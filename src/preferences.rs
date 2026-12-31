use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{OnceLock, RwLock},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub directory: PathBuf,
    pub auto_save: bool,
    pub notifications: bool,
    pub sounds: bool,
    pub tray_capture: bool,
    pub delay: u64,
    pub magnifier: bool,
    pub snap: bool,
    pub decoration: bool,
    pub cursor: bool,
    pub ink: usize,
    pub weight: i32,
    pub opacity: u8,
    pub zoom: u8,
    pub language: String,
    pub ocr_backend: String,
    pub ocr_model: String,
    pub scroll_pause: u64,
    pub scroll_interval: u64,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            directory: PathBuf::new(),
            auto_save: false,
            notifications: true,
            sounds: true,
            tray_capture: false,
            delay: 3,
            magnifier: true,
            snap: true,
            decoration: true,
            cursor: false,
            ink: 0,
            weight: 3,
            opacity: 100,
            zoom: 100,
            language: "auto".into(),
            ocr_backend: "system".into(),
            ocr_model: "ppocrv6-small".into(),
            scroll_pause: 3,
            scroll_interval: 80,
        }
    }
}

impl Preferences {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.directory.as_os_str().is_empty() || self.directory.is_absolute(),
            "请选择绝对路径"
        );
        ensure!(
            matches!(self.ocr_backend.as_str(), "system" | "rapidocr"),
            "无效的 OCR 后端"
        );
        ensure!(
            matches!(
                self.ocr_model.as_str(),
                "ppocrv5-ch-mobile" | "ppocrv5-ch-server" | "ppocrv6-small" | "ppocrv6-tiny"
            ),
            "无效的增强 OCR 模型"
        );
        ensure!(
            (1..=30).contains(&self.delay)
                && (1..=12).contains(&self.weight)
                && self.ink < crate::editor::INKS.len()
                && (20..=100).contains(&self.opacity)
                && (10..=200).contains(&self.zoom)
                && (1..=30).contains(&self.scroll_pause)
                && (40..=500).contains(&self.scroll_interval),
            "截图参数超出范围"
        );
        ensure!(
            matches!(
                self.language.as_str(),
                "auto" | "chi_sim" | "chi_tra" | "eng"
            ),
            "无效的识别语言"
        );
        Ok(())
    }
}

// The Windows control center runs capture commands on worker threads in the
// same process. Keep a refreshable snapshot so a saved OCR backend takes
// effect without requiring the control center to restart.
fn store() -> &'static RwLock<Preferences> {
    static PREFS: OnceLock<RwLock<Preferences>> = OnceLock::new();
    PREFS.get_or_init(|| {
        RwLock::new(
            crate::shortcuts::Settings::load()
                .unwrap_or_default()
                .preferences,
        )
    })
}

pub fn current() -> Preferences {
    store()
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

pub fn update(preferences: Preferences) {
    *store().write().unwrap_or_else(|error| error.into_inner()) = preferences;
}
