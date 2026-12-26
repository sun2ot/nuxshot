use super::*;
use anyhow::{Result, ensure};
use std::{
    ffi::{CString, c_char, c_void},
    marker::PhantomData,
    os::unix::ffi::OsStrExt,
    path::Path,
};

pub type Raw = *mut c_void;

unsafe extern "C" {
    fn cairo_image_surface_create(format: i32, w: i32, h: i32) -> Raw;
    fn cairo_image_surface_create_from_png(file: *const c_char) -> Raw;
    fn cairo_surface_write_to_png(s: Raw, file: *const c_char) -> i32;
    fn cairo_surface_status(s: Raw) -> i32;
    fn cairo_image_surface_get_width(s: Raw) -> i32;
    fn cairo_image_surface_get_height(s: Raw) -> i32;
    fn cairo_image_surface_get_stride(s: Raw) -> i32;
    fn cairo_image_surface_get_data(s: Raw) -> *mut u8;
    fn cairo_surface_destroy(s: Raw);
    fn cairo_surface_flush(s: Raw);
    fn cairo_surface_mark_dirty(s: Raw);
    fn cairo_create(s: Raw) -> Raw;
    fn cairo_destroy(c: Raw);
    fn cairo_save(c: Raw);
    fn cairo_restore(c: Raw);
    fn cairo_set_source_rgba(c: Raw, r: f64, g: f64, b: f64, a: f64);
    fn cairo_set_source_surface(c: Raw, s: Raw, x: f64, y: f64);
    fn cairo_get_source(c: Raw) -> Raw;
    fn cairo_pattern_set_filter(p: Raw, filter: i32);
    fn cairo_paint(c: Raw);
    fn cairo_translate(c: Raw, x: f64, y: f64);
    fn cairo_scale(c: Raw, x: f64, y: f64);
    fn cairo_move_to(c: Raw, x: f64, y: f64);
    fn cairo_line_to(c: Raw, x: f64, y: f64);
    fn cairo_arc(c: Raw, x: f64, y: f64, r: f64, a: f64, b: f64);
    fn cairo_close_path(c: Raw);
    fn cairo_new_path(c: Raw);
    fn cairo_rectangle(c: Raw, x: f64, y: f64, w: f64, h: f64);
    fn cairo_clip(c: Raw);
    fn cairo_fill(c: Raw);
    fn cairo_stroke(c: Raw);
    fn cairo_set_line_cap(c: Raw, cap: i32);
    fn cairo_set_line_join(c: Raw, join: i32);
    fn cairo_set_line_width(c: Raw, width: f64);
    fn cairo_select_font_face(c: Raw, name: *const c_char, slant: i32, weight: i32);
    fn cairo_set_font_size(c: Raw, size: f64);
    fn cairo_show_text(c: Raw, text: *const c_char);
    fn cairo_text_extents(c: Raw, text: *const c_char, ext: *mut f64);
}
pub struct Image {
    surface: Raw,
    pub w: i32,
    pub h: i32,
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe { cairo_surface_destroy(self.surface) }
    }
}
impl Image {
    fn check(surface: Raw) -> Result<Self> {
        unsafe {
            let image = Self {
                surface,
                w: cairo_image_surface_get_width(surface),
                h: cairo_image_surface_get_height(surface),
            };
            ensure!(
                cairo_surface_status(surface) == 0
                    && image.w > 0
                    && image.h > 0
                    && cairo_image_surface_get_stride(surface) == image.w * 4,
                "图像大小或格式不受支持"
            );
            Ok(image)
        }
    }
    pub fn new(w: i32, h: i32) -> Result<Self> {
        ensure!(
            w > 0 && h > 0 && i64::from(w) * i64::from(h) <= 100_000_000,
            "图像尺寸异常 {w} × {h}"
        );
        Self::check(unsafe { cairo_image_surface_create(0, w, h) })
    }
    pub fn load(path: &Path) -> Result<Self> {
        let name = CString::new(path.as_os_str().as_bytes())?;
        Self::check(unsafe { cairo_image_surface_create_from_png(name.as_ptr()) })
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let name = CString::new(path.as_os_str().as_bytes())?;
        ensure!(
            unsafe { cairo_surface_write_to_png(self.surface, name.as_ptr()) } == 0,
            "PNG 写入失败"
        );
        Ok(())
    }
    pub fn pixels(&self) -> &[u8] {
        // All images have checked packed 32-bit rows, and no drawing can run
        // while a slice of the target is borrowed.
        unsafe {
            cairo_surface_flush(self.surface);
            std::slice::from_raw_parts(
                cairo_image_surface_get_data(self.surface),
                self.w as usize * self.h as usize * 4,
            )
        }
    }
    pub fn from_bytes(w: i32, h: i32, bytes: &[u8]) -> Result<Self> {
        let image = Self::new(w, h)?;
        ensure!(image.pixels().len() == bytes.len(), "像素数据长度错误");
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                cairo_image_surface_get_data(image.surface),
                bytes.len(),
            );
            cairo_surface_mark_dirty(image.surface);
        }
        Ok(image)
    }
    pub fn bounds(&self) -> Rect {
        rect(0., 0., self.w as f64, self.h as f64)
    }
    pub fn rgb(&self, p: Point) -> u32 {
        let x = (p.x as i32).clamp(0, self.w - 1);
        let y = (p.y as i32).clamp(0, self.h - 1);
        let i = ((y * self.w + x) * 4) as usize;
        let d = self.pixels();
        u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0])
    }
    pub fn canvas(&mut self) -> Canvas<'_> {
        Canvas(unsafe { cairo_create(self.surface) }, true, PhantomData)
    }
    pub fn crop(&self, r: Rect) -> Result<Self> {
        let mut out = Self::new(r.w as i32, r.h as i32)?;
        out.canvas().image(self, -r.x, -r.y, 1., 1.);
        Ok(out)
    }
}

pub struct Canvas<'a>(Raw, bool, PhantomData<&'a mut Image>);
impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        if self.1 {
            unsafe { cairo_destroy(self.0) }
        }
    }
}
impl Canvas<'_> {
    pub unsafe fn borrowed(context: Raw) -> Self {
        Self(context, false, PhantomData)
    }
    pub fn save(&self) {
        unsafe { cairo_save(self.0) }
    }
    pub fn restore(&self) {
        unsafe { cairo_restore(self.0) }
    }
    pub fn translate(&self, x: f64, y: f64) {
        unsafe { cairo_translate(self.0, x, y) }
    }
    pub fn scale(&self, x: f64, y: f64) {
        unsafe { cairo_scale(self.0, x, y) }
    }
    pub fn color(&self, rgb: u32, a: f64) {
        let channel = |n: u32| ((rgb >> n) & 255) as f64 / 255.;
        unsafe { cairo_set_source_rgba(self.0, channel(16), channel(8), channel(0), a) }
    }
    pub unsafe fn surface(&self, s: Raw, x: f64, y: f64, nearest: bool) {
        self.save();
        unsafe {
            cairo_set_source_surface(self.0, s, x, y);
            if nearest {
                cairo_pattern_set_filter(cairo_get_source(self.0), 3)
            }
            cairo_paint(self.0);
        }
        self.restore();
    }
    pub fn image(&self, img: &Image, x: f64, y: f64, sx: f64, sy: f64) {
        self.save();
        self.translate(x, y);
        self.scale(sx, sy);
        unsafe { self.surface(img.surface, 0., 0., sx >= 3.) }
        self.restore();
    }
    pub fn clip(&self, r: Rect) {
        unsafe {
            cairo_rectangle(self.0, r.x, r.y, r.w, r.h);
            cairo_clip(self.0)
        }
    }
    pub fn fill(&self) {
        unsafe { cairo_fill(self.0) }
    }
    pub fn stroke(&self, w: f64) {
        unsafe {
            cairo_set_line_width(self.0, w);
            cairo_set_line_cap(self.0, 1);
            cairo_set_line_join(self.0, 1);
            cairo_stroke(self.0)
        }
    }
    pub fn path(&self, points: &[Point]) {
        unsafe {
            if let Some(p) = points.first() {
                cairo_move_to(self.0, p.x, p.y);
            }
            for p in points.iter().skip(1) {
                cairo_line_to(self.0, p.x, p.y)
            }
        }
    }
    pub fn line(&self, points: &[Point], w: f64) {
        self.path(points);
        self.stroke(w)
    }
    pub fn ellipse(&self, r: Rect) {
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        self.save();
        self.translate(r.mid().x, r.mid().y);
        self.scale(r.w / 2., r.h / 2.);
        unsafe { cairo_arc(self.0, 0., 0., 1., 0., std::f64::consts::TAU) }
        self.restore();
    }
    pub fn circle(&self, p: Point, r: f64) {
        unsafe {
            cairo_arc(self.0, p.x, p.y, r, 0., std::f64::consts::TAU);
            cairo_fill(self.0)
        }
    }
    pub fn rounded(&self, b: Rect, r: f64) {
        if r <= 0. {
            unsafe { cairo_rectangle(self.0, b.x, b.y, b.w, b.h) }
            return;
        }
        let quarter = std::f64::consts::FRAC_PI_2;
        let r = r.min(b.w / 2.).min(b.h / 2.);
        for (i, (x, y)) in [
            (b.right() - r, b.bottom() - r),
            (b.x + r, b.bottom() - r),
            (b.x + r, b.y + r),
            (b.right() - r, b.y + r),
        ]
        .into_iter()
        .enumerate()
        {
            unsafe {
                cairo_arc(
                    self.0,
                    x,
                    y,
                    r,
                    i as f64 * quarter,
                    (i + 1) as f64 * quarter,
                )
            }
        }
        unsafe { cairo_close_path(self.0) }
    }
    pub fn block(&self, b: Rect, r: f64, col: u32, a: f64) {
        if b.w > 0. && b.h > 0. {
            self.color(col, a);
            self.rounded(b, r);
            self.fill()
        }
    }
    pub fn text(&self, p: Point, label: &str, size: f64, col: u32, center: bool) {
        let Ok(s) = CString::new(label) else { return };
        self.color(col, 1.);
        unsafe {
            cairo_select_font_face(self.0, c"Noto Sans CJK SC".as_ptr(), 0, 0);
            cairo_set_font_size(self.0, size);
            let mut ext = [0.; 6];
            cairo_text_extents(self.0, s.as_ptr(), ext.as_mut_ptr());
            let x = if center { p.x - ext[4] / 2. } else { p.x };
            cairo_move_to(self.0, x.round(), (p.y + size * 0.36).round());
            cairo_show_text(self.0, s.as_ptr());
            // show_text leaves a current point. A subsequent arc would join it.
            cairo_new_path(self.0);
        }
    }
}
