//! Adapter around the current Linux implementation.
//!
//! This module is deliberately boring: it translates the stable platform
//! contracts to the existing X11/KWin/Spectacle-era functions. Keeping this
//! adapter separate lets the portal backend replace it without touching the
//! editor or host.

use super::{
    core::{
        CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError,
        Point, Rect,
    },
    sdk::CaptureProvider,
};
use crate::{
    capture::{self, KWin, Screen, Target},
    graphics::Image,
};

pub struct LegacyLinuxCapture;

impl LegacyLinuxCapture {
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

    fn frame(image: Image, source: &str) -> CapturedFrame {
        let pixels = PixelBuffer {
            width: image.w as u32,
            height: image.h as u32,
            rgba: image.pixels().to_vec(),
        };
        CapturedFrame {
            pixels,
            origin: Point::default(),
            scale: 1.,
            source: source.into(),
        }
    }

    fn desktop(screens: &[Screen], images: Vec<Image>) -> anyhow::Result<Image> {
        if images.len() == 1 {
            return images
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("截图提供方返回空图像"));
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
        )?;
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

    fn unavailable(error: impl std::fmt::Display) -> PlatformError {
        PlatformError::Unavailable(error.to_string())
    }
}

impl CaptureProvider for LegacyLinuxCapture {
    fn id(&self) -> &'static str {
        "linux-legacy"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        capture::screens()
            .map(|screens| screens.iter().map(Self::display_info).collect())
            .map_err(Self::unavailable)
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        match request.target {
            CaptureTarget::Desktop => {
                let screens = capture::screens().map_err(Self::unavailable)?;
                let images = capture::freeze(&screens).map_err(Self::unavailable)?;
                Self::desktop(&screens, images)
                    .map(|image| Self::frame(image, "linux-legacy/desktop"))
                    .map_err(Self::unavailable)
            }
            CaptureTarget::Display(id) => {
                let screens = capture::screens().map_err(Self::unavailable)?;
                let screen = screens
                    .iter()
                    .find(|screen| screen.name == id)
                    .ok_or_else(|| PlatformError::Unavailable(format!("显示器不存在: {id}")))?;
                let image = if capture::x11() {
                    crate::x11::grab(screen.bounds, screen.scale).map_err(Self::unavailable)?
                } else {
                    KWin::connect()
                        .and_then(|kwin| kwin.grab(Target::Screen(&screen.name)))
                        .map_err(Self::unavailable)?
                };
                Ok(Self::frame(image, "linux-legacy/display"))
            }
            CaptureTarget::Window(_) => KWin::connect()
                .and_then(|kwin| kwin.grab(Target::Window))
                .map(|image| Self::frame(image, "linux-legacy/window"))
                .map_err(Self::unavailable),
            CaptureTarget::Area(area) => KWin::connect()
                .and_then(|kwin| {
                    kwin.grab(Target::Area(crate::graphics::rect(
                        area.x, area.y, area.w, area.h,
                    )))
                })
                .map(|image| Self::frame(image, "linux-legacy/area"))
                .map_err(Self::unavailable),
        }
    }
}
