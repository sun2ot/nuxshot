//! Linux desktop services kept behind the platform SDK boundary.

use super::{
    core::{PlatformError, UserPaths},
    sdk::DesktopServices,
};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

pub struct LegacyLinuxDesktop;

impl LegacyLinuxDesktop {
    fn home() -> Result<PathBuf, PlatformError> {
        env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| PlatformError::Unavailable("未设置 HOME".into()))
    }

    fn xdg_dir(name: &str, fallback: PathBuf) -> PathBuf {
        Command::new("xdg-user-dir")
            .arg(name)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
            .filter(|path| path.is_absolute())
            .unwrap_or(fallback)
    }
}

impl DesktopServices for LegacyLinuxDesktop {
    fn paths(&self) -> Result<UserPaths, PlatformError> {
        let home = Self::home()?;
        let config_dir = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let data_dir = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        Ok(UserPaths {
            config_dir,
            data_dir,
            pictures_dir: Self::xdg_dir("PICTURES", home.join("Pictures")),
        })
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        let mut child = Command::new("notify-send")
            .args(["-a", title, "-i", "nuxshot", "-t", "2800", title, body])
            .spawn()
            .map_err(|error| PlatformError::Unavailable(format!("无法发送桌面通知: {error}")))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn open_path(&self, path: &Path) -> Result<(), PlatformError> {
        let status = Command::new("xdg-open")
            .arg(path)
            .status()
            .map_err(|error| PlatformError::Unavailable(format!("无法打开路径: {error}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Unavailable("无法打开路径".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_fallback_is_absolute() {
        let path =
            LegacyLinuxDesktop::xdg_dir("__nuxshot_missing__", PathBuf::from("/tmp/Pictures"));
        assert!(path.is_absolute());
    }
}
