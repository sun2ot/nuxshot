pub mod control;
mod overlay;
pub mod screen;

pub const APP_ID: &str = "io.github.sun2ot.nuxshot";

use crate::{
    editor::Action,
    graphics::{Image, pt},
    platform::{
        core::{CaptureRequest, CaptureTarget},
        host::PlatformServices,
        image,
    },
    preferences,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, SystemTime},
};
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::Ole::{OleInitialize, OleUninitialize},
};
use windows_sys::{
    Win32::UI::{HiDpi::*, WindowsAndMessaging::*},
    core::w,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn show_error(error: &anyhow::Error) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(&format!("{error:#}")).as_ptr(),
            w!("NuxShot"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn ocr(image: &Image, language: &str) -> Result<String> {
    let preferences = crate::preferences::current();
    if preferences.ocr_backend == "rapidocr" {
        return crate::ocr::recognize(image, &preferences.ocr_model)
            .context("RapidOCR 识别失败，请检查增强模型是否已下载");
    }
    let engine = match language {
        "auto" => OcrEngine::TryCreateFromUserProfileLanguages(),
        value => {
            let tag = match value {
                "chi_sim" => "zh-Hans-CN",
                "chi_tra" => "zh-Hant-TW",
                "eng" => "en-US",
                _ => bail!("未知 OCR 语言"),
            };
            OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&tag.into())?)
        }
    }
    .context("请在 Windows 设置的语言选项中安装对应的 OCR 语言包")?;
    let limit = OcrEngine::MaxImageDimension()? as i32;
    ensure!(
        image.w <= limit && image.h <= limit,
        "Windows OCR 支持的最大边长为 {limit} 像素，请缩小选区"
    );
    let writer = DataWriter::new()?;
    writer.WriteBytes(image.pixels())?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        image.w,
        image.h,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        lines.push(line.Text()?.to_string_lossy());
    }
    let text = lines.join("\n");
    ensure!(!text.trim().is_empty(), "选区内未识别到文字");
    Ok(text)
}

fn handle_ocr_result(services: &PlatformServices, value: &str) -> Result<()> {
    if let Some(edited) = crate::ocr_editor::edit(value)? {
        services.write_clipboard_text(&edited)?;
        success(
            services,
            &format!("已复制 {} 个字符", edited.chars().count()),
        );
    }
    Ok(())
}

fn recognize(image: &Image, barcode: bool) -> Result<String> {
    if !barcode {
        return ocr(image, &preferences::current().language);
    }
    let luminance = image
        .pixels()
        .chunks_exact(4)
        .map(|pixel| {
            ((pixel[0] as u32 * 29 + pixel[1] as u32 * 150 + pixel[2] as u32 * 77) >> 8) as u8
        })
        .collect();
    let result = rxing::helpers::detect_in_luma(luminance, image.w as u32, image.h as u32, None)
        .map_err(|_| anyhow::anyhow!("没有识别到二维码或条码"))?;
    Ok(result.getText().to_owned())
}

fn directory(services: &PlatformServices) -> Result<PathBuf> {
    let mut folder = preferences::current().directory.clone();
    if folder.as_os_str().is_empty() {
        folder = services.paths()?.pictures_dir.join("NuxShot");
    }
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

fn success(services: &PlatformServices, message: &str) {
    let preferences = preferences::current();
    if preferences.notifications {
        let _ = services.notify("NuxShot", message);
    }
    if preferences.sounds {
        let _ = services.play_sound("success");
    }
}

fn save(services: &PlatformServices, image: &Image) -> Result<()> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_micros();
    let folder = directory(services)?;
    let path = folder.join(format!("NuxShot-{stamp}.png"));
    let temp = tempfile::Builder::new()
        .suffix(".png")
        .tempfile_in(folder)?;
    image::save_png(&image.rgba(), temp.path())?;
    temp.persist_noclobber(&path)?;
    success(services, &format!("已保存至 {}", path.display()));
    Ok(())
}

fn copy(services: &PlatformServices, image: &Image) -> Result<()> {
    services.write_clipboard_image(&image.rgba())?;
    if preferences::current().auto_save {
        save(services, image)?;
    } else {
        success(services, &format!("截图已复制  {} × {}", image.w, image.h));
    }
    Ok(())
}

fn execute(services: &PlatformServices, command: &str, path: Option<&Path>) -> Result<()> {
    let load = || -> Result<Image> {
        Image::from_rgba(image::load_png(path.context("需要 PNG 路径")?)?)
    };
    match command {
        "open" | "gui" | "settings" | "tray" => return control::run(services, command == "tray"),
        "pictures" => return Ok(services.open_path(&directory(services)?)?),
        "ocr" | "qr" => {
            println!("{}", recognize(&load()?, command == "qr")?);
            return Ok(());
        }
        "pin" => {
            let image = Image::from_rgba(
                services
                    .read_clipboard_image()?
                    .context("剪贴板里没有图像")?,
            )?;
            return overlay::pin(services, &image, pt(80., 80.));
        }
        "--help" | "-h" => {
            println!(
                "nuxshot [open|settings|tray|pictures|pin|capture|delay|full|window|edit|ocr|qr] [PNG]"
            );
            return Ok(());
        }
        "capture" | "full" | "window" | "edit" | "delay" => (),
        _ => bail!("未知操作：{command}"),
    }
    let prefs = preferences::current();
    if command == "delay" {
        std::thread::sleep(Duration::from_secs(prefs.delay));
    }
    let loaded = command == "edit";
    let (source, origin) = if loaded {
        (load()?, pt(0., 0.))
    } else {
        let target = if command == "window" {
            CaptureTarget::Window("active".into())
        } else {
            CaptureTarget::Desktop
        };
        let frame = services.capture.capture(CaptureRequest {
            target,
            include_cursor: prefs.cursor,
            include_decoration: prefs.decoration,
        })?;
        (
            Image::from_rgba(frame.pixels)?,
            pt(frame.origin.x, frame.origin.y),
        )
    };
    let output = |image: &Image| -> Result<()> {
        if !loaded && let Some(path) = path {
            return Ok(image::save_png(&image.rgba(), path)?);
        }
        copy(services, image)
    };
    if matches!(command, "full" | "window") {
        return output(&source);
    }
    let Some((action, editor)) = overlay::edit(source, origin, loaded)? else {
        return Ok(());
    };
    let selection = editor.pixels(editor.selection.unwrap_or(editor.bounds));
    if action == Action::Color {
        services.write_clipboard_text(&editor.color())?;
        success(services, "颜色已复制");
        return Ok(());
    }
    if action == Action::Scroll {
        ensure!(!loaded, "文件编辑模式无法滚动截屏");
        drop(editor);
        std::thread::sleep(Duration::from_millis(200));
        if let Some(image) = overlay::scroll_capture(origin, selection)? {
            output(&image)?;
        }
        return Ok(());
    }
    let image = editor.export()?;
    drop(editor);
    match action {
        Action::Copy => output(&image),
        Action::Save if !loaded && path.is_some() => output(&image),
        Action::Save => save(services, &image),
        Action::Pin => overlay::pin(
            services,
            &image,
            pt(origin.x + selection.x, origin.y + selection.y),
        ),
        Action::Ocr | Action::Qr => {
            let result = recognize(&image, action == Action::Qr)?;
            if action == Action::Ocr {
                handle_ocr_result(services, &result)?;
            } else {
                services.write_clipboard_text(&result)?;
                success(services, "识别结果已复制到剪贴板");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn run(services: &PlatformServices, command: &str, path: Option<&Path>) -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
    }
    let result = execute(services, command, path);
    unsafe {
        OleUninitialize();
    }
    result
}
