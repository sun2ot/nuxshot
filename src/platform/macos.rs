//! macOS providers using Screen Capture, NSPasteboard and LaunchServices.

use super::{
    core::{
        CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError,
        Point, Rect, ShortcutBinding, UserPaths,
    },
    sdk::{CaptureProvider, ClipboardProvider, DesktopServices, ShortcutProvider, TrayProvider},
};
use std::{
    env,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
};
use tempfile::NamedTempFile;

fn frame(path: &Path, source: &str) -> Result<CapturedFrame, PlatformError> {
    let pixels = super::image::load_png(path)?;
    Ok(CapturedFrame {
        pixels,
        origin: Point::default(),
        scale: 1.,
        source: source.into(),
        damage: None,
    })
}
fn shell_quote(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn macos_display_list() -> Result<Vec<DisplayInfo>, PlatformError> {
    let output = Command::new("system_profiler")
        .args(["SPDisplaysDataType", "-json"])
        .output()
        .map_err(|error| {
            PlatformError::Unavailable(format!("system_profiler unavailable: {error}"))
        })?;
    if !output.status.success() {
        return Err(PlatformError::Unavailable(
            "macOS display enumeration failed".into(),
        ));
    }
    let root: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        PlatformError::Unavailable(format!("invalid display metadata: {error}"))
    })?;
    let displays = root
        .get("SPDisplaysDataType")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flat_map(|items| items.iter())
        .flat_map(|item| item.get("spdisplays_ndrvs"))
        .filter_map(serde_json::Value::as_array)
        .flat_map(|items| items.iter())
        .enumerate()
        .map(|(index, item)| {
            let name = item
                .get("_name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Display")
                .to_owned();
            let (width, height) = item
                .get("spdisplays_resolution")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| {
                    let mut numbers = value
                        .split(|character: char| !character.is_ascii_digit())
                        .filter_map(|part| part.parse::<f64>().ok());
                    Some((numbers.next()?, numbers.next()?))
                })
                .unwrap_or((0., 0.));
            DisplayInfo {
                id: index.to_string(),
                name,
                bounds: Rect {
                    x: 0.,
                    y: 0.,
                    w: width,
                    h: height,
                },
                scale: 1.,
            }
        })
        .filter(|display| display.bounds.w > 0. && display.bounds.h > 0.)
        .collect();
    Ok(displays)
}

pub struct MacOsCapture;
impl CaptureProvider for MacOsCapture {
    fn id(&self) -> &'static str {
        "macos-screencapture"
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        macos_display_list()
    }
    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let file =
            NamedTempFile::new().map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let mut command = Command::new("screencapture");
        command.args(["-x", "-t", "png"]);
        match request.target {
            CaptureTarget::Desktop => {}
            CaptureTarget::Display(id) => {
                let display = id
                    .parse::<u32>()
                    .map_err(|_| PlatformError::InvalidData("invalid macOS display identifier"))?;
                command.args(["-D", &display.to_string()]);
            }
            CaptureTarget::Window(_) => {
                command.arg("-w");
            }
            CaptureTarget::Area(rect) => {
                command.args([
                    "-R",
                    &format!(
                        "{},{},{},{}",
                        rect.x.round(),
                        rect.y.round(),
                        rect.w.round().max(1.),
                        rect.h.round().max(1.)
                    ),
                ]);
            }
        }
        if request.include_cursor {
            command.arg("-C");
        }
        let status = command.arg(file.path()).status().map_err(|error| {
            PlatformError::Unavailable(format!("screencapture unavailable: {error}"))
        })?;
        if !status.success() {
            return Err(PlatformError::UserCancelled);
        }
        frame(file.path(), "macos/screencapture")
    }
}

pub struct MacOsClipboard;
impl ClipboardProvider for MacOsClipboard {
    fn id(&self) -> &'static str {
        "macos-pasteboard"
    }
    fn read_image(&self) -> Result<Option<PixelBuffer>, PlatformError> {
        let output = Command::new("pbpaste")
            .args(["-Prefer", "png"])
            .output()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !output.status.success() || output.stdout.is_empty() {
            return Ok(None);
        }
        let mut file =
            NamedTempFile::new().map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        file.write_all(&output.stdout)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        Ok(Some(frame(file.path(), "macos/pasteboard")?.pixels))
    }
    fn write_image(&self, image: &PixelBuffer) -> Result<(), PlatformError> {
        let file =
            NamedTempFile::new().map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        super::image::save_png(image, file.path())?;
        let path = shell_quote(&file.path().to_string_lossy());
        let script =
            format!("set the clipboard to (read (POSIX file \"{path}\") as «class PNGf») ");
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| PlatformError::Unavailable("无法写入 macOS 剪贴板".into()))
    }
    fn write_text(&self, value: &str) -> Result<(), PlatformError> {
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        child
            .stdin
            .take()
            .ok_or(PlatformError::Unavailable(
                "pbcopy stdin unavailable".into(),
            ))?
            .write_all(value.as_bytes())
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        child
            .wait()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?
            .success()
            .then_some(())
            .ok_or_else(|| PlatformError::Unavailable("无法写入 macOS 剪贴板".into()))
    }
}

pub struct MacOsShortcuts {
    bindings: Mutex<Vec<ShortcutBinding>>,
}
impl MacOsShortcuts {
    pub fn new() -> Self {
        Self {
            bindings: Mutex::new(Vec::new()),
        }
    }
}
impl Default for MacOsShortcuts {
    fn default() -> Self {
        Self::new()
    }
}
impl ShortcutProvider for MacOsShortcuts {
    fn id(&self) -> &'static str {
        "macos-global-hotkeys"
    }
    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        if bindings
            .iter()
            .any(|binding| binding.accelerator.trim().is_empty())
        {
            return Err(PlatformError::InvalidData("empty macOS accelerator"));
        }
        self.bindings
            .lock()
            .map_err(|_| PlatformError::Unavailable("shortcut lock poisoned".into()))?
            .extend_from_slice(bindings);
        Ok(())
    }

    fn unregister(&self) -> Result<(), PlatformError> {
        self.bindings
            .lock()
            .map_err(|_| PlatformError::Unavailable("shortcut lock poisoned".into()))?
            .clear();
        Ok(())
    }
}

pub struct MacOsDesktop;
impl DesktopServices for MacOsDesktop {
    fn paths(&self) -> Result<UserPaths, PlatformError> {
        let home = env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or(PlatformError::Unavailable("未设置 HOME".into()))?;
        Ok(UserPaths {
            config_dir: home.join("Library/Preferences"),
            data_dir: home.join("Library/Application Support/NuxShot"),
            pictures_dir: home.join("Pictures"),
        })
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            shell_quote(body),
            shell_quote(title)
        );
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| PlatformError::Unavailable("通知失败".into()))
    }
    fn play_sound(&self, _sound: &str) -> Result<(), PlatformError> {
        Command::new("afplay")
            .arg("/System/Library/Sounds/Glass.aiff")
            .spawn()
            .map(|_| ())
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
    fn open_path(&self, path: &Path) -> Result<(), PlatformError> {
        let status = Command::new("open")
            .arg(path)
            .status()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| PlatformError::Unavailable("无法打开路径".into()))
    }
}

/// A long-lived NSStatusItem host. The process owns the AppKit object so the
/// status item survives after the launching call returns; the returned child
/// is the lifecycle handle owned by the host.
pub struct MacOsTray;
struct MacOsTrayProcess(Option<std::process::Child>);
impl Drop for MacOsTrayProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl TrayProvider for MacOsTray {
    fn id(&self) -> &'static str {
        "macos-nsstatusitem-tray"
    }

    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError> {
        let script = r#"
use framework "Cocoa"
use framework "Foundation"
property NSStatusBar : a reference to current application's NSStatusBar
property NSVariableStatusItemLength : a reference to current application's NSVariableStatusItemLength
property NSString : a reference to current application's NSString
property NSApplication : a reference to current application's NSApplication
set app to NSApplication's sharedApplication()
app's setActivationPolicy:current application's NSApplicationActivationPolicyAccessory
set item to NSStatusBar's systemStatusBar()'s statusItemWithLength:NSVariableStatusItemLength
item's button()'s setTitle:"NuxShot"
app's run()
"#;
        let child = Command::new("osascript")
            .args(["-l", "AppleScript", "-e", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                PlatformError::Unavailable(format!("macOS tray unavailable: {error}"))
            })?;
        Ok(Box::new(MacOsTrayProcess(Some(child))) as Box<dyn std::any::Any + Send>)
    }
}
