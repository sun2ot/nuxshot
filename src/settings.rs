//! NSH runs the TSX application. GTK owns the window and the desktop event loop.
use crate::{
    native,
    shortcuts::{self, Settings},
    tray, window,
};
use anyhow::{Result, ensure};
use futures_channel::mpsc;
use futures_util::StreamExt;
use nsh_engine::{HostCall, HostChannel};
use nsh_platform_linux::gtk4::{self as gtk, gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{process::Command, time::Duration};

const UI: &str = include_str!(concat!(env!("OUT_DIR"), "/App.js"));

fn controls() -> nsh_core::element::Registry {
    nsh_base::registry_of([
        nsh_base::parts::core as nsh_base::parts::Part,
        nsh_base::parts::fields,
    ])
}

fn parameters(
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

fn connect() -> Result<zbus::blocking::Connection> {
    let connection = zbus::blocking::connection::Builder::session()?
        .method_timeout(Duration::from_secs(3))
        .build()?;
    shortcuts::start_listener(connection.clone(), |action| tray::launch(action.command()))?;
    Ok(connection)
}

fn start_worker(host: &HostChannel, initial: Settings) {
    let (sender, requests) = std::sync::mpsc::channel::<HostCall>();
    host.handle("save", move |call| {
        let _ = sender.send(call);
    });
    let host = host.clone();
    // Serialize writes and keep the registering connection alive for KDE.
    std::thread::spawn(move || {
        let mut connection = None;
        let mut apply = |settings: &Settings| -> Result<()> {
            if connection.is_none() {
                connection = Some(connect()?);
            }
            let Some(connection) = connection.as_ref() else {
                return Err(anyhow::anyhow!("快捷键 D-Bus 连接未建立"));
            };
            let provider =
                crate::platform::linux_shortcuts::KdeGlobalShortcuts::new(connection.clone());
            let bindings = shortcuts::bindings(settings)?;
            use crate::platform::sdk::ShortcutProvider;
            provider
                .register(&bindings)
                .map_err(|error| anyhow::anyhow!(error.to_string()))
        };
        let mut report = |settings: &Settings| match apply(settings) {
            Ok(()) => String::new(),
            Err(error) => {
                eprintln!("NuxShot: {error:#}");
                format!("KDE 快捷键：{error}")
            }
        };

        let _ = host.send("shortcuts", json!(report(&initial)));
        drop(host);
        for call in requests {
            let save = || -> Result<Settings> {
                let mut next: Settings = serde_json::from_value(call.data().clone())?;
                next.normalize()?;
                next.save()?;
                Ok(next)
            };
            match save() {
                Ok(next) => call.resolve(json!({"warning":report(&next),"settings":next})),
                Err(error) => call.reject(error.to_string()),
            }
        }
    });
}

fn launch(command: &str) -> Result<()> {
    if command == "kde" {
        Command::new("systemsettings")
            .arg("kcm_keys")
            .status()
            .or_else(|_| Command::new("kcmshell6").arg("kcm_keys").status())?;
    } else {
        ensure!(
            matches!(
                command,
                "capture" | "delay" | "window" | "full" | "pin" | "pictures"
            ),
            "未知操作"
        );
        ensure!(
            Command::new(std::env::current_exe()?)
                .arg(command)
                .status()?
                .success(),
            "操作失败"
        );
    }
    Ok(())
}

fn actions(host: &HostChannel, window: gtk::Window) {
    let (sender, mut receiver) = mpsc::unbounded();
    for name in ["launch", "directory"] {
        let sender = sender.clone();
        host.handle(name, move |call| {
            let _ = sender.unbounded_send(call);
        });
    }
    glib::spawn_future_local(async move {
        while let Some(call) = receiver.next().await {
            if call.name() == "directory" {
                let dialog = gtk::FileDialog::builder().title("截图保存目录").build();
                let path = dialog
                    .select_folder_future(Some(&window))
                    .await
                    .ok()
                    .and_then(|file| file.path());
                call.resolve(json!(path));
                continue;
            }
            let command = call.data().as_str().unwrap_or_default().to_owned();
            let capture = matches!(command.as_str(), "capture" | "delay" | "window" | "full");
            if capture {
                window.set_visible(false);
            }
            let parent = window.clone();
            glib::spawn_future_local(async move {
                if capture {
                    glib::timeout_future(Duration::from_millis(160)).await;
                }
                let result = gio::spawn_blocking(move || launch(&command)).await;
                if capture {
                    parent.present();
                }
                match result {
                    Ok(Ok(())) => call.resolve(Value::Null),
                    Ok(Err(error)) => call.reject(error.to_string()),
                    Err(_) => call.reject("启动操作失败"),
                }
            });
        }
    });
}

pub fn run(background: bool) -> Result<()> {
    window::init()?;
    let app = gio::Application::new(
        Some("io.github.sun2ot.nuxshot"),
        gio::ApplicationFlags::empty(),
    );
    app.register(gio::Cancellable::NONE)?;
    if app.is_remote() {
        if !background {
            app.activate();
        }
        return Ok(());
    }
    let _hold = app.hold();
    use crate::platform::sdk::TrayProvider;
    let tray = crate::platform::linux_tray::StatusNotifierTray
        .start()
        .map_err(|error| eprintln!("{error}"))
        .ok();
    let window = gtk::Window::builder()
        .title("NuxShot 控制中心")
        .icon_name("nuxshot")
        .default_width(900)
        .default_height(660)
        .hide_on_close(tray.is_some())
        .build();
    crate::icons::attach(&window);
    window.set_size_request(740, 510);
    let app_exit = app.clone();
    if tray.is_none() {
        window.connect_close_request(move |_| {
            app_exit.quit();
            glib::Propagation::Proceed
        });
    }
    nsh_platform_linux::set_ui_sets(vec![controls()]);
    let view = native::app_view();
    let host = view.host();
    let settings = Settings::load().unwrap_or_else(|error| {
        eprintln!("{error:#}");
        Settings::default()
    });
    host.set_params(parameters(&settings, tray.is_some(), crate::icons::logo()));
    actions(&host, window.clone());
    start_worker(&host, settings);
    window.set_child(Some(&view.widget()));
    view.load(native::frontend(UI));
    let silent = std::cell::Cell::new(background && tray.is_some());
    app.connect_activate(move |_| {
        if !silent.replace(false) {
            window.present();
        }
    });
    app.run_with_args(&["nuxshot"]);
    view.stop();
    Ok(())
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
        let mut config = EngineConfig::new(native::frontend(UI));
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
