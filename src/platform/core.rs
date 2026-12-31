#![allow(dead_code)] // staged contracts are consumed incrementally by providers.

//! Platform-neutral data types.
//!
//! This module is deliberately free of GTK, D-Bus, X11 and operating-system
//! handles. It is the only layer shared by the editor, host and providers.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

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

impl Rect {
    pub const fn right(self) -> f64 {
        self.x + self.w
    }

    pub const fn bottom(self) -> f64 {
        self.y + self.h
    }
}

#[derive(Clone, Debug)]
pub struct PixelBuffer {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixelFormat,
    pub rgba: Vec<u8>,
    recycler: Option<Weak<Mutex<PixelBufferPoolInner>>>,
}

impl PartialEq for PixelBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.stride == other.stride
            && self.format == other.format
            && self.rgba == other.rgba
    }
}

impl Eq for PixelBuffer {}

impl Drop for PixelBuffer {
    fn drop(&mut self) {
        let Some(recycler) = self.recycler.take() else {
            return;
        };
        let Some(inner) = recycler.upgrade() else {
            return;
        };
        let Ok(mut inner) = inner.lock() else {
            return;
        };
        if inner.free.len() < inner.capacity {
            inner.free.push(std::mem::take(&mut self.rgba));
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PixelFormat {
    #[default]
    Rgba8888,
}

impl PixelBuffer {
    pub fn required_bytes(width: u32, height: u32) -> Result<usize, PlatformError> {
        width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .map(|bytes| bytes as usize)
            .ok_or(PlatformError::InvalidData(
                "pixel buffer dimensions overflow",
            ))
    }

    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, PlatformError> {
        let stride = width
            .checked_mul(4)
            .ok_or(PlatformError::InvalidData("pixel buffer stride overflow"))?;
        let expected = Self::required_bytes(width, height)?;
        if rgba.len() != expected {
            return Err(PlatformError::InvalidData("pixel buffer length mismatch"));
        }
        Ok(Self {
            width,
            height,
            stride,
            format: PixelFormat::Rgba8888,
            rgba,
            recycler: None,
        })
    }

    fn from_pool(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        recycler: Weak<Mutex<PixelBufferPoolInner>>,
    ) -> Result<Self, PlatformError> {
        let mut buffer = Self::new(width, height, rgba)?;
        buffer.recycler = Some(recycler);
        Ok(buffer)
    }

    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Result<Self, PlatformError> {
        let right = x
            .checked_add(width)
            .ok_or(PlatformError::InvalidData("pixel crop overflow"))?;
        let bottom = y
            .checked_add(height)
            .ok_or(PlatformError::InvalidData("pixel crop overflow"))?;
        if width == 0 || height == 0 || right > self.width || bottom > self.height {
            return Err(PlatformError::InvalidData("pixel crop out of bounds"));
        }
        let stride = self.width as usize * 4;
        let row = width as usize * 4;
        let mut rgba = vec![0; row * height as usize];
        for line in 0..height as usize {
            let source = (y as usize + line) * stride + x as usize * 4;
            let target = line * row;
            rgba[target..target + row].copy_from_slice(&self.rgba[source..source + row]);
        }
        Self::new(width, height, rgba)
    }
}

/// Reuses RGBA allocations between compositor frames.
///
/// A checked-out buffer returns its allocation automatically when the frame is
/// dropped. The pool only owns free buffers and never grows beyond its
/// configured count.
#[derive(Clone, Debug)]
pub struct PixelBufferPool {
    inner: Arc<Mutex<PixelBufferPoolInner>>,
}

impl Default for PixelBufferPool {
    fn default() -> Self {
        Self::new(1)
    }
}

#[derive(Debug)]
struct PixelBufferPoolInner {
    capacity: usize,
    free: Vec<Vec<u8>>,
}

impl PixelBufferPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PixelBufferPoolInner {
                capacity: capacity.max(1),
                free: Vec::new(),
            })),
        }
    }

    pub fn acquire(&mut self, width: u32, height: u32) -> Result<PixelBuffer, PlatformError> {
        let required = PixelBuffer::required_bytes(width, height)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| PlatformError::Unavailable("pixel buffer pool lock poisoned".into()))?;
        let mut rgba = inner.free.pop().unwrap_or_default();
        if rgba.capacity() < required {
            rgba = Vec::with_capacity(required);
        }
        rgba.resize(required, 0);
        PixelBuffer::from_pool(width, height, rgba, Arc::downgrade(&self.inner))
    }

    pub fn release(&mut self, buffer: PixelBuffer) {
        drop(buffer);
    }

    pub fn available(&self) -> usize {
        self.inner.lock().map(|inner| inner.free.len()).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Wayland,
    X11,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackendCaps(u32);

impl BackendCaps {
    pub const INSTANT_FREEZE: Self = Self(1 << 0);
    pub const WINDOW_GEOMETRY: Self = Self(1 << 1);
    pub const CUSTOM_OVERLAY: Self = Self(1 << 2);
    pub const PERSISTENT_SESSION: Self = Self(1 << 3);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn bits(self) -> u32 {
        self.0
    }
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
    pub damage: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub id: String,
    pub accelerator: String,
    pub action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShortcutRegistration {
    pub detected_backend: String,
    pub registered_backend: String,
    pub binding_count: usize,
}

impl ShortcutRegistration {
    pub fn new(
        detected_backend: impl Into<String>,
        registered_backend: impl Into<String>,
        binding_count: usize,
    ) -> Self {
        Self {
            detected_backend: detected_backend.into(),
            registered_backend: registered_backend.into(),
            binding_count,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ShortcutState {
    NotStarted,
    Registered,
    Degraded,
    Disconnected,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShortcutHealth {
    pub backend: String,
    pub state: ShortcutState,
    pub detail: String,
    pub retry_count: u32,
}

impl ShortcutHealth {
    pub fn not_started(backend: impl Into<String>) -> Self {
        Self {
            backend: backend.into(),
            state: ShortcutState::NotStarted,
            detail: "诊断命令未注册快捷键，也未启动 listener".into(),
            retry_count: 0,
        }
    }

    pub fn registered(backend: impl Into<String>) -> Self {
        Self {
            backend: backend.into(),
            state: ShortcutState::Registered,
            detail: "快捷键已注册，监听器正在运行".into(),
            retry_count: 0,
        }
    }

    pub fn degraded(
        backend: impl Into<String>,
        detail: impl Into<String>,
        retry_count: u32,
    ) -> Self {
        Self {
            backend: backend.into(),
            state: ShortcutState::Degraded,
            detail: detail.into(),
            retry_count,
        }
    }

    pub fn disconnected(backend: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            backend: backend.into(),
            state: ShortcutState::Disconnected,
            detail: detail.into(),
            retry_count: 0,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_buffer_pool_reuses_capacity_without_leaking_buffers() {
        let mut pool = PixelBufferPool::new(1);
        let first = pool.acquire(2, 2).unwrap();
        let capacity = first.rgba.capacity();
        pool.release(first);
        assert_eq!(pool.available(), 1);
        let second = pool.acquire(2, 2).unwrap();
        assert_eq!(second.rgba.capacity(), capacity);
        pool.release(second);
        let third = pool.acquire(1, 1).unwrap();
        pool.release(third);
        assert_eq!(pool.available(), 1);
    }

    #[test]
    fn pixel_buffer_pool_rejects_overflow_dimensions() {
        let mut pool = PixelBufferPool::new(1);
        assert!(pool.acquire(u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn pooled_pixel_buffer_returns_its_allocation_on_drop() {
        let mut pool = PixelBufferPool::new(1);
        let capacity = {
            let frame = pool.acquire(8, 4).unwrap();
            frame.rgba.capacity()
        };
        assert_eq!(pool.available(), 1);
        let frame = pool.acquire(8, 4).unwrap();
        assert_eq!(frame.rgba.capacity(), capacity);
        drop(frame);
        assert_eq!(pool.available(), 1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub pictures_dir: PathBuf,
}
