//! Native Wayland global shortcuts through the experimental `xx-hotkey-v1`
//! protocol.
//!
//! The protocol is intentionally kept behind this adapter. It is not part of
//! the stable `wayland-protocols` crate used by this project yet, so the XML
//! is vendored with its upstream MIT notice and generated through the mature
//! `wayland-scanner` binding. Portal GlobalShortcuts remains the first choice
//! because it supports sandboxed clients and user confirmation.

use super::core::{PlatformError, ShortcutBinding};
use super::sdk::ShortcutProvider;
use super::shortcut_supervisor::ShortcutListener;
use crate::shortcuts::ShortcutAction;
use nsh_core::keymap::{Key, Keystroke};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Duration;
use std::{net::Shutdown, os::unix::net::UnixStream};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};

mod protocol {
    pub mod xx_hotkey {
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            #[allow(unused_imports)]
            use bitflags;
            #[allow(unused_imports)]
            use wayland_backend;
            use wayland_client;
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("protocols/xx-hotkey-v1.xml");
        }

        use self::__interfaces::*;
        wayland_scanner::generate_client_code!("protocols/xx-hotkey-v1.xml");
    }
}

use protocol::xx_hotkey::{xx_hotkey_manager_v1, xx_hotkey_v1};

const MOD_SHIFT: u32 = 1;
const MOD_CTRL: u32 = 2;
const MOD_ALT: u32 = 4;
const MOD_SUPER: u32 = 8;

/// A stateful provider whose Wayland objects are owned by the listener thread.
pub struct WaylandHotkeys {
    bindings: Mutex<Vec<ShortcutBinding>>,
}

impl WaylandHotkeys {
    pub fn new() -> Self {
        Self {
            bindings: Mutex::new(Vec::new()),
        }
    }

    pub fn start_listener(
        &self,
        on_action: impl FnMut(ShortcutAction) + Send + 'static,
    ) -> Result<ShortcutListener, PlatformError> {
        let bindings = self.bindings()?;
        if bindings.is_empty() {
            return Err(PlatformError::InvalidData(
                "Wayland xx-hotkey-v1 没有可注册的快捷键",
            ));
        }
        let connection =
            Connection::connect_to_env().map_err(|e| PlatformError::Unavailable(e.to_string()))?;
        start_on(connection, bindings, on_action, Duration::from_secs(5))
    }

    pub(crate) fn bindings(&self) -> Result<Vec<ShortcutBinding>, PlatformError> {
        self.bindings
            .lock()
            .map(|bindings| bindings.clone())
            .map_err(|_| PlatformError::Unavailable("Wayland 快捷键绑定锁已损坏".into()))
    }
}

impl Default for WaylandHotkeys {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutProvider for WaylandHotkeys {
    fn id(&self) -> &'static str {
        "wayland-xx-hotkey-v1"
    }

    fn detected_backend(&self) -> &'static str {
        self.id()
    }

    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        let mut normalized = Vec::with_capacity(bindings.len());
        for binding in bindings {
            if binding.accelerator.trim().is_empty()
                || ShortcutAction::from_id(&binding.id).is_none()
            {
                continue;
            }
            let _ = key_trigger(&binding.accelerator)?;
            normalized.push(binding.clone());
        }
        if normalized.is_empty() {
            return Err(PlatformError::Unavailable(
                "Wayland xx-hotkey-v1 没有有效的快捷键".into(),
            ));
        }
        *self
            .bindings
            .lock()
            .map_err(|_| PlatformError::Unavailable("Wayland 快捷键绑定锁已损坏".into()))? =
            normalized;
        Ok(())
    }

    fn unregister(&self) -> Result<(), PlatformError> {
        self.bindings
            .lock()
            .map_err(|_| PlatformError::Unavailable("Wayland 快捷键绑定锁已损坏".into()))?
            .clear();
        Ok(())
    }
}

// A duplicate of this dedicated connection's socket interrupts even the
// registry roundtrip. Closing an unrelated or shared UI connection is unsafe.
fn start_on(
    connection: Connection,
    bindings: Vec<ShortcutBinding>,
    on_action: impl FnMut(ShortcutAction) + Send + 'static,
    timeout: Duration,
) -> Result<ShortcutListener, PlatformError> {
    let socket = UnixStream::from(
        connection
            .backend()
            .poll_fd()
            .try_clone_to_owned()
            .map_err(|e| PlatformError::Unavailable(e.to_string()))?,
    );
    let (ready, response) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("nuxshot-wayland-hotkeys".into())
        .spawn(move || {
            let result = run_listener(connection, bindings, on_action, &ready);
            if let Err(error) = &result {
                let _ = ready.send(Err(error.clone()));
            }
            result
        })
        .map_err(|e| PlatformError::Unavailable(e.to_string()))?;
    let listener = ShortcutListener::new(worker, move || {
        let _ = socket.shutdown(Shutdown::Both);
    });
    response
        .recv_timeout(timeout)
        .map_err(|error| PlatformError::Unavailable(format!("xx-hotkey-v1 初始绑定失败: {error}")))?
        .map_err(PlatformError::Unavailable)?;
    Ok(listener)
}

struct ListenerState {
    _hotkeys: Vec<xx_hotkey_v1::XxHotkeyV1>,
    expected: usize,
    bound: usize,
    failure: Option<String>,
    on_action: Box<dyn FnMut(ShortcutAction) + Send>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ListenerState {
    fn event(
        _state: &mut Self,
        _registry: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<xx_hotkey_manager_v1::XxHotkeyManagerV1, ()> for ListenerState {
    fn event(
        _state: &mut Self,
        _manager: &xx_hotkey_manager_v1::XxHotkeyManagerV1,
        _event: xx_hotkey_manager_v1::Event,
        _data: &(),
        _connection: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<xx_hotkey_v1::XxHotkeyV1, ShortcutAction> for ListenerState {
    fn event(
        state: &mut Self,
        _hotkey: &xx_hotkey_v1::XxHotkeyV1,
        event: xx_hotkey_v1::Event,
        action: &ShortcutAction,
        _connection: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            xx_hotkey_v1::Event::Bound => state.bound += 1,
            xx_hotkey_v1::Event::Denied { reason, message } => {
                state.failure = Some(format!(
                    "Wayland xx-hotkey-v1 拒绝 {}: {reason:?} {message}",
                    action.id()
                ));
            }
            xx_hotkey_v1::Event::Revoked { message } => {
                state.failure = Some(format!(
                    "Wayland xx-hotkey-v1 撤销 {}: {message}",
                    action.id()
                ));
            }
            xx_hotkey_v1::Event::Triggered { .. } => {
                if state.bound == state.expected && state.failure.is_none() {
                    (state.on_action)(*action);
                }
            }
            xx_hotkey_v1::Event::Released { .. } => {}
        }
    }
}

wayland_client::delegate_noop!(ListenerState: ignore wl_seat::WlSeat);

fn run_listener(
    connection: Connection,
    bindings: Vec<ShortcutBinding>,
    on_action: impl FnMut(ShortcutAction) + Send + 'static,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let (globals, mut queue) =
        registry_queue_init::<ListenerState>(&connection).map_err(|error| error.to_string())?;
    let qh = queue.handle();
    let manager = globals
        .bind::<xx_hotkey_manager_v1::XxHotkeyManagerV1, _, _>(&qh, 1..=1, ())
        .map_err(|error| format!("xx-hotkey-v1 manager unavailable: {error}"))?;
    manager.set_app_id("io.github.sun2ot.nuxshot".into());
    let mut hotkeys = Vec::new();
    for binding in bindings {
        let Some(action) = ShortcutAction::from_id(&binding.id) else {
            continue;
        };
        let (keysym, modifiers) =
            key_trigger(&binding.accelerator).map_err(|error| error.to_string())?;
        let hotkey = manager.create_hotkey(&qh, action);
        hotkey.set_description(action.description().into());
        hotkey.set_key_trigger(
            keysym,
            xx_hotkey_manager_v1::Modifiers::from_bits_retain(modifiers),
        );
        hotkey.commit();
        hotkeys.push(hotkey);
    }
    if hotkeys.is_empty() {
        return Err("xx-hotkey-v1 没有可注册的业务快捷键".into());
    }
    let expected = hotkeys.len();
    let mut state = ListenerState {
        _hotkeys: hotkeys,
        expected,
        bound: 0,
        failure: None,
        on_action: Box::new(on_action),
    };
    let mut announced = false;
    loop {
        queue
            .blocking_dispatch(&mut state)
            .map_err(|error| format!("xx-hotkey-v1 dispatch: {error}"))?;
        if let Some(error) = state.failure.take() {
            return Err(error);
        }
        if !announced && state.bound == expected {
            ready
                .send(Ok(()))
                .map_err(|_| "Wayland 绑定已取消".to_owned())?;
            announced = true;
        }
    }
}

fn key_trigger(accelerator: &str) -> Result<(u32, u32), PlatformError> {
    let stroke = Keystroke::parse_with(accelerator, false)
        .map_err(|error| PlatformError::Unavailable(format!("快捷键格式无效: {error}")))?;
    let keysym = keysym(stroke.key).ok_or(PlatformError::Unsupported(
        "Wayland xx-hotkey-v1 key symbol",
    ))?;
    let mut modifiers = 0;
    if stroke.modifiers.shift {
        modifiers |= MOD_SHIFT;
    }
    if stroke.modifiers.ctrl {
        modifiers |= MOD_CTRL;
    }
    if stroke.modifiers.alt {
        modifiers |= MOD_ALT;
    }
    if stroke.modifiers.cmd {
        modifiers |= MOD_SUPER;
    }
    Ok((keysym, modifiers))
}

fn keysym(key: Key) -> Option<u32> {
    Some(match key {
        Key::Char(value) if value.is_ascii() => value as u32,
        Key::Enter => 0xff0d,
        Key::Escape => 0xff1b,
        Key::Tab => 0xff09,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::Insert => 0xff63,
        Key::Up => 0xff52,
        Key::Down => 0xff54,
        Key::Left => 0xff51,
        Key::Right => 0xff53,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::F(value @ 1..=24) => 0xffbd + u32::from(value),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ascii_and_function_keys_to_x11_keysyms() {
        assert_eq!(keysym(Key::Char('s')), Some(u32::from('s')));
        assert_eq!(keysym(Key::Enter), Some(0xff0d));
        assert_eq!(keysym(Key::F(12)), Some(0xffc9));
        assert_eq!(keysym(Key::F(24)), Some(0xffd5));
    }

    #[test]
    fn converts_wayland_modifier_bits() {
        assert_eq!(
            key_trigger("ctrl+alt+shift+super+f12").unwrap(),
            (0xffc9, 15)
        );
    }

    #[test]
    fn rejects_modifier_without_a_key() {
        assert!(key_trigger("shift").is_err());
        assert!(key_trigger("ctrl+").is_err());
    }

    #[test]
    fn rejects_unsupported_key_symbols() {
        assert!(key_trigger("ctrl+é").is_err());
    }

    #[test]
    fn rejects_empty_and_unknown_actions_before_protocol_binding() {
        let provider = WaylandHotkeys::new();
        let mut binding = ShortcutBinding {
            id: "unknown".into(),
            accelerator: "f12".into(),
            action: String::new(),
        };
        assert!(provider.register(&[binding.clone()]).is_err());
        binding.id = "capture".into();
        binding.accelerator.clear();
        assert!(provider.register(&[binding]).is_err());
    }

    #[test]
    fn stalled_registry_timeout_interrupts_the_worker_and_closes_the_socket() {
        use std::io::Read;
        let (client, mut server) = UnixStream::pair().unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let connection = Connection::from_socket(client).unwrap();
        assert!(start_on(connection, vec![], |_| {}, Duration::from_millis(100)).is_err());
        let mut data = Vec::new();
        server.read_to_end(&mut data).unwrap();
    }
}
