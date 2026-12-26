use crate::shortcuts::{self, Settings};
use nsh_engine::{App, Bundle, Policy};
use serde_json::{Value, json};

pub const UI: &str = include_str!(concat!(env!("OUT_DIR"), "/App.js"));

pub fn controls() -> nsh_core::element::Registry {
    nsh_base::registry_of([
        nsh_base::parts::core as nsh_base::parts::Part,
        nsh_base::parts::fields,
    ])
}

pub fn parameters(
    settings: &Settings,
    tray: bool,
    logo: Option<String>,
) -> serde_json::Map<String, Value> {
    let shortcuts = shortcuts::ShortcutAction::ALL
        .map(|a| json!({"label":a.label(),"description":a.description()}));
    json!({
        "shortcuts": shortcuts,
        "settings": settings,
        "defaults": Settings::default(),
        "logo": logo,
        "tray": tray,
        "platform": crate::platform::current_status(tray),
        "version": env!("CARGO_PKG_VERSION")
    })
    .as_object()
    .cloned()
    .unwrap_or_default()
}

pub fn frontend(source: &str) -> App {
    let policy = Policy {
        declared: Some(
            nsh_core::access::Capabilities::from_json(&json!({"host":true})).unwrap_or_default(),
        ),
        ..Default::default()
    };
    App::Js(Bundle::source(source.to_owned()).with_policy(policy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::{
        ApproxTextEngine, EventKind, EventPayload, MountBatch, MountItem, Size, geometry::px,
    };
    use nsh_engine::{EngineConfig, LocalEngine, MountSink};
    use std::sync::mpsc;
    struct Sink(mpsc::Sender<MountBatch>);
    impl MountSink for Sink {
        fn submit(&self, batch: MountBatch) {
            self.0.send(batch).unwrap();
        }
        fn report_error(&self, message: &str) {
            panic!("{message}");
        }
    }
    #[test]
    fn tsx_switch_and_shortcut_reach_save_handler() {
        let (tx, batches) = mpsc::channel();
        let (sender, saves) = mpsc::channel();
        let mut config = EngineConfig::new(frontend(UI));
        config.viewport = Size::new(px(900.), px(660.));
        config.ui_sets = vec![controls()];
        config
            .host
            .set_params(parameters(&Settings::default(), true, None));
        config.host.handle("save", move |call| {
            sender.send(call.data().clone()).unwrap();
            call.resolve(json!({"settings": Settings::default(), "warning":""}));
        });
        let mut engine = LocalEngine::start(config, ApproxTextEngine, Sink(tx)).unwrap();
        let mut nodes = std::collections::HashMap::new();
        let mut dispatch = |name: &str, kind, data| {
            for item in batches.try_iter().flat_map(|batch| batch.items) {
                if let MountItem::ViewProps { id, props } = item
                    && let Some(test) = props.test_id.as_ref()
                {
                    nodes.insert(test.to_string(), id);
                }
            }
            engine.control().dispatch_event(nodes[name], kind, data);
            engine.pump();
        };
        dispatch("auto_save", EventKind::Press, EventPayload::None);
        dispatch("page-4", EventKind::Press, EventPayload::None);
        dispatch("shortcut-0", EventKind::Focus, EventPayload::None);
        let mut key = nsh_core::KeyEvent::default();
        key.key = "k".into();
        key.code = "KeyK".into();
        key.modifiers.ctrl = true;
        key.modifiers.alt = true;
        key.default_prevented = true;
        dispatch("shortcut-0", EventKind::KeyDown, EventPayload::Key(key));
        dispatch("settings-save", EventKind::Press, EventPayload::None);
        let settings: Settings = serde_json::from_value(saves.try_recv().unwrap()).unwrap();
        assert!(settings.preferences.auto_save);
        assert_eq!(settings.shortcuts[0], "ctrl+alt+k");
    }
}
