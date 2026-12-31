use crate::output;
use ksni::{MenuItem, blocking::TrayMethods, menu::StandardItem};
use std::{env, fs, path::PathBuf};

pub struct Tray {
    icon: String,
    pixmaps: Vec<ksni::Icon>,
}

pub fn launch(command: &'static str) {
    std::thread::spawn(move || {
        let status = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).arg(command).status());
        if let Err(e) = status {
            output::notify(&e.to_string())
        }
    });
}

fn item(name: &str, icon: &str, command: &'static str) -> MenuItem<Tray> {
    StandardItem {
        label: name.into(),
        icon_name: icon.into(),
        activate: Box::new(move |_, _| launch(command)),
        ..Default::default()
    }
    .into()
}

fn from_kdeglobals(text: &str) -> Option<bool> {
    let mut section = "";
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        if section != "Colors:Window" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "BackgroundNormal" {
            continue;
        }
        let channels: Vec<u32> = value
            .split(',')
            .filter_map(|channel| channel.trim().parse().ok())
            .collect();
        if channels.len() >= 3 {
            let luminance = (channels[0] * 299 + channels[1] * 587 + channels[2] * 114) / 1000;
            return Some(luminance < 128);
        }
    }
    None
}

fn selected_icon() -> &'static str {
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        });
    let dark = config
        .and_then(|dir| fs::read_to_string(dir.join("kdeglobals")).ok())
        .and_then(|text| from_kdeglobals(&text))
        .or_else(|| {
            env::var("GTK_THEME")
                .ok()
                .map(|theme| theme.to_ascii_lowercase().contains("dark"))
        })
        .unwrap_or(false);
    icon_for(dark)
}

fn icon_for(dark: bool) -> &'static str {
    if dark {
        "nuxshot-tray-dark"
    } else {
        "nuxshot-tray-light"
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "nuxshot".into()
    }
    fn title(&self) -> String {
        "NuxShot".into()
    }
    fn icon_name(&self) -> String {
        self.icon.clone()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmaps.clone()
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        launch(
            if crate::shortcuts::Settings::load()
                .unwrap_or_default()
                .preferences
                .tray_capture
            {
                "capture"
            } else {
                "settings"
            },
        )
    }
    fn secondary_activate(&mut self, _: i32, _: i32, _: Option<String>) {
        launch("capture")
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            item("打开控制中心", "preferences-desktop", "settings"),
            MenuItem::Separator,
            item("截取区域", "edit-select", "capture"),
            item("延迟截图", "appointment-new", "delay"),
            item("复制全屏", "view-fullscreen", "full"),
            item("复制活动窗口", "window", "window"),
            item("剪贴板贴图", "edit-paste", "pin"),
            MenuItem::Separator,
            item("打开截图目录", "folder-pictures", "pictures"),
            MenuItem::Separator,
            StandardItem {
                label: "退出托盘".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_, _| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn() -> anyhow::Result<ksni::blocking::Handle<Tray>> {
    let icon = selected_icon();
    let tray = Tray {
        icon: icon.to_owned(),
        pixmaps: crate::icons::tray(icon),
    };
    tray.spawn()
        .map_err(|error| anyhow::anyhow!("无法创建托盘图标：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_variant_follows_window_brightness() {
        assert_eq!(
            from_kdeglobals("[Colors:Window]\nBackgroundNormal=32,35,44\n"),
            Some(true)
        );
        assert_eq!(
            from_kdeglobals("[Colors:Window]\nBackgroundNormal=242,244,248\n"),
            Some(false)
        );
        assert_eq!(icon_for(true), "nuxshot-tray-dark");
        assert_eq!(icon_for(false), "nuxshot-tray-light");
        for icon in [
            include_str!("../assets/icons/nuxshot.svg"),
            include_str!("../assets/icons/nuxshot-tray-dark.svg"),
            include_str!("../assets/icons/nuxshot-tray-light.svg"),
        ] {
            assert!(icon.contains("<svg") && icon.contains("</svg>"));
        }
    }
}
