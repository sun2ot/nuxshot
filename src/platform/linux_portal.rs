//! xdg-desktop-portal Screenshot provider.
//!
//! The portal owns compositor-sensitive selection. Desktop captures are
//! non-interactive; window and region requests explicitly enter the portal's
//! interactive chooser instead of inspecting compositor surfaces in-process.

use super::{
    core::{CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PlatformError, Point},
    sdk::CaptureProvider,
};
use std::{collections::HashMap, path::PathBuf};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::OwnedValue,
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
const REQUEST: &str = "org.freedesktop.portal.Request";

pub struct PortalCapture {
    connection: Connection,
}

impl PortalCapture {
    pub fn connect() -> Result<Self, PlatformError> {
        let connection = Connection::session().map_err(|error| {
            PlatformError::Unavailable(format!("portal session bus unavailable: {error}"))
        })?;
        let bus = Proxy::new(
            &connection,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let owned: bool = bus
            .call("NameHasOwner", &(PORTAL,))
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !owned {
            return Err(PlatformError::Unavailable(
                "xdg-desktop-portal is not running".into(),
            ));
        }
        Ok(Self { connection })
    }

    fn screenshot(
        &self,
        interactive: bool,
        include_cursor: bool,
    ) -> Result<PathBuf, PlatformError> {
        let proxy = Proxy::new(&self.connection, PORTAL, OBJECT, SCREENSHOT)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let mut options: HashMap<&str, OwnedValue> = HashMap::new();
        options.insert("interactive", OwnedValue::from(interactive));
        options.insert("show-pointer", OwnedValue::from(include_cursor));
        let request: zbus::zvariant::OwnedObjectPath =
            proxy.call("Screenshot", &("", options)).map_err(|error| {
                PlatformError::Unavailable(format!("portal screenshot request failed: {error}"))
            })?;
        let request_proxy = Proxy::new(&self.connection, PORTAL, request.as_str(), REQUEST)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let mut responses = request_proxy
            .receive_signal("Response")
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let message = responses.next().ok_or(PlatformError::Unavailable(
            "portal response stream ended".into(),
        ))?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(|error| {
                PlatformError::Unavailable(format!("invalid portal response: {error}"))
            })?;
        if code != 0 {
            return Err(if code == 1 {
                PlatformError::UserCancelled
            } else {
                PlatformError::Unavailable(format!("portal response code {code}"))
            });
        }
        let uri = results.get("uri").ok_or(PlatformError::Unavailable(
            "portal response has no screenshot URI".into(),
        ))?;
        let uri = uri.try_clone().map_err(|error| {
            PlatformError::Unavailable(format!("invalid portal screenshot URI: {error}"))
        })?;
        let uri = String::try_from(uri).map_err(|error| {
            PlatformError::Unavailable(format!("invalid portal screenshot URI: {error}"))
        })?;
        file_uri_to_path(&uri)
    }
}

impl CaptureProvider for PortalCapture {
    fn id(&self) -> &'static str {
        "linux-portal"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        Err(PlatformError::Unsupported("portal display enumeration"))
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        // The Screenshot portal deliberately owns the selection UI. For
        // region/window requests we ask for an interactive capture rather
        // than pretending that a client can inspect compositor surfaces.
        let interactive = !matches!(request.target, CaptureTarget::Desktop);
        let path = self.screenshot(interactive, request.include_cursor)?;
        let image = super::image::load_png(&path)?;
        Ok(CapturedFrame {
            pixels: image,
            origin: Point::default(),
            scale: 1.,
            source: "linux-portal/screenshot".into(),
        })
    }
}

fn file_uri_to_path(uri: &str) -> Result<PathBuf, PlatformError> {
    let encoded = uri
        .strip_prefix("file://")
        .ok_or(PlatformError::InvalidData("portal URI is not a file URI"))?;
    let mut bytes = Vec::with_capacity(encoded.len());
    let raw = encoded.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%' {
            if index + 2 >= raw.len() {
                return Err(PlatformError::InvalidData("truncated URI escape"));
            }
            let high = (raw[index + 1] as char).to_digit(16);
            let low = (raw[index + 2] as char).to_digit(16);
            let (Some(high), Some(low)) = (high, low) else {
                return Err(PlatformError::InvalidData("invalid URI escape"));
            };
            bytes.push((high * 16 + low) as u8);
            index += 3;
        } else {
            bytes.push(raw[index]);
            index += 1;
        }
    }
    let path = PathBuf::from(
        String::from_utf8(bytes)
            .map_err(|_| PlatformError::InvalidData("portal URI is not UTF-8"))?,
    );
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(PlatformError::InvalidData("portal URI is not absolute"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_file_uri() {
        assert_eq!(
            file_uri_to_path("file:///tmp/a%20b.png").unwrap(),
            PathBuf::from("/tmp/a b.png")
        );
    }
    #[test]
    fn rejects_non_file_uri() {
        assert!(file_uri_to_path("https://example.invalid/a").is_err());
    }
}
