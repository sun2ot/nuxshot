//! GTK owns widgets and controllers. Callbacks only enqueue input or paint;
//! editing and process launches happen after GTK returns to the main loop.
use crate::{
    capture::{self, Screen},
    editor::Editor,
    graphics::*,
    panel, x11,
};
use anyhow::Result;
use gtk4_layer_shell::{self as layer_shell, Edge, KeyboardMode, Layer, LayerShell};
use nsh_platform_linux::gtk4::{self as gtk, glib::translate::IntoGlib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::mpsc,
};

pub fn init() -> Result<()> {
    gtk::glib::set_prgname(Some("nuxshot"));
    gtk::glib::set_application_name("NuxShot");
    gtk::init().map_err(|err| anyhow::anyhow!("{err}"))?;
    gtk::Window::set_default_icon_name("nuxshot");
    Ok(())
}
pub fn step(block: bool) -> bool {
    gtk::glib::MainContext::default().iteration(block)
}
pub enum Event {
    Activate(crate::editor::Action),
    Press(Point, bool),
    Release(Point),
    Motion(Point),
    Right,
    Key(u32, bool, bool),
    Wheel(f64, bool),
    Text,
    Close,
}
struct State {
    editor: RefCell<Editor>,
    queue: RefCell<VecDeque<Event>>,
    active: Cell<bool>,
    pointer: Cell<Point>,
    role: Cell<Role>,
    offset: Cell<Point>,
    typing: Cell<Option<Point>>,
    selection: Option<Rect>,
}
impl State {
    fn emit(&self, event: Event) {
        self.queue.borrow_mut().push_back(event)
    }
}
fn paint(s: &State, cr: &gtk::cairo::Context, w: i32, h: i32) {
    let Ok(e) = s.editor.try_borrow() else { return };
    let c = Canvas::from_cairo_context(cr);
    c.save();
    let role = s.role.get();
    if role == Role::Pin {
        c.color(0x162734, 0.75);
        c.rounded(rect(0.5, 0.5, w as f64 - 1., h as f64 - 1.), 0.);
        c.stroke(1.);
    } else if role == Role::Progress {
        let bounds = rect(0., 0., w as f64, h as f64);
        c.clear(bounds);
        if let Some(selection) = s.selection {
            let draw_backdrop = |area: Rect| {
                if area.w > 0. && area.h > 0. {
                    c.save();
                    c.clip(area);
                    c.image(
                        &e.image,
                        0.,
                        0.,
                        w as f64 / e.image.w.max(1) as f64,
                        h as f64 / e.image.h.max(1) as f64,
                    );
                    c.restore();
                }
            };
            draw_backdrop(rect(bounds.x, bounds.y, bounds.w, selection.y));
            draw_backdrop(rect(
                bounds.x,
                selection.bottom(),
                bounds.w,
                bounds.bottom() - selection.bottom(),
            ));
            draw_backdrop(rect(bounds.x, selection.y, selection.x, selection.h));
            draw_backdrop(rect(
                selection.right(),
                selection.y,
                bounds.right() - selection.right(),
                selection.h,
            ));
            let shade = |area: Rect| {
                if area.w > 0. && area.h > 0. {
                    c.block(area, 0., 0x06101e, 0.44);
                }
            };
            shade(rect(bounds.x, bounds.y, bounds.w, selection.y));
            shade(rect(
                bounds.x,
                selection.bottom(),
                bounds.w,
                bounds.bottom() - selection.bottom(),
            ));
            shade(rect(bounds.x, selection.y, selection.x, selection.h));
            shade(rect(
                selection.right(),
                selection.y,
                bounds.right() - selection.right(),
                selection.h,
            ));
            c.color(0x51eed1, 1.);
            c.rounded(selection.inset(-0.7), 0.);
            c.stroke(1.4);
        } else {
            c.image(
                &e.image,
                0.,
                0.,
                w as f64 / e.image.w.max(1) as f64,
                h as f64 / e.image.h.max(1) as f64,
            );
        }
    } else if role == Role::Capture {
        c.scale(w as f64 / e.bounds.w, h as f64 / e.bounds.h);
        panel::paint(&c, &e, s.active.get());
    } else if role == Role::Edit {
        let sx = if e.viewport.w > 0. {
            w as f64 / e.viewport.w
        } else {
            1.
        };
        let sy = if e.viewport.h > 0. {
            h as f64 / e.viewport.h
        } else {
            1.
        };
        c.scale(sx, sy);
        c.block(rect(0., 0., e.viewport.w, e.viewport.h), 0., 0x111a29, 1.);
        let offset = s.offset.get();
        c.translate(offset.x, offset.y);
        c.image(
            &e.image,
            0.,
            0.,
            e.bounds.w / e.image.w.max(1) as f64,
            e.bounds.h / e.image.h.max(1) as f64,
        );
        panel::paint(&c, &e, s.active.get());
    }
    c.restore();
}

fn press(gesture: &gtk::GestureClick, n: i32, x: f64, y: f64, s: &State) {
    let o = s.offset.get();
    let p = pt(x - o.x, y - o.y);
    match gesture.current_button() {
        1 => s.emit(Event::Press(p, n == 2)),
        3 => {
            s.pointer.set(p);
            s.emit(Event::Right)
        }
        _ => (),
    }
}

fn release(_: &gtk::GestureClick, _: i32, x: f64, y: f64, s: &State) {
    let o = s.offset.get();
    s.emit(Event::Release(pt(x - o.x, y - o.y)))
}

fn motion(_: &gtk::EventControllerMotion, x: f64, y: f64, s: &State) {
    let o = s.offset.get();
    s.emit(Event::Motion(pt(x - o.x, y - o.y)))
}

fn bar_motion(_: &gtk::EventControllerMotion, x: f64, y: f64, s: &State) {
    if let Ok(editor) = s.editor.try_borrow()
        && let Some(r) = panel::buttons(&editor)
    {
        s.emit(Event::Motion(pt(r.x + x, r.y + y)));
    }
}

fn wheel(controller: &gtk::EventControllerScroll, dy: f64, s: &State) -> gtk::glib::Propagation {
    let modifiers = controller.current_event_state();
    s.emit(Event::Wheel(
        dy,
        modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK),
    ));
    gtk::glib::Propagation::Stop
}

fn key(
    _: &gtk::EventControllerKey,
    key: gtk::gdk::Key,
    _: u32,
    modifiers: gtk::gdk::ModifierType,
    s: &State,
) -> gtk::glib::Propagation {
    let key = key.into_glib();
    if s.typing.get().is_some() && key != 0xff1b {
        return gtk::glib::Propagation::Proceed;
    }
    s.emit(Event::Key(
        key,
        modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK),
        modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK),
    ));
    gtk::glib::Propagation::Stop
}

fn close(s: &State) -> gtk::glib::Propagation {
    s.emit(Event::Close);
    gtk::glib::Propagation::Stop
}

fn submit(s: &State) {
    s.emit(Event::Text)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Capture,
    Edit,
    Pin,
    Progress,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PinAction {
    Edit,
    Copy,
    Save,
    Ocr,
    Qr,
    Close,
}
enum PinEditEnd {
    Return,
    Close,
}
#[derive(Clone, Copy)]
struct EditLayout {
    width: f64,
    height: f64,
    image_w: f64,
    image_h: f64,
    offset: Point,
}
impl EditLayout {
    fn origin(&self, screen: &Screen, image_at: Point) -> Point {
        pt(
            (image_at.x - self.offset.x).clamp(0., (screen.bounds.w - self.width).max(0.)),
            (image_at.y - self.offset.y).clamp(0., (screen.bounds.h - self.height).max(0.)),
        )
    }
}
fn layout_width(image_w: f64) -> (f64, f64) {
    let mut width = (image_w + 12.).max(24.);
    loop {
        let (_, bar_w, bar_h) = panel::metrics(width);
        if bar_w + 12. > width {
            width = bar_w + 12.;
        } else {
            return (width, bar_h);
        }
    }
}
fn edit_layout(want_w: f64, want_h: f64, screen: &Screen) -> EditLayout {
    const SIDE: f64 = 6.;
    const TOP: f64 = 6.;
    const GAP: f64 = 10.;
    const STYLE: f64 = 46.;
    let sw = screen.bounds.w.max(1.);
    let sh = screen.bounds.h.max(1.);
    let mut image_w = want_w.max(1.);
    let mut image_h = want_h.max(1.);
    for _ in 0..12 {
        let (_, bar_h) = layout_width(image_w);
        let max_w = (sw - SIDE * 2.).max(1.);
        let max_h = (sh - (TOP + GAP + bar_h + STYLE + SIDE)).max(1.);
        let fit = (max_w / image_w).min(max_h / image_h).min(1.);
        if fit > 0.999 {
            break;
        }
        image_w = (image_w * fit).max(1.);
        image_h = (image_h * fit).max(1.);
    }
    let (fitted_width, _) = layout_width(image_w);
    let width = fitted_width.min(sw.max(1.)).round().max(1.);
    let (_, _, bar_h) = panel::metrics(width);
    let height = (TOP + image_h + GAP + bar_h + STYLE + SIDE).round().max(1.);
    EditLayout {
        width,
        height,
        image_w,
        image_h,
        offset: pt(((width - image_w) / 2.).max(SIDE), TOP),
    }
}
pub struct Window {
    toolbar: Option<crate::native::Toolbar>,
    _background: Option<crate::native::Background>,
    preview: Option<gtk::Widget>,
    win: gtk::Window,
    area: gtk::DrawingArea,
    entry: gtk::Entry,
    layer: bool,
    state: Rc<State>,
}
impl Drop for Window {
    fn drop(&mut self) {
        self.win.destroy()
    }
}
impl Window {
    pub fn new(screen: &Screen, image: Image, role: Role) -> Self {
        Self::build(screen, image, role, None, None)
    }
    pub fn preview(
        screen: &Screen,
        widget: gtk::Widget,
        selection: Rect,
        background: Image,
    ) -> Result<Self> {
        Ok(Self::build(
            screen,
            background,
            Role::Progress,
            Some(widget),
            Some(selection),
        ))
    }
    fn build(
        screen: &Screen,
        image: Image,
        role: Role,
        preview: Option<gtk::Widget>,
        selection: Option<Rect>,
    ) -> Self {
        let pin = role == Role::Pin;
        let local = role == Role::Edit;
        let layout = local.then(|| edit_layout(image.w as f64, image.h as f64, screen));
        let editor = if let Some(layout) = layout {
            let mut editor = Editor::new(image, layout.image_w, layout.image_h);
            editor.local(
                layout.image_w,
                layout.image_h,
                rect(
                    -layout.offset.x,
                    -layout.offset.y,
                    layout.width,
                    layout.height,
                ),
            );
            editor
        } else {
            Editor::new(image, screen.bounds.w, screen.bounds.h)
        };
        let state = Rc::new(State {
            editor: RefCell::new(editor),
            queue: RefCell::new(VecDeque::new()),
            active: Cell::new(false),
            pointer: Cell::new(pt(0., 0.)),
            role: Cell::new(role),
            offset: Cell::new(layout.map(|layout| layout.offset).unwrap_or(pt(0., 0.))),
            typing: Cell::new(None),
            selection,
        });
        let win = gtk::Window::new();
        crate::icons::attach(&win);
        win.set_title(Some("NuxShot"));
        win.set_decorated(false);
        if role == Role::Progress {
            win.add_css_class("nsh-transparent");
        }
        if let Some(layout) = layout {
            win.set_default_size(layout.width as i32, layout.height as i32);
        }
        let layer = !capture::x11() && layer_shell::is_supported();
        if layer {
            win.init_layer_shell();
            win.set_namespace(Some("nuxshot"));
            win.set_monitor(Some(&screen.monitor));
            win.set_exclusive_zone(-1);
            win.set_layer(if pin { Layer::Top } else { Layer::Overlay });
            win.set_keyboard_mode(match role {
                Role::Progress => KeyboardMode::None,
                Role::Pin => KeyboardMode::OnDemand,
                Role::Capture | Role::Edit => KeyboardMode::Exclusive,
            });
            for (edge, value) in [
                (
                    Edge::Left,
                    role == Role::Capture || role == Role::Progress || role == Role::Pin,
                ),
                (Edge::Right, role == Role::Capture || role == Role::Progress),
                (
                    Edge::Top,
                    role == Role::Capture || role == Role::Progress || role == Role::Pin,
                ),
                (
                    Edge::Bottom,
                    role == Role::Capture || role == Role::Progress,
                ),
            ] {
                win.set_anchor(edge, value);
            }
        } else if role == Role::Capture || role == Role::Progress {
            win.fullscreen_on_monitor(&screen.monitor);
        }

        let area = gtk::DrawingArea::new();
        area.set_focusable(true);
        area.set_cursor_from_name(Some(if pin { "grab" } else { "crosshair" }));
        {
            let state = state.clone();
            area.set_draw_func(move |_, cr, w, h| paint(&state, cr, w, h));
        }
        let overlay = gtk::Overlay::new();
        let background = matches!(role, Role::Capture | Role::Pin)
            .then(|| crate::native::Background::new(&state.editor.borrow().image));
        let content_widget = preview
            .clone()
            .or_else(|| background.as_ref().map(|host| host.widget()));
        if role == Role::Progress {
            if let Some(widget) = preview.as_ref() {
                widget.set_halign(gtk::Align::Center);
                widget.set_valign(gtk::Align::Center);
            }
            overlay.set_child(Some(&area));
            if let Some(widget) = preview.as_ref() {
                overlay.add_overlay(widget);
            }
        } else if let Some(widget) = content_widget.as_ref() {
            overlay.set_child(Some(widget));
            overlay.add_overlay(&area);
        } else {
            overlay.set_child(Some(&area));
        }
        win.set_child(Some(&overlay));

        let toolbar = (role != Role::Progress).then(crate::native::Toolbar::new);
        if let Some(bar) = &toolbar {
            let widget = bar.widget();
            overlay.add_overlay(&widget);
            let hover = gtk::EventControllerMotion::new();
            let state = state.clone();
            hover.connect_motion(move |controller, x, y| bar_motion(controller, x, y, &state));
            widget.add_controller(hover);
        }

        let entry = gtk::Entry::new();
        entry.set_halign(gtk::Align::Center);
        entry.set_valign(gtk::Align::Center);
        overlay.add_overlay(&entry);
        entry.set_visible(false);

        let gesture = gtk::GestureClick::new();
        gesture.set_button(0);
        {
            let state = state.clone();
            gesture.connect_pressed(move |gesture, n, x, y| press(gesture, n, x, y, &state));
        }
        {
            let state = state.clone();
            gesture.connect_released(move |gesture, n, x, y| release(gesture, n, x, y, &state));
        }
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        if role == Role::Progress {
            win.add_controller(gesture);
        } else {
            area.add_controller(gesture);
        }

        let pointer = gtk::EventControllerMotion::new();
        {
            let state = state.clone();
            pointer.connect_motion(move |controller, x, y| motion(controller, x, y, &state));
        }
        area.add_controller(pointer);

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::HORIZONTAL,
        );
        {
            let state = state.clone();
            scroll.connect_scroll(move |controller, _, dy| wheel(controller, dy, &state));
        }
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        if role == Role::Progress {
            win.add_controller(scroll);
        } else {
            area.add_controller(scroll);
        }

        let keys = gtk::EventControllerKey::new();
        {
            let state = state.clone();
            keys.connect_key_pressed(move |controller, keyval, keycode, modifiers| {
                key(controller, keyval, keycode, modifiers, &state)
            });
        }
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        win.add_controller(keys);
        {
            let state = state.clone();
            win.connect_close_request(move |_| close(&state));
        }
        {
            let state = state.clone();
            entry.connect_activate(move |_| submit(&state));
        }

        Self {
            toolbar,
            _background: background,
            preview,
            win,
            area,
            entry,
            layer,
            state,
        }
    }
    pub fn edit(&self) -> std::cell::RefMut<'_, Editor> {
        self.state.editor.borrow_mut()
    }
    pub fn next(&self) -> Option<Event> {
        if let Some(bar) = &self.toolbar {
            bar.sync(&self.state.editor.borrow(), self.state.offset.get());
            if let Some(action) = bar.action() {
                self.area.grab_focus();
                return Some(Event::Activate(action));
            }
        }
        self.state.queue.borrow_mut().pop_front()
    }

    fn pin_menu(&self) -> Option<PinAction> {
        let (sender, receiver) = mpsc::channel::<Option<PinAction>>();
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for (label, action) in [
            ("编辑截图", PinAction::Edit),
            ("复制到剪贴板", PinAction::Copy),
            ("保存图片", PinAction::Save),
            ("识别文字（OCR）", PinAction::Ocr),
            ("识别二维码", PinAction::Qr),
            ("关闭贴图", PinAction::Close),
        ] {
            let button = gtk::Button::with_label(label);
            let sender = sender.clone();
            button.connect_clicked(move |_| {
                let _ = sender.send(Some(action));
            });
            menu.append(&button);
        }
        let popover = gtk::Popover::builder()
            .has_arrow(false)
            .child(&menu)
            .build();
        let sender = sender.clone();
        popover.connect_closed(move |_| {
            let _ = sender.send(None);
        });
        popover.set_parent(&self.area);
        let pointer = self.state.pointer.get();
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
            pointer.x.round() as i32,
            pointer.y.round() as i32,
            1,
            1,
        )));
        popover.popup();
        let action = loop {
            if let Ok(action) = receiver.try_recv() {
                break action;
            }
            step(true);
        };
        popover.popdown();
        popover.unparent();
        action
    }
    pub fn present(&self) {
        self.win.present();
        self.area.grab_focus();
    }
    pub fn hide(&self) {
        self.win.set_visible(false)
    }
    /// Make the scroll selection input-transparent so wheel and pointer
    /// events reach the page below, while keeping the preview card and the
    /// surrounding overlay clickable for finishing or cancelling.
    pub fn set_scroll_input_region(&self, hole: Rect, keep: Option<Rect>) -> bool {
        if self.state.role.get() != Role::Progress {
            return false;
        }
        let Some(surface) = self.win.surface() else {
            return false;
        };
        let fallback = self.state.editor.borrow().bounds;
        let width = match self.win.width() {
            width if width > 1 => width,
            _ => fallback.w.round() as i32,
        }
        .max(1);
        let height = match self.win.height() {
            height if height > 1 => height,
            _ => fallback.h.round() as i32,
        }
        .max(1);
        let clamp = |value: f64, max: i32| value.round().clamp(0., max as f64) as i32;
        let x1 = clamp(hole.x, width);
        let y1 = clamp(hole.y, height);
        let x2 = clamp(hole.right(), width).max(x1);
        let y2 = clamp(hole.bottom(), height).max(y1);
        let mut rectangles = Vec::with_capacity(5);
        let push = |rectangles: &mut Vec<_>, x: i32, y: i32, w: i32, h: i32| {
            if w > 0 && h > 0 {
                rectangles.push(gtk::cairo::RectangleInt::new(x, y, w, h));
            }
        };
        // Everything around the hole stays interactive.
        push(&mut rectangles, 0, 0, width, y1);
        push(&mut rectangles, 0, y2, width, height - y2);
        push(&mut rectangles, 0, y1, x1, y2 - y1);
        push(&mut rectangles, x2, y1, width - x2, y2 - y1);
        if let Some(area) = keep {
            let x = clamp(area.x, width);
            let y = clamp(area.y, height);
            let right = clamp(area.right(), width);
            let bottom = clamp(area.bottom(), height);
            push(&mut rectangles, x, y, right - x, bottom - y);
        }
        surface.set_input_region(Some(&gtk::cairo::Region::create_rectangles(&rectangles)));
        true
    }
    pub fn redraw(&self) {
        self.area.queue_draw()
    }
    pub fn activate(&self, on: bool) {
        self.state.active.set(on);
        self.redraw()
    }
    pub fn typing(&self) -> bool {
        self.state.typing.get().is_some()
    }
    pub fn start_text(&self, p: Point) {
        self.state.typing.set(Some(p));
        let offset = self.state.offset.get();
        let viewport = self.edit().viewport;
        let x = p.x + offset.x;
        let y = p.y + offset.y;
        self.entry.set_text("");
        self.entry
            .set_margin_start(x.min(viewport.w - 215.).max(0.) as i32);
        self.entry
            .set_margin_top((y - 18.).clamp(0., (viewport.h - 40.).max(0.)) as i32);
        self.entry.set_visible(true);
        self.entry.grab_focus();
    }
    pub fn finish_text(&self, commit: bool) {
        let Some(at) = self.state.typing.take() else {
            return;
        };
        if commit {
            self.edit().text(at, self.entry.text().to_string());
        }
        self.entry.set_visible(false);
        self.area.grab_focus();
        self.redraw();
    }
    pub fn place(&self, s: &Screen, p: Point, w: i32, h: i32, first: bool) {
        if self.state.role.get() == Role::Progress {
            if let Some(widget) = self.preview.as_ref() {
                widget.set_margin_start(p.x as i32);
                widget.set_margin_top(p.y as i32);
                widget.set_size_request(w, h);
            }
        } else {
            self.win.set_default_size(w, h);
        }
        if self.layer && self.state.role.get() != Role::Progress {
            self.win.set_margin(Edge::Left, p.x as i32);
            self.win.set_margin(Edge::Top, p.y as i32);
        }
        if first && self.state.role.get() == Role::Progress {
            self.win.set_visible(true);
        } else if first {
            self.present()
        }
        if capture::x11() && self.state.role.get() != Role::Progress {
            x11::place(
                &self.win,
                (s.bounds.x + p.x) as i32 * s.scale,
                (s.bounds.y + p.y) as i32 * s.scale,
                first,
            );
        }
    }

    fn enter_edit(&self, s: &Screen, layout: &EditLayout, origin: Point) {
        self.state.queue.borrow_mut().clear();
        self.area.set_cursor_from_name(Some("crosshair"));
        self.win.set_opacity(1.);
        self.state.offset.set(layout.offset);
        self.state.role.set(Role::Edit);
        self.state.active.set(true);
        {
            let mut editor = self.edit();
            editor.local(
                layout.image_w,
                layout.image_h,
                rect(
                    -layout.offset.x,
                    -layout.offset.y,
                    layout.width,
                    layout.height,
                ),
            );
        }
        if self.layer {
            self.win.set_layer(Layer::Overlay);
            self.win.set_keyboard_mode(KeyboardMode::Exclusive);
        }
        self.place(s, origin, layout.width as i32, layout.height as i32, true);
        self.redraw();
    }
    fn leave_edit(&self, s: &Screen, origin: Point, w: i32, h: i32, opacity: f64) {
        self.finish_text(false);
        self.state.queue.borrow_mut().clear();
        self.state.offset.set(pt(0., 0.));
        self.state.role.set(Role::Pin);
        self.state.active.set(false);
        self.edit().reset();
        if let Some(bar) = &self.toolbar {
            bar.sync(&self.state.editor.borrow(), pt(0., 0.));
        }
        self.area.set_cursor_from_name(Some("grab"));
        self.win.set_opacity(opacity);
        if self.layer {
            self.win.set_layer(Layer::Top);
            self.win.set_keyboard_mode(KeyboardMode::OnDemand);
        }
        self.place(s, origin, w, h, true);
        self.redraw();
    }
    fn pin_edit(&self, id: usize, layout: &EditLayout, window_origin: Point) -> Result<PinEditEnd> {
        use crate::editor::Action;
        loop {
            let Some(event) = self.next() else {
                step(true);
                continue;
            };
            if self.typing() {
                match event {
                    Event::Activate(action) => self.finish_text(action != Action::Cancel),
                    Event::Text | Event::Press(..) => {
                        self.finish_text(true);
                        continue;
                    }
                    Event::Key(0xff1b, ..) | Event::Right => {
                        self.finish_text(false);
                        continue;
                    }
                    Event::Close => {
                        self.finish_text(false);
                        return Ok(PinEditEnd::Close);
                    }
                    _ => continue,
                }
            }
            let mut editor = self.edit();
            let action = match event {
                Event::Activate(action) => Some(action),
                Event::Key(key, ctrl, shift) => editor.key(key, ctrl, shift),
                Event::Motion(p) => {
                    editor.motion(p);
                    None
                }
                Event::Press(p, double) => editor.press(p, double),
                Event::Release(p) => {
                    editor.release(p);
                    None
                }
                Event::Wheel(dy, _) => Some(Action::Size(-dy.signum() as i32)),
                Event::Right if editor.selection.is_some() => {
                    editor.reset();
                    None
                }
                Event::Right => {
                    drop(editor);
                    return Ok(PinEditEnd::Return);
                }
                Event::Close => {
                    drop(editor);
                    return Ok(PinEditEnd::Close);
                }
                Event::Text => None,
            };
            self.redraw();
            let Some(action) = action.and_then(|action| editor.act(action)) else {
                continue;
            };
            if action == Action::Cancel {
                drop(editor);
                return Ok(PinEditEnd::Return);
            }
            if let Action::Type(at) = action {
                drop(editor);
                self.start_text(at);
                continue;
            }
            let selection = editor.selection.unwrap_or(editor.bounds);
            let out_scale = 1. / editor.sx;
            let color = editor.color();
            let image = if matches!(action, Action::Scroll | Action::Color) {
                None
            } else {
                Some(editor.export()?)
            };
            drop(editor);
            let result: Result<Option<PinEditEnd>> = (|| {
                if action == Action::Scroll {
                    crate::output::notify("贴图编辑无法滚动截屏");
                    return Ok(None);
                }
                if action == Action::Color {
                    crate::output::text(&color)?;
                    return Ok(Some(PinEditEnd::Return));
                }
                let image = image.ok_or_else(|| anyhow::anyhow!("导出贴图失败"))?;
                match action {
                    Action::Copy => crate::output::copy(&image)?,
                    Action::Save => {
                        crate::output::save(&image)?;
                    }
                    Action::Pin => {
                        let x = (window_origin.x + layout.offset.x + selection.x) as i32;
                        let y = (window_origin.y + layout.offset.y + selection.y) as i32;
                        crate::output::pin(&image, x, y, id, out_scale)?;
                    }
                    Action::Ocr | Action::Qr => {
                        let value = if action == Action::Qr {
                            crate::output::qr(&image)?
                        } else {
                            crate::output::ocr(&image)?
                        };
                        if action == Action::Ocr {
                            if let Some(edited) = crate::output::edit_text(&value)? {
                                crate::output::text(&edited)?;
                                crate::output::success(&format!(
                                    "已复制 {} 个字符",
                                    edited.chars().count()
                                ));
                            }
                        } else {
                            crate::output::text(&value)?;
                            crate::output::success(&format!(
                                "已复制 {} 个字符",
                                value.chars().count()
                            ));
                        }
                    }
                    _ => return Ok(None),
                }
                Ok(Some(PinEditEnd::Return))
            })();
            match result {
                Ok(Some(end)) => return Ok(end),
                Ok(None) => self.present(),
                Err(error) => {
                    eprintln!("{error:#}");
                    crate::output::notify(&format!("{error:#}"));
                    self.present();
                }
            }
        }
    }

    fn run_pin_action(&self, action: PinAction) -> Result<bool> {
        let editor = self.edit();
        match action {
            PinAction::Edit => Ok(false),
            PinAction::Copy => {
                crate::output::copy(&editor.image)?;
                Ok(false)
            }
            PinAction::Save => {
                crate::output::save(&editor.image)?;
                Ok(false)
            }
            PinAction::Ocr | PinAction::Qr => {
                let value = if action == PinAction::Qr {
                    crate::output::qr(&editor.image)?
                } else {
                    crate::output::ocr(&editor.image)?
                };
                if action == PinAction::Ocr {
                    if let Some(edited) = crate::output::edit_text(&value)? {
                        crate::output::text(&edited)?;
                        crate::output::success(&format!(
                            "已复制 {} 个字符",
                            edited.chars().count()
                        ));
                    }
                } else {
                    crate::output::text(&value)?;
                    crate::output::success(&format!("已复制 {} 个字符", value.chars().count()));
                }
                Ok(false)
            }
            PinAction::Close => Ok(true),
        }
    }
    pub fn pin(&self, s: &Screen, id: usize, mut origin: Point, scale: f64) -> Result<()> {
        let (w, h) = {
            let e = self.edit();
            (e.image.w as f64, e.image.h as f64)
        };
        let max = (s.bounds.w / w).min(s.bounds.h / h).min(8.);
        let min = (35. / w.max(h)).min(max);
        let prefs = crate::preferences::current();
        let mut zoom = (scale * f64::from(prefs.zoom) / 100.).clamp(min, max);
        let mut opacity = f64::from(prefs.opacity) / 100.;
        self.win.set_opacity(opacity);
        let mut drag = None;
        let mut first = true;
        loop {
            let (width, height) = ((w * zoom).round().max(1.), (h * zoom).round().max(1.));
            origin.x = origin.x.clamp(0., (s.bounds.w - width).max(0.));
            origin.y = origin.y.clamp(0., (s.bounds.h - height).max(0.));
            self.place(s, origin, width as i32, height as i32, first);
            first = false;
            let mut edit = false;
            loop {
                let Some(event) = self.next() else {
                    step(true);
                    continue;
                };
                match event {
                    Event::Press(_, true) | Event::Close | Event::Key(0xff1b, _, _) => {
                        return Ok(());
                    }
                    Event::Right => {
                        if let Some(action) = self.pin_menu() {
                            if action == PinAction::Edit {
                                drag = None;
                                edit = true;
                                break;
                            }
                            if self.run_pin_action(action)? {
                                return Ok(());
                            }
                        }
                    }
                    Event::Press(p, _) => drag = Some(p),
                    Event::Release(_) => drag = None,
                    Event::Motion(p) => {
                        if let Some(anchor) = drag {
                            origin.x += p.x - anchor.x;
                            origin.y += p.y - anchor.y;
                            break;
                        }
                    }
                    Event::Wheel(dy, true) => {
                        opacity = (opacity - dy * 0.08).clamp(0.2, 1.);
                        self.win.set_opacity(opacity)
                    }
                    Event::Wheel(dy, false) => {
                        let next = (zoom * 1.12f64.powf(-dy)).clamp(min, max);
                        origin.x += w * (zoom - next) / 2.;
                        origin.y += h * (zoom - next) / 2.;
                        zoom = next;
                        break;
                    }
                    Event::Key(k, true, _) if k == b'c' as u32 => {
                        crate::output::copy(&self.edit().image)?
                    }
                    Event::Key(k, true, _) if k == b's' as u32 => {
                        crate::output::save(&self.edit().image)?;
                    }
                    _ => (),
                }
            }
            if edit {
                let layout = edit_layout(w * zoom, h * zoom, s);
                let window_origin = layout.origin(s, origin);
                self.enter_edit(s, &layout, window_origin);
                match self.pin_edit(id, &layout, window_origin)? {
                    PinEditEnd::Return => {
                        self.leave_edit(s, origin, width as i32, height as i32, opacity);
                        continue;
                    }
                    PinEditEnd::Close => return Ok(()),
                }
            }
        }
    }
}
