//! Host-facing platform boundary.

#[path = "platform/contracts.rs"]
pub mod contracts;
#[path = "platform/core.rs"]
pub mod core;
#[path = "platform/host.rs"]
pub mod host;
#[path = "platform/image.rs"]
pub mod image;
#[path = "platform/plugins.rs"]
pub mod plugins;
#[path = "platform/sdk.rs"]
pub mod sdk;

#[cfg(target_os = "linux")]
#[path = "platform/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
#[path = "platform/linux_capture.rs"]
pub mod linux_capture;
#[cfg(target_os = "linux")]
#[path = "platform/linux_clipboard.rs"]
pub mod linux_clipboard;
#[cfg(target_os = "linux")]
#[path = "platform/linux_desktop.rs"]
pub mod linux_desktop;
#[cfg(target_os = "linux")]
#[path = "platform/linux_portal.rs"]
pub mod linux_portal;
#[cfg(target_os = "linux")]
#[path = "platform/linux_shortcuts.rs"]
pub mod linux_shortcuts;
#[cfg(target_os = "linux")]
#[path = "platform/linux_tray.rs"]
pub mod linux_tray;

#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
pub mod macos;
#[cfg(windows)]
#[path = "platform/windows.rs"]
pub mod windows;

#[cfg(target_os = "linux")]
pub use linux::current_status;
#[cfg(windows)]
pub use windows::current_status;
