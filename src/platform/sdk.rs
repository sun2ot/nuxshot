#![allow(dead_code)] // not every capability has a provider in the first migration slice.

//! Provider-facing SDK traits.

use super::core::{
    CaptureRequest, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError, ShortcutBinding,
    UserPaths,
};
use std::{path::Path, time::Duration};

pub trait CaptureProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError>;
    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError>;
}
pub trait ClipboardProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn read_image(&self) -> Result<Option<PixelBuffer>, PlatformError>;
    fn write_image(&self, image: &PixelBuffer) -> Result<(), PlatformError>;
    fn write_text(&self, value: &str) -> Result<(), PlatformError>;
}
pub trait ShortcutProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError>;
    fn unregister(&self) -> Result<(), PlatformError> {
        Ok(())
    }
}
pub trait DesktopServices: Send + Sync {
    fn paths(&self) -> Result<UserPaths, PlatformError>;
    fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError>;
    fn open_path(&self, path: &Path) -> Result<(), PlatformError>;
}

pub trait TrayProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    pub timeout: Duration,
    pub retries: u8,
}
