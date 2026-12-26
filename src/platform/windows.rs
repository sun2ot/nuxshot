//! Windows providers built on Win32/.NET system bridges.

use super::{
    core::{
        CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError,
        Rect, ShortcutBinding, UserPaths,
    },
    host::PlatformServices,
    sdk::{CaptureProvider, ClipboardProvider, DesktopServices, ShortcutProvider, TrayProvider},
};
use serde_json::Value;
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};
use tempfile::TempDir;

const DPI_AWARE: &str = r#"
Add-Type 'using System.Runtime.InteropServices; public static class NuxDpi {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr context);
}'
[void][NuxDpi]::SetProcessDpiAwarenessContext([IntPtr](-4))
"#;

#[derive(serde::Deserialize)]
struct Selection {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    path: Option<PathBuf>,
}

pub fn show_error(error: &PlatformError) {
    let _ = powershell(
        "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.MessageBox]::Show($env:NUXSHOT_ERROR,'NuxShot')",
    )
    .env("NUXSHOT_ERROR", error.to_string())
    .status();
}

pub fn run(
    services: &PlatformServices,
    command: &str,
    destination: Option<&Path>,
) -> Result<(), PlatformError> {
    let target = match command {
        "capture" | "full" => CaptureTarget::Desktop,
        "window" => CaptureTarget::Window("active".into()),
        _ => {
            return Err(PlatformError::InvalidData(
                "expected capture, full or window",
            ));
        }
    };
    let mut pixels = services
        .capture
        .capture(CaptureRequest {
            target,
            include_cursor: false,
            include_decoration: true,
        })?
        .pixels;
    let mut output = destination.map(Path::to_owned);
    if command == "capture" {
        let directory = png_directory()?;
        let preview = directory.path().join("preview.png");
        super::image::save_png(&pixels, &preview)?;
        let script = format!("{DPI_AWARE}\n{}", include_str!("select.ps1"));
        let response = command_output(
            powershell(&script)
                .env("NUXSHOT_PREVIEW", preview)
                .env("NUXSHOT_DESTINATION", destination.unwrap_or(Path::new(""))),
        )?;
        if response.trim().is_empty() {
            return Ok(());
        }
        let selection: Selection = serde_json::from_str(&response)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        output = selection.path.or(output);
        let image = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.rgba)
            .ok_or(PlatformError::InvalidData("invalid screenshot"))?;
        let cropped = image::imageops::crop_imm(
            &image,
            selection.left,
            selection.top,
            selection.width,
            selection.height,
        )
        .to_image();
        pixels = PixelBuffer::new(cropped.width(), cropped.height(), cropped.into_raw())?;
    }
    match output {
        Some(path) => super::image::save_png(&pixels, &path),
        None => services.clipboard.write_image(&pixels),
    }
}

fn png_directory() -> Result<TempDir, PlatformError> {
    tempfile::tempdir().map_err(|error| PlatformError::Unavailable(error.to_string()))
}

fn powershell(script: &str) -> Command {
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

fn command_output(command: &mut Command) -> Result<String, PlatformError> {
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
fn capture_script(request: &CaptureRequest, path: &str) -> String {
    let path = ps_quote(path);
    let bounds = match &request.target {
        CaptureTarget::Desktop => "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $x=$b.Left; $y=$b.Top; $w=$b.Width; $h=$b.Height".to_owned(),
        CaptureTarget::Display(id) => format!("$s=[Windows.Forms.Screen]::AllScreens | Where-Object {{$_.DeviceName -eq \"{}\"}} | Select-Object -First 1; if ($null -eq $s) {{ throw 'display not found' }}; $b=$s.Bounds; $x=$b.Left; $y=$b.Top; $w=$b.Width; $h=$b.Height", ps_quote(id)),
        CaptureTarget::Area(rect) => format!("$x={}; $y={}; $w={}; $h={}", rect.x.round(), rect.y.round(), rect.w.round().max(1.), rect.h.round().max(1.)),
        CaptureTarget::Window(_) => "$sig='using System; using System.Runtime.InteropServices; public static class NuxShotWin { [DllImport(\"user32.dll\")] public static extern IntPtr GetForegroundWindow(); [DllImport(\"user32.dll\")] public static extern bool GetWindowRect(IntPtr h, out RECT r); public struct RECT { public int Left; public int Top; public int Right; public int Bottom; } }'; Add-Type $sig; $r=New-Object NuxShotWin+RECT; [NuxShotWin]::GetWindowRect([NuxShotWin]::GetForegroundWindow(), [ref]$r) | Out-Null; $x=$r.Left; $y=$r.Top; $w=$r.Right-$r.Left; $h=$r.Bottom-$r.Top".to_owned(),
    };
    format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; {}; if ($w -le 0 -or $h -le 0) {{ throw 'invalid capture bounds' }}; $bmp=New-Object Drawing.Bitmap $w,$h; $g=[Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($x,$y,0,0,$bmp.Size); $bmp.Save(\"{}\",[Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()",
        bounds, path
    )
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
        let directory = png_directory()?;
        let file = directory.path().join("capture.png");
        let script = capture_script(&request, &file.to_string_lossy());
        powershell_status(&format!("{DPI_AWARE}\n{script}"))?;
        frame(&file, "windows/gdi")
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
        powershell_status(&format!("Set-Clipboard -Value \"{}\"", ps_quote(value)))
    }
}

fn windows_hotkey(value: &str) -> Option<(u32, u32)> {
    let mut modifiers = 0;
    let mut key = None;
    for part in value
        .split('+')
        .map(|part| part.trim().to_ascii_lowercase())
    {
        match part.as_str() {
            "alt" => modifiers |= 1,
            "ctrl" | "control" => modifiers |= 2,
            "shift" => modifiers |= 4,
            "win" | "meta" | "super" => modifiers |= 8,
            "space" => key = Some(0x20),
            "enter" | "return" => key = Some(0x0d),
            "tab" => key = Some(0x09),
            "escape" | "esc" => key = Some(0x1b),
            "backspace" => key = Some(0x08),
            "delete" | "del" => key = Some(0x2e),
            "insert" | "ins" => key = Some(0x2d),
            "home" => key = Some(0x24),
            "end" => key = Some(0x23),
            "pageup" | "page-up" => key = Some(0x21),
            "pagedown" | "page-down" => key = Some(0x22),
            "left" => key = Some(0x25),
            "up" => key = Some(0x26),
            "right" => key = Some(0x27),
            "down" => key = Some(0x28),
            function
                if function.len() > 1
                    && function.starts_with('f')
                    && function[1..]
                        .parse::<u32>()
                        .is_ok_and(|n| (1..=24).contains(&n)) =>
            {
                key = Some(0x70 + function[1..].parse::<u32>().ok()? - 1)
            }
            single if single.len() == 1 => key = single.as_bytes().first().copied().map(u32::from),
            _ => return None,
        }
    }
    key.map(|key| (modifiers, key))
}
pub struct WindowsShortcuts {
    process: Mutex<Option<std::process::Child>>,
}
impl WindowsShortcuts {
    pub fn new() -> Self {
        Self::default()
    }
}
impl Default for WindowsShortcuts {
    fn default() -> Self {
        Self {
            process: Mutex::new(None),
        }
    }
}
impl Drop for WindowsShortcuts {
    fn drop(&mut self) {
        if let Ok(process) = self.process.get_mut()
            && let Some(mut child) = process.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl ShortcutProvider for WindowsShortcuts {
    fn id(&self) -> &'static str {
        "windows-register-hotkey"
    }
    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        let mut definitions = Vec::with_capacity(bindings.len());
        for (index, binding) in bindings.iter().enumerate() {
            let Some((modifiers, key)) = windows_hotkey(&binding.accelerator) else {
                return Err(PlatformError::InvalidData("invalid Windows accelerator"));
            };
            definitions.push(format!(
                "[NuxShotHotkeys]::Register({}, {}, {})",
                0x4e00 + index as i32,
                modifiers,
                key
            ));
        }
        let script = format!(
            r#"Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NuxShotHotkeys {{
  [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr h, int id, uint modifiers, uint key);
  [DllImport("user32.dll")] public static extern int GetMessage(out MSG message, IntPtr h, uint min, uint max);
  [StructLayout(LayoutKind.Sequential)] public struct MSG {{ public IntPtr h; public uint m; public UIntPtr w; public IntPtr l; public uint t; public int x; public int y; }}
}}
'@;
{};
$message = New-Object NuxShotHotkeys+MSG;
while ([NuxShotHotkeys]::GetMessage([ref]$message, [IntPtr]::Zero, 0, 0) -gt 0) {{ }}"#,
            definitions.join("; ")
        );
        let child = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                PlatformError::Unavailable(format!("RegisterHotKey unavailable: {error}"))
            })?;
        let mut process = self
            .process
            .lock()
            .map_err(|_| PlatformError::Unavailable("hotkey lock poisoned".into()))?;
        if let Some(mut previous) = process.replace(child) {
            let _ = previous.kill();
            let _ = previous.wait();
        }
        Ok(())
    }

    fn unregister(&self) -> Result<(), PlatformError> {
        let mut process = self
            .process
            .lock()
            .map_err(|_| PlatformError::Unavailable("hotkey lock poisoned".into()))?;
        if let Some(mut child) = process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        Ok(())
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
        powershell_status(&format!(
            "Start-Process -FilePath \"{}\"",
            ps_quote(&path.to_string_lossy())
        ))
    }
}

pub struct WindowsTray;
struct WindowsTrayProcess(Option<std::process::Child>);
impl Drop for WindowsTrayProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl TrayProvider for WindowsTray {
    fn id(&self) -> &'static str {
        "windows-notifyicon-tray"
    }
    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError> {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $n=New-Object Windows.Forms.NotifyIcon; $n.Icon=[Drawing.SystemIcons]::Application; $n.Text='NuxShot'; $n.Visible=$true; while ($true) { Start-Sleep -Seconds 60 }";
        let child = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| PlatformError::Unavailable(format!("tray unavailable: {error}")))?;
        Ok(Box::new(WindowsTrayProcess(Some(child))) as Box<dyn std::any::Any + Send>)
    }
}
