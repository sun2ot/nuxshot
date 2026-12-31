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
    mem::size_of,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
    time::Duration,
};
use tempfile::TempDir;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};
use windows_sys::{
    Win32::{
        System::LibraryLoader::GetModuleHandleW,
        System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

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
        damage: None,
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
            CaptureTarget::Window(_) => {
                // A tray context menu temporarily owns the foreground HWND.
                // The tray launcher forwards the original handle through the
                // child process environment so this request cannot capture
                // the zero-sized hidden tray owner.
                let handle = env::var("NUXSHOT_CAPTURE_HWND")
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .map(|value| value as _);
                handle.map_or_else(
                    || crate::win::screen::active(request.include_decoration),
                    |window| crate::win::screen::active_handle(window, request.include_decoration),
                )?
            }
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
            damage: None,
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
        native_toast(title, body).or_else(|toast_error| {
            native_balloon(title, body).map_err(|balloon_error| {
                PlatformError::Unavailable(format!(
                    "Windows notification failed: {toast_error}; fallback failed: {balloon_error}"
                ))
            })
        })
    }
    fn play_sound(&self, _sound: &str) -> Result<(), PlatformError> {
        powershell_status("Add-Type -AssemblyName System.Console; [Console]::Beep(880,120)")
    }
    fn open_path(&self, path: &Path) -> Result<(), PlatformError> {
        Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}

fn xml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' | '\n' | '\r' => escaped.push(character),
            character if character < ' ' => (),
            character => escaped.push(character),
        }
    }
    escaped
}

fn toast_xml(title: &str, body: &str) -> String {
    let mut lines = format!("<text>{}</text>", xml_escape(title));
    if !body.is_empty() {
        lines.push_str(&format!("<text>{}</text>", xml_escape(body)));
    }
    format!("<toast><visual><binding template=\"ToastGeneric\">{lines}</binding></visual></toast>")
}

fn native_toast(title: &str, body: &str) -> Result<(), PlatformError> {
    register_notification_app()?;
    let document = XmlDocument::new()
        .and_then(|document| {
            document.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
            Ok(document)
        })
        .map_err(|error| PlatformError::Unavailable(format!("无法创建 Windows Toast：{error}")))?;
    let toast = ToastNotification::CreateToastNotification(&document)
        .map_err(|error| PlatformError::Unavailable(format!("无法创建 Windows Toast：{error}")))?;
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(crate::win::APP_ID))
            .map_err(|error| {
                PlatformError::Unavailable(format!("无法连接 Windows Toast：{error}"))
            })?;
    notifier
        .Show(&toast)
        .map_err(|error| PlatformError::Unavailable(format!("无法显示 Windows Toast：{error}")))
}

fn registry_string(key: &str, name: &str, value: &str) -> Result<(), PlatformError> {
    let key = key.encode_utf16().chain([0]).collect::<Vec<_>>();
    let name = name.encode_utf16().chain([0]).collect::<Vec<_>>();
    let value = value.encode_utf16().chain([0]).collect::<Vec<_>>();
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * size_of::<u16>()) as u32,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(PlatformError::Unavailable(format!(
            "无法注册 Windows 通知应用：错误 {status}"
        )))
    }
}

fn register_notification_app() -> Result<(), PlatformError> {
    let key = format!("Software\\Classes\\AppUserModelId\\{}", crate::win::APP_ID);
    registry_string(&key, "DisplayName", "NuxShot")?;
    let icon = std::env::current_exe()
        .map_err(|error| PlatformError::Unavailable(format!("无法确定 NuxShot 路径：{error}")))?;
    registry_string(&key, "IconUri", &icon.to_string_lossy())
}

fn copy_wide(target: &mut [u16], value: &str) {
    let mut offset = 0;
    for character in value.chars() {
        let mut units = [0; 2];
        let encoded = character.encode_utf16(&mut units);
        if offset + encoded.len() >= target.len() {
            break;
        }
        target[offset..offset + encoded.len()].copy_from_slice(encoded);
        offset += encoded.len();
    }
}

fn native_balloon(title: &str, body: &str) -> Result<(), PlatformError> {
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("NuxShot.Notification"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        if window.is_null() {
            return Err(PlatformError::Unavailable(
                "无法创建 Windows 通知窗口".into(),
            ));
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            ..Default::default()
        };
        copy_wide(&mut data.szTip, "NuxShot");
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            DestroyWindow(window);
            return Err(PlatformError::Unavailable(
                "无法创建 Windows 通知区域图标".into(),
            ));
        }
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        copy_wide(&mut data.szInfoTitle, title);
        copy_wide(&mut data.szInfo, body);
        let shown = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
        std::thread::sleep(Duration::from_secs(3));
        Shell_NotifyIconW(
            NIM_DELETE,
            &NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                ..Default::default()
            },
        );
        DestroyWindow(window);
        if !shown {
            return Err(PlatformError::Unavailable(
                "无法显示 Windows 通知气泡".into(),
            ));
        }
        Ok(())
    }
}
