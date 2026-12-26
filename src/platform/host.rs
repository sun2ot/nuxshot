#![allow(dead_code)] // host composition grows as each legacy service is migrated.

//! Host-owned provider composition and backend selection.

#[cfg(target_os = "macos")]
use super::macos::{MacOsCapture, MacOsClipboard, MacOsDesktop, MacOsShortcuts, MacOsTray};
#[cfg(windows)]
use super::windows::{
    WindowsCapture, WindowsClipboard, WindowsDesktop, WindowsShortcuts, WindowsTray,
};
use super::{
    core::{
        Capability, CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PlatformError,
        SessionKind,
    },
    plugins::CapabilityGrant,
    sdk::{CaptureProvider, ClipboardProvider, DesktopServices, ShortcutProvider, TrayProvider},
};
#[cfg(target_os = "linux")]
use super::{
    linux_clipboard::LinuxClipboard, linux_desktop::LegacyLinuxDesktop,
    linux_legacy::LegacyLinuxCapture, linux_portal::PortalCapture,
    linux_shortcuts::KdeGlobalShortcuts, linux_tray::StatusNotifierTray,
};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
#[cfg(target_os = "linux")]
use zbus::blocking::Connection;

pub struct PlatformServices {
    pub capture: Box<dyn CaptureProvider>,
    pub clipboard: Box<dyn ClipboardProvider>,
    pub shortcuts: Box<dyn ShortcutProvider>,
    pub desktop: Box<dyn DesktopServices>,
    pub tray: Box<dyn TrayProvider>,
}

#[cfg(target_os = "linux")]
static LINUX_SERVICES: OnceLock<Result<PlatformServices, PlatformError>> = OnceLock::new();

struct GuardedClipboard {
    inner: Box<dyn ClipboardProvider>,
    grant: CapabilityGrant,
}
impl ClipboardProvider for GuardedClipboard {
    fn id(&self) -> &'static str {
        self.inner.id()
    }
    fn read_image(&self) -> Result<Option<super::core::PixelBuffer>, PlatformError> {
        if !self.grant.allows(Capability::Clipboard) {
            return Err(PlatformError::PermissionDenied(Capability::Clipboard));
        }
        self.inner.read_image()
    }
    fn write_image(&self, image: &super::core::PixelBuffer) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::Clipboard) {
            return Err(PlatformError::PermissionDenied(Capability::Clipboard));
        }
        self.inner.write_image(image)
    }
    fn write_text(&self, value: &str) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::Clipboard) {
            return Err(PlatformError::PermissionDenied(Capability::Clipboard));
        }
        self.inner.write_text(value)
    }
}

struct GuardedShortcuts {
    inner: Box<dyn ShortcutProvider>,
    grant: CapabilityGrant,
}
impl ShortcutProvider for GuardedShortcuts {
    fn id(&self) -> &'static str {
        self.inner.id()
    }
    fn register(&self, bindings: &[super::core::ShortcutBinding]) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::GlobalShortcuts) {
            return Err(PlatformError::PermissionDenied(Capability::GlobalShortcuts));
        }
        self.inner.register(bindings)
    }
    fn unregister(&self) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::GlobalShortcuts) {
            return Err(PlatformError::PermissionDenied(Capability::GlobalShortcuts));
        }
        self.inner.unregister()
    }
}

struct GuardedDesktop {
    inner: Box<dyn DesktopServices>,
    grant: CapabilityGrant,
}
impl DesktopServices for GuardedDesktop {
    fn paths(&self) -> Result<super::core::UserPaths, PlatformError> {
        if !self.grant.allows(Capability::FileSystem) {
            return Err(PlatformError::PermissionDenied(Capability::FileSystem));
        }
        self.inner.paths()
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::Notifications) {
            return Err(PlatformError::PermissionDenied(Capability::Notifications));
        }
        self.inner.notify(title, body)
    }
    fn open_path(&self, path: &std::path::Path) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::FileSystem) {
            return Err(PlatformError::PermissionDenied(Capability::FileSystem));
        }
        self.inner.open_path(path)
    }
}

struct GuardedTray {
    inner: Box<dyn TrayProvider>,
    grant: CapabilityGrant,
}
impl TrayProvider for GuardedTray {
    fn id(&self) -> &'static str {
        self.inner.id()
    }
    fn start(&self) -> Result<Box<dyn std::any::Any + Send>, PlatformError> {
        if !self.grant.allows(Capability::Tray) {
            return Err(PlatformError::PermissionDenied(Capability::Tray));
        }
        self.inner.start()
    }
}

impl PlatformServices {
    /// Return the process-wide Linux service bundle. Keeping one host-owned
    /// bundle prevents business code from constructing provider objects (and
    /// opening extra D-Bus connections) for every clipboard or notification.
    #[cfg(target_os = "linux")]
    pub fn linux_shared() -> Result<&'static Self, PlatformError> {
        LINUX_SERVICES
            .get_or_init(Self::linux)
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn read_clipboard_image(&self) -> Result<Option<super::core::PixelBuffer>, PlatformError> {
        self.clipboard.read_image()
    }

    pub fn write_clipboard_image(
        &self,
        image: &super::core::PixelBuffer,
    ) -> Result<(), PlatformError> {
        self.clipboard.write_image(image)
    }

    pub fn write_clipboard_text(&self, value: &str) -> Result<(), PlatformError> {
        self.clipboard.write_text(value)
    }

    pub fn paths(&self) -> Result<super::core::UserPaths, PlatformError> {
        self.desktop.paths()
    }

    pub fn notify(&self, title: &str, body: &str) -> Result<(), PlatformError> {
        self.desktop.notify(title, body)
    }

    pub fn open_path(&self, path: &Path) -> Result<(), PlatformError> {
        self.desktop.open_path(path)
    }

    pub fn current() -> Result<Self, PlatformError> {
        #[cfg(target_os = "linux")]
        {
            return Self::linux();
        }
        #[cfg(windows)]
        {
            return Self::windows();
        }
        #[cfg(target_os = "macos")]
        {
            return Self::macos();
        }
        #[allow(unreachable_code)]
        Err(PlatformError::Unsupported("platform host"))
    }

    #[cfg(target_os = "linux")]
    pub fn linux() -> Result<Self, PlatformError> {
        let connection = Connection::session().map_err(|error| {
            PlatformError::Unavailable(format!("session bus unavailable: {error}"))
        })?;
        let grant = CapabilityGrant::allow([
            Capability::ScreenCapture,
            Capability::WindowCapture,
            Capability::Clipboard,
            Capability::GlobalShortcuts,
            Capability::Notifications,
            Capability::Tray,
            Capability::FileSystem,
        ]);
        Ok(Self {
            capture: Box::new(CaptureService::linux()),
            clipboard: Box::new(GuardedClipboard {
                inner: Box::new(LinuxClipboard),
                grant: grant.clone(),
            }),
            shortcuts: Box::new(GuardedShortcuts {
                inner: Box::new(KdeGlobalShortcuts::new(connection)),
                grant: grant.clone(),
            }),
            desktop: Box::new(GuardedDesktop {
                inner: Box::new(LegacyLinuxDesktop),
                grant: grant.clone(),
            }),
            tray: Box::new(GuardedTray {
                inner: Box::new(StatusNotifierTray),
                grant,
            }),
        })
    }

    #[cfg(windows)]
    pub fn windows() -> Result<Self, PlatformError> {
        let grant = Self::full_grant();
        Ok(Self {
            capture: Box::new(CaptureService::from_provider(
                Box::new(WindowsCapture),
                grant.clone(),
                BackendSelection {
                    id: "windows-native",
                    reason: "Windows Graphics/GDI provider",
                },
            )),
            clipboard: Box::new(GuardedClipboard {
                inner: Box::new(WindowsClipboard),
                grant: grant.clone(),
            }),
            shortcuts: Box::new(GuardedShortcuts {
                inner: Box::new(WindowsShortcuts::new()),
                grant: grant.clone(),
            }),
            desktop: Box::new(GuardedDesktop {
                inner: Box::new(WindowsDesktop),
                grant: grant.clone(),
            }),
            tray: Box::new(GuardedTray {
                inner: Box::new(WindowsTray),
                grant,
            }),
        })
    }

    #[cfg(target_os = "macos")]
    pub fn macos() -> Result<Self, PlatformError> {
        let grant = Self::full_grant();
        Ok(Self {
            capture: Box::new(CaptureService::from_provider(
                Box::new(MacOsCapture),
                grant.clone(),
                BackendSelection {
                    id: "macos-native",
                    reason: "ScreenCaptureKit/screencapture provider",
                },
            )),
            clipboard: Box::new(GuardedClipboard {
                inner: Box::new(MacOsClipboard),
                grant: grant.clone(),
            }),
            shortcuts: Box::new(GuardedShortcuts {
                inner: Box::new(MacOsShortcuts::new()),
                grant: grant.clone(),
            }),
            desktop: Box::new(GuardedDesktop {
                inner: Box::new(MacOsDesktop),
                grant: grant.clone(),
            }),
            tray: Box::new(GuardedTray {
                inner: Box::new(MacOsTray),
                grant,
            }),
        })
    }

    fn full_grant() -> CapabilityGrant {
        CapabilityGrant::allow([
            Capability::ScreenCapture,
            Capability::WindowCapture,
            Capability::Clipboard,
            Capability::GlobalShortcuts,
            Capability::Notifications,
            Capability::Tray,
            Capability::FileSystem,
        ])
    }
}

/// The host-owned capture seam. The editor talks to this wrapper rather than
/// selecting X11, KWin or portal code itself.
pub struct CaptureService {
    provider: Box<dyn CaptureProvider>,
    fallback: Option<Box<dyn CaptureProvider>>,
    grant: CapabilityGrant,
    pub selection: BackendSelection,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureAction {
    Desktop,
    Display(String),
    Window(String),
    Area(super::core::Rect),
}

impl CaptureService {
    pub fn from_provider(
        provider: Box<dyn CaptureProvider>,
        grant: CapabilityGrant,
        selection: BackendSelection,
    ) -> Self {
        Self {
            provider,
            fallback: None,
            grant,
            selection,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn linux() -> Self {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && let Ok(provider) = PortalCapture::connect()
        {
            let fallback = Self::legacy_linux();
            return Self {
                provider: Box::new(provider),
                fallback: Some(fallback.provider),
                grant: CapabilityGrant::allow([
                    Capability::ScreenCapture,
                    Capability::WindowCapture,
                ]),
                selection: BackendSelection {
                    id: "linux-portal",
                    reason: "Wayland portal is available",
                },
            };
        }
        Self::legacy_linux()
    }

    #[cfg(target_os = "linux")]
    pub fn legacy_linux() -> Self {
        Self {
            provider: Box::new(LegacyLinuxCapture),
            fallback: None,
            grant: CapabilityGrant::allow([Capability::ScreenCapture, Capability::WindowCapture]),
            selection: BackendSelection {
                id: "linux-legacy",
                reason: "compatibility backend",
            },
        }
    }

    pub fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        self.provider.displays()
    }

    pub fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let capability = match &request.target {
            CaptureTarget::Window(_) => Capability::WindowCapture,
            CaptureTarget::Desktop | CaptureTarget::Display(_) | CaptureTarget::Area(_) => {
                Capability::ScreenCapture
            }
        };
        if !self.grant.allows(capability) {
            return Err(PlatformError::PermissionDenied(capability));
        }
        match self.provider.capture(request.clone()) {
            Ok(frame) => Ok(frame),
            Err(PlatformError::Unsupported(_)) => self
                .fallback
                .as_ref()
                .ok_or(PlatformError::Unsupported("capture target"))?
                .capture(request),
            Err(error) => Err(error),
        }
    }

    pub fn execute(&self, action: CaptureAction) -> Result<CapturedFrame, PlatformError> {
        let target = match action {
            CaptureAction::Desktop => CaptureTarget::Desktop,
            CaptureAction::Display(id) => CaptureTarget::Display(id),
            CaptureAction::Window(id) => CaptureTarget::Window(id),
            CaptureAction::Area(rect) => CaptureTarget::Area(rect),
        };
        self.capture(CaptureRequest {
            target,
            include_cursor: false,
            include_decoration: true,
        })
    }
}

impl CaptureProvider for CaptureService {
    fn id(&self) -> &'static str {
        self.selection.id
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        self.displays()
    }
    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        CaptureService::capture(self, request)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendDescriptor {
    pub id: &'static str,
    pub platform: &'static str,
    pub priority: u8,
    pub capabilities: &'static [Capability],
}
impl BackendDescriptor {
    pub fn supports(&self, capability: Capability) -> bool {
        self.capabilities.iter().any(|item| *item == capability)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendSelection {
    pub id: &'static str,
    pub reason: &'static str,
}
pub fn select_capture_backend(session: SessionKind, portal_available: bool) -> BackendSelection {
    if portal_available && matches!(session, SessionKind::Wayland) {
        BackendSelection {
            id: "linux-portal",
            reason: "Wayland portal is available",
        }
    } else {
        BackendSelection {
            id: "linux-legacy",
            reason: "portal unavailable; using compatibility backend",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wayland_prefers_portal() {
        assert_eq!(
            select_capture_backend(SessionKind::Wayland, true).id,
            "linux-portal"
        );
    }
    #[test]
    fn portal_is_not_selected_without_wayland() {
        assert_eq!(
            select_capture_backend(SessionKind::X11, true).id,
            "linux-legacy"
        );
    }

    #[test]
    fn execute_maps_business_action_to_contract_target() {
        use super::super::core::Rect;
        use std::sync::{Arc, Mutex};

        struct RecordingProvider(Arc<Mutex<Option<CaptureTarget>>>);
        impl CaptureProvider for RecordingProvider {
            fn id(&self) -> &'static str {
                "recording"
            }
            fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
                Ok(Vec::new())
            }
            fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
                *self.0.lock().unwrap() = Some(request.target);
                Ok(CapturedFrame {
                    pixels: super::super::core::PixelBuffer {
                        width: 1,
                        height: 1,
                        rgba: vec![0; 4],
                    },
                    origin: super::super::core::Point::default(),
                    scale: 1.,
                    source: "test".into(),
                })
            }
        }

        let seen = Arc::new(Mutex::new(None));
        let service = CaptureService::from_provider(
            Box::new(RecordingProvider(seen.clone())),
            CapabilityGrant::allow([Capability::ScreenCapture]),
            BackendSelection {
                id: "recording",
                reason: "contract test",
            },
        );
        service
            .execute(CaptureAction::Area(Rect {
                x: 1.,
                y: 2.,
                w: 3.,
                h: 4.,
            }))
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            Some(CaptureTarget::Area(Rect {
                x: 1.,
                y: 2.,
                w: 3.,
                h: 4.
            }))
        );
    }

    #[test]
    fn unsupported_primary_capture_uses_compatibility_fallback() {
        struct Unsupported;
        impl CaptureProvider for Unsupported {
            fn id(&self) -> &'static str {
                "portal"
            }
            fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
                Ok(Vec::new())
            }
            fn capture(&self, _: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
                Err(PlatformError::Unsupported("area"))
            }
        }
        struct Fallback;
        impl CaptureProvider for Fallback {
            fn id(&self) -> &'static str {
                "legacy"
            }
            fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
                Ok(Vec::new())
            }
            fn capture(&self, _: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
                Ok(CapturedFrame {
                    pixels: super::super::core::PixelBuffer::new(1, 1, vec![0; 4]).unwrap(),
                    origin: super::super::core::Point::default(),
                    scale: 1.,
                    source: "fallback".into(),
                })
            }
        }
        let service = CaptureService {
            provider: Box::new(Unsupported),
            fallback: Some(Box::new(Fallback)),
            grant: CapabilityGrant::allow([Capability::ScreenCapture]),
            selection: BackendSelection {
                id: "portal",
                reason: "primary",
            },
        };
        let frame = service
            .execute(CaptureAction::Area(super::super::core::Rect {
                x: 0.,
                y: 0.,
                w: 1.,
                h: 1.,
            }))
            .unwrap();
        assert_eq!(frame.source, "fallback");
    }

    #[test]
    fn guarded_clipboard_rejects_without_grant() {
        struct NeverClipboard;
        impl ClipboardProvider for NeverClipboard {
            fn id(&self) -> &'static str {
                "never"
            }
            fn read_image(&self) -> Result<Option<super::super::core::PixelBuffer>, PlatformError> {
                panic!("provider must not be reached")
            }
            fn write_image(
                &self,
                _: &super::super::core::PixelBuffer,
            ) -> Result<(), PlatformError> {
                panic!("provider must not be reached")
            }
            fn write_text(&self, _: &str) -> Result<(), PlatformError> {
                panic!("provider must not be reached")
            }
        }
        let guarded = GuardedClipboard {
            inner: Box::new(NeverClipboard),
            grant: CapabilityGrant::allow([]),
        };
        assert_eq!(
            guarded.write_text("test"),
            Err(PlatformError::PermissionDenied(Capability::Clipboard))
        );
    }
}
