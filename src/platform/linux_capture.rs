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
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaylandProtocolCaps {
    pub ext_image_copy_capture: bool,
    pub wlr_screencopy: bool,
    pub outputs: bool,
    pub hotkeys: bool,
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

pub fn detect_wayland_protocols() -> WaylandProtocolCaps {
    let Ok(connection) = Connection::connect_to_env() else {
        return WaylandProtocolCaps::default();
    };
    let Ok((globals, _event_queue)) = registry_queue_init::<ProtocolProbe>(&connection) else {
        return WaylandProtocolCaps::default();
    };
    globals
        .contents()
        .with_list(|items| registry_caps(items.iter().map(|item| item.interface.as_str())))
}

fn registry_caps<'a>(interfaces: impl Iterator<Item = &'a str>) -> WaylandProtocolCaps {
    let mut caps = WaylandProtocolCaps::default();
    let mut source = false;
    for name in interfaces {
        match name {
            "ext_output_image_capture_source_manager_v1" => source = true,
            "ext_image_copy_capture_manager_v1" => caps.ext_image_copy_capture = true,
            "zwlr_screencopy_manager_v1" => caps.wlr_screencopy = true,
            "wl_output" => caps.outputs = true,
            "xx_hotkey_manager_v1" => caps.hotkeys = true,
            _ => {}
        }
    }
    caps.ext_image_copy_capture &= source;
    caps
}

struct ProtocolProbe;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ProtocolProbe {
    fn event(
        _state: &mut Self,
        _registry: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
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
    let started = std::time::Instant::now();
    let width = image.w;
    let height = image.h;
    let mut rgba = image.pixels().to_vec();
    super::image::bgra_to_rgba(&mut rgba);
    let pixels = PixelBuffer::new(image.w as u32, image.h as u32, rgba)?;
    capture::profile_capture(
        source,
        format_args!(
            "frame_convert_ms={:.2} pixels={}x{} raw_bytes={}",
            started.elapsed().as_secs_f64() * 1000.,
            width,
            height,
            width as usize * height as usize * 4,
        ),
    );
    Ok(CapturedFrame {
        pixels,
        origin,
        scale,
        source: source.into(),
        damage: None,
    })
}

fn frame_pixels(pixels: PixelBuffer, origin: Point, scale: f64, source: &str) -> CapturedFrame {
    capture::profile_capture(
        source,
        format_args!(
            "direct_contract pixels={}x{} raw_bytes={}",
            pixels.width,
            pixels.height,
            pixels.rgba.len(),
        ),
    );
    CapturedFrame {
        pixels,
        origin,
        scale,
        source: source.into(),
        damage: None,
    }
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
            hotkeys: false,
        };
        assert!(caps.can_capture());
        assert!(caps.backend_caps().contains(BackendCaps::CUSTOM_OVERLAY));
    }

    #[test]
    fn wire_names_require_both_ext_managers() {
        let mut names = vec![
            "wl_output",
            "ext_image_copy_capture_manager_v1",
            "zwlr_screencopy_manager_v1",
            "xx_hotkey_manager_v1",
        ];
        let caps = registry_caps(names.iter().copied());
        assert!(caps.hotkeys && caps.wlr_screencopy && !caps.ext_image_copy_capture);
        names.push("ext_output_image_capture_source_manager_v1");
        assert!(registry_caps(names.into_iter()).ext_image_copy_capture);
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
        capture::KWin::connect()
            .map_err(|error| PlatformError::Unavailable(format!("KWin 截图服务不可用: {error}")))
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
                // KDE's KWin service is available even when grim is not
                // installed. Prefer it for every compositor capture so a
                // missing optional grim binary cannot surface as the primary
                // runtime error.
                let image = if self.kde {
                    (|| -> anyhow::Result<Image> {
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
                            .map_err(|error| anyhow::anyhow!(error.to_string()))
                    })()
                } else {
                    capture::grim(None, request.include_cursor).or_else(|grim_error| {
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
                }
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
                let origin = Point {
                    x: screen.bounds.x,
                    y: screen.bounds.y,
                };
                if !self.kde {
                    match capture::grim_pixels(Some(screen.bounds), request.include_cursor) {
                        Ok(pixels) => {
                            return Ok(frame_pixels(
                                pixels,
                                origin,
                                f64::from(screen.scale),
                                "linux-wayland/enhancement-display",
                            ));
                        }
                        Err(grim_error) => {
                            let image = self
                                .kwin()?
                                .grab(
                                    capture::Target::Screen(&screen.name),
                                    request.include_cursor,
                                    request.include_decoration,
                                )
                                .map_err(|kwin_error| {
                                    PlatformError::Unavailable(format!(
                                        "grim: {grim_error}; KWin: {kwin_error}"
                                    ))
                                })?;
                            return frame(
                                image,
                                origin,
                                f64::from(screen.scale),
                                "linux-wayland/enhancement-display",
                            );
                        }
                    }
                }
                let image = self
                    .kwin()?
                    .grab(
                        capture::Target::Screen(&screen.name),
                        request.include_cursor,
                        request.include_decoration,
                    )
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(
                    image,
                    origin,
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
                // A scrolling session compares frames from successive calls.
                // KDE's KWin path is the stable compositor-native provider,
                // so do not alternate between grim and KWin when grim happens
                // to appear or disappear between samples. Wlroots sessions
                // retain grim with the KWin fallback.
                let origin = Point {
                    x: area.x,
                    y: area.y,
                };
                if !self.kde {
                    match capture::grim_pixels(Some(bounds), request.include_cursor) {
                        Ok(pixels) => {
                            return Ok(frame_pixels(
                                pixels,
                                origin,
                                1.,
                                "linux-wayland/enhancement-area",
                            ));
                        }
                        Err(grim_error) => {
                            let image = self
                                .kwin()?
                                .grab(
                                    capture::Target::Area(bounds),
                                    request.include_cursor,
                                    request.include_decoration,
                                )
                                .map_err(|kwin_error| {
                                    PlatformError::Unavailable(format!(
                                        "grim: {grim_error}; KWin: {kwin_error}"
                                    ))
                                })?;
                            return frame(image, origin, 1., "linux-wayland/enhancement-area");
                        }
                    }
                }
                let image = self
                    .kwin()?
                    .grab(
                        capture::Target::Area(bounds),
                        request.include_cursor,
                        request.include_decoration,
                    )
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
                frame(image, origin, 1., "linux-wayland/enhancement-area")
            }
        }
    }
}
