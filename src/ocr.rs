//! Optional, self-contained RapidOCR backend.
//!
//! The system OCR implementation remains the default. RapidOCR models are
//! downloaded into the user's application data directory and are never
//! required at install time.
use anyhow::{Context, Result, ensure};
use rapidocr_core::{
    RapidOcr,
    model::{ModelAssetSpec, ModelCache, ModelDownloadMode, model_set_by_name},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const MODEL_NAMES: [&str; 4] = [
    "ppocrv5-ch-mobile",
    "ppocrv5-ch-server",
    "ppocrv6-small",
    "ppocrv6-tiny",
];

pub fn model_label(name: &str) -> &'static str {
    match name {
        "ppocrv5-ch-mobile" => "PP-OCRv5 mobile",
        "ppocrv5-ch-server" => "PP-OCRv5 server",
        "ppocrv6-small" => "PP-OCRv6 small",
        "ppocrv6-tiny" => "PP-OCRv6 tiny",
        _ => "RapidOCR",
    }
}

pub fn model_hint(name: &str) -> &'static str {
    match name {
        "ppocrv5-ch-mobile" => "体积略大，识别精度更高，适合复杂截图",
        "ppocrv5-ch-server" => "体积较大，精度最高，适合高质量截图",
        "ppocrv6-small" => "体积适中，速度和精度均衡",
        "ppocrv6-tiny" => "体积更小，速度更快，精度略低",
        _ => "可选的 RapidOCR 模型",
    }
}

fn model_root() -> Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("未找到 LOCALAPPDATA")?;
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("未找到用户数据目录")?;
    Ok(base.join("NuxShot").join("ocr-models"))
}

pub fn model_status(name: &str) -> Result<bool> {
    let spec = model_set_by_name(name).context("未知 OCR 模型")?;
    Ok(ModelCache::new(model_root()?)
        .missing_assets(spec)
        .is_empty())
}

pub fn models() -> Result<serde_json::Value> {
    let preferences = crate::shortcuts::Settings::load()
        .map(|settings| settings.preferences)
        .unwrap_or_default();
    Ok(serde_json::json!(
        MODEL_NAMES
            .iter()
            .map(|name| serde_json::json!({
                "id": name,
                "label": model_label(name),
                "hint": model_hint(name),
                "installed": model_status(name).unwrap_or(false),
                "enabled": preferences.ocr_backend == "rapidocr" && preferences.ocr_model == *name,
            }))
            .collect::<Vec<_>>()
    ))
}

fn part_path(path: &Path) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(".part");
    PathBuf::from(value)
}

fn download_with_progress(name: &str, mut progress: impl FnMut(f32)) -> Result<()> {
    let spec = model_set_by_name(name).context("未知 OCR 模型")?;
    let cache = ModelCache::new(model_root()?);
    let missing = cache.missing_assets(spec);
    if missing.is_empty() {
        cache
            .ensure_model_set(spec, ModelDownloadMode::Never)
            .with_context(|| format!("校验 {} 模型失败", model_label(name)))?;
        progress(1.0);
        return Ok(());
    }
    fs::create_dir_all(cache.root()).context("创建 OCR 模型目录失败")?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("NuxShot RapidOCR model downloader")
        .build()
        .context("创建 OCR 模型下载器失败")?;
    let count = missing.len() as f32;
    for (index, asset) in missing.into_iter().enumerate() {
        download_asset(
            &client,
            cache.asset_path(asset),
            asset,
            index as f32 / count,
            1.0 / count,
            &mut progress,
        )
        .with_context(|| format!("下载 {} 失败", asset.name))?;
    }
    cache
        .ensure_model_set(spec, ModelDownloadMode::Never)
        .with_context(|| format!("校验 {} 模型失败", model_label(name)))?;
    progress(1.0);
    Ok(())
}

fn download_asset(
    client: &reqwest::blocking::Client,
    path: PathBuf,
    asset: ModelAssetSpec,
    base: f32,
    weight: f32,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    let part = part_path(&path);
    let _ = fs::remove_file(&part);
    let result = (|| -> Result<()> {
        let mut response = client
            .get(asset.url)
            .send()
            .with_context(|| format!("请求 {} 失败", asset.url))?
            .error_for_status()
            .with_context(|| format!("下载地址返回错误 {}", asset.url))?;
        let total = response.content_length();
        let mut file = fs::File::create(&part).context("创建临时模型文件失败")?;
        let mut hasher = Sha256::new();
        let mut read_total = 0_u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = response.read(&mut buffer).context("读取模型下载内容失败")?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])
                .context("写入临时模型文件失败")?;
            hasher.update(&buffer[..read]);
            read_total += read as u64;
            if let Some(total) = total.filter(|total| *total > 0) {
                progress((base + weight * (read_total as f32 / total as f32)).min(1.0));
            }
        }
        file.flush().context("刷新模型文件失败")?;
        file.sync_all().context("同步模型文件失败")?;
        if let Some(expected) = asset.sha256 {
            let actual = hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            ensure!(
                actual == expected,
                "模型校验失败，期望 {expected}，实际 {actual}"
            );
        }
        drop(file);
        fs::rename(&part, &path).context("安装模型文件失败")?;
        progress((base + weight).min(1.0));
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

pub fn recognize(image: &crate::graphics::Image, name: &str) -> Result<String> {
    let spec = model_set_by_name(name).context("未知 OCR 模型")?;
    let root = model_root()?;
    let cache = ModelCache::new(&root);
    ensure!(
        cache.missing_assets(spec).is_empty(),
        "增强 OCR 模型尚未下载，请先在设置页下载"
    );
    let mut runner = RapidOcr::new(cache.config_for(spec)).context("初始化 RapidOCR 失败")?;
    let mut rgb = image::RgbImage::new(image.w as u32, image.h as u32);
    for (dst, src) in rgb.pixels_mut().zip(image.pixels().chunks_exact(4)) {
        // Both Cairo's ARGB32 memory layout and the Windows drawing buffer are
        // BGRA on little-endian hosts. RapidOCR's detector is more stable on
        // grayscale input for colored terminal text and long ASCII hashes.
        let value = ((src[2] as u32 * 77 + src[1] as u32 * 150 + src[0] as u32 * 29) >> 8) as u8;
        *dst = image::Rgb([value, value, value]);
    }
    let output = runner.run_image(&rgb).context("RapidOCR 识别失败")?;
    let text = output
        .lines
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    ensure!(!text.trim().is_empty(), "选区内未识别到文字");
    Ok(text)
}

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

pub fn download_serialized_with_progress(name: &str, mut progress: impl FnMut(f32)) -> Result<()> {
    let _guard = DOWNLOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    progress(0.0);
    download_with_progress(name, &mut progress)
}
