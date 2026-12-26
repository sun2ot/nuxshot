//! The overlay and exported bitmap use separate drawing paths. All toolbar
//! geometry is shared by painting, hover labels and pointer dispatch.
use crate::{
    editor::{Action, Editor, INKS, Tool, handles},
    graphics::*,
};
use Action::{Cancel, Copy, Ink, Ocr, Pin, Qr, Redo, Save, Scroll, Size, Undo};
const PAPER: u32 = 0xf1f6ff;
const MINT: u32 = 0x51eed1;
const DARK: u32 = 0x111a29;
pub const TOOLS: [(Action, &str); 18] = [
    (Action::Tool(Tool::Move), "移动选区   V"),
    (Action::Tool(Tool::Box), "矩形   R"),
    (Action::Tool(Tool::Oval), "椭圆   E"),
    (Action::Tool(Tool::Arrow), "箭头   A"),
    (Action::Tool(Tool::Pen), "画笔   B"),
    (Action::Tool(Tool::Marker), "荧光笔   H"),
    (Action::Tool(Tool::Number), "编号   N"),
    (Action::Tool(Tool::Text), "文字   T"),
    (Action::Tool(Tool::Mosaic), "马赛克   M"),
    (Undo, "撤销   Ctrl Z"),
    (Redo, "重做   Ctrl Y"),
    (Ocr, "提取文字   Ctrl O"),
    (Qr, "扫码   Ctrl Q"),
    (Scroll, "滚动长截图   Ctrl L"),
    (Pin, "贴到桌面   Ctrl P"),
    (Save, "保存   Ctrl S"),
    (Cancel, "取消   Esc"),
    (Copy, "复制   Enter"),
];

struct Panel {
    bar: Rect,
    cols: usize,
    style: Option<Rect>,
}
impl Panel {
    fn new(e: &Editor, r: Rect) -> Self {
        let cols = if e.viewport.w >= 652. {
            18
        } else if e.viewport.w >= 346. {
            9
        } else {
            6
        };
        let width = cols as f64 * 35. + 12.;
        let height = (18 / cols) as f64 * 35. + 12.;
        let style = e.tool != Tool::Move;
        let total = height + if style { 46. } else { 0. };
        let x = (r.right() - width).clamp(6., (e.viewport.w - width - 6.).max(6.));
        let above = r.bottom() + total + 13. > e.viewport.h && r.y > total + 14.;
        let y = if above {
            r.y - height - 10.
        } else {
            (r.bottom() + 10.).min(e.viewport.h - total - 6.)
        };
        Self {
            bar: rect(x, y, width, height),
            cols,
            style: style.then(|| rect(x, if above { y - 46. } else { y + height + 5. }, 297., 41.)),
        }
    }
    fn items(&self) -> Vec<(Action, Rect, &'static str)> {
        let mut items = Vec::new();
        for (i, (action, label)) in TOOLS.into_iter().enumerate() {
            items.push((
                action,
                rect(
                    self.bar.x + 6. + (i % self.cols) as f64 * 35.,
                    self.bar.y + 6. + (i / self.cols) as f64 * 35.,
                    35.,
                    35.,
                ),
                label,
            ));
        }
        if let Some(r) = self.style {
            for i in 0..7 {
                items.push((
                    Ink(i),
                    rect(r.x + 6. + i as f64 * 27., r.y, 27., 41.),
                    "更换颜色   1 – 7",
                ))
            }
            items.push((Size(-1), rect(r.x + 206., r.y, 28., 41.), "减小笔宽"));
            items.push((Size(1), rect(r.x + 263., r.y, 28., 41.), "增大笔宽"));
        }
        items
    }
}
#[cfg(target_os = "linux")]
pub fn buttons(e: &Editor) -> Option<Rect> {
    let bar = Panel::new(e, e.selection?).bar;
    e.idle().then_some(bar.inset(6.))
}
pub fn hit(e: &Editor, p: Point) -> Option<Action> {
    let panel = Panel::new(e, e.selection?);
    for (a, b, _) in panel.items() {
        if b.has(p) {
            return Some(a);
        }
    }
    // Swallow clicks on padding without starting a new selection.
    (panel.bar.has(p) || panel.style.is_some_and(|r| r.has(p))).then_some(Size(0))
}
pub fn icon(c: &Canvas, action: Action, col: u32) {
    use Tool::*;
    c.color(col, 1.);
    let line = |points: &[(i32, i32)]| {
        c.line(
            &points
                .iter()
                .map(|&(x, y)| pt(x as f64, y as f64))
                .collect::<Vec<_>>(),
            1.8,
        )
    };
    let outline = |r: Rect| {
        c.rounded(r, 1.8);
        c.stroke(1.7)
    };
    match action {
        Action::Tool(Move) => line(&[
            (-6, -8),
            (-5, 6),
            (-1, 2),
            (3, 8),
            (6, 6),
            (2, 0),
            (8, -1),
            (-6, -8),
        ]),
        Action::Tool(Box) => outline(rect(-8., -6., 16., 12.)),
        Action::Tool(Oval) => {
            c.ellipse(rect(-8., -7., 16., 14.));
            c.stroke(1.8)
        }
        Action::Tool(Arrow) => {
            line(&[(-7, 7), (7, -7), (0, -7)]);
            line(&[(7, -7), (7, 0)])
        }
        Action::Tool(Pen) => {
            line(&[(-8, 8), (-7, 3), (4, -8), (8, -4), (-3, 7), (-8, 8)]);
            line(&[(1, -5), (5, -1)])
        }
        Action::Tool(Marker) => {
            line(&[(-6, 1), (3, -8), (8, -3), (-1, 6), (-6, 1)]);
            line(&[(-5, 3), (-8, 6), (-4, 6), (-3, 5)]);
            line(&[(1, 8), (8, 8)])
        }
        Action::Tool(Number) => {
            c.ellipse(rect(-8., -8., 16., 16.));
            c.stroke(1.7);
            c.text(pt(0., -1.), "1", 12., col, true)
        }
        Action::Tool(Text) => {
            line(&[(-7, -4), (-7, -7), (7, -7), (7, -4)]);
            line(&[(0, -7), (0, 7)]);
            line(&[(-4, 7), (4, 7)])
        }
        Action::Tool(Mosaic) => {
            for i in 0..9 {
                c.block(
                    rect(
                        -8. + (i % 3) as f64 * 6.,
                        -8. + (i / 3) as f64 * 6.,
                        4.8,
                        4.8,
                    ),
                    0.6,
                    col,
                    if i % 2 == 0 { 1. } else { 0.4 },
                )
            }
        }
        Undo | Redo => {
            if action == Redo {
                c.scale(-1., 1.)
            }
            line(&[(-3, -8), (-8, -3), (-3, 2)]);
            line(&[(-7, -3), (2, -3), (6, -1), (7, 3), (5, 7), (-2, 7)])
        }
        Pin => {
            line(&[(-1, -8), (8, 1)]);
            line(&[(0, -6), (-4, -1), (-8, 0), (0, 8), (1, 4), (6, 0)]);
            line(&[(-4, 4), (-8, 8)])
        }
        Save => {
            line(&[(0, -8), (0, 3), (-5, -2)]);
            line(&[(0, 3), (5, -2)]);
            line(&[(-8, 3), (-8, 7), (8, 7), (8, 3)])
        }
        Copy => c.line(&[pt(-8., 0.), pt(-2., 6.), pt(8., -6.)], 2.6),
        Cancel => {
            line(&[(-6, -6), (6, 6)]);
            line(&[(-6, 6), (6, -6)])
        }
        Ocr => {
            for i in 0..4 {
                let x = if i % 2 == 0 { 1 } else { -1 };
                let y = if i < 2 { 1 } else { -1 };
                line(&[(4 * x, 8 * y), (8 * x, 8 * y), (8 * x, 4 * y)])
            }
            line(&[(-4, -3), (4, -3)]);
            line(&[(-4, 2), (2, 2)])
        }
        Qr => {
            for (x, y) in [(-8., -8.), (2., -8.), (-8., 2.)] {
                outline(rect(x, y, 6., 6.))
            }
            line(&[(2, 2), (5, 2), (5, 5), (8, 5)]);
            line(&[(2, 7), (2, 8)])
        }
        Scroll => {
            line(&[(-7, -8), (-7, 8)]);
            line(&[(7, -8), (7, 8)]);
            line(&[(-3, -3), (0, -6), (3, -3)]);
            line(&[(-3, 3), (0, 6), (3, 3)]);
            line(&[(0, -6), (0, 6)])
        }
        Size(n) => {
            line(&[(-5, 0), (5, 0)]);
            if n > 0 {
                line(&[(0, -5), (0, 5)])
            }
        }
        _ => (),
    }
}
fn card(c: &Canvas, r: Rect) {
    for i in 1..=6 {
        c.block(r.inset(-i as f64), 12. + i as f64, 0x02080e, 0.045)
    }
    c.block(r, 12., DARK, 0.99);
    c.color(0xffffff, 0.14);
    c.rounded(r.inset(0.5), 12.);
    c.stroke(1.);
}
fn toolbar(c: &Canvas, e: &Editor, r: Rect) {
    let panel = Panel::new(e, r);
    card(c, panel.bar);
    if let Some(s) = panel.style {
        card(c, s);
        c.text(
            pt(s.x + 249., s.mid().y),
            &e.weight.to_string(),
            13.,
            PAPER,
            true,
        );
    }
    let mut hover = None;
    for (a, b, label) in panel.items() {
        let hot = b.has(e.cursor);
        if hot {
            hover = Some((b, label))
        }
        if let Ink(i) = a {
            if e.ink == i || hot {
                c.color(PAPER, 1.);
                c.ellipse(rect(b.mid().x - 10., b.mid().y - 10., 20., 20.));
                c.stroke(1.5)
            }
            c.color(INKS[i], 1.);
            c.circle(b.mid(), 7.5);
            continue;
        }
        #[cfg(windows)]
        if a == Action::Tool(e.tool) || a == Copy {
            c.block(b.inset(1.), 8., MINT, 0.32);
        }
        #[cfg(target_os = "linux")]
        if !matches!(a, Size(_)) {
            continue;
        }
        if hot {
            c.block(b.inset(1.), 8., PAPER, 0.14)
        }
        c.save();
        c.translate(b.mid().x, b.mid().y);
        let disabled = (a == Undo && !e.can_undo()) || (a == Redo && !e.can_redo());
        icon(c, a, if disabled { 0x728197 } else { PAPER });
        c.restore();
    }
    if let Some((b, title)) = hover {
        let x = b.mid().x.clamp(86., e.viewport.w.max(172.) - 86.);
        let y = if b.y > 40. {
            b.y - 23.
        } else {
            b.bottom() + 22.
        };
        c.block(rect(x - 80., y - 15., 160., 30.), 7., DARK, 0.98);
        c.text(pt(x, y), title, 12., PAPER, true);
    }
}
fn loupe(c: &Canvas, e: &Editor) {
    if !crate::preferences::current().magnifier {
        return;
    }
    let p = e.cursor;
    if !e.viewport.has(p) {
        return;
    }
    let x = if p.x + 160. > e.viewport.w {
        p.x - 154.
    } else {
        p.x + 22.
    };
    let y = if p.y + 176. > e.viewport.h {
        p.y - 170.
    } else {
        p.y + 22.
    };
    let r = rect(x.round(), y.round(), 132., 150.);
    card(c, r);
    let mid = pt(r.x + 66., r.y + 60.);
    let cell = 9.;
    let source = pt((p.x * e.sx).floor(), (p.y * e.sy).floor());
    c.save();
    c.clip(rect(mid.x - 49.5, mid.y - 49.5, 99., 99.));
    c.image(
        &e.image,
        mid.x - (source.x + 0.5) * cell,
        mid.y - (source.y + 0.5) * cell,
        cell,
        cell,
    );
    for i in 0..=11 {
        c.block(
            rect(mid.x - 49.5 + i as f64 * cell, mid.y - 50., 0.7, 100.),
            0.,
            0x627085,
            0.4,
        );
        c.block(
            rect(mid.x - 50., mid.y - 49.5 + i as f64 * cell, 100., 0.7),
            0.,
            0x627085,
            0.4,
        );
    }
    c.color(0x020609, 1.);
    c.rounded(rect(mid.x - 5., mid.y - 5., 10., 10.), 0.);
    c.stroke(3.);
    c.color(MINT, 1.);
    c.rounded(rect(mid.x - 5., mid.y - 5., 10., 10.), 0.);
    c.stroke(1.6);
    c.restore();
    c.block(
        rect(r.x + 12., r.y + 122., 15., 15.),
        3.,
        e.image.rgb(source),
        1.,
    );
    c.text(pt(r.x + 33., r.y + 129.), &e.color(), 13., PAPER, false);
    c.text(pt(r.x + 115., r.y + 129.), "C", 12., MINT, true);
}
pub fn paint(c: &Canvas, e: &Editor, active: bool) {
    let b = e.bounds;
    let shade = |r| c.block(r, 0., 0x06101e, 0.44);
    if let Some(r) = e.selection {
        shade(rect(0., 0., b.w, r.y));
        shade(rect(0., r.bottom(), b.w, b.h - r.bottom()));
        shade(rect(0., r.y, r.x, r.h));
        shade(rect(r.right(), r.y, b.w - r.right(), r.h));
        c.save();
        c.clip(r);
        e.draw_marks(c);
        c.restore();
        c.color(MINT, 1.);
        c.rounded(r.inset(-0.7), 0.);
        c.stroke(1.4);
        for p in handles(r) {
            c.color(DARK, 1.);
            c.circle(p, 4.4);
            c.color(MINT, 1.);
            c.circle(p, 3.4)
        }
        let px = e.pixels(r);
        let x = r.x.min(b.w - 122.).max(4.);
        let y = if r.y >= 35. { r.y - 33. } else { r.y + 7. };
        c.block(rect(x, y, 116., 26.), 6., DARK, 0.97);
        c.text(
            pt(x + 58., y + 13.),
            &format!("{} × {}", px.w, px.h),
            13.,
            PAPER,
            true,
        );
        if e.idle() {
            toolbar(c, e, r)
        }
        if e.selecting() {
            loupe(c, e)
        }
    } else {
        shade(b);
        if active {
            let y = if e.cursor.y < 85. && e.cursor.y >= 0. {
                b.h - 52.
            } else {
                44.
            };
            let label = if b.w > 560. && crate::preferences::current().snap {
                "拖动框选    /    单击吸附    /    C 取色    /    Ctrl A 全屏    /    Esc 退出"
            } else {
                "拖动框选    ·    Esc 退出"
            };
            let w = if b.w > 560. { 498. } else { 204. };
            card(c, rect(b.w / 2. - w / 2., y - 21., w, 42.));
            c.text(pt(b.w / 2., y), label, 14., PAPER, true);
            loupe(c, e);
        }
    }
}
