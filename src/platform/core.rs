#![allow(dead_code)] // staged contracts are consumed incrementally by providers.

//! Platform-neutral data types.
//!
//! This module is deliberately free of GTK, D-Bus, X11 and operating-system
//! handles. It is the only layer shared by the editor, host and providers.

use std::path::PathBuf;

pub type DisplayId = String;
pub type WindowId = String;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PixelBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PixelBuffer {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, PlatformError> {
        let expected = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(PlatformError::InvalidData(
                "pixel buffer dimensions overflow",
            ))? as usize;
        if rgba.len() != expected {
            return Err(PlatformError::InvalidData("pixel buffer length mismatch"));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Wayland,
    X11,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayInfo {
    pub id: DisplayId,
    pub name: String,
    pub bounds: Rect,
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureTarget {
    Desktop,
    Display(DisplayId),
    Window(WindowId),
    Area(Rect),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptureRequest {
    pub target: CaptureTarget,
    pub include_cursor: bool,
    pub include_decoration: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapturedFrame {
    pub pixels: PixelBuffer,
    pub origin: Point,
    pub scale: f64,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub id: String,
    pub accelerator: String,
    pub action: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum Capability {
    ScreenCapture,
    WindowCapture,
    GlobalShortcuts,
    Clipboard,
    Notifications,
    Tray,
    FileSystem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformError {
    PermissionDenied(Capability),
    UserCancelled,
    Unsupported(&'static str),
    Unavailable(String),
    InvalidData(&'static str),
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PermissionDenied(capability) => write!(f, "permission denied: {capability:?}"),
            Self::UserCancelled => f.write_str("user cancelled"),
            Self::Unsupported(name) => write!(f, "unsupported: {name}"),
            Self::Unavailable(message) => f.write_str(message),
            Self::InvalidData(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for PlatformError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub pictures_dir: PathBuf,
}
