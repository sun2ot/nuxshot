use super::core::SessionKind;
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
    let session = detect_session(
        env::var_os("WAYLAND_DISPLAY").is_some(),
        env::var_os("DISPLAY").is_some(),
        env::var("XDG_SESSION_TYPE").ok().as_deref(),
    );
    let (session_name, capture, backend) = match session {
        SessionKind::Wayland => (
            "Wayland",
            "portal 主机操作 / 兼容编辑器",
            "linux-portal + linux-legacy",
        ),
        SessionKind::X11 => (
            "X11",
            "X11 根窗口 / KWin 窗口 / Spectacle 回退",
            "linux-legacy",
        ),
        SessionKind::Unknown => ("未知会话", "自动探测", "待探测"),
    };
    json!({
        "session": session_name,
        "capture": capture,
        "capture_backend": backend,
        "shortcuts": "KDE KGlobalAccel（可选）",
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
