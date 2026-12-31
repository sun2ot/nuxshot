//! Linux desktop services kept behind the platform SDK boundary.

use super::{
    core::{PlatformError, UserPaths},
    sdk::DesktopServices,
};
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    process::Command,
};
use zbus::{Connection, OwnedVariant, Proxy};

pub struct LinuxDesktop;

impl LinuxDesktop {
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

impl DesktopServices for LinuxDesktop {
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
        let dbus_result = zbus::block_on(async {
            let connection = Connection::session().await?;
            let proxy = Proxy::new(
                &connection,
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
            )
            .await?;
            let hints: HashMap<&str, OwnedVariant> = HashMap::new();
            let _: u32 = proxy
                .call(
                    "Notify",
                    &(
                        "NuxShot",
                        0u32,
                        "nuxshot",
                        title,
                        body,
                        Vec::<String>::new(),
                        hints,
                        2800i32,
                    ),
                )
                .await?;
            Ok::<(), zbus::Error>(())
        });
        if dbus_result.is_ok() {
            return Ok(());
        }
        let fallback = Command::new("notify-send")
            .args(["-a", title, "-i", "nuxshot", "-t", "2800", title, body])
            .output();
        match fallback {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(PlatformError::Unavailable(format!(
                "桌面通知失败，D-Bus: {}; notify-send: {}",
                dbus_result
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "unknown error".into()),
                String::from_utf8_lossy(&output.stderr).trim()
            ))),
            Err(error) => Err(PlatformError::Unavailable(format!(
                "桌面通知失败，D-Bus: {}; 无法启动 notify-send: {error}",
                dbus_result
                    .err()
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "unknown error".into())
            ))),
        }
    }

    fn play_sound(&self, sound: &str) -> Result<(), PlatformError> {
        let sound = match sound {
            "error" => "bell",
            "success" => "complete",
            _ => "message",
        };
        if let Ok(status) = Command::new("canberra-gtk-play")
            .args(["-i", sound, "-V", "0.65"])
            .status()
            && status.success()
        {
            return Ok(());
        }
        let path = format!("/usr/share/sounds/freedesktop/stereo/{sound}.oga");
        for player in ["pw-play", "paplay", "aplay"] {
            if let Ok(status) = Command::new(player).arg(&path).status()
                && status.success()
            {
                return Ok(());
            }
        }
        Err(PlatformError::Unavailable(format!(
            "无法播放桌面提示音: {sound}"
        )))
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
        let path = LinuxDesktop::xdg_dir("__nuxshot_missing__", PathBuf::from("/tmp/Pictures"));
        assert!(path.is_absolute());
    }
}
