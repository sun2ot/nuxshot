use super::{Point, Rect, rect};
use crate::platform::core::PixelBuffer;
use anyhow::{Result, ensure};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{Win32::Graphics::GdiPlus::*, core::w};

pub struct Image {
    pub w: i32,
    pub h: i32,
    pub(crate) data: Vec<u8>,
}

fn swap_channels(data: &mut [u8]) {
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

impl Image {
    pub fn new(width: i32, height: i32) -> Result<Self> {
        ensure!(
            width > 0 && height > 0 && i64::from(width) * i64::from(height) <= 100_000_000,
            "图片尺寸无效"
        );
        Self::from_data(width, height, vec![0; (width * height * 4) as usize])
    }
    pub fn from_data(width: i32, height: i32, data: Vec<u8>) -> Result<Self> {
        static STARTED: OnceLock<bool> = OnceLock::new();
        ensure!(
            *STARTED.get_or_init(|| unsafe {
                let mut token = 0;
                let input = GdiplusStartupInput {
                    GdiplusVersion: 1,
                    ..Default::default()
                };
                GdiplusStartup(&mut token, &input, null_mut()) == Ok
            }),
            "无法初始化 GDI+"
        );
        ensure!(
            width > 0
                && height > 0
                && i64::from(width) * i64::from(height) <= 100_000_000
                && data.len() == (width * height * 4) as usize,
            "图片数据无效"
        );
        Result::Ok(Self {
            w: width,
            h: height,
            data,
        })
    }
    pub fn from_bytes(width: i32, height: i32, data: &[u8]) -> Result<Self> {
        Self::from_data(width, height, data.to_vec())
    }
    pub fn from_rgba(mut pixels: PixelBuffer) -> Result<Self> {
        swap_channels(&mut pixels.rgba);
        let width = pixels.width as i32;
        let height = pixels.height as i32;
        let rgba = std::mem::take(&mut pixels.rgba);
        Self::from_data(width, height, rgba)
    }
    pub fn rgba(&self) -> PixelBuffer {
        let mut rgba = self.data.clone();
        swap_channels(&mut rgba);
        PixelBuffer::new(self.w as u32, self.h as u32, rgba)
            .expect("drawing buffer dimensions must fit PixelBuffer")
    }
    pub fn pixels(&self) -> &[u8] {
        &self.data
    }
    pub fn bounds(&self) -> Rect {
        rect(0., 0., self.w as f64, self.h as f64)
    }
    pub fn rgb(&self, point: Point) -> u32 {
        let col = (point.x as i32).clamp(0, self.w - 1);
        let row = (point.y as i32).clamp(0, self.h - 1);
        let start = ((row * self.w + col) * 4) as usize;
        u32::from_le_bytes(self.data[start..start + 4].try_into().unwrap()) & 0xffffff
    }
    pub fn crop(&self, area: Rect) -> Result<Self> {
        let mut out = Self::new(area.w as i32, area.h as i32)?;
        let left = area.x as i32;
        let top = area.y as i32;
        ensure!(
            left >= 0 && top >= 0 && left <= self.w - out.w && top <= self.h - out.h,
            "选区超出图像"
        );
        for (row, dest) in out.data.chunks_exact_mut(out.w as usize * 4).enumerate() {
            let start = ((top as usize + row) * self.w as usize + left as usize) * 4;
            dest.copy_from_slice(&self.data[start..start + dest.len()]);
        }
        Result::Ok(out)
    }
    fn bitmap(width: i32, height: i32, pixels: *const u8) -> *mut GpImage {
        let mut bitmap = null_mut();
        unsafe {
            GdipCreateBitmapFromScan0(width, height, width * 4, 0x26200a, pixels, &mut bitmap);
        }
        bitmap.cast()
    }
    pub fn canvas(&mut self) -> Canvas<'_> {
        let bitmap = Self::bitmap(self.w, self.h, self.data.as_mut_ptr());
        let mut graphics = null_mut();
        let mut path = null_mut();
        unsafe {
            GdipGetImageGraphicsContext(bitmap, &mut graphics);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
            GdipCreatePath(FillModeAlternate, &mut path);
        }
        Canvas {
            bitmap,
            graphics,
            path,
            color: Cell::new(0xff000000),
            states: RefCell::default(),
            image: PhantomData,
        }
    }
}

pub struct Canvas<'a> {
    bitmap: *mut GpImage,
    graphics: *mut GpGraphics,
    path: *mut GpPath,
    states: RefCell<Vec<(u32, u32)>>,
    color: Cell<u32>,
    image: PhantomData<&'a mut Image>,
}

impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePath(self.path);
            GdipDeleteGraphics(self.graphics);
            GdipDisposeImage(self.bitmap);
        }
    }
}

impl Canvas<'_> {
    pub fn save(&self) {
        let mut state = 0;
        unsafe {
            GdipSaveGraphics(self.graphics, &mut state);
        }
        self.states.borrow_mut().push((state, self.color.get()));
    }
    pub fn restore(&self) {
        if let Some((state, color)) = self.states.borrow_mut().pop() {
            unsafe {
                GdipRestoreGraphics(self.graphics, state);
            }
            self.color.set(color);
        }
    }
    pub fn translate(&self, left: f64, top: f64) {
        unsafe {
            GdipTranslateWorldTransform(self.graphics, left as f32, top as f32, MatrixOrderPrepend);
        }
    }
    pub fn scale(&self, horizontal: f64, vertical: f64) {
        unsafe {
            GdipScaleWorldTransform(
                self.graphics,
                horizontal as f32,
                vertical as f32,
                MatrixOrderPrepend,
            );
        }
    }
    pub fn color(&self, rgb: u32, alpha: f64) {
        self.color
            .set(rgb | (((alpha * 255.).round() as u32) << 24));
    }
    pub fn clip(&self, area: Rect) {
        unsafe {
            GdipSetClipRect(
                self.graphics,
                area.x as f32,
                area.y as f32,
                area.w as f32,
                area.h as f32,
                CombineModeIntersect,
            );
        }
    }
    pub fn image(&self, image: &Image, left: f64, top: f64, horizontal: f64, vertical: f64) {
        self.save();
        unsafe {
            let bitmap = Image::bitmap(image.w, image.h, image.data.as_ptr());
            GdipSetInterpolationMode(self.graphics, InterpolationModeNearestNeighbor);
            GdipSetPixelOffsetMode(self.graphics, PixelOffsetModeHalf);
            GdipDrawImageRectRect(
                self.graphics,
                bitmap,
                left as f32,
                top as f32,
                (image.w as f64 * horizontal) as f32,
                (image.h as f64 * vertical) as f32,
                0.,
                0.,
                image.w as f32,
                image.h as f32,
                UnitPixel,
                null(),
                0,
                null_mut(),
            );
            GdipDisposeImage(bitmap);
        }
        self.restore();
    }
    pub fn path(&self, points: &[Point]) {
        let vertices: Vec<_> = points
            .iter()
            .map(|point| PointF {
                X: point.x as f32,
                Y: point.y as f32,
            })
            .collect();
        unsafe {
            GdipAddPathLine2(self.path, vertices.as_ptr(), vertices.len() as i32);
        }
    }
    pub fn stroke(&self, width: f64) {
        unsafe {
            let mut pen = null_mut();
            GdipCreatePen1(self.color.get(), width as f32, UnitWorld, &mut pen);
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawPath(self.graphics, pen, self.path);
            GdipDeletePen(pen);
            GdipResetPath(self.path);
        }
    }
    pub fn fill(&self) {
        unsafe {
            let mut brush = null_mut();
            GdipCreateSolidFill(self.color.get(), &mut brush);
            GdipFillPath(self.graphics, brush.cast(), self.path);
            GdipDeleteBrush(brush.cast());
            GdipResetPath(self.path);
        }
    }
    pub fn line(&self, points: &[Point], width: f64) {
        self.path(points);
        self.stroke(width);
    }
    pub fn ellipse(&self, area: Rect) {
        unsafe {
            GdipAddPathEllipse(
                self.path,
                area.x as f32,
                area.y as f32,
                area.w as f32,
                area.h as f32,
            );
        }
    }
    pub fn circle(&self, center: Point, radius: f64) {
        self.ellipse(rect(
            center.x - radius,
            center.y - radius,
            radius * 2.,
            radius * 2.,
        ));
        self.fill();
    }
    pub fn rounded(&self, area: Rect, radius: f64) {
        let diameter = (radius * 2.).min(area.w).min(area.h);
        unsafe {
            if diameter <= 0. {
                GdipAddPathRectangle(
                    self.path,
                    area.x as f32,
                    area.y as f32,
                    area.w as f32,
                    area.h as f32,
                );
            } else {
                let right = area.right() - diameter;
                let bottom = area.bottom() - diameter;
                for (left, top, angle) in [
                    (area.x, area.y, 180.),
                    (right, area.y, 270.),
                    (right, bottom, 0.),
                    (area.x, bottom, 90.),
                ] {
                    GdipAddPathArc(
                        self.path,
                        left as f32,
                        top as f32,
                        diameter as f32,
                        diameter as f32,
                        angle,
                        90.,
                    );
                }
                GdipClosePathFigure(self.path);
            }
        }
    }
    pub fn block(&self, area: Rect, radius: f64, color: u32, alpha: f64) {
        if area.w > 0. && area.h > 0. {
            self.color(color, alpha);
            self.rounded(area, radius);
            self.fill();
        }
    }
    pub fn text(&self, at: Point, label: &str, size: f64, color: u32, center: bool) {
        let label: Vec<_> = label.encode_utf16().collect();
        let bounds = RectF {
            X: at.x as f32,
            Y: at.y as f32,
            Width: 0.,
            Height: 0.,
        };
        unsafe {
            let mut brush = null_mut();
            let mut font = null_mut();
            // Font-family and string-format construction is surprisingly
            // expensive on the first editor frame. Keep the immutable GDI+
            // objects alive for this process so moving the pointer does not
            // rebuild them for every toolbar label.
            static FAMILY: OnceLock<usize> = OnceLock::new();
            static FORMATS: OnceLock<[usize; 2]> = OnceLock::new();
            let family = *FAMILY.get_or_init(|| {
                let mut family = null_mut();
                if GdipCreateFontFamilyFromName(w!("Microsoft YaHei UI"), null_mut(), &mut family)
                    != Ok
                {
                    GdipGetGenericFontFamilySansSerif(&mut family);
                }
                family as usize
            }) as *mut GpFontFamily;
            let formats = FORMATS.get_or_init(|| {
                let mut formats = [0usize; 2];
                for (index, format) in formats.iter_mut().enumerate() {
                    let mut value = null_mut();
                    GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut value);
                    GdipSetStringFormatLineAlign(value, StringAlignmentCenter);
                    if index == 1 {
                        GdipSetStringFormatAlign(value, StringAlignmentCenter);
                    }
                    *format = value as usize;
                }
                formats
            });
            let format = formats[center as usize] as *mut GpStringFormat;
            GdipCreateFont(family, size as f32, 0, UnitPixel, &mut font);
            GdipCreateSolidFill(color | 0xff000000, &mut brush);
            GdipDrawString(
                self.graphics,
                label.as_ptr(),
                label.len() as i32,
                font,
                &bounds,
                format,
                brush.cast(),
            );
            GdipDeleteBrush(brush.cast());
            GdipDeleteFont(font);
        }
    }
}
