//! Native Shell owns the frozen desktop texture. GTK overlays a transparent
//! input and annotation surface so moving the pointer never re-uploads it.
use crate::graphics::{Image, Raw};
use nsh_core::{
    element::{AnyValue, ImageSrc, NoEvent, PropError, PropSpec, Root, TsTypes},
    prelude::*,
};
use nsh_platform_linux::{App, AppView, gtk4::glib::object::ObjectType};
use std::{rc::Rc, sync::Arc};

#[derive(Clone)]
struct Data<T>(Option<Arc<T>>);
type Snapshot = Data<ImageSrc>;
impl<T> PartialEq for Data<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}
impl<T: Clone + 'static> Props for Data<T> {
    fn initial() -> Self {
        Self(None)
    }
    fn spec(_: &mut TsTypes) -> Vec<PropSpec> {
        Vec::new()
    }
    fn set(&mut self, key: &str, value: Option<AnyValue>) -> Result<bool, PropError> {
        ().set(key, value)
    }
    fn set_children(&mut self, _: Children) -> bool {
        false
    }
    fn set_slot(&mut self, _: &str, _: Option<Slot>) -> bool {
        false
    }
}
struct Desktop;
impl Component for Desktop {
    type Props = Snapshot;
    type Event = NoEvent;
    fn view(props: Snapshot, _: Scope<NoEvent>) -> impl IntoElement {
        let mut root = view().w_full().h_full();
        if let Some(source) = props.0 {
            let frame = image(source.as_ref().clone())
                .object_fit(ResizeMode::Stretch)
                .w_full()
                .h_full();
            root = root.child(frame);
        }
        root
    }
}

pub struct Background(Rc<AppView>);
impl Background {
    pub fn new(bitmap: &Image) -> Self {
        let mut rgba = bitmap.pixels().to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let texture = Arc::new(ImageSrc::rgba(bitmap.w as u32, bitmap.h as u32, rgba));
        let app = app_view();
        let root = Root::new::<Desktop>(move || Data(Some(texture.clone())));
        app.load(App::Rust(root));
        Self(app)
    }
    pub fn widget(&self) -> Raw {
        self.0.widget().as_ptr().cast()
    }
}

use crate::{
    editor::{Action, Editor},
    panel,
};
use nsh_core::element::on_host_event;
use nsh_platform_linux::{
    AppOptions,
    gtk4::{self as gtk, prelude::WidgetExt},
};
use std::{cell::Cell, sync::mpsc};

use nsh_engine::{Bundle, Policy};
use serde_json::json;
pub fn frontend(source: &str) -> App {
    let policy = Policy {
        declared: Some(
            nsh_core::access::Capabilities::from_json(&json!({"host":true})).unwrap_or_default(),
        ),
        ..Default::default()
    };
    App::Js(Bundle::source(source.to_owned()).with_policy(policy))
}

pub(crate) fn app_view() -> Rc<AppView> {
    AppView::new(AppOptions {
        title: "NuxShot".into(),
        app_id: "io.github.sun2ot.nuxshot".into(),
        ..Default::default()
    })
}

// Build transparent high-DPI glyphs once. NSH owns layout, selection,
// hover, accessibility and activation for all eighteen toolbar controls.
fn glyph(action: Action) -> ImageSrc {
    let mut icon = match Image::new(48, 48) {
        Ok(icon) => icon,
        Err(_) => return ImageSrc::rgba(48, 48, vec![0; 48 * 48 * 4]),
    };
    {
        let c = icon.canvas();
        c.translate(24., 24.);
        c.scale(2., 2.);
        panel::icon(&c, action, 0xffffff);
    }
    let mut pixels = icon.pixels().to_vec();
    for p in pixels.as_chunks_mut::<4>().0 {
        p[..3].copy_from_slice(if action == Action::Copy {
            &[17, 26, 41]
        } else {
            &[241, 246, 255]
        });
    }
    ImageSrc::rgba(48, 48, pixels)
}

fn controls(tx: mpsc::Sender<Action>) -> Root {
    let channel = Arc::new(tx);
    Root::new::<Controls>(move || Data(Some(channel.clone())))
}
struct Controls;
impl Component for Controls {
    type Props = Data<mpsc::Sender<Action>>;
    type Event = NoEvent;
    fn view(props: Self::Props, _: Scope<NoEvent>) -> impl IntoElement {
        let cols = signal(18usize);
        let selected = signal(0usize);
        let hovered = signal(usize::MAX);
        let undo = signal(false);
        let redo = signal(false);
        on_host_event("tools", move |v| {
            cols.set(v[0].as_u64().unwrap_or(18).max(1) as usize);
            selected.set(v[1].as_u64().unwrap_or_default() as usize);
            hovered.set(v[2].as_u64().unwrap_or(u64::MAX) as usize);
            undo.set(v[3].as_bool().unwrap_or(false));
            redo.set(v[4].as_bool().unwrap_or(false));
        });
        let mut row = view().w_full().h_full().bg(rgba(0x111a29ff));
        for (i, (action, label)) in panel::TOOLS.into_iter().enumerate() {
            let enabled = move || match action {
                Action::Undo => undo.get(),
                Action::Redo => redo.get(),
                _ => true,
            };
            let sender = props.0.clone();
            let control = nsh_base::button()
                .absolute()
                .left(move || px((i % cols.get()) as f32 * 35. + 1.))
                .top(move || px((i / cols.get()) as f32 * 35. + 1.))
                .w(px(33.))
                .h(px(33.))
                .rounded(px(8.))
                .items_center()
                .justify_center()
                .accessibility_label(label.to_owned())
                .disabled(move || !enabled())
                .selected(move || selected.get() == i)
                .opacity(move || if enabled() { 1. } else { 0.42_f32 })
                .bg(move || {
                    rgba(if action == Action::Copy {
                        0x51eed1ff
                    } else if selected.get() == i {
                        0x16685fff
                    } else if hovered.get() == i {
                        0x34465bff
                    } else {
                        0x111a29ff
                    })
                })
                .child(image(glyph(action)).w(px(24.)).h(px(24.)))
                .on_press(move || {
                    if let Some(tx) = &sender {
                        let _ = tx.send(action);
                        gtk::glib::MainContext::default().wakeup();
                    }
                });
            row = row.child(control);
        }
        row
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ToolbarState {
    bounds: crate::graphics::Rect,
    selected: usize,
    hovered: usize,
    undo: bool,
    redo: bool,
}
pub struct Toolbar {
    view: Rc<AppView>,
    input: mpsc::Receiver<Action>,
    last: Cell<Option<ToolbarState>>,
}
impl Toolbar {
    pub fn new() -> Self {
        let view = app_view();
        let (tx, input) = mpsc::channel();
        let widget = view.widget();
        widget.set_halign(gtk::Align::Start);
        widget.set_valign(gtk::Align::Start);
        widget.set_visible(false);
        view.load(App::Rust(controls(tx)));
        Self {
            view,
            input,
            last: Cell::new(None),
        }
    }
    pub fn widget(&self) -> Raw {
        self.view.widget().as_ptr().cast()
    }
    pub fn action(&self) -> Option<Action> {
        self.input.try_recv().ok()
    }
    pub fn sync(&self, e: &Editor) {
        let Some(bounds) = panel::buttons(e) else {
            if self.last.take().is_some() {
                self.view.widget().set_visible(false)
            }
            return;
        };
        let index = |a| {
            panel::TOOLS
                .iter()
                .position(|item| Some(item.0) == a)
                .unwrap_or(usize::MAX)
        };
        let info = ToolbarState {
            bounds,
            selected: index(Some(Action::Tool(e.tool))),
            hovered: index(panel::hit(e, e.cursor)),
            undo: e.can_undo(),
            redo: e.can_redo(),
        };
        if self.last.replace(Some(info)) == Some(info) {
            return;
        }
        let widget = self.view.widget();
        widget.set_size_request(bounds.w as i32, bounds.h as i32);
        widget.set_margin_start(bounds.x.round().max(0.) as i32);
        widget.set_margin_top(bounds.y.round().max(0.) as i32);
        let data = nsh_core::JsonValue::Array(vec![
            ((bounds.w / 35.) as usize).into(),
            info.selected.into(),
            info.hovered.into(),
            info.undo.into(),
            info.redo.into(),
        ]);
        let _ = self.view.host().send("tools", data);
        widget.set_visible(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::{ApproxTextEngine, EventKind, EventPayload, MountBatch, MountItem, Size};
    use nsh_engine::{EngineConfig, LocalEngine, MountSink};
    struct Sink(mpsc::Sender<MountBatch>);
    impl MountSink for Sink {
        fn submit(&self, batch: MountBatch) {
            self.0.send(batch).unwrap()
        }
    }

    #[test]
    fn shell_mounts_toolbar_and_delivers_copy() {
        let (tx, batches) = mpsc::channel();
        let (sender, replies) = mpsc::channel();
        let mut config = EngineConfig::new(App::Rust(controls(sender)));
        let host = config.host.clone();
        config.viewport = Size::new(px(630.), px(35.));
        let mut engine = LocalEngine::start(config, ApproxTextEngine, Sink(tx)).unwrap();
        let items: Vec<_> = batches.try_iter().flat_map(|batch| batch.items).collect();
        assert_eq!(
            items
                .iter()
                .filter(|i| matches!(i, MountItem::Image { .. }))
                .count(),
            panel::TOOLS.len()
        );
        let copy = items
            .iter()
            .find_map(|item| match item {
                MountItem::Frame { id, frame }
                    if frame.origin.x.0 == 596. && frame.size.width.0 == 33. =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .expect("copy button at the right edge");
        engine
            .control()
            .dispatch_event(copy, EventKind::Press, EventPayload::None);
        engine.pump();
        assert_eq!(replies.try_recv().unwrap(), Action::Copy);

        host.send(
            "tools",
            nsh_core::JsonValue::Array(vec![
                9.into(),
                1.into(),
                9.into(),
                true.into(),
                false.into(),
            ]),
        )
        .unwrap();
        engine.pump();
        let undo = batches
            .try_iter()
            .flat_map(|batch| batch.items)
            .find_map(|item| match item {
                MountItem::Frame { id, frame }
                    if frame.origin.x.0 == 1.
                        && frame.origin.y.0 == 36.
                        && frame.size.width.0 == 33. =>
                {
                    Some(id)
                }
                _ => None,
            })
            .expect("undo moves to the second row on narrow screens");
        engine
            .control()
            .dispatch_event(undo, EventKind::Press, EventPayload::None);
        engine.pump();
        assert_eq!(replies.try_recv().unwrap(), Action::Undo);
    }
}
