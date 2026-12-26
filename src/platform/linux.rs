use super::{
    core::{BackendCaps, SessionKind},
    linux_capture::detect_wayland_protocols,
};
use serde_json::{Value, json};
use std::env;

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
            "Wayland Registry 直采 / Portal 回退",
            "linux-wayland",
            wayland_caps.backend_caps(),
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
        "backend_caps": caps.bits(),
        "wayland_protocols": {
            "ext_image_copy_capture": wayland_caps.ext_image_copy_capture,
            "wlr_screencopy": wayland_caps.wlr_screencopy,
            "wl_output": wayland_caps.outputs
        },
        "desktop": desktop,
        "shortcuts": "portal Global Shortcuts / KDE KGlobalAccel（自动选择）",
        "tray": if tray { "StatusNotifierItem" } else { "未检测到托盘" },
        "architecture": "Host + provider adapters"
        ,"capabilities": [
            "screen-capture", "window-capture", "clipboard",
            "global-shortcuts", "notifications", "tray", "filesystem"
        ]
    })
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
