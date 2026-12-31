#![allow(dead_code)] // host composition grows as each provider is integrated.

//! Host-owned provider composition and backend selection.

#[cfg(target_os = "macos")]
use super::macos::{MacOsCapture, MacOsClipboard, MacOsDesktop, MacOsShortcuts, MacOsTray};
#[cfg(windows)]
use super::windows::{
    WindowsCapture, WindowsClipboard, WindowsDesktop, WindowsShortcuts, WindowsTray,
};
use super::{
    core::{
        BackendCaps, Capability, CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo,
        PlatformError, SessionKind,
    },
    plugins::CapabilityGrant,
    sdk::{CaptureProvider, ClipboardProvider, DesktopServices, ShortcutProvider, TrayProvider},
};
#[cfg(target_os = "linux")]
use super::{
    linux_capture::{WaylandEnhancement, X11Capture, detect_wayland_protocols},
    linux_clipboard::LinuxClipboard,
    linux_desktop::LinuxDesktop,
    linux_portal::{PortalCapture, PortalPipeWireCapture},
    linux_shortcuts::LinuxShortcuts,
    linux_tray::StatusNotifierTray,
    wayland_direct::WlrScreencopyCapture,
    wayland_ext::ExtImageCopyCapture,
};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
#[cfg(target_os = "linux")]
use zbus::Connection;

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
    fn detected_backend(&self) -> &'static str {
        self.inner.detected_backend()
    }
    fn register(&self, bindings: &[super::core::ShortcutBinding]) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::GlobalShortcuts) {
            return Err(PlatformError::PermissionDenied(Capability::GlobalShortcuts));
        }
        self.inner.register(bindings)
    }
    fn register_with_status(
        &self,
        bindings: &[super::core::ShortcutBinding],
    ) -> Result<super::core::ShortcutRegistration, PlatformError> {
        if !self.grant.allows(Capability::GlobalShortcuts) {
            return Err(PlatformError::PermissionDenied(Capability::GlobalShortcuts));
        }
        self.inner.register_with_status(bindings)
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
    fn play_sound(&self, sound: &str) -> Result<(), PlatformError> {
        if !self.grant.allows(Capability::Notifications) {
            return Err(PlatformError::PermissionDenied(Capability::Notifications));
        }
        self.inner.play_sound(sound)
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

    pub fn play_sound(&self, sound: &str) -> Result<(), PlatformError> {
        self.desktop.play_sound(sound)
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
        let connection = zbus::block_on(Connection::session()).map_err(|error| {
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
                inner: Box::new(LinuxShortcuts::new(connection)),
                grant: grant.clone(),
            }),
            desktop: Box::new(GuardedDesktop {
                inner: Box::new(LinuxDesktop),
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
                    caps: BackendCaps::INSTANT_FREEZE
                        .union(BackendCaps::WINDOW_GEOMETRY)
                        .union(BackendCaps::CUSTOM_OVERLAY),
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
                    caps: BackendCaps::INSTANT_FREEZE.union(BackendCaps::CUSTOM_OVERLAY),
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
/// selecting session protocols or desktop enhancements itself.
pub struct CaptureService {
    provider: Box<dyn CaptureProvider>,
    fallbacks: Vec<Box<dyn CaptureProvider>>,
    grant: CapabilityGrant,
    pub selection: BackendSelection,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct CaptureSessionMetrics {
    pub samples: u64,
    pub failed_samples: u64,
    pub total_ms: f64,
    pub average_ms: f64,
    pub provider: Option<String>,
    pub last_source: Option<String>,
    pub last_width: Option<u32>,
    pub last_height: Option<u32>,
}

/// A stable sampling session used by long screenshots and future streaming
/// providers. The selected provider remains fixed for the lifetime of the
/// session, while metrics stay independent from the compositor adapter.
pub struct CaptureSession<'a> {
    service: &'a CaptureService,
    selected_provider: Option<usize>,
    metrics: CaptureSessionMetrics,
}

impl<'a> CaptureSession<'a> {
    pub fn new(service: &'a CaptureService) -> Self {
        Self {
            service,
            selected_provider: None,
            metrics: CaptureSessionMetrics::default(),
        }
    }

    pub fn capture(&mut self, action: CaptureAction) -> Result<CapturedFrame, PlatformError> {
        let started = std::time::Instant::now();
        let result = self
            .service
            .execute_stable(action, &mut self.selected_provider);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
        self.metrics.total_ms += elapsed_ms;
        match &result {
            Ok(frame) => {
                self.metrics.samples += 1;
                self.metrics.average_ms = self.metrics.total_ms / self.metrics.samples as f64;
                self.metrics.last_source = Some(frame.source.clone());
                self.metrics.last_width = Some(frame.pixels.width);
                self.metrics.last_height = Some(frame.pixels.height);
                self.metrics.provider = self
                    .selected_provider
                    .map(|index| self.service.provider_id(index).to_owned());
            }
            Err(_) => {
                self.metrics.failed_samples += 1;
            }
        }
        result
    }

    pub fn metrics(&self) -> &CaptureSessionMetrics {
        &self.metrics
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureAction {
    Desktop,
    Display(String),
    Window(String),
    Area(super::core::Rect),
}

#[cfg(target_os = "linux")]
struct UnavailableCapture {
    id: &'static str,
    message: String,
}

#[cfg(target_os = "linux")]
impl CaptureProvider for UnavailableCapture {
    fn id(&self) -> &'static str {
        self.id
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        Err(PlatformError::Unavailable(self.message.clone()))
    }

    fn capture(&self, _request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        Err(PlatformError::Unavailable(self.message.clone()))
    }
}

impl CaptureService {
    pub fn from_provider(
        provider: Box<dyn CaptureProvider>,
        grant: CapabilityGrant,
        selection: BackendSelection,
    ) -> Self {
        Self {
            provider,
            fallbacks: Vec::new(),
            grant,
            selection,
        }
    }

    fn provider_id(&self, index: usize) -> &'static str {
        if index == 0 {
            self.provider.id()
        } else {
            self.fallbacks
                .get(index - 1)
                .map(|provider| provider.id())
                .unwrap_or("invalid-provider")
        }
    }

    #[cfg(target_os = "linux")]
    pub fn linux() -> Self {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let x11 = std::env::var_os("DISPLAY").is_some();
        let grant = CapabilityGrant::allow([Capability::ScreenCapture, Capability::WindowCapture]);
        let override_backend = backend_override();
        let portal_requested = is_sandboxed() || override_backend == Some("portal");
        let x11_requested = override_backend == Some("x11")
            || (override_backend.is_none() && !wayland && x11 && !portal_requested);
        let wayland_requested = override_backend == Some("wayland") || wayland;
        let portal_pipewire = if portal_requested || wayland_requested {
            PortalPipeWireCapture::connect()
                .ok()
                .map(|provider| Box::new(provider) as Box<dyn CaptureProvider>)
        } else {
            None
        };
        let portal = if portal_requested || wayland_requested {
            PortalCapture::connect()
                .ok()
                .map(|provider| Box::new(provider) as Box<dyn CaptureProvider>)
        } else {
            None
        };
        let enhancement =
            || -> Box<dyn CaptureProvider> { Box::new(WaylandEnhancement::new(is_kde_session())) };

        if portal_requested {
            if let Some(provider) = portal_pipewire {
                return Self {
                    provider,
                    fallbacks: portal.into_iter().collect(),
                    grant,
                    selection: BackendSelection {
                        id: "linux-portal-pipewire",
                        reason: "Portal ScreenCast + PipeWire preferred for continuous capture",
                        caps: BackendCaps::empty(),
                    },
                };
            }
            return match portal {
                Some(provider) => Self {
                    provider,
                    fallbacks: Vec::new(),
                    grant,
                    selection: BackendSelection {
                        id: "linux-portal",
                        reason: "Portal ScreenCast + PipeWire preferred for continuous capture",
                        caps: BackendCaps::empty(),
                    },
                },
                None => Self {
                    provider: Box::new(UnavailableCapture {
                        id: "linux-portal",
                        message: "xdg-desktop-portal 不可用".into(),
                    }),
                    fallbacks: Vec::new(),
                    grant,
                    selection: BackendSelection {
                        id: "linux-portal",
                        reason: "portal required by sandbox or MYSHOT_BACKEND",
                        caps: BackendCaps::empty(),
                    },
                },
            };
        }
        if wayland_requested && !x11_requested {
            let protocol_caps = detect_wayland_protocols();
            let kde = is_kde_session();
            let direct_caps = protocol_caps.backend_caps().union(if kde {
                BackendCaps::WINDOW_GEOMETRY
            } else {
                BackendCaps::empty()
            });
            if protocol_caps.can_capture() {
                let ext_direct = protocol_caps
                    .ext_image_copy_capture
                    .then(|| Box::new(ExtImageCopyCapture) as Box<dyn CaptureProvider>);
                let wlr_direct = protocol_caps
                    .wlr_screencopy
                    .then(|| Box::new(WlrScreencopyCapture) as Box<dyn CaptureProvider>);
                let direct = ext_direct.or(wlr_direct);
                let mut fallbacks: Vec<Box<dyn CaptureProvider>> = Vec::new();
                if protocol_caps.ext_image_copy_capture && protocol_caps.wlr_screencopy {
                    fallbacks.push(Box::new(WlrScreencopyCapture));
                }
                if direct.is_some() {
                    fallbacks.push(enhancement());
                }
                if let Some(provider) = portal_pipewire {
                    fallbacks.push(provider);
                }
                if let Some(provider) = portal {
                    fallbacks.push(provider);
                }
                return Self {
                    provider: direct.unwrap_or_else(enhancement),
                    fallbacks,
                    grant,
                    selection: BackendSelection {
                        id: "linux-wayland",
                        reason: if protocol_caps.ext_image_copy_capture {
                            "Wayland Registry ext-image-copy-capture detected; in-process wl_shm provider active with wlr-screencopy/grim/KWin/Portal fallback"
                        } else if protocol_caps.wlr_screencopy {
                            "Wayland Registry wlr-screencopy detected; in-process wl_shm provider active with grim/KWin fallback"
                        } else {
                            "Wayland Registry capability detected; grim/KWin bridge active"
                        },
                        caps: direct_caps,
                    },
                };
            }
            // KDE exposes a non-interactive KWin area capture even when the
            // Wayland registry has no generic capture manager. Prefer it for
            // scrolling and keep the portal as a safe fallback.
            if kde {
                return Self {
                    provider: enhancement(),
                    fallbacks: portal_pipewire.into_iter().chain(portal).collect(),
                    grant,
                    selection: BackendSelection {
                        id: "linux-wayland-kde",
                        reason: "KWin enhancement preferred; scroll captures pin KWin",
                        caps: BackendCaps::WINDOW_GEOMETRY,
                    },
                };
            }
            if let Some(provider) = portal_pipewire.or(portal) {
                return Self {
                    provider,
                    fallbacks: vec![enhancement()],
                    grant,
                    selection: BackendSelection {
                        id: "linux-portal",
                        reason: "Wayland Registry has no capture manager; portal fallback",
                        caps: BackendCaps::empty(),
                    },
                };
            }
            if kde {
                return Self {
                    provider: enhancement(),
                    fallbacks: Vec::new(),
                    grant,
                    selection: BackendSelection {
                        id: "linux-wayland-kde",
                        reason: "KWin enhancement; portal unavailable",
                        caps: BackendCaps::WINDOW_GEOMETRY,
                    },
                };
            }
            return Self {
                provider: Box::new(UnavailableCapture {
                    id: "linux-wayland",
                    message: "Wayland 未提供截图协议且 xdg-desktop-portal 不可用".into(),
                }),
                fallbacks: Vec::new(),
                grant,
                selection: BackendSelection {
                    id: "linux-wayland",
                    reason: "Wayland capture protocols and portal unavailable",
                    caps: BackendCaps::empty(),
                },
            };
        }
        if !x11_requested {
            return Self {
                provider: Box::new(UnavailableCapture {
                    id: "linux-unknown",
                    message: "未检测到 Wayland 或 X11 会话".into(),
                }),
                fallbacks: Vec::new(),
                grant,
                selection: BackendSelection {
                    id: "linux-unknown",
                    reason: "session protocol unavailable",
                    caps: BackendCaps::empty(),
                },
            };
        }
        Self {
            provider: Box::new(X11Capture),
            fallbacks: Vec::new(),
            grant,
            selection: BackendSelection {
                id: "linux-x11",
                reason: "native X11 protocol backend",
                caps: BackendCaps::INSTANT_FREEZE
                    .union(BackendCaps::WINDOW_GEOMETRY)
                    .union(BackendCaps::CUSTOM_OVERLAY)
                    .union(BackendCaps::PERSISTENT_SESSION),
            },
        }
    }

    pub fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        let mut providers = std::iter::once(&self.provider).chain(self.fallbacks.iter());
        let mut last = PlatformError::Unsupported("display enumeration");
        let mut attempts = Vec::new();
        while let Some(provider) = providers.next() {
            match provider.displays() {
                Ok(displays) => return Ok(displays),
                Err(PlatformError::Unsupported(detail)) => {
                    attempts.push(ProviderAttempt::unsupported(provider.id(), detail));
                }
                Err(error) => {
                    attempts.push(ProviderAttempt::unavailable(provider.id(), &error));
                    last = error;
                }
            }
        }
        Err(with_provider_attempts("显示器枚举失败", last, &attempts))
    }

    /// Return the provider chain that this host actually constructed.
    ///
    /// `BackendSelection` describes the policy decision. This trace also
    /// includes the concrete adapter objects, which matters when a Wayland
    /// protocol is detected but the current implementation still uses grim,
    /// KWin, or Portal as the active provider.
    pub fn selection_trace(&self) -> BackendSelectionTrace {
        let detected_backend = match self.selection.id {
            "linux-wayland" | "linux-wayland-kde" => "wayland-session",
            "linux-portal" => "xdg-desktop-portal",
            "linux-x11" => "x11-session",
            "linux-unknown" => "unknown-session",
            "windows-native" => "windows-native",
            "macos-native" => "macos-native",
            _ => self.selection.id,
        };
        let fallback_chain = self
            .fallbacks
            .iter()
            .map(|provider| provider.id().to_owned())
            .collect();
        let mut rejected_backends = Vec::new();
        if self.selection.reason.contains("protocol unavailable")
            || self
                .selection
                .reason
                .contains("protocols and portal unavailable")
        {
            rejected_backends.push("wayland-direct-capture".to_owned());
        }
        if self.selection.reason.contains("not implemented") {
            rejected_backends.push("wayland-direct-capture".to_owned());
        }
        BackendSelectionTrace {
            detected_backend: detected_backend.to_owned(),
            selected_backend: self.selection.id.to_owned(),
            active_backend: self.provider.id().to_owned(),
            fallback_chain,
            rejected_backends,
            selection_reason: self.selection.reason.to_owned(),
            capabilities: self.selection.caps.bits(),
        }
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
        let mut selected = None;
        self.capture_stable(request, &mut selected)
    }

    pub fn capture_displays(
        &self,
        displays: &[DisplayInfo],
        include_cursor: bool,
        include_decoration: bool,
    ) -> Result<Vec<CapturedFrame>, PlatformError> {
        if displays.is_empty() {
            return Err(PlatformError::Unavailable("没有可捕获的显示器".into()));
        }
        if self.provider.id() == "linux-portal" {
            let frame = self.capture(CaptureRequest {
                target: CaptureTarget::Desktop,
                include_cursor,
                include_decoration,
            })?;
            return split_desktop_frame(frame, displays);
        }
        displays
            .iter()
            .map(|display| {
                self.capture(CaptureRequest {
                    target: CaptureTarget::Display(display.id.clone()),
                    include_cursor,
                    include_decoration,
                })
            })
            .collect()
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

    /// Capture a sequence through one provider. The first call selects the
    /// first provider that succeeds. Later calls stay on that provider so a
    /// long screenshot never mixes compositor and portal scaling.
    pub fn execute_stable(
        &self,
        action: CaptureAction,
        selected: &mut Option<usize>,
    ) -> Result<CapturedFrame, PlatformError> {
        let target = match action {
            CaptureAction::Desktop => CaptureTarget::Desktop,
            CaptureAction::Display(id) => CaptureTarget::Display(id),
            CaptureAction::Window(id) => CaptureTarget::Window(id),
            CaptureAction::Area(rect) => CaptureTarget::Area(rect),
        };
        let capability = match &target {
            CaptureTarget::Window(_) => Capability::WindowCapture,
            CaptureTarget::Desktop | CaptureTarget::Display(_) | CaptureTarget::Area(_) => {
                Capability::ScreenCapture
            }
        };
        if !self.grant.allows(capability) {
            return Err(PlatformError::PermissionDenied(capability));
        }
        let request = CaptureRequest {
            target,
            include_cursor: false,
            include_decoration: true,
        };
        self.capture_stable(request, selected)
    }

    fn capture_stable(
        &self,
        request: CaptureRequest,
        selected: &mut Option<usize>,
    ) -> Result<CapturedFrame, PlatformError> {
        if let Some(index) = *selected {
            let provider = if index == 0 {
                &self.provider
            } else {
                self.fallbacks
                    .get(index - 1)
                    .ok_or_else(|| PlatformError::Unavailable("截图提供方序号无效".into()))?
            };
            return provider.capture(request).map_err(|error| {
                PlatformError::Unavailable(format!(
                    "稳定截图 provider {} 失败: {error}",
                    provider.id()
                ))
            });
        }
        let mut last = PlatformError::Unsupported("capture target");
        let mut providers = std::iter::once(&self.provider).chain(self.fallbacks.iter());
        let mut attempts = Vec::new();
        for (index, provider) in providers.by_ref().enumerate() {
            match provider.capture(request.clone()) {
                Ok(frame) => {
                    for attempt in &attempts {
                        let attempt: &ProviderAttempt = attempt;
                        eprintln!(
                            "NuxShot: {} {} {} → {}",
                            attempt.provider, attempt.result, attempt.detail, frame.source
                        );
                    }
                    #[cfg(target_os = "linux")]
                    crate::capture::profile_capture(
                        &frame.source,
                        format_args!(
                            "selected={} pixels={}x{} scale={} damage={:?}",
                            provider.id(),
                            frame.pixels.width,
                            frame.pixels.height,
                            frame.scale,
                            frame.damage
                        ),
                    );
                    *selected = Some(index);
                    return Ok(frame);
                }
                Err(PlatformError::Unsupported(detail)) => {
                    attempts.push(ProviderAttempt::unsupported(provider.id(), detail));
                }
                Err(error @ PlatformError::Unavailable(_)) => {
                    attempts.push(ProviderAttempt::unavailable(provider.id(), &error));
                    last = error;
                }
                Err(error) => return Err(error),
            }
        }
        Err(with_provider_attempts(
            "稳定截图 provider 链失败",
            last,
            &attempts,
        ))
    }
}

fn split_desktop_frame(
    frame: CapturedFrame,
    displays: &[DisplayInfo],
) -> Result<Vec<CapturedFrame>, PlatformError> {
    if displays.len() == 1 {
        return Ok(vec![frame]);
    }
    let left = displays
        .iter()
        .map(|display| display.bounds.x)
        .fold(f64::INFINITY, f64::min);
    let top = displays
        .iter()
        .map(|display| display.bounds.y)
        .fold(f64::INFINITY, f64::min);
    let width = displays
        .iter()
        .map(|display| display.bounds.right() - left)
        .fold(0., f64::max);
    let height = displays
        .iter()
        .map(|display| display.bounds.bottom() - top)
        .fold(0., f64::max);
    if width <= 0. || height <= 0. {
        return Err(PlatformError::InvalidData("显示器布局无效"));
    }
    let scale_x = frame.pixels.width as f64 / width;
    let scale_y = frame.pixels.height as f64 / height;
    displays
        .iter()
        .map(|display| {
            let bounds = display.bounds;
            let x = ((bounds.x - left) * scale_x).round().max(0.) as u32;
            let y = ((bounds.y - top) * scale_y).round().max(0.) as u32;
            let right = ((bounds.right() - left) * scale_x)
                .round()
                .min(frame.pixels.width as f64) as u32;
            let bottom = ((bounds.bottom() - top) * scale_y)
                .round()
                .min(frame.pixels.height as f64) as u32;
            let pixels =
                frame
                    .pixels
                    .crop(x, y, right.saturating_sub(x), bottom.saturating_sub(y))?;
            Ok(CapturedFrame {
                pixels,
                origin: super::core::Point {
                    x: bounds.x,
                    y: bounds.y,
                },
                scale: display.scale,
                source: format!("{}/display", frame.source),
                damage: None,
            })
        })
        .collect()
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
    pub caps: BackendCaps,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BackendSelectionTrace {
    pub detected_backend: String,
    pub selected_backend: String,
    pub active_backend: String,
    pub fallback_chain: Vec<String>,
    pub rejected_backends: Vec<String>,
    pub selection_reason: String,
    pub capabilities: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderAttempt {
    pub provider: String,
    pub result: &'static str,
    pub detail: String,
}

impl ProviderAttempt {
    fn unsupported(provider: &'static str, detail: &'static str) -> Self {
        Self {
            provider: provider.to_owned(),
            result: "unsupported",
            detail: detail.to_owned(),
        }
    }

    fn unavailable(provider: &'static str, error: &PlatformError) -> Self {
        Self {
            provider: provider.to_owned(),
            result: "unavailable",
            detail: error.to_string(),
        }
    }
}

fn with_provider_attempts(
    prefix: &str,
    last: PlatformError,
    attempts: &[ProviderAttempt],
) -> PlatformError {
    let trace = attempts
        .iter()
        .map(|attempt| {
            format!(
                "{}={}({})",
                attempt.provider, attempt.result, attempt.detail
            )
        })
        .collect::<Vec<_>>()
        .join(" -> ");
    PlatformError::Unavailable(format!("{prefix}: {last}; attempts: {trace}"))
}

#[cfg(target_os = "linux")]
fn is_kde_session() -> bool {
    [
        std::env::var("XDG_CURRENT_DESKTOP").ok(),
        std::env::var("XDG_SESSION_DESKTOP").ok(),
        std::env::var("KDE_FULL_SESSION").ok(),
    ]
    .into_iter()
    .flatten()
    .flat_map(|value| {
        value
            .split(':')
            .map(str::to_ascii_uppercase)
            .collect::<Vec<_>>()
    })
    .any(|value| value == "KDE" || value == "PLASMA" || value == "1")
}

#[cfg(target_os = "linux")]
fn is_sandboxed() -> bool {
    std::path::Path::new("/.flatpak-info").exists() || std::env::var_os("SNAP").is_some()
}

#[cfg(target_os = "linux")]
fn normalize_backend_override(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "portal" => Some("portal"),
        "wayland" | "wlroots" => Some("wayland"),
        "x11" => Some("x11"),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn backend_override() -> Option<&'static str> {
    std::env::var("MYSHOT_BACKEND")
        .ok()
        .and_then(|value| normalize_backend_override(&value))
}

pub fn select_capture_backend(
    session: SessionKind,
    wayland_protocol_available: bool,
    portal_available: bool,
) -> BackendSelection {
    if matches!(session, SessionKind::X11) {
        BackendSelection {
            id: "linux-x11",
            reason: "native X11 protocol backend",
            caps: BackendCaps::INSTANT_FREEZE
                .union(BackendCaps::WINDOW_GEOMETRY)
                .union(BackendCaps::CUSTOM_OVERLAY)
                .union(BackendCaps::PERSISTENT_SESSION),
        }
    } else if wayland_protocol_available && matches!(session, SessionKind::Wayland) {
        BackendSelection {
            id: "linux-wayland",
            reason: "Wayland capture protocol backend",
            caps: BackendCaps::INSTANT_FREEZE.union(BackendCaps::CUSTOM_OVERLAY),
        }
    } else if portal_available && matches!(session, SessionKind::Wayland) {
        BackendSelection {
            id: "linux-portal",
            reason: "Wayland portal fallback; capture protocol unavailable",
            caps: BackendCaps::empty(),
        }
    } else if matches!(session, SessionKind::Wayland) {
        BackendSelection {
            id: "linux-wayland",
            reason: "Wayland capture protocol and portal unavailable",
            caps: BackendCaps::empty(),
        }
    } else {
        BackendSelection {
            id: "linux-unknown",
            reason: "session protocol unavailable",
            caps: BackendCaps::empty(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::core::PixelBuffer;
    use super::*;
    #[test]
    fn wayland_protocol_is_preferred() {
        assert_eq!(
            select_capture_backend(SessionKind::Wayland, true, true).id,
            "linux-wayland"
        );
    }

    #[test]
    fn wayland_uses_portal_when_protocol_is_unavailable() {
        assert_eq!(
            select_capture_backend(SessionKind::Wayland, false, true).id,
            "linux-portal"
        );
    }
    #[test]
    fn x11_is_not_replaced_by_portal() {
        assert_eq!(
            select_capture_backend(SessionKind::X11, false, true).id,
            "linux-x11"
        );
    }

    #[test]
    fn wayland_without_protocol_or_portal_is_unavailable() {
        assert_eq!(
            select_capture_backend(SessionKind::Wayland, false, false).id,
            "linux-wayland"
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
                    pixels: super::super::core::PixelBuffer::new(1, 1, vec![0; 4]).unwrap(),
                    origin: super::super::core::Point::default(),
                    scale: 1.,
                    source: "test".into(),
                    damage: None,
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
                caps: BackendCaps::empty(),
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
                "fallback"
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
                    damage: None,
                })
            }
        }
        let service = CaptureService {
            provider: Box::new(Unsupported),
            fallbacks: vec![Box::new(Fallback)],
            grant: CapabilityGrant::allow([Capability::ScreenCapture]),
            selection: BackendSelection {
                id: "portal",
                reason: "primary",
                caps: BackendCaps::empty(),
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
    fn capture_session_pins_provider_and_collects_metrics() {
        struct StableProvider;
        impl CaptureProvider for StableProvider {
            fn id(&self) -> &'static str {
                "stable"
            }
            fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
                Ok(Vec::new())
            }
            fn capture(&self, _: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
                Ok(CapturedFrame {
                    pixels: PixelBuffer::new(2, 2, vec![0; 16]).unwrap(),
                    origin: super::super::core::Point::default(),
                    scale: 1.,
                    source: "stable/source".into(),
                    damage: None,
                })
            }
        }

        let service = CaptureService::from_provider(
            Box::new(StableProvider),
            CapabilityGrant::allow([Capability::ScreenCapture]),
            BackendSelection {
                id: "stable",
                reason: "contract test",
                caps: BackendCaps::empty(),
            },
        );
        let mut session = CaptureSession::new(&service);
        for _ in 0..2 {
            session
                .capture(CaptureAction::Area(super::super::core::Rect {
                    x: 0.,
                    y: 0.,
                    w: 2.,
                    h: 2.,
                }))
                .unwrap();
        }
        assert_eq!(session.metrics().samples, 2);
        assert_eq!(session.metrics().failed_samples, 0);
        assert_eq!(session.metrics().provider.as_deref(), Some("stable"));
        assert_eq!(
            session.metrics().last_source.as_deref(),
            Some("stable/source")
        );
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
