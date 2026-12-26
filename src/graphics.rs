#[cfg(target_os = "linux")]
#[path = "graphics_cairo.rs"]
mod render;
#[cfg(windows)]
#[path = "win/drawing.rs"]
mod render;
pub use render::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
pub fn pt(x: f64, y: f64) -> Point {
    Point { x, y }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn between(a: Point, b: Point) -> Self {
        rect(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }
    pub fn right(self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(self) -> f64 {
        self.y + self.h
    }
    pub fn mid(self) -> Point {
        pt(self.x + self.w / 2., self.y + self.h / 2.)
    }
    pub fn has(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn inset(self, n: f64) -> Self {
        rect(self.x + n, self.y + n, self.w - 2. * n, self.h - 2. * n)
    }
    pub fn constrain(self, p: Point) -> Point {
        pt(
            p.x.clamp(self.x, self.right()),
            p.y.clamp(self.y, self.bottom()),
        )
    }
    pub fn shift(self, dx: f64, dy: f64, bounds: Rect) -> Self {
        rect(
            (self.x + dx).clamp(0., (bounds.w - self.w).max(0.)),
            (self.y + dy).clamp(0., (bounds.h - self.h).max(0.)),
            self.w,
            self.h,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    #[test]
    fn rounded_annotation_does_not_connect_to_previous_text() -> Result<()> {
        let mut image = Image::new(300, 100)?;
        {
            let c = image.canvas();
            c.text(pt(10., 50.), "A", 16., 0xffffff, false);
            c.block(rect(210., 20., 70., 60.), 8., 0x22ddaa, 1.);
        }
        assert_eq!(image.rgb(pt(125., 50.)), 0);
        assert_eq!(image.rgb(pt(245., 50.)), 0x22ddaa);
        Ok(())
    }
}
