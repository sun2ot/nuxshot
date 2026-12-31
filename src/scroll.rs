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
fn shift_score(
    old: &[u8],
    new: &[u8],
    w: usize,
    h: usize,
    margin: usize,
    dy: usize,
    reverse: bool,
) -> f64 {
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
                if reverse {
                    difference += old[i + k].abs_diff(new[j + k]) as u64;
                    detail += old[prior + k].abs_diff(old[i + k]) as u64;
                } else {
                    difference += old[j + k].abs_diff(new[i + k]) as u64;
                    detail += new[prior + k].abs_diff(new[i + k]) as u64;
                }
            }
        }
    }
    if detail < 450 {
        f64::INFINITY
    } else {
        difference as f64 / detail as f64
    }
}

fn best_shift(
    old: &[u8],
    new: &[u8],
    w: usize,
    h: usize,
    margin: usize,
    max: usize,
    reverse: bool,
) -> (f64, usize, Vec<f64>) {
    let mut best = (f64::INFINITY, 0);
    let mut scores = Vec::with_capacity(max + 1);
    for dy in 0..=max {
        let score = shift_score(old, new, w, h, margin, dy, reverse);
        scores.push(score);
        if score < best.0 {
            best = (score, dy);
        }
    }
    (best.0, best.1, scores)
}

fn valid_shift(cost: f64, offset: usize, scores: &[f64]) -> bool {
    if offset < 2 || cost > 0.6 {
        return false;
    }
    !scores
        .iter()
        .enumerate()
        .any(|(dy, &score)| dy.abs_diff(offset) > 2 && score <= cost * 1.2 + 0.055)
}

// Positive values indicate downward page movement. Negative values indicate
// upward movement, which the long-screenshot accumulator must ignore.
fn displacement(a: &Image, b: &Image) -> Option<isize> {
    if a.w != b.w || a.h != b.h || a.h < 96 {
        return None;
    }
    let (w, h) = (a.w as usize, a.h as usize);
    let (old, new) = (a.pixels(), b.pixels());
    if old == new {
        return None;
    }
    let margin = h / 12;
    // Keep a substantial overlap between frames.  Looking at only a handful
    // of rows makes a repeated avatar, divider, or other UI decoration look
    // like a valid match and produces a duplicated seam in the result.  The
    // The minimum is large enough to retain a useful signal on small
    // selections, while still allowing a fast wheel to move most of a
    // viewport at once. Keep the absolute floor below the smallest supported
    // selection height so a normal short scroll still has room to match.
    let min_overlap = (h / 5).max(48);
    let max = h.saturating_sub(margin * 2 + min_overlap);
    if max < 2 {
        return None;
    }
    let (forward_cost, forward_offset, forward_scores) =
        best_shift(old, new, w, h, margin, max, false);
    let (reverse_cost, reverse_offset, reverse_scores) =
        best_shift(old, new, w, h, margin, max, true);
    let forward = valid_shift(forward_cost, forward_offset, &forward_scores)
        .then_some((forward_cost, forward_offset));
    let reverse = valid_shift(reverse_cost, reverse_offset, &reverse_scores)
        .then_some((reverse_cost, reverse_offset));
    match (forward, reverse) {
        (Some((forward_cost, offset)), Some((reverse_cost, reverse_offset))) => {
            if reverse_cost + 0.055 < forward_cost {
                Some(-(reverse_offset as isize))
            } else if forward_cost + 0.055 < reverse_cost {
                Some(offset as isize)
            } else {
                None
            }
        }
        (Some((_, offset)), None) => Some(offset as isize),
        (None, Some((_, offset))) => Some(-(offset as isize)),
        (None, None) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PushResult {
    Appended,
    IgnoredUpward,
    Unmatched,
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

    pub(crate) fn differs(&self, next: &Image) -> bool {
        self.last.pixels() != next.pixels()
    }
    pub(crate) fn push(&mut self, next: Image) -> Result<PushResult> {
        ensure!(
            next.w == self.last.w && next.h == self.last.h,
            "滚动期间显示比例发生变化"
        );
        let Some(delta) = displacement(&self.last, &next) else {
            // A transient overlay or a jump is not a valid stitching anchor.
            // Advancing here silently removed the missing rows on the next match.
            return Ok(PushResult::Unmatched);
        };
        // A reverse wheel tick must not become the new stitching anchor. If it
        // did, the next downward tick would append content already present in
        // the accumulated image and produce a duplicated seam.
        if delta < 0 {
            return Ok(PushResult::IgnoredUpward);
        }
        let delta = delta as usize;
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
        Ok(PushResult::Appended)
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

#[cfg(test)]
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

impl Strip {
    // Show the visible tail of the stitched strip. This is the part that
    // corresponds to the page currently under the selection and was the
    // behavior used by the earlier scroll-capture implementation.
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
        // Do not let a continuously-ready GTK source starve the timer or the
        // outer scroll state machine.
        for _ in 0..32 {
            if !window::step(false) {
                break;
            }
        }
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
    let mut capture_session = platform::host::CaptureSession::new(&capture_service);
    let grab = |session: &mut platform::host::CaptureSession<'_>| -> Result<(Image, String)> {
        let frame = session
            .capture(platform::host::CaptureAction::Area(platform::core::Rect {
                x: area.x,
                y: area.y,
                w: area.w,
                h: area.h,
            }))
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let source = frame.source.clone();
        let image = Image::from_rgba(
            frame.pixels.width as i32,
            frame.pixels.height as i32,
            &frame.pixels.rgba,
        )?;
        Ok((image, source))
    };
    let background_frame = capture_session
        .capture(platform::host::CaptureAction::Area(platform::core::Rect {
            x: s.bounds.x,
            y: s.bounds.y,
            w: s.bounds.w,
            h: s.bounds.h,
        }))
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let background = Image::from_rgba(
        background_frame.pixels.width as i32,
        background_frame.pixels.height as i32,
        &background_frame.pixels.rgba,
    )?;
    let (first_image, first_source) = grab(&mut capture_session)?;
    eprintln!(
        "[scroll] initial frame source={} size={}x{}",
        first_source, first_image.w, first_image.h
    );
    let mut strip = Strip::new(first_image);
    let first = strip.height();
    let prefs = crate::preferences::current();
    let bounds = preview_bounds(s.bounds, r);
    // Keep the full overlay visible for the whole capture so the preview
    // card and border stay stable and controllable. The selected page area is
    // both visually transparent and input-transparent, letting the page below
    // receive wheel events directly without hiding the overlay.
    let display = s;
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
    let win = Window::preview(display, view.widget(), r, background)?;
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
    for _ in 0..50 {
        if win.set_scroll_input_region(r, Some(bounds)) {
            break;
        }
        pump_for(Duration::from_millis(2));
    }
    let start = Instant::now();
    let mut changed = start;
    let mut appended = false;
    while start.elapsed() < Duration::from_secs(120) {
        for _ in 0..32 {
            if !window::step(false) {
                break;
            }
        }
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
                Event::Wheel(..) => {
                    // Wheels over the selection pass through to the page;
                    // wheels over the surrounding overlay are harmless.
                }
                _ => (),
            }
        }
        let timeout = if appended {
            prefs.scroll_pause
        } else {
            8.max(prefs.scroll_pause)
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
        let (next, source) = match grab(&mut capture_session) {
            Ok(next) => next,
            Err(error) => {
                eprintln!("[scroll] sample capture failed: {error:#}");
                changed = Instant::now();
                continue;
            }
        };
        let moving = strip.differs(&next);
        let pushed = strip.push(next);
        match pushed {
            Ok(PushResult::Appended) => {
                appended = true;
                changed = Instant::now();
                match strip.frame(bounds, prefs.scroll_pause) {
                    Ok(frame) => {
                        if let Err(error) = host.send("frame", frame) {
                            eprintln!("[scroll] preview update failed: {error}");
                        }
                    }
                    Err(error) => {
                        eprintln!("[scroll] preview frame failed: {error:#}");
                    }
                }
            }
            Ok(PushResult::IgnoredUpward) => {}
            Ok(PushResult::Unmatched) => {
                // If the page changed but the overlap matcher could not find
                // a reliable seam, keep sampling from the newest frame. This
                // avoids closing the preview while a fast or animated page is
                // still moving.
                if moving {
                    changed = Instant::now();
                }
            }
            Err(error) => {
                eprintln!(
                    "[scroll] sample rejected source={} size={}x{}: {error:#}",
                    source, strip.last.w, strip.last.h
                );
                changed = Instant::now();
            }
        }
    }
    let metrics = capture_session.metrics();
    crate::capture::profile_capture(
        "scroll-session",
        format_args!(
            "samples={} failed_samples={} total_ms={:.2} average_ms={:.2} provider={} last_source={} last_size={}x{}",
            metrics.samples,
            metrics.failed_samples,
            metrics.total_ms,
            metrics.average_ms,
            metrics.provider.as_deref().unwrap_or("unknown"),
            metrics.last_source.as_deref().unwrap_or("unknown"),
            metrics.last_width.unwrap_or_default(),
            metrics.last_height.unwrap_or_default(),
        ),
    );
    if !appended {
        return Ok(None);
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
        assert_eq!(strip.push(frame(0)?)?, PushResult::Unmatched);
        assert_eq!(strip.push(frame(310)?)?, PushResult::Unmatched);
        assert_eq!(
            strip.push(Image::new(w as i32, 240)?)?,
            PushResult::Unmatched
        );
        for y in [73, 166, 254, 310] {
            assert_eq!(strip.push(frame(y)?)?, PushResult::Appended)
        }
        assert_eq!(strip.data, data);
        let mut flat = Strip::new(Image::new(200, 300)?);
        assert_eq!(flat.push(Image::new(200, 300)?)?, PushResult::Unmatched);
        Ok(())
    }

    #[test]
    fn displacement_rejects_frames_with_only_a_tiny_overlap() -> Result<()> {
        let w = 128usize;
        let h = 240usize;
        let rows = 520usize;
        let data = (0..rows * w)
            .flat_map(|i: usize| {
                let i = i as u32;
                i.wrapping_mul(1_927_437_351)
                    .rotate_left(i % 32)
                    .to_le_bytes()
            })
            .collect::<Vec<_>>();
        let frame = |start: usize| {
            Image::from_bytes(
                w as i32,
                h as i32,
                &data[start * w * 4..(start + h) * w * 4],
            )
        };

        // The old search range accepted this 41-row overlap.  It is too
        // little information to distinguish real page movement from a
        // repeated decoration, so it must not extend the output.
        assert!(displacement(&frame(0)?, &frame(199)?,).is_none());

        let short_height = 120usize;
        let short_rows = 260usize;
        let short_data = (0..short_rows * w)
            .flat_map(|i: usize| {
                let i = i as u32;
                i.wrapping_mul(2_431_975_321)
                    .rotate_left(i % 29)
                    .to_le_bytes()
            })
            .collect::<Vec<_>>();
        let short_frame = |start: usize| {
            Image::from_bytes(
                w as i32,
                short_height as i32,
                &short_data[start * w * 4..(start + short_height) * w * 4],
            )
        };
        assert_eq!(displacement(&short_frame(0)?, &short_frame(40)?), Some(40));
        Ok(())
    }

    #[test]
    fn reverse_displacement_is_reported_without_extending_the_strip() -> Result<()> {
        let w = 208usize;
        let h = 240usize;
        let rows = 800usize;
        let data = (0..rows)
            .flat_map(|row| {
                (0..w).flat_map(move |column| {
                    let value = row
                        .wrapping_mul(1927437351)
                        .rotate_left((column % 32) as u32) as u8;
                    [value, value.wrapping_add(17), value.wrapping_add(43), 255]
                })
            })
            .collect::<Vec<_>>();
        let frame = |start: usize| {
            Image::from_bytes(
                w as i32,
                h as i32,
                &data[start * w * 4..(start + h) * w * 4],
            )
        };
        assert_eq!(displacement(&frame(0)?, &frame(73)?), Some(73));
        assert_eq!(displacement(&frame(73)?, &frame(0)?), Some(-73));
        let mut strip = Strip::new(frame(0)?);
        assert_eq!(strip.push(frame(73)?)?, PushResult::Appended);
        let height = strip.height();
        assert_eq!(strip.push(frame(0)?)?, PushResult::IgnoredUpward);
        assert_eq!(strip.height(), height);
        assert_eq!(strip.push(frame(120)?)?, PushResult::Appended);
        assert!(strip.height() > height);
        Ok(())
    }
}
