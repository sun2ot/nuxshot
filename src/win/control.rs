use super::wide;
use crate::{
    frontend,
    platform::{
        core::{PlatformError, ShortcutBinding},
        host::PlatformServices,
        sdk::{ShortcutProvider, TrayProvider},
        windows::{command_output, powershell},
    },
    shortcuts::{self, Settings, ShortcutAction},
};
use anyhow::{Result, ensure};
use base64::Engine;
use nsh_core::keymap::{Key, Keystroke};
use nsh_engine::HostCall;
use nsh_platform_windows::{AppOptions, AppView};
use serde_json::{Value, json};
use std::{
    process::Command,
    ptr::{null, null_mut},
    sync::mpsc,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::{Dwm::DwmFlush, Gdi::UpdateWindow},
        System::LibraryLoader::GetModuleHandleW,
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*,
        },
    },
    core::w,
};

const TRAY: u32 = WM_APP + 100;
const REQUEST: u32 = WM_APP + 101;
const PRESENT: u32 = WM_APP + 102;
const TRAY_FORWARD: u32 = WM_APP + 103;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const TRAY_CLASS: *const u16 = w!("NuxShot.Tray");
const FIRST: i32 = 0x4e00;
const TITLE: &str = "NuxShot 控制中心";
const OWNER: &str = "NuxShot.Control.0.6";
const ACTIONS: [(&str, &str); 8] = [
    ("open", "控制中心"),
    ("capture", "区域截图"),
    ("full", "全屏截图"),
    ("window", "活动窗口"),
    ("delay", "延迟截图"),
    ("pin", "剪贴板贴图"),
    ("pictures", "截图目录"),
    ("quit", "退出 NuxShot"),
];

fn hotkey(value: &str) -> Option<(u32, u32)> {
    let stroke = Keystroke::parse_with(value, false).ok()?;
    let keys = stroke.modifiers;
    let mut modifiers = MOD_NOREPEAT;
    if keys.ctrl {
        modifiers |= MOD_CONTROL;
    }
    if keys.shift {
        modifiers |= MOD_SHIFT;
    }
    if keys.alt {
        modifiers |= MOD_ALT;
    }
    if keys.cmd {
        modifiers |= MOD_WIN;
    }
    let key = match stroke.key {
        Key::Char(character) if character.is_ascii_alphanumeric() => {
            character.to_ascii_uppercase() as u16
        }
        Key::Char(' ') => VK_SPACE,
        Key::Char(character) if character.is_ascii() => {
            let scan = unsafe { VkKeyScanW(character as u16) };
            if scan < 0 {
                return None;
            }
            if scan & 0x100 != 0 {
                modifiers |= MOD_SHIFT;
            }
            scan as u16 & 255
        }
        Key::F(number @ 1..=24) => VK_F1 + number as u16 - 1,
        Key::Enter => VK_RETURN,
        Key::Escape => VK_ESCAPE,
        Key::Tab => VK_TAB,
        Key::Backspace => VK_BACK,
        Key::Delete => VK_DELETE,
        Key::Insert => VK_INSERT,
        Key::Left => VK_LEFT,
        Key::Right => VK_RIGHT,
        Key::Up => VK_UP,
        Key::Down => VK_DOWN,
        Key::Home => VK_HOME,
        Key::End => VK_END,
        Key::PageUp => VK_PRIOR,
        Key::PageDown => VK_NEXT,
        _ => return None,
    };
    Some((modifiers, key as u32))
}

pub struct WindowsShortcuts;
impl WindowsShortcuts {
    pub fn new() -> Self {
        Self
    }
}
impl ShortcutProvider for WindowsShortcuts {
    fn id(&self) -> &'static str {
        "windows-register-hotkey"
    }
    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        self.unregister()?;
        let mut failed = Vec::new();
        for binding in bindings
            .iter()
            .filter(|binding| !binding.accelerator.is_empty())
        {
            let action = ShortcutAction::from_id(&binding.id)
                .ok_or(PlatformError::InvalidData("未知快捷键"))?;
            let registered = hotkey(&binding.accelerator).is_some_and(|(modifiers, key)| unsafe {
                RegisterHotKey(null_mut(), FIRST + action.index() as i32, modifiers, key) != 0
            });
            if !registered {
                failed.push(format!("{} ({})", binding.action, binding.accelerator));
            }
        }
        if !failed.is_empty() {
            return Err(PlatformError::Unavailable(format!(
                "快捷键被占用或不受支持：{}",
                failed.join("、")
            )));
        }
        Ok(())
    }
    fn unregister(&self) -> Result<(), PlatformError> {
        for action in ShortcutAction::ALL {
            unsafe {
                UnregisterHotKey(null_mut(), FIRST + action.index() as i32);
            }
        }
        Ok(())
    }
}

pub struct WindowsTray;
struct Tray(usize);

unsafe extern "system" fn tray_window_proc(
    window: HWND,
    message: u32,
    param: usize,
    data: isize,
) -> isize {
    unsafe {
        // Explorer can deliver the Shell_NotifyIcon callback synchronously
        // through this window procedure. Re-queue it so the control-center
        // message loop handles both synchronous and queued callbacks in one
        // place. A separate message value avoids forwarding the same message
        // again if it is ever dispatched through this procedure.
        if message == TRAY {
            PostMessageW(window, TRAY_FORWARD, param, data);
            return 0;
        }
        DefWindowProcW(window, message, param, data)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let window = self.0 as HWND;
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
        }
    }
}
impl TrayProvider for WindowsTray {
    fn id(&self) -> &'static str {
        "windows-notifyicon-tray"
    }
    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError> {
        unsafe {
            let instance = GetModuleHandleW(null());
            for class in [w!("STATIC"), TRAY_CLASS] {
                let old = FindWindowW(class, wide(OWNER).as_ptr());
                if !old.is_null() {
                    Shell_NotifyIconW(
                        NIM_DELETE,
                        &NOTIFYICONDATAW {
                            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                            hWnd: old,
                            uID: 1,
                            ..Default::default()
                        },
                    );
                }
            }
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(tray_window_proc),
                lpszClassName: TRAY_CLASS,
                ..Default::default()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                TRAY_CLASS,
                wide(OWNER).as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if window.is_null() {
                return Err(PlatformError::Unavailable("无法创建托盘窗口".into()));
            }
            let tray = Tray(window as usize);
            let mut icon = LoadIconW(instance, 1 as *const u16);
            if icon.is_null() {
                icon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            let mut info = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY,
                hIcon: icon,
                ..Default::default()
            };
            let tip = wide("NuxShot");
            info.szTip[..tip.len()].copy_from_slice(&tip);
            if Shell_NotifyIconW(NIM_ADD, &info) == 0 {
                return Err(PlatformError::Unavailable("通知区域不可用".into()));
            }
            let version = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                Anonymous: NOTIFYICONDATAW_0 {
                    uVersion: NOTIFYICON_VERSION_4,
                },
                ..Default::default()
            };
            Shell_NotifyIconW(NIM_SETVERSION, &version);
            Ok(Box::new(tray))
        }
    }
}

fn menu(window: HWND) -> Option<(&'static str, Option<usize>)> {
    unsafe {
        let menu = CreatePopupMenu();
        for (index, (_, label)) in ACTIONS.iter().enumerate() {
            AppendMenuW(menu, MF_STRING, index + 1, wide(label).as_ptr());
        }
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        let previous = GetForegroundWindow();
        SetForegroundWindow(window);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            window,
            null(),
        );
        // Keep the application that was active before the tray menu in the
        // foreground. The `window` command starts a child process after this
        // function returns, and that process uses the foreground window as its
        // capture target.
        if !previous.is_null() && previous != window {
            SetForegroundWindow(previous);
        }
        DestroyMenu(menu);
        PostMessageW(window, WM_NULL, 0, 0);
        ACTIONS.get((id as usize).wrapping_sub(1)).map(|entry| {
            let handle = (entry.0 == "window" && !previous.is_null()).then_some(previous as usize);
            (entry.0, handle)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayAction {
    Open,
    Capture,
    Menu,
}

fn tray_action(message: u32, capture_on_left_click: bool) -> Option<TrayAction> {
    match message & 0xffff {
        WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => Some(if capture_on_left_click {
            TrayAction::Capture
        } else {
            TrayAction::Open
        }),
        WM_LBUTTONDBLCLK => Some(TrayAction::Open),
        WM_RBUTTONUP | WM_CONTEXTMENU => Some(TrayAction::Menu),
        _ => None,
    }
}

fn is_close_message(message: u32, param: usize) -> bool {
    message == WM_CLOSE || (message == WM_SYSCOMMAND && (param as u32 & 0xfff0) == SC_CLOSE)
}

fn restore(window: HWND) {
    unsafe {
        let current_thread = GetCurrentThreadId();
        let target_thread = GetWindowThreadProcessId(window, null_mut());
        let attached = target_thread != 0 && target_thread != current_thread;
        if attached {
            AttachThreadInput(current_thread, target_thread, 1);
        }
        ShowWindow(
            window,
            if IsIconic(window) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetWindowPos(
            window,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        BringWindowToTop(window);
        SetForegroundWindow(window);
        SetActiveWindow(window);
        SetFocus(window);
        if attached {
            AttachThreadInput(current_thread, target_thread, 0);
        }
    }
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    param: usize,
    data: isize,
    _id: usize,
    tray: usize,
) -> isize {
    unsafe {
        if is_close_message(message, param) {
            if tray != 0 {
                ShowWindow(window, SW_HIDE);
            } else {
                PostQuitMessage(0);
            }
            return 0;
        }
        if message == WM_GETMINMAXINFO && data != 0 {
            let size = &mut *(data as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(window) as i32;
            size.ptMinTrackSize = POINT {
                x: 740 * dpi / 96,
                y: 510 * dpi / 96,
            };
            return 0;
        }
        DefSubclassProc(window, message, param, data)
    }
}

fn register(services: &PlatformServices, settings: &Settings) -> String {
    shortcuts::bindings(settings)
        .and_then(|bindings| Ok(services.shortcuts.register(&bindings)?))
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default()
}
fn directory() -> Result<Value> {
    let path = command_output(&mut powershell(
        "Add-Type -AssemblyName System.Windows.Forms; $dialog=New-Object Windows.Forms.FolderBrowserDialog; if ($dialog.ShowDialog() -eq 'OK') { $dialog.SelectedPath }; $dialog.Dispose()",
    ))?;
    Ok(if path.trim().is_empty() {
        Value::Null
    } else {
        json!(path.trim())
    })
}

fn launch(window: HWND, command: &str, call: Option<HostCall>, capture_window: Option<usize>) {
    let capture = matches!(command, "capture" | "delay" | "window" | "full");
    let restore = capture && unsafe { IsWindowVisible(window) != 0 };
    if restore {
        unsafe {
            ShowWindow(window, SW_HIDE);
            UpdateWindow(window);
            DwmFlush();
        }
    }
    let handle = window as usize;
    let action = command.to_owned();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let mut process = Command::new(std::env::current_exe()?);
            process.arg(&action);
            if let Some(handle) = capture_window {
                process.env("NUXSHOT_CAPTURE_HWND", handle.to_string());
            }
            let mut child = process.spawn()?;
            if capture {
                ensure!(child.wait()?.success(), "操作失败");
            }
            Ok(())
        })();
        if restore {
            unsafe {
                PostMessageW(handle as HWND, PRESENT, 0, 0);
            }
        }
        if let Some(call) = call {
            match result {
                Ok(()) => call.resolve(Value::Null),
                Err(error) => call.reject(error.to_string()),
            }
        }
    });
}

pub fn run(services: &PlatformServices, background: bool) -> Result<()> {
    let existing = unsafe { FindWindowW(null(), wide(TITLE).as_ptr()) };
    if !existing.is_null() {
        if !background {
            unsafe {
                PostMessageW(existing, PRESENT, 0, 0);
            }
        }
        return Ok(());
    }
    let mut settings = Settings::load()?;
    let tray = services.tray.start().ok();
    nsh_platform_windows::set_ui_sets(vec![frontend::controls()]);
    let view = AppView::new(
        None,
        AppOptions {
            app_id: super::APP_ID.into(),
            title: TITLE.into(),
            size: (900, 660),
            notifications: true,
            ..Default::default()
        },
    )?;
    let window = view.hwnd().0;
    ensure!(
        unsafe { SetWindowSubclass(window, Some(subclass), 1, tray.is_some() as usize) } != 0,
        "无法初始化控制中心"
    );
    let host = view.host();
    let logo = format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../../assets/icons/nuxshot.svg"))
    );
    let mut params = frontend::parameters(&settings, tray.is_some(), Some(logo));
    params.insert(
        "shortcutWarning".into(),
        json!(register(services, &settings)),
    );
    host.set_params(params);
    let (sender, requests) = mpsc::channel::<HostCall>();
    let handle = window as usize;
    for name in ["save", "launch", "directory"] {
        let sender = sender.clone();
        host.handle(name, move |call| {
            if sender.send(call).is_ok() {
                unsafe {
                    PostMessageW(handle as HWND, REQUEST, 0, 0);
                }
            }
        });
    }
    view.load(frontend::frontend(frontend::UI));
    if !background || tray.is_none() {
        view.show();
        unsafe {
            if IsWindowVisible(window) == 0 {
                ShowWindow(window, SW_SHOW);
            }
        }
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        let action = match message.message {
            REQUEST if message.hwnd == window => {
                while let Ok(call) = requests.try_recv() {
                    let result = (|| -> Result<Value> {
                        match call.name() {
                            "save" => {
                                let mut next: Settings =
                                    serde_json::from_value(call.data().clone())?;
                                next.normalize()?;
                                next.save()?;
                                settings = next;
                                Ok(
                                    json!({"settings":settings,"warning":register(services,&settings)}),
                                )
                            }
                            "directory" => directory(),
                            _ => Ok(Value::Null),
                        }
                    })();
                    if call.name() == "launch" {
                        let command = call.data().as_str().unwrap_or_default().to_owned();
                        if matches!(
                            command.as_str(),
                            "capture" | "full" | "window" | "delay" | "pin" | "pictures"
                        ) {
                            launch(window, &command, Some(call), None);
                        } else {
                            call.reject("未知操作");
                        }
                    } else {
                        match result {
                            Ok(value) => call.resolve(value),
                            Err(error) => call.reject(error.to_string()),
                        }
                    }
                }
                None
            }
            PRESENT => Some(("open", None)),
            TRAY | TRAY_FORWARD => {
                match tray_action(message.lParam as u32, settings.preferences.tray_capture) {
                    Some(TrayAction::Capture) => Some(("capture", None)),
                    Some(TrayAction::Open) => Some(("open", None)),
                    Some(TrayAction::Menu) => menu(message.hwnd),
                    None => None,
                }
            }
            WM_HOTKEY if message.hwnd.is_null() => ShortcutAction::ALL
                .get(message.wParam.wrapping_sub(FIRST as usize))
                .map(|action| (action.command(), None)),
            _ => {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                None
            }
        };
        match action {
            Some(("open", _)) => restore(window),
            Some(("quit", _)) => break,
            Some((command, target)) => launch(window, command, None, target),
            None => (),
        }
    }
    services.shortcuts.unregister()?;
    unsafe {
        RemoveWindowSubclass(window, Some(subclass), 1);
    }
    view.stop();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_keys_match_virtual_key_codes() {
        assert_eq!(
            hotkey("ctrl+alt+s"),
            Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x53))
        );
        assert_eq!(
            hotkey("cmd+shift+f12"),
            Some((MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, VK_F12 as u32))
        );
    }

    #[test]
    fn closing_system_command_is_handled_like_close() {
        assert!(is_close_message(WM_CLOSE, 0));
        assert!(is_close_message(WM_SYSCOMMAND, SC_CLOSE as usize));
        assert!(is_close_message(
            WM_SYSCOMMAND,
            (SC_CLOSE | 0x0002) as usize
        ));
        assert!(!is_close_message(WM_SYSCOMMAND, SC_MINIMIZE as usize));
    }

    #[test]
    fn tray_clicks_restore_or_capture_and_context_opens_menu() {
        assert_eq!(tray_action(WM_LBUTTONUP, false), Some(TrayAction::Open));
        assert_eq!(tray_action(WM_LBUTTONUP, true), Some(TrayAction::Capture));
        assert_eq!(tray_action(NIN_SELECT, false), Some(TrayAction::Open));
        assert_eq!(tray_action(NIN_KEYSELECT, true), Some(TrayAction::Capture));
        assert_eq!(
            tray_action((7 << 16) | NIN_SELECT, false),
            Some(TrayAction::Open)
        );
        assert_eq!(
            tray_action((7 << 16) | WM_CONTEXTMENU, false),
            Some(TrayAction::Menu)
        );
        assert_eq!(tray_action(WM_LBUTTONDBLCLK, true), Some(TrayAction::Open));
        assert_eq!(tray_action(WM_RBUTTONUP, false), Some(TrayAction::Menu));
        assert_eq!(tray_action(WM_CONTEXTMENU, false), Some(TrayAction::Menu));
        assert_eq!(tray_action(WM_MOUSEMOVE, false), None);
    }
}
