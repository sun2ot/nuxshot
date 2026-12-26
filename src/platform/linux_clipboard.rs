//! X11/Wayland clipboard adapter.

use super::{
    core::{PixelBuffer, PlatformError},
    sdk::ClipboardProvider,
};
use std::{
    io::Write,
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

pub struct LinuxClipboard;

impl LinuxClipboard {
    fn x11() -> bool {
        crate::capture::x11()
    }

    fn command_write(mime: &str, data: &[u8]) -> Result<(), PlatformError> {
        let mut command = if Self::x11() {
            let mut command = Command::new("xclip");
            command.args(["-selection", "clipboard", "-t", mime]);
            command
        } else {
            let mut command = Command::new("wl-copy");
            command.args(["--type", mime]);
            command
        };
        let mut child = command.stdin(Stdio::piped()).spawn().map_err(|error| {
            PlatformError::Unavailable(format!("需要 wl-clipboard 或 xclip: {error}"))
        })?;
        child
            .stdin
            .take()
            .ok_or(PlatformError::Unavailable("无法打开剪贴板输入".into()))?
            .write_all(data)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let status = child
            .wait()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Unavailable("无法复制到剪贴板".into()))
        }
    }
}

impl ClipboardProvider for LinuxClipboard {
    fn id(&self) -> &'static str {
        "linux-clipboard"
    }

    fn read_image(&self) -> Result<Option<PixelBuffer>, PlatformError> {
        let output = if Self::x11() {
            Command::new("xclip")
                .args(["-selection", "clipboard", "-t", "image/png", "-o"])
                .output()
        } else {
            Command::new("wl-paste")
                .args(["--no-newline", "--type", "image/png"])
                .output()
        }
        .map_err(|error| PlatformError::Unavailable(format!("无法读取剪贴板: {error}")))?;
        if !output.status.success() || output.stdout.is_empty() {
            return Ok(None);
        }
        let mut file =
            NamedTempFile::new().map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        file.write_all(&output.stdout)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        Ok(Some(super::image::load_png(file.path())?))
    }

    fn write_image(&self, image: &PixelBuffer) -> Result<(), PlatformError> {
        let file =
            NamedTempFile::new().map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        super::image::save_png(image, file.path())?;
        Self::command_write(
            "image/png",
            &std::fs::read(file.path())
                .map_err(|error| PlatformError::Unavailable(error.to_string()))?,
        )
    }

    fn write_text(&self, value: &str) -> Result<(), PlatformError> {
        Self::command_write(
            if Self::x11() {
                "UTF8_STRING"
            } else {
                "text/plain;charset=utf-8"
            },
            value.as_bytes(),
        )
    }
}
