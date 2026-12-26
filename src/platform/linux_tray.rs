//! StatusNotifierItem tray adapter.

use super::{core::PlatformError, sdk::TrayProvider};

pub struct StatusNotifierTray;

impl TrayProvider for StatusNotifierTray {
    fn id(&self) -> &'static str {
        "linux-status-notifier-item"
    }

    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError> {
        crate::tray::spawn()
            .map(|handle| Box::new(handle) as Box<dyn std::any::Any + Send>)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}
