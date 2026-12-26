use crate::{graphics::*, panel};
use anyhow::Result;

pub const INKS: [u32; 7] = [
    0xff525d, 0xffb832, 0x1bd79a, 0x3994ff, 0xa97aff, 0xfafafa, 0x121826,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Move,
    Box,
    Oval,
    Arrow,
    Pen,
    Marker,
    Number,
    Text,
    Mosaic,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Tool(Tool),
    Ink(usize),
    Size(i32),
    Undo,
    Redo,
    Copy,
    Save,
    Pin,
    Ocr,
    Qr,
    Scroll,
    Cancel,
    Color,
    Type(Point),
}
#[derive(Clone)]
struct Mark {
    tool: Tool,
    start: Point,
    end: Point,
    points: Vec<Point>,
    text: String,
    color: u32,
    width: f64,
}
impl Mark {
    fn draw(&self, c: &Canvas, editor: &Editor) {
        use Tool::*;
        let (a, b) = (self.start, self.end);
        let area = Rect::between(a, b);
        let w = self.width;
        c.color(self.color, 1.);
        match self.tool {
            Move => (),
            Box => {
                c.rounded(area, 1.);
                c.stroke(w)
            }
            Oval => {
                c.ellipse(area);
                c.stroke(w)
            }
            Arrow => {
                let angle = (b.y - a.y).atan2(b.x - a.x);
                let length = (b.y - a.y).hypot(b.x - a.x);
                let head = (w * 4. + 5.).min(length * 0.6);
                let at = |back: f64, side: f64| {
                    pt(
                        b.x - back * angle.cos() - side * angle.sin(),
                        b.y - back * angle.sin() + side * angle.cos(),
                    )
                };
                c.path(&[
                    a,
                    at(head * 0.75, w * 0.8),
                    at(head, head * 0.43),
                    b,
                    at(head, -head * 0.43),
                    at(head * 0.75, -w * 0.8),
                ]);
                c.fill();
            }
            Pen | Marker => {
                let width = if self.tool == Marker {
                    c.color(self.color, 0.4);
                    w * 5. + 4.
                } else {
                    w
                };
                if self.points.len() == 1 {
                    c.circle(a, width / 2.)
                } else {
                    c.line(&self.points, width)
                }
            }
            Number => {
                let radius = 10. + w;
                c.circle(a, radius);
                let fg = if matches!(self.color, 0xfafafa | 0xffb832 | 0x1bd79a) {
                    0x101824
                } else {
                    0xffffff
                };
                c.text(a, &self.text, radius * 1.1, fg, true);
            }
            Text => {
                for (i, line) in self.text.lines().enumerate() {
                    let size = 12. + w * 3.;
                    c.text(
                        pt(a.x, a.y + size * i as f64 * 1.25),
                        line,
                        size,
                        self.color,
                        false,
                    )
                }
            }
            Mosaic => {
                // Average entire blocks so no source pixel survives at the centre.
                let r = editor.pixels(area);
                let block = (w * 3. + 4.) as usize;
                let data = editor.image.pixels();
                c.save();
                c.scale(1. / editor.sx, 1. / editor.sy);
                for y in (r.y as usize..r.bottom() as usize).step_by(block) {
                    for x in (r.x as usize..r.right() as usize).step_by(block) {
                        let x2 = (x + block).min(r.right() as usize);
                        let y2 = (y + block).min(r.bottom() as usize);
                        let mut sum = [0u32; 3];
                        for row in y..y2 {
                            let base = row * editor.image.w as usize;
                            for px in data[(base + x) * 4..(base + x2) * 4].as_chunks::<4>().0 {
                                for k in 0..3 {
                                    sum[k] += px[k] as u32
                                }
                            }
                        }
                        let n = ((x2 - x) * (y2 - y)) as u32;
                        let rgb = (sum[2] / n) << 16 | (sum[1] / n) << 8 | (sum[0] / n);
                        c.block(
                            rect(x as f64, y as f64, (x2 - x) as f64, (y2 - y) as f64),
                            0.,
                            rgb,
                            1.,
                        );
                    }
                }
                c.restore();
            }
        }
    }
}

enum Drag {
    Select(Point),
    Move(Point, Rect),
    Resize(Point, usize, Rect),
    Draw(Mark),
}
pub struct Editor {
    pub image: Image,
    pub bounds: Rect,
    pub viewport: Rect,
    pub selection: Option<Rect>,
    pub cursor: Point,
    pub tool: Tool,
    pub ink: usize,
    pub weight: i32,
    pub sx: f64,
    pub sy: f64,
    marks: Vec<Mark>,
    redo: Vec<Mark>,
    drag: Option<Drag>,
}
impl Editor {
    pub fn new(image: Image, width: f64, height: f64) -> Self {
        Self {
            bounds: rect(0., 0., width, height),
            viewport: rect(0., 0., width, height),
            sx: image.w as f64 / width,
            sy: image.h as f64 / height,
            image,
            selection: None,
            cursor: pt(-1., -1.),
            tool: Tool::Move,
            ink: crate::preferences::current().ink,
            weight: crate::preferences::current().weight,
            marks: vec![],
            redo: vec![],
            drag: None,
        }
    }
    pub fn pixels(&self, r: Rect) -> Rect {
        let to_px = |x: f64, y: f64| {
            self.image
                .bounds()
                .constrain(pt((x * self.sx).round(), (y * self.sy).round()))
        };
        Rect::between(to_px(r.x, r.y), to_px(r.right(), r.bottom()))
    }
    pub fn color(&self) -> String {
        format!(
            "#{:06X}",
            self.image
                .rgb(pt(self.cursor.x * self.sx, self.cursor.y * self.sy))
        )
    }
    pub fn export(&self) -> Result<Image> {
        let r = self.pixels(self.selection.unwrap_or(self.bounds));
        let mut out = self.image.crop(r)?;
        {
            let c = out.canvas();
            c.translate(-r.x, -r.y);
            c.scale(self.sx, self.sy);
            self.draw_marks(&c);
        }
        Ok(out)
    }
    pub fn draw_marks(&self, c: &Canvas) {
        for m in &self.marks {
            m.draw(c, self)
        }
        if let Some(Drag::Draw(m)) = &self.drag {
            m.draw(c, self)
        }
    }
    pub fn selecting(&self) -> bool {
        matches!(self.drag, Some(Drag::Select(_) | Drag::Resize(..)))
    }
    pub fn idle(&self) -> bool {
        self.drag.is_none()
    }
    pub fn can_undo(&self) -> bool {
        !self.marks.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    fn mark(&self, p: Point) -> Mark {
        Mark {
            tool: self.tool,
            start: p,
            end: p,
            points: vec![p],
            text: String::new(),
            color: INKS[self.ink],
            width: self.weight as f64,
        }
    }
    fn push(&mut self, mark: Mark) {
        self.marks.push(mark);
        self.redo.clear()
    }
    pub fn text(&mut self, p: Point, value: String) {
        if value.trim().is_empty() {
            return;
        }
        let mut mark = self.mark(p);
        mark.tool = Tool::Text;
        mark.text = value;
        self.push(mark);
    }
    pub fn press(&mut self, p: Point, double: bool) -> Option<Action> {
        self.cursor = p;
        if let Some(r) = self.selection {
            if let Some(action) = panel::hit(self, p) {
                return Some(action);
            }
            for (i, handle) in handles(r).iter().enumerate() {
                if (p.x - handle.x).abs() < 6. && (p.y - handle.y).abs() < 6. {
                    self.drag = Some(Drag::Resize(handles(r)[(i + 4) % 8], i, r));
                    return None;
                }
            }
            if r.has(p) {
                match self.tool {
                    Tool::Move if double => return Some(Action::Copy),
                    Tool::Move => self.drag = Some(Drag::Move(p, r)),
                    Tool::Text => return Some(Action::Type(p)),
                    Tool::Number => {
                        let mut mark = self.mark(p);
                        mark.text = (self.marks.iter().filter(|m| m.tool == Tool::Number).count()
                            + 1)
                        .to_string();
                        self.push(mark);
                    }
                    _ => self.drag = Some(Drag::Draw(self.mark(p))),
                }
                return None;
            }
        }
        if !self.bounds.has(p) {
            return None;
        }
        self.reset();
        self.drag = Some(Drag::Select(p));
        None
    }
    pub fn motion(&mut self, p: Point) {
        self.cursor = self.viewport.constrain(p);
        let p = self.bounds.constrain(p);
        match &mut self.drag {
            None => (),
            Some(Drag::Select(origin)) => self.selection = Some(Rect::between(*origin, p)),
            Some(Drag::Move(origin, r)) => {
                self.selection = Some(r.shift(p.x - origin.x, p.y - origin.y, self.bounds))
            }
            Some(Drag::Resize(fixed, i, r)) => {
                let mut b = Rect::between(*fixed, p);
                if matches!(*i, 1 | 5) {
                    b.x = r.x;
                    b.w = r.w
                }
                if matches!(*i, 3 | 7) {
                    b.y = r.y;
                    b.h = r.h
                }
                if b.w >= 2. && b.h >= 2. {
                    self.selection = Some(b)
                }
            }
            Some(Drag::Draw(m)) => {
                m.end = self.selection.unwrap_or(self.bounds).constrain(p);
                if matches!(m.tool, Tool::Pen | Tool::Marker) && m.points.last() != Some(&m.end) {
                    m.points.push(m.end)
                }
            }
        }
    }
    pub fn release(&mut self, p: Point) {
        self.motion(p);
        match self.drag.take() {
            Some(Drag::Draw(mark)) => self.push(mark),
            Some(Drag::Select(_)) if self.selection.is_some_and(|r| r.w < 2. || r.h < 2.) => {
                self.selection = crate::preferences::current().snap.then(|| self.snap(p));
            }
            _ => (),
        }
    }
    // Find a continuous boundary on each side using parallel probes. Sparse
    // glyph edges and thin dividers that don't cross the probes are ignored.
    fn snap(&self, p: Point) -> Rect {
        let data = self.image.pixels();
        let w = self.image.w;
        let h = self.image.h;
        let x = (p.x * self.sx) as i32;
        let y = (p.y * self.sy) as i32;
        let offset = |x: i32, y: i32| ((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize;
        let edge = |vertical: bool, dir: i32| {
            let (start, other, limit) = if vertical { (x, y, w) } else { (y, x, h) };
            let mut pos = start + dir * 5;
            while pos > 0 && pos < limit {
                let mut votes = 0;
                for t in -5..=5 {
                    let along = other + t * 4;
                    let index = |v| {
                        if vertical {
                            offset(v, along)
                        } else {
                            offset(along, v)
                        }
                    };
                    let (a, b) = (index(pos - 1), index(pos));
                    if (0..3).any(|k| data[a + k].abs_diff(data[b + k]) > 20) {
                        votes += 1
                    }
                }
                if votes >= 8 {
                    break;
                }
                pos += dir;
            }
            pos.clamp(0, limit) as f64 / if vertical { self.sx } else { self.sy }
        };
        Rect::between(
            pt(edge(true, -1), edge(false, -1)),
            pt(edge(true, 1), edge(false, 1)),
        )
    }
    pub fn reset(&mut self) {
        self.selection = None;
        self.drag = None;
        self.marks.clear();
        self.redo.clear();
        self.tool = Tool::Move;
    }
    pub fn act(&mut self, action: Action) -> Option<Action> {
        match action {
            Action::Tool(t) => self.tool = if self.tool == t { Tool::Move } else { t },
            Action::Ink(i) => self.ink = i,
            Action::Size(d) => self.weight = (self.weight + d).clamp(1, 12),
            Action::Undo => {
                if let Some(m) = self.marks.pop() {
                    self.redo.push(m)
                }
            }
            Action::Redo => {
                if let Some(m) = self.redo.pop() {
                    self.marks.push(m)
                }
            }
            _ => return Some(action),
        }
        None
    }
    pub fn key(&mut self, key: u32, ctrl: bool, shift: bool) -> Option<Action> {
        use Action::*;
        if key == 0xff1b {
            return Some(Cancel);
        }
        if key == 0xff0d || key == 0xff8d {
            return Some(Copy);
        }
        if (0xff51..=0xff54).contains(&key) {
            let d = if shift { 10. } else { 1. };
            let (dx, dy) = match key {
                0xff51 => (-d, 0.),
                0xff52 => (0., -d),
                0xff53 => (d, 0.),
                _ => (0., d),
            };
            if let Some(mut r) = self.selection {
                if ctrl {
                    r.w = (r.w + dx / self.sx).clamp(1. / self.sx, self.bounds.w - r.x);
                    r.h = (r.h + dy / self.sy).clamp(1. / self.sy, self.bounds.h - r.y);
                    self.selection = Some(r)
                } else {
                    self.selection = Some(r.shift(dx / self.sx, dy / self.sy, self.bounds))
                }
            } else {
                self.cursor = self.bounds.constrain(pt(
                    self.cursor.x + dx / self.sx,
                    self.cursor.y + dy / self.sy,
                ))
            }
            return None;
        }
        let ch = char::from_u32(key)?.to_ascii_lowercase();
        if ctrl {
            return match ch {
                'a' => {
                    self.selection = Some(self.bounds);
                    None
                }
                'c' => Some(Copy),
                's' => Some(Save),
                'p' => Some(Pin),
                'z' if shift => Some(Redo),
                'z' => Some(Undo),
                'y' => Some(Redo),
                'o' => Some(Ocr),
                'l' => Some(Scroll),
                'q' => Some(Qr),
                _ => None,
            };
        }
        if ch == 'c' {
            return Some(Color);
        }
        self.selection?;
        match ch {
            'v' => Some(Tool(self::Tool::Move)),
            'r' => Some(Tool(self::Tool::Box)),
            'e' => Some(Tool(self::Tool::Oval)),
            'a' => Some(Tool(self::Tool::Arrow)),
            'b' => Some(Tool(self::Tool::Pen)),
            'h' => Some(Tool(self::Tool::Marker)),
            'n' => Some(Tool(self::Tool::Number)),
            't' => Some(Tool(self::Tool::Text)),
            'm' => Some(Tool(self::Tool::Mosaic)),
            '1'..='7' => Some(Ink((ch as u8 - b'1') as usize)),
            _ => None,
        }
    }
}
pub fn handles(r: Rect) -> [Point; 8] {
    let m = r.mid();
    [
        pt(r.x, r.y),
        pt(m.x, r.y),
        pt(r.right(), r.y),
        pt(r.right(), m.y),
        pt(r.right(), r.bottom()),
        pt(m.x, r.bottom()),
        pt(r.x, r.bottom()),
        pt(r.x, m.y),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_drag_fractional_scale_and_history() -> Result<()> {
        let mut editor = Editor::new(Image::new(1500, 900)?, 1000., 600.);
        editor.press(pt(550., 350.), false);
        editor.release(pt(100., 50.));
        editor.act(Action::Tool(Tool::Pen));
        editor.press(pt(150., 90.), false);
        editor.release(pt(400., 90.));
        let out = editor.export()?;
        assert_eq!((out.w, out.h), (675, 450));
        assert_eq!(out.rgb(pt(100., 60.)), INKS[0]);
        editor.act(Action::Undo);
        assert_eq!(editor.export()?.rgb(pt(100., 60.)), 0);
        editor.act(Action::Redo);
        assert_eq!(editor.export()?.rgb(pt(100., 60.)), INKS[0]);
        Ok(())
    }
}
