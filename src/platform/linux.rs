use super::{
    core::{BackendCaps, SessionKind},
    linux_capture::detect_wayland_protocols,
};
use serde_json::{Value, json};
use std::{env, process::Command};
use zbus::{Connection, Proxy};

pub fn detect_session(
    wayland_display: bool,
    x11_display: bool,
    session_type: Option<&str>,
) -> SessionKind {
    if wayland_display || session_type.is_some_and(|value| value.eq_ignore_ascii_case("wayland")) {
        SessionKind::Wayland
    } else if x11_display || session_type.is_some_and(|value| value.eq_ignore_ascii_case("x11")) {
        SessionKind::X11
    } else {
        SessionKind::Unknown
    }
}

pub fn current_status(tray: bool) -> Value {
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let kde = is_kde_session();
    let session = detect_session(
        env::var_os("WAYLAND_DISPLAY").is_some(),
        env::var_os("DISPLAY").is_some(),
        env::var("XDG_SESSION_TYPE").ok().as_deref(),
    );
    let wayland_caps = if matches!(session, SessionKind::Wayland) {
        detect_wayland_protocols()
    } else {
        Default::default()
    };
    let sandboxed =
        std::path::Path::new("/.flatpak-info").exists() || env::var_os("SNAP").is_some();
    let (session_name, capture, backend, caps) = match session {
        SessionKind::Wayland if !sandboxed && wayland_caps.can_capture() => (
            "Wayland",
            "Wayland protocol detected; grim/KWin bridge / Portal fallback",
            "linux-wayland",
            wayland_caps.backend_caps(),
        ),
        SessionKind::Wayland if !sandboxed && kde && !wayland_caps.can_capture() => (
            "Wayland",
            "KWin 区域直采（滚动固定） / Portal 回退",
            "linux-wayland-kde",
            BackendCaps::WINDOW_GEOMETRY,
        ),
        SessionKind::Wayland => (
            "Wayland",
            "Portal 截图 / KWin 与协议增强",
            "linux-portal",
            BackendCaps::empty(),
        ),
        SessionKind::X11 => (
            "X11",
            "X11 原生根窗口与活动窗口",
            "linux-x11",
            BackendCaps::INSTANT_FREEZE
                .union(BackendCaps::WINDOW_GEOMETRY)
                .union(BackendCaps::CUSTOM_OVERLAY)
                .union(BackendCaps::PERSISTENT_SESSION),
        ),
        SessionKind::Unknown => ("未知会话", "自动探测", "待探测", BackendCaps::empty()),
    };
    json!({
        "session": session_name,
        "capture": capture,
        "capture_backend": backend,
        "capture_backend_reason": capture,
        "backend_caps": caps.bits(),
        "wayland_protocols": {
            "ext_image_copy_capture": wayland_caps.ext_image_copy_capture,
            "wlr_screencopy": wayland_caps.wlr_screencopy,
            "xx_hotkey": wayland_caps.hotkeys,
            "wl_output": wayland_caps.outputs
        },
        "desktop": desktop,
        "shortcuts": "Portal GlobalShortcuts → Wayland xx-hotkey-v1 → KDE KGlobalAccel",
        "shortcut_config_bridge": "nuxshot shortcut-snippet niri|hyprland",
        "shortcut_registration": "diagnose 只探测后端，不注册快捷键",
        "shortcut_health": "NotStarted",
        "notifications": notification_backend(),
        "tray": if tray { "StatusNotifierItem" } else { "未检测到托盘" },
        "architecture": "Host + provider adapters"
        ,"capabilities": [
            "screen-capture", "window-capture", "clipboard",
            "global-shortcuts", "notifications", "tray", "filesystem"
        ]
    })
}

fn notification_backend() -> String {
    let dbus_owner = zbus::block_on(async {
        let connection = Connection::session().await?;
        let proxy = Proxy::new(
            &connection,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .await?;
        proxy
            .call::<_, _, bool>("NameHasOwner", &("org.freedesktop.Notifications",))
            .await
    });
    if matches!(dbus_owner, Ok(true)) {
        return "org.freedesktop.Notifications D-Bus owner".into();
    }
    if Command::new("notify-send").arg("--help").output().is_ok() {
        return "notify-send fallback（未检测到 D-Bus notification daemon）".into();
    }
    "通知不可用（未检测到 D-Bus daemon 和 notify-send）".into()
}

fn is_kde_session() -> bool {
    [
        env::var("XDG_CURRENT_DESKTOP").ok(),
        env::var("XDG_SESSION_DESKTOP").ok(),
        env::var("KDE_FULL_SESSION").ok(),
    ]
    .into_iter()
    .flatten()
    .flat_map(|value| {
        value
            .split(':')
            .map(str::to_ascii_uppercase)
            .collect::<Vec<_>>()
    })
    .any(|value| value == "KDE" || value == "PLASMA" || value == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_wins_when_xwayland_is_also_present() {
        assert_eq!(
            detect_session(true, true, Some("x11")),
            SessionKind::Wayland
        );
    }

    #[test]
    fn session_type_is_used_when_display_variables_are_missing() {
        assert_eq!(detect_session(false, false, Some("x11")), SessionKind::X11);
        assert_eq!(
            detect_session(false, false, Some("wayland")),
            SessionKind::Wayland
        );
    }
}
