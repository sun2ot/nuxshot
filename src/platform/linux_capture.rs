//! Linux capture backends selected by session protocol.
//!
//! The X11 implementation is the protocol backend for an X11 session. The
//! Wayland implementation is selected after Registry capability probing and
//! uses a wlroots protocol client bridge (`grim`) with KWin as a KDE extension;
//! the freedesktop portal remains the capability fallback.

use super::{
    core::{
        BackendCaps, CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer,
        PlatformError, Point, Rect,
    },
    sdk::CaptureProvider,
};
use crate::{capture, capture::Screen, graphics::Image};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaylandProtocolCaps {
    pub ext_image_copy_capture: bool,
    pub wlr_screencopy: bool,
    pub outputs: bool,
}

impl WaylandProtocolCaps {
    pub fn can_capture(self) -> bool {
        self.ext_image_copy_capture || self.wlr_screencopy
    }

    pub fn backend_caps(self) -> BackendCaps {
        if self.can_capture() {
            BackendCaps::INSTANT_FREEZE.union(BackendCaps::CUSTOM_OVERLAY)
        } else {
            BackendCaps::empty()
        }
    }
}

#[repr(C)]
struct WlDisplay {
    _private: [u8; 0],
}
#[repr(C)]
struct WlRegistry {
    _private: [u8; 0],
}
#[repr(C)]
struct WlInterface {
    _private: [u8; 0],
}

#[repr(C)]
struct WlRegistryListener {
    global: Option<unsafe extern "C" fn(*mut c_void, *mut WlRegistry, u32, *const c_char, u32)>,
    global_remove: Option<unsafe extern "C" fn(*mut c_void, *mut WlRegistry, u32)>,
}

unsafe extern "C" {
    fn wl_display_connect(name: *const c_char) -> *mut WlDisplay;
    fn wl_display_disconnect(display: *mut WlDisplay);
    fn wl_proxy_marshal_flags(
        proxy: *mut c_void,
        opcode: u32,
        interface: *const WlInterface,
        version: u32,
        flags: u32,
        ...
    ) -> *mut c_void;
    fn wl_proxy_add_listener(
        proxy: *mut c_void,
        implementation: *const *const c_void,
        data: *mut c_void,
    ) -> i32;
    fn wl_display_roundtrip(display: *mut WlDisplay) -> i32;
    static wl_registry_interface: WlInterface;
}

unsafe extern "C" fn registry_global(
    data: *mut c_void,
    _registry: *mut WlRegistry,
    _name: u32,
    interface: *const c_char,
    _version: u32,
) {
    if data.is_null() || interface.is_null() {
        return;
    }
    let caps = unsafe { &mut *(data.cast::<WaylandProtocolCaps>()) };
    let name = unsafe { CStr::from_ptr(interface).to_bytes() };
    caps.ext_image_copy_capture |= name == b"ext-image-copy-capture-manager-v1";
    caps.wlr_screencopy |= name == b"zwlr-screencopy-manager-v1";
    caps.outputs |= name == b"wl_output";
}

unsafe extern "C" fn registry_global_remove(
    _data: *mut c_void,
    _registry: *mut WlRegistry,
    _name: u32,
) {
}

pub fn detect_wayland_protocols() -> WaylandProtocolCaps {
    let display = unsafe { wl_display_connect(ptr::null()) };
    if display.is_null() {
        return WaylandProtocolCaps::default();
    }
    let mut caps = WaylandProtocolCaps::default();
    let registry = unsafe {
        wl_proxy_marshal_flags(
            display.cast::<c_void>(),
            1,
            &wl_registry_interface,
            1,
            0,
            ptr::null_mut::<c_void>(),
        )
        .cast::<WlRegistry>()
    };
    let listener = WlRegistryListener {
        global: Some(registry_global),
        global_remove: Some(registry_global_remove),
    };
    let added = !registry.is_null()
        && unsafe {
            wl_proxy_add_listener(
                registry.cast::<c_void>(),
                (&listener as *const WlRegistryListener).cast::<*const c_void>(),
                (&mut caps as *mut WaylandProtocolCaps).cast::<c_void>(),
            )
        } == 0;
    if added {
        unsafe { wl_display_roundtrip(display) };
    }
    unsafe { wl_display_disconnect(display) };
    caps
}

fn display_info(screen: &Screen) -> DisplayInfo {
    DisplayInfo {
        id: screen.name.clone(),
        name: screen.name.clone(),
        bounds: Rect {
            x: screen.bounds.x,
            y: screen.bounds.y,
            w: screen.bounds.w,
            h: screen.bounds.h,
        },
        scale: f64::from(screen.scale),
    }
}

fn frame(
    image: Image,
    origin: Point,
    scale: f64,
    source: &str,
) -> Result<CapturedFrame, PlatformError> {
    let pixels = PixelBuffer::new(image.w as u32, image.h as u32, image.pixels().to_vec())?;
    Ok(CapturedFrame {
        pixels,
        origin,
        scale,
        source: source.into(),
    })
}

fn screens() -> Result<Vec<Screen>, PlatformError> {
    capture::screens().map_err(|error| PlatformError::Unavailable(error.to_string()))
}

fn desktop(screens: &[Screen], images: Vec<Image>) -> Result<Image, PlatformError> {
    if images.len() == 1 {
        return images
            .into_iter()
            .next()
            .ok_or(PlatformError::Unavailable("截图提供方返回空图像".into()));
    }
    let left = screens
        .iter()
        .map(|screen| screen.bounds.x)
        .fold(f64::INFINITY, f64::min);
    let top = screens
        .iter()
        .map(|screen| screen.bounds.y)
        .fold(f64::INFINITY, f64::min);
    let width = screens
        .iter()
        .map(|screen| screen.bounds.right() - left)
        .fold(0., f64::max);
    let height = screens
        .iter()
        .map(|screen| screen.bounds.bottom() - top)
        .fold(0., f64::max);
    let scale = screens
        .iter()
        .zip(&images)
        .map(|(screen, image)| image.w as f64 / screen.bounds.w)
        .fold(1., f64::max);
    let mut full = Image::new(
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    )
    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
    for (screen, image) in screens.iter().zip(images) {
        let bounds = screen.bounds;
        full.canvas().image(
            &image,
            ((bounds.x - left) * scale).round(),
            ((bounds.y - top) * scale).round(),
            bounds.w * scale / image.w as f64,
            bounds.h * scale / image.h as f64,
        );
    }
    Ok(full)
}

pub struct X11Capture;

impl CaptureProvider for X11Capture {
    fn id(&self) -> &'static str {
        "linux-x11"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        screens().map(|items| items.iter().map(display_info).collect())
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        match request.target {
            CaptureTarget::Desktop => {
                let screens = screens()?;
                let images = screens
                    .iter()
                    .map(|screen| crate::x11::grab(screen.bounds, screen.scale))
                    .collect::<anyhow::Result<Vec<_>>>()
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                let image = desktop(&screens, images)?;
                frame(image, Point::default(), 1., "linux-x11/desktop")
            }
            CaptureTarget::Display(id) => {
                let screen = screens()?
                    .into_iter()
                    .find(|screen| screen.name == id)
                    .ok_or_else(|| PlatformError::Unavailable(format!("显示器不存在: {id}")))?;
                let image = crate::x11::grab(screen.bounds, screen.scale)
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    Point {
                        x: screen.bounds.x,
                        y: screen.bounds.y,
                    },
                    f64::from(screen.scale),
                    "linux-x11/display",
                )
            }
            CaptureTarget::Window(_) => {
                let image = crate::x11::active_grab(request.include_decoration)
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(image, Point::default(), 1., "linux-x11/window")
            }
            CaptureTarget::Area(area) => {
                let image =
                    crate::x11::grab(crate::graphics::rect(area.x, area.y, area.w, area.h), 1)
                        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    Point {
                        x: area.x,
                        y: area.y,
                    },
                    1.,
                    "linux-x11/area",
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_capture_caps_enable_protocol_route() {
        let caps = WaylandProtocolCaps {
            ext_image_copy_capture: true,
            wlr_screencopy: false,
            outputs: true,
        };
        assert!(caps.can_capture());
        assert!(caps.backend_caps().contains(BackendCaps::CUSTOM_OVERLAY));
    }

    #[test]
    fn empty_registry_caps_use_portal_fallback() {
        assert!(!WaylandProtocolCaps::default().can_capture());
        assert_eq!(WaylandProtocolCaps::default().backend_caps().bits(), 0);
    }
}

pub struct WaylandEnhancement {
    kde: bool,
}

impl WaylandEnhancement {
    pub fn new(kde: bool) -> Self {
        Self { kde }
    }

    fn kwin(&self) -> Result<capture::KWin, PlatformError> {
        if !self.kde {
            return Err(PlatformError::Unsupported("KWin enhancement"));
        }
        capture::KWin::connect().map_err(|error| PlatformError::Unavailable(error.to_string()))
    }

    fn screen(&self, id: &str) -> Result<Screen, PlatformError> {
        screens()?
            .into_iter()
            .find(|screen| screen.name == id)
            .ok_or_else(|| PlatformError::Unavailable(format!("显示器不存在: {id}")))
    }
}

impl CaptureProvider for WaylandEnhancement {
    fn id(&self) -> &'static str {
        if self.kde {
            "linux-wayland-kde-enhancement"
        } else {
            "linux-wayland-wlroots-enhancement"
        }
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        screens().map(|items| items.iter().map(display_info).collect())
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        match request.target {
            CaptureTarget::Desktop => {
                let image = capture::grim(None, request.include_cursor)
                    .or_else(|grim_error| {
                        let screens =
                            screens().map_err(|error| anyhow::anyhow!(error.to_string()))?;
                        let kwin = self
                            .kwin()
                            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
                        let images = screens
                            .iter()
                            .map(|screen| {
                                kwin.grab(
                                    capture::Target::Screen(&screen.name),
                                    request.include_cursor,
                                    request.include_decoration,
                                )
                            })
                            .collect::<anyhow::Result<Vec<_>>>()?;
                        desktop(&screens, images)
                            .map_err(|error| anyhow::anyhow!("grim: {grim_error:#}; KWin: {error}"))
                    })
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    Point::default(),
                    1.,
                    "linux-wayland/enhancement-desktop",
                )
            }
            CaptureTarget::Display(id) => {
                let screen = self.screen(&id)?;
                let image = capture::grim(Some(screen.bounds), request.include_cursor)
                    .or_else(|grim_error| {
                        self.kwin()?
                            .grab(
                                capture::Target::Screen(&screen.name),
                                request.include_cursor,
                                request.include_decoration,
                            )
                            .map_err(|kwin_error| {
                                anyhow::anyhow!("grim: {grim_error:#}; KWin: {kwin_error:#}")
                            })
                    })
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    Point {
                        x: screen.bounds.x,
                        y: screen.bounds.y,
                    },
                    f64::from(screen.scale),
                    "linux-wayland/enhancement-display",
                )
            }
            CaptureTarget::Window(_) => {
                let image = self
                    .kwin()?
                    .grab(
                        capture::Target::Window,
                        request.include_cursor,
                        request.include_decoration,
                    )
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(image, Point::default(), 1., "linux-wayland/kde-window")
            }
            CaptureTarget::Area(area) => {
                let bounds = crate::graphics::rect(area.x, area.y, area.w, area.h);
                let image = capture::grim(Some(bounds), request.include_cursor)
                    .or_else(|grim_error| {
                        self.kwin()?
                            .grab(
                                capture::Target::Area(bounds),
                                request.include_cursor,
                                request.include_decoration,
                            )
                            .map_err(|kwin_error| {
                                anyhow::anyhow!("grim: {grim_error:#}; KWin: {kwin_error:#}")
                            })
                    })
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    Point {
                        x: area.x,
                        y: area.y,
                    },
                    1.,
                    "linux-wayland/enhancement-area",
                )
            }
        }
    }
}
