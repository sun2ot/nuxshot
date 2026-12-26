use crate::graphics::*;
#[cfg(target_os = "linux")]
use crate::{
    capture::Screen,
    platform,
    window::{self, Event, Window},
};
#[cfg(target_os = "linux")]
use anyhow::bail;
use anyhow::{Result, ensure};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

// Look for the same content in successive frames. Matching two separated
// horizontal strips prevents a fixed navigation bar from dictating the offset.
fn displacement(a: &Image, b: &Image) -> Option<usize> {
    if a.w != b.w || a.h != b.h || a.h < 96 {
        return None;
    }
    let (w, h) = (a.w as usize, a.h as usize);
    let (old, new) = (a.pixels(), b.pixels());
    if old == new {
        return None;
    }
    let mut best = (f64::INFINITY, 0);
    let mut scores = Vec::new();
    let max = h * 2 / 3;
    for dy in 0..=max {
        let margin = h / 12;
        let span = h - dy - margin * 2;
        let mut difference = 0u64;
        let mut detail = 0u64;
        for line in 0..32 {
            let y = margin + line * span / 32;
            for column in 0..32 {
                let x = w / 16 + (column * 7 * w / 8) / 32;
                let i = (y * w + x) * 4;
                let j = i + dy * w * 4;
                let prior = i - 4 * w;
                for k in 0..3 {
                    difference += old[j + k].abs_diff(new[i + k]) as u64;
                    detail += new[prior + k].abs_diff(new[i + k]) as u64;
                }
            }
        }
        let score = if detail < 450 {
            f64::INFINITY
        } else {
            difference as f64 / detail as f64
        };
        scores.push(score);
        if score < best.0 {
            best = (score, dy)
        }
    }
    let (cost, offset) = best;
    if offset < 2 || cost > 0.6 {
        return None;
    }
    let ambiguous = scores
        .iter()
        .enumerate()
        .any(|(dy, &score)| dy.abs_diff(offset) > 2 && score <= cost * 1.2 + 0.055);
    (!ambiguous).then_some(offset)
}

pub(crate) struct Strip {
    last: Image,
    data: Vec<u8>,
}
impl Strip {
    pub(crate) fn new(first: Image) -> Self {
        Self {
            data: first.pixels().to_vec(),
            last: first,
        }
    }
    pub(crate) fn finish(self, first: usize) -> Result<Image> {
        ensure!(
            self.height() > first,
            "未检测到可拼接的内容，请在选区内缓慢向下滚动"
        );
        Image::from_bytes(self.last.w, self.height() as i32, &self.data)
    }
    pub(crate) fn height(&self) -> usize {
        self.data.len() / (4 * self.last.w as usize)
    }
    pub(crate) fn push(&mut self, next: Image) -> Result<bool> {
        ensure!(
            next.w == self.last.w && next.h == self.last.h,
            "滚动期间显示比例发生变化"
        );
        let Some(delta) = displacement(&self.last, &next) else {
            return Ok(false);
        };
        let stride = next.w as usize * 4;
        let h = next.h as usize;
        // Cut inside the overlap, leaving sticky headers and footers at
        // the outer ends of the final image.
        let cut = (h - delta) / 2;
        let keep = self.data.len() - (h - delta - cut) * stride;
        ensure!(
            self.height() + delta <= 30000 && self.data.len() + stride * delta <= 240_000_000,
            "已达到长截图尺寸上限"
        );
        self.data.truncate(keep);
        self.data.extend_from_slice(&next.pixels()[cut * stride..]);
        self.last = next;
        Ok(true)
    }
}

// Prefer the right edge, then the left, then a horizontal gap.
pub(crate) fn preview_bounds(b: Rect, r: Rect) -> Rect {
    let width = 224_f64.min(b.w);
    let height = (b.h * 0.56).clamp(220., 480.).min(b.h);
    let y = r.y.clamp(0., b.h - height);
    for right in [true, false] {
        let space = if right { b.w - r.right() } else { r.x };
        let w = width.min((space - 16.).floor());
        if w >= 144. {
            let x = if right {
                r.right().ceil() + 8.
            } else {
                r.x.floor() - 8. - w
            };
            return rect(x, y, w, height.floor());
        }
    }
    let x = (r.right() - width).clamp(0., b.w - width);
    for below in [true, false] {
        let space = if below { b.h - r.bottom() } else { r.y };
        let h = height.min((space - 16.).floor());
        if h >= 154. {
            let y = if below {
                r.bottom().ceil() + 8.
            } else {
                r.y.floor() - 8. - h
            };
            return rect(x, y, width, h.floor());
        }
    }
    rect((b.w - width - 8.).max(0.), y, width, height.floor())
}

pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

impl Strip {
    // Sample only the visible tail. Memory and work stay bounded as the strip grows.
    pub(crate) fn thumbnail(&self, width: usize, height: usize) -> Vec<u8> {
        let stride = self.last.w as usize;
        let rows = self.height();
        let scale = stride as f64 / width as f64;
        let mut rgb = vec![0; width * height * 3];
        for from_bottom in 0..height {
            let offset = (from_bottom as f64 * scale) as usize;
            if offset >= rows {
                break;
            }
            let row = (rows - 1 - offset) * stride;
            for x in 0..width {
                let src = (row + x * stride / width) * 4;
                let dest = ((height - 1 - from_bottom) * width + x) * 3;
                rgb[dest..dest + 3].copy_from_slice(&[
                    self.data[src + 2],
                    self.data[src + 1],
                    self.data[src],
                ]);
            }
        }
        rgb
    }

    #[cfg(target_os = "linux")]
    fn frame(&self, bounds: Rect, pause: u64) -> Result<serde_json::Value> {
        use nsh_platform_linux::gtk4::{
            gdk_pixbuf::{Colorspace, Pixbuf},
            glib,
        };
        let width = (bounds.w as i32 - 16).max(1);
        let height = (bounds.h as i32 - 82)
            .max(1)
            .min((self.height() as i32 * width / self.last.w).max(1));
        let bytes = glib::Bytes::from_owned(self.thumbnail(width as usize, height as usize));
        let pixels =
            Pixbuf::from_bytes(&bytes, Colorspace::Rgb, false, 8, width, height, width * 3);
        let png = pixels.save_to_bufferv("png", &[])?;
        Ok(
            serde_json::json!({"src":format!("data:image/png;base64,{}",glib::base64_encode(&png)),
            "width":self.last.w,"height":self.height(),"pause":pause}),
        )
    }
}

#[cfg(target_os = "linux")]
fn pump_for(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        while window::step(false) {}
        std::thread::sleep(Duration::from_millis(4));
    }
}

#[cfg(target_os = "linux")]
pub fn run(s: &Screen, r: Rect) -> Result<Option<Image>> {
    ensure!(r.w >= 90. && r.h >= 120., "请框选至少 90 × 120 的滚动区域");
    let area = rect(
        (s.bounds.x + r.x).round(),
        (s.bounds.y + r.y).round(),
        r.w.round(),
        r.h.round(),
    );
    let capture_service = platform::host::CaptureService::linux();
    let grab = || {
        let frame = capture_service
            .execute(platform::host::CaptureAction::Area(platform::core::Rect {
                x: area.x,
                y: area.y,
                w: area.w,
                h: area.h,
            }))
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        Image::from_bytes(
            frame.pixels.width as i32,
            frame.pixels.height as i32,
            &frame.pixels.rgba,
        )
    };
    let background_frame = capture_service
        .execute(platform::host::CaptureAction::Area(platform::core::Rect {
            x: s.bounds.x,
            y: s.bounds.y,
            w: s.bounds.w,
            h: s.bounds.h,
        }))
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let background = Image::from_bytes(
        background_frame.pixels.width as i32,
        background_frame.pixels.height as i32,
        &background_frame.pixels.rgba,
    )?;
    let mut strip = Strip::new(grab()?);
    let first = strip.height();
    use nsh_platform_linux::gtk4::glib::object::ObjectType;
    let prefs = crate::preferences::current();
    let bounds = preview_bounds(s.bounds, r);
    // Keep the overlay on the captured monitor so the dimmed context and
    // selection frame remain visible while scrolling. Full-screen input is
    // handled by the overlay regardless of where the preview card is placed.
    let display = s;
    // The overlay now covers the entire monitor, so it must be hidden for
    // every sampling pass rather than only when the preview card overlaps
    // the selected area.
    let hide_during_grab = true;
    let view = crate::native::app_view();
    let host = view.host();
    let frame = strip.frame(bounds, prefs.scroll_pause)?;
    let Some(params) = frame.as_object() else {
        bail!("长截图预览参数格式无效");
    };
    host.set_params(params.clone());
    view.load(crate::native::frontend(include_str!(concat!(
        env!("OUT_DIR"),
        "/Preview.js"
    ))));
    let win = Window::preview(display, view.widget().as_ptr().cast(), r, background)?;
    let show = || {
        win.place(
            display,
            pt(bounds.x, bounds.y),
            bounds.w as i32,
            bounds.h as i32,
            true,
        )
    };
    show();
    let start = Instant::now();
    let mut changed = start;
    while start.elapsed() < Duration::from_secs(120) {
        while window::step(false) {}
        while let Some(event) = win.next() {
            match event {
                Event::Press(..) | Event::Key(0xff0d, ..) => {
                    return Ok(Some(Image::from_bytes(
                        strip.last.w,
                        strip.height() as i32,
                        &strip.data,
                    )?));
                }
                Event::Close | Event::Right | Event::Key(0xff1b, ..) => return Ok(None),
                _ => (),
            }
        }
        let timeout = if strip.height() == first {
            8.max(prefs.scroll_pause)
        } else {
            prefs.scroll_pause
        };
        if changed.elapsed() >= Duration::from_secs(timeout) {
            break;
        }
        pump_for(Duration::from_millis(prefs.scroll_interval));
        if strip.height() + strip.last.h as usize > 30000
            || strip.data.len() + strip.last.pixels().len() > 240_000_000
        {
            break;
        }
        if hide_during_grab {
            win.hide();
            pump_for(Duration::from_millis(60));
        }
        let next = grab()?;
        if hide_during_grab {
            show();
        }
        if strip.push(next)? {
            changed = Instant::now();
            host.send("frame", strip.frame(bounds, prefs.scroll_pause)?)
                .map_err(anyhow::Error::msg)?;
        }
    }
    Ok(Some(strip.finish(first)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_avoids_capture_and_tracks_last_row() {
        let screen = rect(0., 0., 1200., 900.);
        for area in [
            rect(10., 40., 850., 810.),
            rect(240., 0., 960., 900.),
            rect(0., 200., 1200., 700.),
        ] {
            let preview = preview_bounds(screen, area);
            assert!(!overlaps(area, preview));
            assert!(preview.right() <= screen.w && preview.bottom() <= screen.h);
        }
        assert!(overlaps(screen, preview_bounds(screen, screen)));
        let strip = Strip::new(
            Image::from_bytes(1, 3, &[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]).unwrap(),
        );
        assert_eq!(strip.thumbnail(1, 2), [6, 5, 4, 9, 8, 7]);
    }
    #[test]
    fn repeated_and_ambiguous_frames_never_extend_output() -> Result<()> {
        let w = 208;
        let data = (0..w * 550)
            .flat_map(|i: u32| i.wrapping_mul(1927437351).rotate_left(i % 32).to_le_bytes())
            .collect::<Vec<_>>();
        let frame = |start: usize| {
            Image::from_bytes(w as i32, 240, &data[start * 832..(start + 240) * 832])
        };
        let mut strip = Strip::new(frame(0)?);
        assert!(!strip.push(frame(0)?)?);
        for y in [73, 166, 254, 310] {
            assert!(strip.push(frame(y)?)?)
        }
        assert_eq!(strip.data, data);
        let mut flat = Strip::new(Image::new(200, 300)?);
        assert!(!flat.push(Image::new(200, 300)?)?);
        Ok(())
    }
}
