use crate::graphics::Image;
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::{CStr, c_void},
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};
use tempfile::{Builder, NamedTempFile};

pub fn notify(message: &str) {
    let _ = crate::platform::host::PlatformServices::linux_shared()
        .and_then(|services| services.notify("NuxShot", message));
}
pub fn success(message: &str) {
    if crate::preferences::current().notifications {
        notify(message);
    }
}
pub fn directory() -> Result<PathBuf> {
    let configured = &crate::preferences::current().directory;
    if !configured.as_os_str().is_empty() {
        std::fs::create_dir_all(configured)?;
        return Ok(configured.clone());
    }
    let dir = crate::platform::host::PlatformServices::linux_shared()
        .and_then(|services| services.paths())
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .pictures_dir
        .join("NuxShot");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
pub fn save(image: &Image) -> Result<PathBuf> {
    let dir = directory()?;
    let temp = NamedTempFile::new_in(&dir)?;
    image.save(temp.path())?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_micros();
    let name = dir.join(format!("NuxShot-{stamp}.png"));
    temp.persist_noclobber(&name)?;
    success(&format!("已保存至 {}", name.display()));
    Ok(name)
}
pub fn png(image: &Image) -> Result<NamedTempFile> {
    let file = Builder::new().suffix(".png").tempfile()?;
    image.save(file.path())?;
    Ok(file)
}
pub fn copy(image: &Image) -> Result<()> {
    crate::platform::host::PlatformServices::linux_shared()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .write_clipboard_image(
            &crate::platform::core::PixelBuffer::new(
                image.w as u32,
                image.h as u32,
                image.pixels().to_vec(),
            )
            .map_err(|error| anyhow::anyhow!(error.to_string()))?,
        )
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if crate::preferences::current().auto_save {
        save(image)?;
    }
    Ok(())
}
pub fn text(value: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "选区内未识别到文字");
    crate::platform::host::PlatformServices::linux_shared()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .write_clipboard_text(value)
        .map_err(|error| anyhow::anyhow!(error.to_string()))
}
pub fn paste() -> Result<Image> {
    let pixels = crate::platform::host::PlatformServices::linux_shared()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .read_clipboard_image()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .context("剪贴板里没有 PNG 图像")?;
    Image::from_bytes(pixels.width as i32, pixels.height as i32, &pixels.rgba)
}
pub fn ocr(image: &Image) -> Result<String> {
    let file = png(image)?;
    let list = Command::new("tesseract")
        .arg("--list-langs")
        .output()
        .context("请安装 tesseract-ocr")?;
    let available = String::from_utf8_lossy(&list.stdout);
    let requested = &crate::preferences::current().language;
    let langs = ["chi_sim", "eng", "chi_tra"]
        .into_iter()
        .filter(|lang| requested == "auto" || requested == *lang)
        .filter(|lang| available.lines().any(|s| s == *lang))
        .collect::<Vec<_>>()
        .join("+");
    ensure!(
        !langs.is_empty(),
        "缺少所选 OCR 语言包，请安装对应的 Tesseract 语言包或选择自动"
    );
    let result = Command::new("tesseract")
        .arg(file.path())
        .args(["stdout", "-l", &langs, "--psm", "6"])
        .output()?;
    ensure!(
        result.status.success(),
        "OCR 失败，{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value = String::from_utf8(result.stdout)?;
    ensure!(!value.trim().is_empty(), "未识别到文字。可用语言 {langs}");
    Ok(value.trim().into())
}

unsafe extern "C" {
    fn ZXing_ImageView_new(
        data: *const u8,
        width: i32,
        height: i32,
        format: u32,
        row: i32,
        pixel: i32,
    ) -> *mut c_void;
    fn ZXing_ImageView_delete(view: *mut c_void);
    fn ZXing_ReadBarcodes(view: *mut c_void, options: *const c_void) -> *mut c_void;
    fn ZXing_Barcodes_size(codes: *const c_void) -> i32;
    fn ZXing_Barcodes_at(codes: *const c_void, index: i32) -> *const c_void;
    fn ZXing_Barcode_text(code: *const c_void) -> *mut i8;
    fn ZXing_Barcodes_delete(codes: *mut c_void);
    fn ZXing_free(ptr: *mut c_void);
}
pub fn qr(image: &Image) -> Result<String> {
    let gray = image
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8)
        .collect::<Vec<_>>();
    let mut values = Vec::new();
    // ZXing-C ImageFormat::Lum. The view borrows gray for this synchronous read.
    unsafe {
        let view = ZXing_ImageView_new(gray.as_ptr(), image.w, image.h, 0x01000000, image.w, 1);
        ensure!(!view.is_null(), "扫码图像无效");
        let codes = ZXing_ReadBarcodes(view, std::ptr::null());
        ZXing_ImageView_delete(view);
        if !codes.is_null() {
            for i in 0..ZXing_Barcodes_size(codes) {
                let s = ZXing_Barcode_text(ZXing_Barcodes_at(codes, i));
                if !s.is_null() {
                    values.push(CStr::from_ptr(s).to_string_lossy().into_owned());
                    ZXing_free(s.cast());
                }
            }
            ZXing_Barcodes_delete(codes);
        }
    }
    if values.is_empty() {
        bail!("选区内没有可识别的二维码或条形码")
    }
    Ok(values.join("\n"))
}

pub fn pin(image: &Image, x: i32, y: i32, screen: usize, scale: f64) -> Result<()> {
    let file = png(image)?;
    // Hand over an open descriptor, never leave a pin bitmap on disk.
    Command::new(std::env::current_exe()?)
        .arg("pin-stdin")
        .args([
            x.to_string(),
            y.to_string(),
            screen.to_string(),
            scale.to_string(),
        ])
        .stdin(file.reopen()?)
        .spawn()?;
    Ok(())
}
pub fn stdin_image() -> Result<Image> {
    let mut f = NamedTempFile::new()?;
    std::io::copy(
        &mut std::io::Read::take(std::io::stdin(), 400_000_000),
        &mut f,
    )?;
    Image::load(f.path())
}
pub fn open(path: &Path) -> Result<()> {
    crate::platform::host::PlatformServices::linux_shared()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?
        .open_path(path)
        .map_err(|error| anyhow::anyhow!(error.to_string()))
}
