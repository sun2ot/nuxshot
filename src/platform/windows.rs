//! Windows providers built on Win32/.NET system bridges.

use super::{
    core::{
        CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError,
        Rect, UserPaths,
    },
    sdk::{CaptureProvider, ClipboardProvider, DesktopServices},
};
use serde_json::Value;
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub use crate::win::{
    control::{WindowsShortcuts, WindowsTray},
    run, show_error,
};

pub fn current_status(tray: bool) -> Value {
    serde_json::json!({
        "session":"Windows",
        "capture":"虚拟桌面 / 活动窗口 / 滚动区域",
        "capture_backend":"Win32 GDI",
        "shortcuts":"RegisterHotKey",
        "tray":if tray {"Windows 通知区域"} else {"未检测到托盘"},
        "architecture":"NSH · Direct2D",
        "capabilities":["screen-capture","window-capture","clipboard","global-shortcuts","notifications","tray","filesystem","ocr","barcode","scroll"]
    })
}

fn png_directory() -> Result<TempDir, PlatformError> {
    tempfile::tempdir().map_err(|error| PlatformError::Unavailable(error.to_string()))
}

pub(crate) fn powershell(script: &str) -> Command {
    let mut command = Command::new("powershell.exe");
    command
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command"])
        .arg(format!(
            "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8;\n{script}"
        ));
    command
}

fn ps_quote(value: &str) -> String {
    value
        .replace('`', "``")
        .replace('$', "`$")
        .replace('"', "`\"")
}
fn powershell_status(script: &str) -> Result<(), PlatformError> {
    powershell_output(script).map(|_| ())
}
fn powershell_output(script: &str) -> Result<String, PlatformError> {
    command_output(&mut powershell(script))
}

pub(crate) fn command_output(command: &mut Command) -> Result<String, PlatformError> {
    let output = command
        .output()
        .map_err(|error| PlatformError::Unavailable(format!("PowerShell unavailable: {error}")))?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|error| {
            PlatformError::Unavailable(format!("PowerShell output is not UTF-8: {error}"))
        })
    } else {
        Err(PlatformError::Unavailable(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}
fn frame(path: &Path, source: &str) -> Result<CapturedFrame, PlatformError> {
    let pixels = super::image::load_png(path)?;
    Ok(CapturedFrame {
        pixels,
        origin: super::core::Point::default(),
        scale: 1.,
        source: source.into(),
    })
}
pub struct WindowsCapture;
impl CaptureProvider for WindowsCapture {
    fn id(&self) -> &'static str {
        "windows-gdi-capture"
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        let json = powershell_output(
            "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.Screen]::AllScreens | ForEach-Object { [PSCustomObject]@{ id=$_.DeviceName; name=$_.DeviceName; x=$_.Bounds.Left; y=$_.Bounds.Top; w=$_.Bounds.Width; h=$_.Bounds.Height; scale=1.0 } } | ConvertTo-Json -Compress",
        )?;
        let values: Vec<Value> = match serde_json::from_str(&json) {
            Ok(Value::Array(values)) => values,
            Ok(value) => vec![value],
            Err(error) => {
                return Err(PlatformError::Unavailable(format!(
                    "invalid display list: {error}"
                )));
            }
        };
        values
            .into_iter()
            .map(|value| {
                let number = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or_default();
                let text = |key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                Ok(DisplayInfo {
                    id: text("id"),
                    name: text("name"),
                    bounds: Rect {
                        x: number("x"),
                        y: number("y"),
                        w: number("w"),
                        h: number("h"),
                    },
                    scale: number("scale").max(1.),
                })
            })
            .collect()
    }
    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let area = match &request.target {
            CaptureTarget::Desktop => crate::win::screen::desktop(),
            CaptureTarget::Window(_) => crate::win::screen::active(request.include_decoration)?,
            CaptureTarget::Display(id) => {
                self.displays()?
                    .into_iter()
                    .find(|display| display.id == *id)
                    .ok_or(PlatformError::InvalidData("显示器不存在"))?
                    .bounds
            }
            CaptureTarget::Area(area) => *area,
        };
        let image = crate::win::screen::grab(area, request.include_cursor)?;
        Ok(CapturedFrame {
            pixels: image.rgba(),
            origin: super::core::Point {
                x: area.x,
                y: area.y,
            },
            scale: 1.,
            source: "windows/gdi".into(),
        })
    }
}

pub struct WindowsClipboard;
impl ClipboardProvider for WindowsClipboard {
    fn id(&self) -> &'static str {
        "windows-clipboard"
    }
    fn read_image(&self) -> Result<Option<PixelBuffer>, PlatformError> {
        let directory = png_directory()?;
        let file = directory.path().join("clipboard.png");
        let path = ps_quote(&file.to_string_lossy());
        powershell_status(&format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; if ([Windows.Forms.Clipboard]::ContainsImage()) {{ [Windows.Forms.Clipboard]::GetImage().Save(\"{path}\",[Drawing.Imaging.ImageFormat]::Png) }}"
        ))?;
        if !file.exists() {
            return Ok(None);
        }
        Ok(Some(frame(&file, "windows/clipboard")?.pixels))
    }
    fn write_image(&self, image: &PixelBuffer) -> Result<(), PlatformError> {
        let directory = png_directory()?;
        let file = directory.path().join("clipboard.png");
        super::image::save_png(image, &file)?;
        let path = ps_quote(&file.to_string_lossy());
        powershell_status(&format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $img=[Drawing.Image]::FromFile(\"{path}\"); [Windows.Forms.Clipboard]::SetImage($img); $img.Dispose()"
        ))
    }
    fn write_text(&self, value: &str) -> Result<(), PlatformError> {
        crate::win::screen::copy_text(value)
    }
}

pub struct WindowsDesktop;
impl DesktopServices for WindowsDesktop {
    fn paths(&self) -> Result<UserPaths, PlatformError> {
        let home = env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .ok_or(PlatformError::Unavailable("未设置 USERPROFILE".into()))?;
        Ok(UserPaths {
            config_dir: home.join("AppData/Roaming/NuxShot"),
            data_dir: home.join("AppData/Local/NuxShot"),
            pictures_dir: home.join("Pictures"),
        })
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        powershell_status(&format!(
            "Add-Type -AssemblyName System.Windows.Forms; $n=New-Object Windows.Forms.NotifyIcon; $n.Icon=[Drawing.SystemIcons]::Information; $n.Visible=$true; $n.ShowBalloonTip(3000,\"{}\",\"{}\",[Windows.Forms.ToolTipIcon]::Info); Start-Sleep -Seconds 3; $n.Dispose()",
            ps_quote(title),
            ps_quote(body)
        ))
    }
    fn open_path(&self, path: &Path) -> Result<(), PlatformError> {
        Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}
