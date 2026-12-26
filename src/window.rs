//! GTK owns widgets and controllers. Callbacks only enqueue input or paint;
//! editing and process launches happen after GTK returns to the main loop.
use crate::{
    capture::{self, Screen},
    editor::Editor,
    graphics::*,
    panel, x11,
};
use anyhow::Result;
use nsh_platform_linux::gtk4::{self as gtk, glib::translate::from_glib_borrow, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::{CStr, c_char},
    process::Command,
    ptr::null_mut,
    sync::mpsc,
};

unsafe extern "C" {
    fn g_set_prgname(name: *const c_char);
    fn g_set_application_name(name: *const c_char);
    fn g_main_context_iteration(ctx: Raw, block: i32) -> i32;
    fn gtk_window_new() -> Raw;
    fn gtk_window_set_child(w: Raw, child: Raw);
    fn gtk_window_set_decorated(w: Raw, on: i32);
    fn gtk_window_set_title(w: Raw, s: *const c_char);
    fn gtk_window_set_default_size(w: Raw, width: i32, height: i32);
    fn gtk_window_fullscreen_on_monitor(w: Raw, monitor: Raw);
    fn gtk_window_present(w: Raw);
    fn gtk_window_destroy(w: Raw);
    fn gtk_widget_set_visible(w: Raw, show: i32);
    fn gtk_widget_set_opacity(w: Raw, opacity: f64);
    fn gtk_widget_set_focusable(w: Raw, on: i32);
    fn gtk_widget_grab_focus(w: Raw) -> i32;
    fn gtk_widget_queue_draw(w: Raw);
    fn gtk_widget_set_cursor_from_name(w: Raw, s: *const c_char);
    fn gtk_widget_set_margin_start(w: Raw, x: i32);
    fn gtk_widget_set_margin_top(w: Raw, y: i32);
    fn gtk_widget_set_halign(w: Raw, align: i32);
    fn gtk_widget_set_valign(w: Raw, align: i32);
    fn gtk_widget_set_size_request(w: Raw, width: i32, height: i32);
    fn gtk_drawing_area_new() -> Raw;
    fn gtk_drawing_area_set_draw_func(
        w: Raw,
        draw: extern "C" fn(Raw, Raw, i32, i32, Raw),
        data: Raw,
        destroy: Raw,
    );
    fn gtk_overlay_new() -> Raw;
    fn gtk_overlay_set_child(w: Raw, child: Raw);
    fn gtk_overlay_add_overlay(w: Raw, child: Raw);
    fn gtk_entry_new() -> Raw;
    fn gtk_editable_get_text(w: Raw) -> *const c_char;
    fn gtk_editable_set_text(w: Raw, s: *const c_char);
    fn gtk_event_controller_motion_new() -> Raw;
    fn gtk_event_controller_scroll_new(flags: u32) -> Raw;
    fn gtk_event_controller_key_new() -> Raw;
    fn gtk_event_controller_set_propagation_phase(controller: Raw, phase: i32);
    fn gtk_event_controller_get_current_event_state(controller: Raw) -> u32;
    fn gtk_gesture_click_new() -> Raw;
    fn gtk_gesture_single_set_button(w: Raw, button: u32);
    fn gtk_gesture_single_get_current_button(w: Raw) -> u32;
    fn gtk_widget_add_controller(w: Raw, controller: Raw);
    fn g_signal_connect_data(
        w: Raw,
        signal: *const c_char,
        callback: *const (),
        data: Raw,
        destroy: Raw,
        flags: u32,
    ) -> u64;

    fn gtk_layer_is_supported() -> i32;
    fn gtk_layer_init_for_window(w: Raw);
    fn gtk_layer_set_namespace(w: Raw, name: *const c_char);
    fn gtk_layer_set_layer(w: Raw, layer: i32);
    fn gtk_layer_set_anchor(w: Raw, edge: i32, on: i32);
    fn gtk_layer_set_margin(w: Raw, edge: i32, margin: i32);
    fn gtk_layer_set_keyboard_mode(w: Raw, mode: i32);
    fn gtk_layer_set_monitor(w: Raw, monitor: Raw);
    fn gtk_layer_set_exclusive_zone(w: Raw, zone: i32);
}

pub fn init() -> Result<()> {
    unsafe {
        g_set_prgname(c"nuxshot".as_ptr());
        g_set_application_name(c"NuxShot".as_ptr());
        gtk::init().map_err(|err| anyhow::anyhow!("{err}"))?;
        gtk::Window::set_default_icon_name("nuxshot");
    }
    Ok(())
}
pub fn step(block: bool) -> bool {
    unsafe { g_main_context_iteration(null_mut(), block as i32) != 0 }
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
    role: Role,
    typing: Cell<Option<Point>>,
    selection: Option<Rect>,
}
impl State {
    fn emit(&self, event: Event) {
        self.queue.borrow_mut().push_back(event)
    }
}
// The boxed state outlives the GTK window and is stable across moves of Window.
unsafe fn state<'a>(data: Raw) -> &'a State {
    unsafe { &*data.cast::<State>() }
}
extern "C" fn draw(_: Raw, cr: Raw, w: i32, h: i32, data: Raw) {
    let s = unsafe { state(data) };
    let Ok(e) = s.editor.try_borrow() else { return };
    let c = unsafe { Canvas::borrowed(cr) };
    c.save();
    if s.role == Role::Pin {
        c.color(0x162734, 0.75);
        c.rounded(rect(0.5, 0.5, w as f64 - 1., h as f64 - 1.), 0.);
        c.stroke(1.);
    } else if s.role == Role::Progress {
        c.image(
            &e.image,
            0.,
            0.,
            w as f64 / e.image.w.max(1) as f64,
            h as f64 / e.image.h.max(1) as f64,
        );
        c.block(rect(0., 0., w as f64, h as f64), 0., 0x06101e, 0.44);
        if let Some(selection) = s.selection {
            c.color(0x51eed1, 1.);
            c.rounded(selection.inset(-0.7), 0.);
            c.stroke(1.4);
        }
    } else if s.role == Role::Capture {
        c.scale(w as f64 / e.bounds.w, h as f64 / e.bounds.h);
        panel::paint(&c, &e, s.active.get());
    }
    c.restore();
}
extern "C" fn press(g: Raw, n: i32, x: f64, y: f64, data: Raw) {
    let s = unsafe { state(data) };
    match unsafe { gtk_gesture_single_get_current_button(g) } {
        1 => s.emit(Event::Press(pt(x, y), n == 2)),
        3 => {
            s.pointer.set(pt(x, y));
            s.emit(Event::Right)
        }
        _ => (),
    }
}
extern "C" fn release(_: Raw, _: i32, x: f64, y: f64, data: Raw) {
    unsafe { state(data) }.emit(Event::Release(pt(x, y)))
}
extern "C" fn motion(_: Raw, x: f64, y: f64, data: Raw) {
    unsafe { state(data) }.emit(Event::Motion(pt(x, y)))
}
extern "C" fn bar_motion(_: Raw, x: f64, y: f64, data: Raw) {
    let state = unsafe { state(data) };
    if let Ok(editor) = state.editor.try_borrow()
        && let Some(r) = panel::buttons(&editor)
    {
        state.emit(Event::Motion(pt(r.x + x, r.y + y)));
    }
}
extern "C" fn wheel(g: Raw, _: f64, dy: f64, data: Raw) -> i32 {
    let modifiers = unsafe { gtk_event_controller_get_current_event_state(g) };
    unsafe { state(data) }.emit(Event::Wheel(dy, modifiers & 4 != 0));
    1
}
extern "C" fn key(_: Raw, key: u32, _: u32, modifiers: u32, data: Raw) -> i32 {
    let s = unsafe { state(data) };
    if s.typing.get().is_some() && key != 0xff1b {
        return 0;
    }
    s.emit(Event::Key(key, modifiers & 4 != 0, modifiers & 1 != 0));
    1
}
extern "C" fn close(_: Raw, data: Raw) -> i32 {
    unsafe { state(data) }.emit(Event::Close);
    1
}
extern "C" fn submit(_: Raw, data: Raw) {
    unsafe { state(data) }.emit(Event::Text)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Capture,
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
pub struct Window {
    toolbar: Option<crate::native::Toolbar>,
    _background: Option<crate::native::Background>,
    preview: Option<Raw>,
    win: Raw,
    area: Raw,
    entry: Raw,
    layer: bool,
    state: Box<State>,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe { gtk_window_destroy(self.win) }
    }
}
impl Window {
    pub fn new(screen: &Screen, image: Image, role: Role) -> Self {
        Self::build(screen, image, role, None, None)
    }
    pub fn preview(
        screen: &Screen,
        widget: Raw,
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
        preview: Option<Raw>,
        selection: Option<Rect>,
    ) -> Self {
        let pin = role != Role::Capture;
        let editor = Editor::new(image, screen.bounds.w, screen.bounds.h);
        let mut state = Box::new(State {
            editor: RefCell::new(editor),
            queue: RefCell::new(VecDeque::new()),
            active: Cell::new(false),
            pointer: Cell::new(pt(0., 0.)),
            role,
            typing: Cell::new(None),
            selection,
        });
        let data = std::ptr::from_mut(state.as_mut()).cast();
        unsafe {
            let win = gtk_window_new();
            // GTK owns this window until gtk_window_destroy.
            let window = from_glib_borrow::<_, gtk::Window>(win.cast::<gtk::ffi::GtkWindow>());
            crate::icons::attach(&window);
            gtk_window_set_title(win, c"NuxShot".as_ptr());
            gtk_window_set_decorated(win, 0);
            let layer = !capture::x11() && gtk_layer_is_supported() != 0;
            if layer {
                gtk_layer_init_for_window(win);
                gtk_layer_set_namespace(win, c"nuxshot".as_ptr());
                gtk_layer_set_monitor(win, screen.monitor);
                gtk_layer_set_exclusive_zone(win, -1);
                gtk_layer_set_layer(win, if pin { 2 } else { 3 });
                gtk_layer_set_keyboard_mode(
                    win,
                    match role {
                        Role::Progress => 0,
                        Role::Pin => 2,
                        Role::Capture => 1,
                    },
                );
                for edge in 0..4 {
                    gtk_layer_set_anchor(
                        win,
                        edge,
                        (role != Role::Pin || edge == 0 || edge == 2) as i32,
                    )
                }
            } else if !pin || role == Role::Progress {
                gtk_window_fullscreen_on_monitor(win, screen.monitor)
            }
            let area = gtk_drawing_area_new();
            gtk_widget_set_focusable(area, 1);
            gtk_widget_set_cursor_from_name(
                area,
                if pin { c"grab" } else { c"crosshair" }.as_ptr(),
            );
            gtk_drawing_area_set_draw_func(area, draw, data, null_mut());
            let overlay = gtk_overlay_new();
            let background = (role != Role::Progress)
                .then(|| crate::native::Background::new(&state.editor.borrow().image));
            if role == Role::Progress {
                if let Some(widget) = preview {
                    gtk_widget_set_halign(widget, 1);
                    gtk_widget_set_valign(widget, 1);
                }
            }
            if role == Role::Progress {
                gtk_overlay_set_child(overlay, area);
                if let Some(widget) = preview {
                    gtk_overlay_add_overlay(overlay, widget);
                }
            } else if let Some(widget) =
                preview.or_else(|| background.as_ref().map(|host| host.widget()))
            {
                gtk_overlay_set_child(overlay, widget);
                gtk_overlay_add_overlay(overlay, area);
            } else {
                gtk_overlay_set_child(overlay, area);
            }
            gtk_window_set_child(win, overlay);
            let toolbar = (!pin).then(crate::native::Toolbar::new);
            if let Some(bar) = &toolbar {
                gtk_overlay_add_overlay(overlay, bar.widget());
                let hover = gtk_event_controller_motion_new();
                g_signal_connect_data(
                    hover,
                    c"motion".as_ptr(),
                    bar_motion as *const (),
                    data,
                    null_mut(),
                    0,
                );
                gtk_widget_add_controller(bar.widget(), hover);
            }
            let entry = gtk_entry_new();
            gtk_widget_set_halign(entry, 1);
            gtk_widget_set_valign(entry, 1);
            gtk_overlay_add_overlay(overlay, entry);
            gtk_widget_set_visible(entry, 0);
            let bind = |obj, signal: &CStr, callback: *const ()| {
                g_signal_connect_data(obj, signal.as_ptr(), callback, data, null_mut(), 0);
            };
            let gesture = gtk_gesture_click_new();
            gtk_gesture_single_set_button(gesture, 0);
            bind(gesture, c"pressed", press as *const ());
            bind(gesture, c"released", release as *const ());
            if role == Role::Progress {
                // Capture at the window level so clicks over the preview card
                // reach the full-screen confirmation surface as well.
                gtk_event_controller_set_propagation_phase(gesture, 1);
                gtk_widget_add_controller(win, gesture);
            } else {
                gtk_widget_add_controller(area, gesture);
            }
            let pointer = gtk_event_controller_motion_new();
            bind(pointer, c"motion", motion as *const ());
            gtk_widget_add_controller(area, pointer);
            let scroll = gtk_event_controller_scroll_new(1 | 4);
            bind(scroll, c"scroll", wheel as *const ());
            gtk_widget_add_controller(area, scroll);
            let keys = gtk_event_controller_key_new();
            // GTK_PHASE_CAPTURE keeps shortcuts active when NSH buttons have focus.
            gtk_event_controller_set_propagation_phase(keys, 1);
            bind(keys, c"key-pressed", key as *const ());
            gtk_widget_add_controller(win, keys);
            bind(win, c"close-request", close as *const ());
            bind(entry, c"activate", submit as *const ());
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
    }
    pub fn edit(&self) -> std::cell::RefMut<'_, Editor> {
        self.state.editor.borrow_mut()
    }
    pub fn next(&self) -> Option<Event> {
        if let Some(bar) = &self.toolbar {
            bar.sync(&self.state.editor.borrow());
            if let Some(action) = bar.action() {
                unsafe {
                    gtk_widget_grab_focus(self.area);
                }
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
        let area =
            unsafe { from_glib_borrow::<_, gtk::Widget>(self.area.cast::<gtk::ffi::GtkWidget>()) };
        popover.set_parent(&*area);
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
        action.flatten()
    }
    pub fn present(&self) {
        unsafe {
            gtk_window_present(self.win);
            gtk_widget_grab_focus(self.area);
        }
    }
    pub fn hide(&self) {
        unsafe { gtk_widget_set_visible(self.win, 0) }
    }
    pub fn redraw(&self) {
        unsafe { gtk_widget_queue_draw(self.area) }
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
        let b = self.edit().bounds;
        unsafe {
            gtk_editable_set_text(self.entry, c"".as_ptr());
            gtk_widget_set_margin_start(self.entry, p.x.min(b.w - 215.).max(0.) as i32);
            gtk_widget_set_margin_top(
                self.entry,
                (p.y - 18.).clamp(0., (b.h - 40.).max(0.)) as i32,
            );
            gtk_widget_set_visible(self.entry, 1);
            gtk_widget_grab_focus(self.entry);
        }
    }
    pub fn finish_text(&self, commit: bool) {
        let Some(at) = self.state.typing.take() else {
            return;
        };
        unsafe {
            if commit {
                let value = CStr::from_ptr(gtk_editable_get_text(self.entry))
                    .to_string_lossy()
                    .into_owned();
                self.edit().text(at, value);
            }
            gtk_widget_set_visible(self.entry, 0);
            gtk_widget_grab_focus(self.area);
        }
        self.redraw();
    }
    pub fn place(&self, s: &Screen, p: Point, w: i32, h: i32, first: bool) {
        unsafe {
            if self.state.role == Role::Progress {
                if let Some(widget) = self.preview {
                    gtk_widget_set_margin_start(widget, p.x as i32);
                    gtk_widget_set_margin_top(widget, p.y as i32);
                    gtk_widget_set_size_request(widget, w, h);
                }
            } else {
                gtk_window_set_default_size(self.win, w, h);
            }
            if self.layer && self.state.role != Role::Progress {
                gtk_layer_set_margin(self.win, 0, p.x as i32);
                gtk_layer_set_margin(self.win, 2, p.y as i32);
            }
            if first && self.state.role == Role::Progress {
                gtk_widget_set_visible(self.win, 1);
            } else if first {
                self.present()
            }
            if capture::x11() && self.state.role != Role::Progress {
                x11::place(
                    self.win,
                    (s.bounds.x + p.x) as i32 * s.scale,
                    (s.bounds.y + p.y) as i32 * s.scale,
                    first,
                );
            }
        }
    }

    fn run_pin_action(&self, action: PinAction) -> Result<bool> {
        let editor = self.edit();
        match action {
            PinAction::Edit => {
                let path = crate::output::save(&editor.image)?;
                Command::new(std::env::current_exe()?)
                    .args(["edit", path.to_string_lossy().as_ref()])
                    .spawn()?;
                Ok(false)
            }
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
                crate::output::text(&value)?;
                crate::output::success(&format!("已复制 {} 个字符", value.chars().count()));
                Ok(false)
            }
            PinAction::Close => Ok(true),
        }
    }
    pub fn pin(&self, s: &Screen, mut origin: Point, scale: f64) -> Result<()> {
        let (w, h) = {
            let e = self.edit();
            (e.image.w as f64, e.image.h as f64)
        };
        let max = (s.bounds.w / w).min(s.bounds.h / h).min(8.);
        let min = (35. / w.max(h)).min(max);
        let prefs = crate::preferences::current();
        let mut zoom = (scale * f64::from(prefs.zoom) / 100.).clamp(min, max);
        let mut opacity = f64::from(prefs.opacity) / 100.;
        unsafe { gtk_widget_set_opacity(self.win, opacity) }
        let mut drag = None;
        let mut first = true;
        loop {
            let (width, height) = ((w * zoom).round().max(1.), (h * zoom).round().max(1.));
            origin.x = origin.x.clamp(0., (s.bounds.w - width).max(0.));
            origin.y = origin.y.clamp(0., (s.bounds.h - height).max(0.));
            self.place(s, origin, width as i32, height as i32, first);
            first = false;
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
                        if let Some(action) = self.pin_menu()
                            && self.run_pin_action(action)?
                        {
                            return Ok(());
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
                        unsafe { gtk_widget_set_opacity(self.win, opacity) }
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
        }
    }
}
