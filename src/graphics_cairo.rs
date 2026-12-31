use super::*;
use anyhow::{Context, Result, ensure};
use cairo::{
    Context as CairoContext, Filter, FontSlant, FontWeight, Format, ImageSurface, LineCap,
    LineJoin, Operator,
};
use std::{fs::File, marker::PhantomData, path::Path};

/// A Cairo image with a stable backing allocation.
///
/// `cairo-rs` owns the surface and all Cairo calls go through its typed API.
/// The backing `Vec` stays in a boxed allocation so the surface can safely use
/// it without a self-referential Rust object. Drawing is serialized by the
/// mutable `Image` borrow used to create a `Canvas`.
pub struct Image {
    surface: ImageSurface,
    data: Box<Vec<u8>>,
    pub w: i32,
    pub h: i32,
}

impl Image {
    fn validate_dimensions(w: i32, h: i32) -> Result<usize> {
        ensure!(
            w > 0 && h > 0 && i64::from(w) * i64::from(h) <= 100_000_000,
            "图像尺寸异常 {w} × {h}"
        );
        usize::try_from(w)
            .ok()
            .and_then(|width| {
                usize::try_from(h)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(4))
            .context("图像缓冲区大小溢出")
    }

    fn from_data(mut data: Box<Vec<u8>>, w: i32, h: i32) -> Result<Self> {
        let expected = Self::validate_dimensions(w, h)?;
        ensure!(data.len() == expected, "像素数据长度错误");
        let stride = w.checked_mul(4).context("图像行跨度溢出")?;
        let surface = unsafe {
            ImageSurface::create_for_data_unsafe(data.as_mut_ptr(), Format::ARgb32, w, h, stride)
        }
        .context("无法创建 Cairo 图像表面")?;
        ensure!(surface.stride() == stride, "Cairo 图像行跨度不受支持");
        Ok(Self {
            surface,
            data,
            w,
            h,
        })
    }

    fn check_dimensions(w: i32, h: i32) -> Result<()> {
        Self::validate_dimensions(w, h).map(|_| ())
    }

    pub fn new(w: i32, h: i32) -> Result<Self> {
        let len = Self::validate_dimensions(w, h)?;
        Self::from_data(Box::new(vec![0; len]), w, h)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut file =
            File::open(path).with_context(|| format!("无法打开 PNG {}", path.display()))?;
        let source = ImageSurface::create_from_png(&mut file)
            .with_context(|| format!("无法读取 PNG {}", path.display()))?;
        let w = source.width();
        let h = source.height();
        Self::check_dimensions(w, h)?;
        let mut image = Self::new(w, h)?;
        let source_stride = usize::try_from(source.stride()).context("PNG 行跨度无效")?;
        let destination_stride = usize::try_from(w.checked_mul(4).context("PNG 行跨度溢出")?)
            .context("PNG 行跨度无效")?;
        source
            .with_data(|bytes| {
                for (source_row, destination_row) in bytes
                    .chunks_exact(source_stride)
                    .zip(image.data.chunks_exact_mut(destination_stride))
                    .take(h as usize)
                {
                    destination_row.copy_from_slice(&source_row[..destination_stride]);
                }
            })
            .context("无法读取 Cairo PNG 像素")?;
        image.surface.mark_dirty();
        Ok(image)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut file =
            File::create(path).with_context(|| format!("无法创建 PNG {}", path.display()))?;
        self.surface
            .write_to_png(&mut file)
            .with_context(|| format!("无法写入 PNG {}", path.display()))?;
        Ok(())
    }

    pub fn pixels(&self) -> &[u8] {
        self.surface.flush();
        &self.data
    }

    pub fn from_bytes(w: i32, h: i32, bytes: &[u8]) -> Result<Self> {
        let expected = Self::validate_dimensions(w, h)?;
        ensure!(bytes.len() == expected, "像素数据长度错误");
        let mut data = Box::new(vec![0; expected]);
        data.copy_from_slice(bytes);
        Self::from_data(data, w, h)
    }

    /// Convert the platform contract's RGBA pixels to Cairo's native
    /// premultiplied BGRA layout. Capture providers and PNG codecs expose
    /// RGBA, while the editor surface stores BGRA on little-endian Linux.
    pub fn from_rgba(w: i32, h: i32, bytes: &[u8]) -> Result<Self> {
        let expected = Self::validate_dimensions(w, h)?;
        ensure!(bytes.len() == expected, "像素数据长度错误");
        let mut data = Box::new(vec![0; expected]);
        for (destination, source) in data.chunks_exact_mut(4).zip(bytes.chunks_exact(4)) {
            destination[0] = source[2];
            destination[1] = source[1];
            destination[2] = source[0];
            destination[3] = source[3];
        }
        Self::from_data(data, w, h)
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
        Canvas {
            context: CairoContext::new(&self.surface).expect("valid Cairo image surface"),
            _image: PhantomData,
        }
    }

    pub fn crop(&self, r: Rect) -> Result<Self> {
        let mut out = Self::new(r.w as i32, r.h as i32)?;
        out.canvas().image(self, -r.x, -r.y, 1., 1.);
        Ok(out)
    }
}

pub struct Canvas<'a> {
    context: CairoContext,
    _image: PhantomData<&'a mut Image>,
}

impl Canvas<'_> {
    pub fn from_cairo_context(context: &cairo::Context) -> Self {
        Self {
            context: context.clone(),
            _image: PhantomData,
        }
    }

    pub fn save(&self) {
        let _ = self.context.save();
    }

    pub fn restore(&self) {
        let _ = self.context.restore();
    }

    pub fn translate(&self, x: f64, y: f64) {
        self.context.translate(x, y);
    }

    pub fn scale(&self, x: f64, y: f64) {
        self.context.scale(x, y);
    }

    pub fn color(&self, rgb: u32, a: f64) {
        let channel = |n: u32| ((rgb >> n) & 255) as f64 / 255.;
        self.context
            .set_source_rgba(channel(16), channel(8), channel(0), a);
    }

    fn surface(&self, surface: &ImageSurface, x: f64, y: f64, nearest: bool) {
        let _ = self.context.set_source_surface(surface, x, y);
        if nearest {
            self.context.source().set_filter(Filter::Nearest);
        }
        let _ = self.context.paint();
    }

    pub fn image(&self, img: &Image, x: f64, y: f64, sx: f64, sy: f64) {
        self.save();
        self.translate(x, y);
        self.scale(sx, sy);
        self.surface(&img.surface, 0., 0., sx >= 3.);
        self.restore();
    }

    pub fn clip(&self, r: Rect) {
        self.context.rectangle(r.x, r.y, r.w, r.h);
        self.context.clip();
    }

    pub fn clear(&self, r: Rect) {
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        self.save();
        self.context.set_operator(Operator::Clear);
        self.context.rectangle(r.x, r.y, r.w, r.h);
        let _ = self.context.fill();
        self.restore();
    }

    pub fn fill(&self) {
        let _ = self.context.fill();
    }

    pub fn stroke(&self, w: f64) {
        self.context.set_line_width(w);
        self.context.set_line_cap(LineCap::Round);
        self.context.set_line_join(LineJoin::Round);
        let _ = self.context.stroke();
    }

    pub fn path(&self, points: &[Point]) {
        if let Some(p) = points.first() {
            self.context.move_to(p.x, p.y);
        }
        for p in points.iter().skip(1) {
            self.context.line_to(p.x, p.y);
        }
    }

    pub fn line(&self, points: &[Point], w: f64) {
        self.path(points);
        self.stroke(w);
    }

    pub fn ellipse(&self, r: Rect) {
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        self.save();
        self.translate(r.mid().x, r.mid().y);
        self.scale(r.w / 2., r.h / 2.);
        self.context.arc(0., 0., 1., 0., std::f64::consts::TAU);
        self.restore();
    }

    pub fn circle(&self, p: Point, r: f64) {
        self.context.arc(p.x, p.y, r, 0., std::f64::consts::TAU);
        let _ = self.context.fill();
    }

    pub fn rounded(&self, b: Rect, r: f64) {
        if r <= 0. {
            self.context.rectangle(b.x, b.y, b.w, b.h);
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
            self.context
                .arc(x, y, r, i as f64 * quarter, (i + 1) as f64 * quarter);
        }
        self.context.close_path();
    }

    pub fn block(&self, b: Rect, r: f64, col: u32, a: f64) {
        if b.w > 0. && b.h > 0. {
            self.color(col, a);
            self.rounded(b, r);
            self.fill();
        }
    }

    pub fn text(&self, p: Point, label: &str, size: f64, col: u32, center: bool) {
        self.color(col, 1.);
        self.context
            .select_font_face("Noto Sans CJK SC", FontSlant::Normal, FontWeight::Normal);
        self.context.set_font_size(size);
        let Ok(ext) = self.context.text_extents(label) else {
            return;
        };
        let x = if center {
            p.x - ext.x_advance() / 2.
        } else {
            p.x
        };
        self.context.move_to(x.round(), (p.y + size * 0.36).round());
        let _ = self.context.show_text(label);
        // show_text leaves a current point. A subsequent arc would join it.
        self.context.new_path();
    }
}
