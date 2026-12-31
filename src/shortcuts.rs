//! Persistent shortcut settings and KDE's session-bus global shortcut service.
use crate::platform::core::ShortcutBinding;
use crate::preferences::Preferences;
use anyhow::{Context, Result, anyhow, bail};
use nsh_core::keymap::{Key, Keystroke};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
#[cfg(target_os = "linux")]
use zbus::{Connection, Proxy};

#[cfg(target_os = "linux")]
pub const COMPONENT: &str = "nuxshot";
#[cfg(target_os = "linux")]
const SERVICE: &str = "org.kde.kglobalaccel";
#[cfg(target_os = "linux")]
const OBJECT: &str = "/kglobalaccel";
#[cfg(target_os = "linux")]
const INTERFACE: &str = "org.kde.KGlobalAccel";
#[cfg(all(test, target_os = "linux"))]
const COMPONENT_INTERFACE: &str = "org.kde.kglobalaccel.Component";
const SHIFT_MODIFIER: u32 = 0x0200_0000;
const CTRL_MODIFIER: u32 = 0x0400_0000;
const ALT_MODIFIER: u32 = 0x0800_0000;
const META_MODIFIER: u32 = 0x1000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Capture,
    Pin,
    Full,
    Window,
}

impl ShortcutAction {
    pub const ALL: [Self; 4] = [Self::Capture, Self::Pin, Self::Full, Self::Window];

    pub const fn index(self) -> usize {
        match self {
            Self::Capture => 0,
            Self::Pin => 1,
            Self::Full => 2,
            Self::Window => 3,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Pin => "pin",
            Self::Full => "full",
            Self::Window => "window",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Capture => "区域截图",
            Self::Pin => "剪贴板贴图",
            Self::Full => "全屏截图",
            Self::Window => "活动窗口",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Capture => "框选任意区域，进入标注与取色编辑器",
            Self::Pin => "把剪贴板中的图像贴到桌面",
            Self::Full => "复制整个桌面的画面",
            Self::Window => "复制当前活动窗口",
        }
    }

    pub const fn command(self) -> &'static str {
        self.id()
    }

    pub const fn default_keys(self) -> &'static str {
        match self {
            Self::Capture => "ctrl+alt+s",
            Self::Pin => "ctrl+alt+v",
            Self::Full => "ctrl+alt+f",
            Self::Window => "ctrl+alt+w",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub preferences: Preferences,
    pub shortcuts: [String; 4],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            preferences: Preferences::default(),
            shortcuts: ShortcutAction::ALL.map(|action| action.default_keys().to_owned()),
        }
    }
}

impl Settings {
    #[cfg(test)]
    pub fn from_values(values: [String; 4]) -> Self {
        Self {
            shortcuts: values,
            ..Self::default()
        }
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&settings_path()?)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let mut settings = Self::default();
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(settings),
            Err(error) => {
                return Err(error).with_context(|| format!("无法读取 {}", path.display()));
            }
        };
        let mut section = "";
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                section = &line[1..line.len() - 1];
                continue;
            }
            if section == "general"
                && let Some(json) = line.strip_prefix("preferences=")
            {
                settings.preferences = serde_json::from_str(json).context("无法读取偏好设置")?;
                settings.preferences.validate()?;
            }
            if section != "shortcuts" {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some(action) = ShortcutAction::from_id(key.trim()) else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() || parse_keystroke(value).is_ok() {
                settings.shortcuts[action.index()] = value.to_owned();
            }
        }
        if settings.normalize().is_err() {
            settings.shortcuts = Self::default().shortcuts;
        }
        Ok(settings)
    }

    pub fn save(&self) -> Result<()> {
        Self::save_to(self, &settings_path()?)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let mut normalized = self.clone();
        normalized.normalize()?;
        let parent = path.parent().context("配置路径缺少父目录")?;
        fs::create_dir_all(parent)?;
        if path.is_file() {
            let backup = Self::backup_path(path);
            fs::copy(path, &backup)
                .with_context(|| format!("无法创建配置备份 {}", backup.display()))?;
        }
        let mut file = NamedTempFile::new_in(parent)?;
        writeln!(file, "[shortcuts]")?;
        for action in ShortcutAction::ALL {
            writeln!(
                file,
                "{}={}",
                action.id(),
                normalized.shortcuts[action.index()]
            )?;
        }
        writeln!(file, "[general]")?;
        writeln!(
            file,
            "preferences={}",
            serde_json::to_string(&normalized.preferences)?
        )?;
        file.as_file_mut().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    /// Returns the sidecar backup created by the last successful save.
    pub fn backup_path(path: &Path) -> PathBuf {
        let mut backup = path.as_os_str().to_owned();
        backup.push(".bak");
        PathBuf::from(backup)
    }

    /// Restores the sidecar backup using the same atomic replacement path as
    /// normal saves. The backup remains available for a second rollback.
    #[allow(dead_code)]
    pub fn rollback_from(path: &Path) -> Result<()> {
        let backup = Self::backup_path(path);
        let content =
            fs::read(&backup).with_context(|| format!("无法读取配置备份 {}", backup.display()))?;
        let parent = path.parent().context("配置路径缺少父目录")?;
        fs::create_dir_all(parent)?;
        let mut file = NamedTempFile::new_in(parent)?;
        file.write_all(&content)?;
        file.as_file_mut().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    pub fn normalize(&mut self) -> Result<()> {
        self.preferences.validate()?;
        let mut used: Vec<(i32, ShortcutAction)> = Vec::new();
        for action in ShortcutAction::ALL {
            let index = action.index();
            let value = self.shortcuts[index].trim().to_owned();
            if value.is_empty() {
                self.shortcuts[index].clear();
                continue;
            }
            let stroke = Keystroke::parse_with(&value, false)
                .map_err(|_| anyhow!("无法识别“{}”的快捷键格式", action.label()))?;
            if !(stroke.modifiers.ctrl
                || stroke.modifiers.alt
                || stroke.modifiers.cmd
                || matches!(stroke.key, Key::F(_)))
            {
                bail!(
                    "“{}”需要 Ctrl、Alt、Meta 或功能键，不能使用单个普通按键",
                    action.label()
                );
            }
            let code =
                qt_key(stroke).with_context(|| format!("“{}”的按键不受支持", action.label()))?;
            if let Some((_, previous)) = used.iter().find(|(used, _)| *used == code) {
                bail!(
                    "“{}”与“{}”不能使用相同的快捷键",
                    previous.label(),
                    action.label()
                );
            }
            used.push((code, action));
            self.shortcuts[index] = stroke.to_string();
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn settings_path() -> Result<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
        .context("未找到用户配置目录")?;
    Ok(base.join("nuxshot").join("settings.ini"))
}

#[cfg(windows)]
fn settings_path() -> Result<PathBuf> {
    let base = env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .context("未找到 APPDATA")?;
    Ok(PathBuf::from(base).join("NuxShot/settings.ini"))
}

fn parse_keystroke(value: &str) -> Result<Keystroke> {
    Keystroke::parse_with(value, false).map_err(|error| anyhow!("快捷键格式错误：{error}"))
}

fn qt_key(stroke: Keystroke) -> Option<i32> {
    let mut code = match stroke.key {
        Key::Char(character) if character.is_ascii_alphanumeric() => {
            character.to_ascii_uppercase() as u32
        }
        Key::Char(character) if character.is_ascii() => character as u32,
        Key::Enter => 0x0100_0004,
        Key::Escape => 0x0100_0000,
        Key::Tab => 0x0100_0001,
        Key::Backspace => 0x0100_0003,
        Key::Delete => 0x0100_0007,
        Key::Insert => 0x0100_0006,
        Key::Left => 0x0100_0012,
        Key::Up => 0x0100_0013,
        Key::Right => 0x0100_0014,
        Key::Down => 0x0100_0015,
        Key::PageUp => 0x0100_0016,
        Key::PageDown => 0x0100_0017,
        Key::Home => 0x0100_0010,
        Key::End => 0x0100_0011,
        Key::F(number @ 1..=24) => 0x0100_002f + u32::from(number),
        _ => return None,
    };
    let modifiers = stroke.modifiers;
    if modifiers.shift {
        code |= SHIFT_MODIFIER;
    }
    if modifiers.ctrl {
        code |= CTRL_MODIFIER;
    }
    if modifiers.alt {
        code |= ALT_MODIFIER;
    }
    if modifiers.cmd {
        code |= META_MODIFIER;
    }
    Some(code as i32)
}

#[cfg(target_os = "linux")]
fn action_descriptor(action: ShortcutAction) -> Vec<String> {
    vec![
        COMPONENT.to_owned(),
        action.id().to_owned(),
        "NuxShot".to_owned(),
        action.label().to_owned(),
    ]
}

pub fn bindings(settings: &Settings) -> Result<Vec<ShortcutBinding>> {
    let mut checked = settings.clone();
    checked.normalize()?;
    Ok(ShortcutAction::ALL
        .into_iter()
        .map(|action| ShortcutBinding {
            id: action.id().into(),
            accelerator: checked.shortcuts[action.index()].clone(),
            action: action.label().into(),
        })
        .collect())
}

/// Applies data-only shortcut bindings. Platform adapters call this function;
/// settings parsing and persistence stay outside the provider.
#[cfg(target_os = "linux")]
pub fn apply_bindings(connection: &Connection, bindings: &[ShortcutBinding]) -> Result<()> {
    zbus::block_on(async {
        let proxy = Proxy::new(connection, SERVICE, OBJECT, INTERFACE)
            .await
            .context("无法连接 KDE 全局快捷键服务")?;
        let mut conflicts = Vec::new();
        // Migrate only v0.3 desktop shortcuts still bound to our original defaults.
        for (action, shortcut_id) in [
            (ShortcutAction::Capture, "_launch"),
            (ShortcutAction::Pin, "Pin"),
        ] {
            let id = vec!["nuxshot.desktop", shortcut_id, "NuxShot", action.label()];
            let previous: Vec<i32> = proxy.call("shortcut", &id).await?;
            if previous
                == [qt_key(parse_keystroke(action.default_keys())?).context("无效的默认快捷键")?]
            {
                proxy
                    .call_method("setForeignShortcut", &(id, Vec::<i32>::new()))
                    .await?;
            }
        }
        for binding in bindings {
            let action = ShortcutAction::from_id(&binding.id)
                .with_context(|| format!("未知快捷键动作 {}", binding.id))?;
            let descriptor = action_descriptor(action);
            proxy
                .call::<_, _, ()>("doRegister", &(descriptor.clone(),))
                .await
                .with_context(|| format!("注册“{}”动作失败", action.label()))?;
            let keys = if binding.accelerator.is_empty() {
                Vec::new()
            } else {
                let stroke = parse_keystroke(&binding.accelerator)?;
                vec![qt_key(stroke).context("无法转换快捷键")?]
            };
            let applied: Vec<i32> = proxy
                .call("setShortcut", &(descriptor, &keys, PRESENT | NO_AUTOLOAD))
                .await
                .with_context(|| format!("应用“{}”快捷键失败", action.label()))?;
            if applied != keys {
                conflicts.push(action.label());
            }
        }
        if !conflicts.is_empty() {
            bail!("{} 快捷键冲突，请重新录制", conflicts.join("、"));
        }
        Ok(())
    })
}

#[cfg(target_os = "linux")]
const PRESENT: u32 = 2;
#[cfg(target_os = "linux")]
const NO_AUTOLOAD: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nuxshot").join("settings.ini");
        let mut settings = Settings::from_values([
            "ctrl+alt+k".into(),
            "".into(),
            "cmd+f3".into(),
            "ctrl+shift+w".into(),
        ]);
        settings.preferences.directory = dir.path().join("我的 截图");
        settings.preferences.scroll_pause = 5;
        settings.normalize().unwrap();
        assert_eq!(
            settings.shortcuts,
            ["ctrl+alt+k", "", "cmd+f3", "ctrl+shift+w"]
        );
        settings.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), settings);

        let mut duplicate = Settings::from_values([
            "ctrl+alt+s".into(),
            "ctrl+alt+s".into(),
            Default::default(),
            Default::default(),
        ]);
        let error = duplicate.normalize().unwrap_err().to_string();
        assert!(error.contains("区域截图") && error.contains("剪贴板贴图"));

        let mut unmodified =
            Settings::from_values(["a".into(), String::new(), String::new(), String::new()]);
        assert!(unmodified.normalize().is_err());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn qt_key_codes_match_kde_and_dbus_types() {
        let stroke = parse_keystroke("ctrl+alt+s").unwrap();
        assert_eq!(qt_key(stroke), Some(0x0c00_0053));
        let stroke = parse_keystroke("cmd+shift+f12").unwrap();
        assert_eq!(qt_key(stroke), Some(0x1300_003b));
        let descriptor = action_descriptor(ShortcutAction::Capture);
        assert_eq!(descriptor, ["nuxshot", "capture", "NuxShot", "区域截图"]);

        let register = zbus::Message::method_call("/kglobalaccel", "doRegister")
            .build(&(descriptor.clone(),))
            .unwrap();
        assert_eq!(register.body().signature().to_string_no_parens(), "as");
        let registered: (Vec<String>,) = register.body().deserialize().unwrap();
        assert_eq!(registered.0, descriptor);

        let shortcut = zbus::Message::method_call("/kglobalaccel", "setShortcut")
            .build(&(
                descriptor.clone(),
                vec![qt_key(stroke).unwrap()],
                PRESENT | NO_AUTOLOAD,
            ))
            .unwrap();
        assert_eq!(shortcut.body().signature().to_string_no_parens(), "asaiu");
        let applied: (Vec<String>, Vec<i32>, u32) = shortcut.body().deserialize().unwrap();
        assert_eq!(applied, (descriptor, vec![0x1300_003b], 6));

        let signal = zbus::Message::signal(
            "/component/nuxshot",
            COMPONENT_INTERFACE,
            "globalShortcutPressed",
        )
        .build(&(COMPONENT, "capture", 1_234_i64))
        .unwrap();
        assert_eq!(signal.body().signature().to_string_no_parens(), "ssx");
        let signal_body = signal.body();
        let pressed: (&str, &str, i64) = signal_body.deserialize().unwrap();
        assert_eq!(pressed, ("nuxshot", "capture", 1_234));
    }

    #[test]
    fn invalid_lines_fall_back_without_breaking_loading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ini");
        fs::write(
            &path,
            "[shortcuts]\ncapture=ctrl+alt+x\npin=not+a+key\nfull=\nwindow=\n",
        )
        .unwrap();
        let loaded = Settings::load_from(&path).unwrap();
        assert_eq!(loaded.shortcuts[0], "ctrl+alt+x");
        assert_eq!(loaded.shortcuts[1], ShortcutAction::Pin.default_keys());
        assert!(loaded.shortcuts[2].is_empty());
    }

    #[test]
    fn save_creates_backup_and_rollback_restores_previous_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.ini");
        let first = Settings::from_values([
            "ctrl+alt+a".into(),
            String::new(),
            String::new(),
            String::new(),
        ]);
        first.save_to(&path).unwrap();
        let second = Settings::from_values([
            "ctrl+alt+b".into(),
            String::new(),
            String::new(),
            String::new(),
        ]);
        second.save_to(&path).unwrap();
        assert!(Settings::backup_path(&path).is_file());
        assert_eq!(Settings::load_from(&path).unwrap(), second);
        Settings::rollback_from(&path).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), first);
    }

    #[test]
    fn bindings_are_platform_neutral() {
        let settings = Settings::default();
        let bindings = bindings(&settings).unwrap();
        assert_eq!(bindings.len(), ShortcutAction::ALL.len());
        assert_eq!(bindings[0].id, "capture");
        assert_eq!(bindings[0].accelerator, "ctrl+alt+s");
        assert_eq!(bindings[0].action, "区域截图");
    }
}
