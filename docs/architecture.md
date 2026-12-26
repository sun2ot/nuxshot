# NuxShot cross-platform architecture

This document proposes a path from the current Linux/KDE implementation to a
single application that can support Linux (Wayland and X11), Windows, and
macOS without putting desktop-specific assumptions into the capture/editor
logic.

## Why a boundary is needed

The original prototype wired platform code into nearly every layer. The current
migration keeps the remaining native UI host while routing capture and system
services through explicit providers:

- `src/capture.rs` contains shared Linux monitor geometry plus isolated
  compositor enhancement helpers; `src/platform/linux_capture.rs` owns the
  X11 and Wayland capture provider routing.
- `src/shortcuts.rs` owns the KDE `KGlobalAccel` fallback while
  `src/platform/linux_shortcuts.rs` owns the portal GlobalShortcuts path.
- `src/tray.rs`, `src/icons.rs`, `src/native.rs`, `src/settings.rs`, and
  `src/window.rs` depend on Linux GTK bindings and/or the Linux NSH runtime.
- `build.rs` unconditionally links Linux shared libraries.
- Paths, notifications, clipboard access, and the single-instance lock use
  Linux/XDG conventions directly.

As a result, adding `cfg` flags around `main.rs` would not be enough: the
application and editor would still be coupled to a particular compositor,
desktop shell, and toolkit.

## Target dependency direction

Use a Cargo workspace with one direction of dependency flow:

```text
nuxshot-app  ->  nuxshot-platform  ->  platform backends
      \      ->  nuxshot-core
       \     ->  nuxshot-ui
```

Suggested crates/modules:

- **`nuxshot-core`**: image buffers, selections, annotations, actions, file
  formats, and error types. No GTK, D-Bus, X11, Win32, Cocoa, or environment
  variables.
- **`nuxshot-ui`**: the annotation state machine and rendering primitives. It
  consumes a frozen frame and emits `Action`s; it does not decide how the frame
  was captured or where it is copied.
- **`nuxshot-platform`**: small traits and capability types shared by all
  operating systems.
- **`nuxshot-app`**: command dispatch, orchestration, persistence, and
  dependency injection of the platform services.
- **`platform-linux`**, **`platform-windows`**, **`platform-macos`**: concrete
  implementations selected with target-specific Cargo dependencies.

The first step does not require moving every file into a separate published
crate. Keeping these as modules in one package is fine while the interfaces
stabilize; the important part is the dependency direction.

## Interfaces to stabilize first

Keep the interfaces small and model capabilities explicitly instead of
returning desktop-specific objects:

```rust
pub trait ScreenProvider {
    fn screens(&self) -> Result<Vec<ScreenInfo>, PlatformError>;
}

pub trait CaptureBackend {
    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError>;
}

pub trait WindowBackend {
    fn active_window(&self) -> Result<Option<WindowInfo>, PlatformError>;
}

pub trait Clipboard {
    fn read_image(&self) -> Result<Option<Image>, PlatformError>;
    fn write_image(&self, image: &Image) -> Result<(), PlatformError>;
}

pub trait HotkeyService {
    fn register(&mut self, shortcut: Shortcut, action: ActionId)
        -> Result<(), PlatformError>;
}

pub trait TrayService {
    fn start(&self, menu: &[TrayItem]) -> Result<TrayHandle, PlatformError>;
}

pub trait Notifier {
    fn notify(&self, notification: Notification) -> Result<(), PlatformError>;
}
```

`CaptureRequest` should contain only intent (`FullScreen`, `Screen(id)`,
`ActiveWindow`, `Area`, `Delay`) and preferences such as cursor/decorations.
`CapturedFrame` should contain pixels plus scale and origin metadata. It should
not contain a `GdkMonitor`, an X11 ID, a `KWin` proxy, or a platform file URI.

The host records backend capabilities separately from the provider ID:
`INSTANT_FREEZE`, `WINDOW_GEOMETRY`, `CUSTOM_OVERLAY`, and
`PERSISTENT_SESSION`. Routing facts include the sandbox markers, the session
protocol, the Wayland Registry globals, and `MYSHOT_BACKEND`; desktop names are
diagnostic labels only.

The application should construct a `PlatformServices` value at startup. The
same command and editor code can then run with a Linux, Windows, or macOS
implementation:

```rust
pub struct PlatformServices {
    pub screens: Box<dyn ScreenProvider>,
    pub capture: Box<dyn CaptureBackend>,
    pub windows: Box<dyn WindowBackend>,
    pub clipboard: Box<dyn Clipboard>,
    pub hotkeys: Box<dyn HotkeyService>,
    pub tray: Box<dyn TrayService>,
    pub notifications: Box<dyn Notifier>,
}
```

## Linux backend: prefer capabilities over desktop detection

Linux is not one platform API. The backend should select capabilities at
runtime and use the least privileged mechanism that works:

1. **Wayland protocol path (capability selected)**
   - Detect `/.flatpak-info` and `SNAP` first; sandboxed processes require the
     portal route.
   - In a Wayland session, scan `wl_registry` for
     `ext-image-copy-capture-manager-v1` and `zwlr-screencopy-manager-v1`.
     When either is present, the compositor protocol route is primary and the
     portal is a fallback for operations it cannot provide.
   - Use `xdg-desktop-portal` Screenshot and GlobalShortcuts when the registry
     has no capture manager or when the compositor route is unavailable.
   - Keep all portal calls in one adapter and translate responses into
     `CapturedFrame` and `PlatformError`.
2. **X11 protocol path**
   - Keep root capture, EWMH active-window lookup and window placement in the
     isolated X11 adapter.
   - Detect X11 once in the host router. A Wayland session must never fall back
     to XWayland for native Wayland content.
3. **Desktop enhancements (optional)**
   - On Wayland, `grim`/wlroots screencopy is an enhancement for wlroots
     compositors and KWin ScreenShot2 is an enhancement for KDE/Plasma.
   - Neither enhancement is required by GNOME, niri or UKUI/银河麒麟; the
     portal remains the common capability fallback.
4. **Shell integration**
   - Put tray, notification, config-directory, and single-instance behavior
     behind their own traits. A missing tray implementation must not prevent
     capture mode from starting.

This makes “Linux support” testable as a matrix of capabilities rather than a
list of desktop names. The startup diagnostic reports the selected protocol
backend and its enhancement fallback instead of claiming that a desktop name
alone proves compatibility.

## Windows and macOS adapters

The non-Linux implementations should satisfy the same interfaces without
leaking native handles:

- **Windows**: Windows Graphics Capture for monitors/windows, `RegisterHotKey`
  (or a focused native hotkey service), Win32 clipboard, and
  `Shell_NotifyIcon` for the tray.
- **macOS**: ScreenCaptureKit (with the required user permission flow),
  `CGEvent`/native shortcut integration, NSPasteboard, and `NSStatusItem`.

Permission failures should be typed (`PermissionDenied`, `UserCancelled`,
`Unsupported`) so the UI can explain the next action instead of showing a
backend-specific error string.

## Desktop compatibility assessment

This is the code-level support matrix for the current 0.6.x implementation;
it distinguishes a working backend from a desktop-specific enhancement.

| Environment | Capture path | Shortcuts and tray | Current boundary |
| --- | --- | --- | --- |
| KDE on X11 | Native X11 root/EWMH capture | KGlobalAccel and StatusNotifierItem | Protocol path is complete; KWin is not required |
| KDE on Wayland | Registry-selected wlroots route; Portal fallback; KWin enhancement | Portal GlobalShortcuts, then KGlobalAccel | KWin remains an enhancement; no KDE API is required for the common route |
| niri on Wayland | Registry-selected wlroots route; Portal fallback | Portal GlobalShortcuts when supplied by the session | No KWin dependency; continuous long capture still needs ScreenCast/PipeWire |
| 银河麒麟 X11 | Native X11 root/EWMH capture | KGlobalAccel only when its service is present; StatusNotifierItem | No UKUI-specific capture dependency |
| 银河麒麟 Wayland | Registry-selected Wayland route; Portal fallback; compositor enhancement when present | Depends on supplied desktop services | Protocol path is the common baseline; real-device validation remains required |

The Windows port is isolated behind `cfg(windows)` and does not change the
Linux capture, clipboard, shortcut, or tray modules. Linux capture commands
and the editor freeze now use `CaptureService`; the GTK windows remain only as
the rendering/interaction host for the returned frames.

## Architecture health

The project is suitable for continued multi-platform development, with a
healthy but incomplete boundary:

- **Healthy**: data-only capture contracts, typed platform errors, capability
  grants, one session router, and protocol-specific providers are in place.
- **Implemented**: sandbox detection, `MYSHOT_BACKEND` overrides, Wayland
  Registry capability probing, `BackendCaps`, native X11 routing with EWMH
  frame extents, per-output frame cropping with scale metadata, compositor
  enhancement fallback, and portal-first global shortcut selection.
- **Remaining by design**: in-process `ext-image-copy-capture-v1` and
  `zwlr-screencopy` buffer bindings are Phase 2 work; the current protocol
  route uses the `grim` protocol client bridge. ScreenCast+PipeWire streaming
  remains Phase 3 for persistent window/region frames and long capture.
- **Validation**: code-level compatibility is implemented, but real GNOME,
  KDE, niri and UKUI/Kylin sessions are still required before claiming
  hardware-level completion.

## UI and rendering

The current GTK/NSH FFI layer should not own capture policy. There are two
reasonable migration choices:

1. keep a native UI per operating system behind a common `nuxshot-ui` state
   machine; or
2. move the overlay and settings UI to a cross-platform toolkit (for example a
   `winit` + `egui`/`wgpu` frontend) while keeping the platform adapters native.

Either choice is viable. The important rule is that the editor receives a
`CapturedFrame` and emits actions; it never calls KWin, X11, D-Bus, or shell
commands directly. For Wayland, the overlay must also handle compositor
restrictions explicitly instead of assuming that a transparent fullscreen GTK
window can always read or place pixels.

## Build, packaging, and test strategy

- Make Linux-only dependencies target-specific in `Cargo.toml`; remove
  unconditional Linux soname linking from `build.rs`.
- Add a CI matrix for `ubuntu-latest`, `windows-latest`, and `macos-latest`.
  The non-Linux jobs should at least compile the core/app and run unit tests.
- On Linux, run unit tests for core and adapter contracts, plus smoke tests in
  both an X11 session and a Wayland session. A portal mock should cover the
  request/response and cancellation paths.
- Keep packaging in per-target directories (`packaging/linux`,
  `packaging/windows`, `packaging/macos`) and do not make a Debian dependency
  part of the core build.
- Add a `--diagnose` command that prints the selected backend, permissions, and
  optional integrations. This will make reports from different desktop
  environments actionable.

## Incremental migration plan

1. Keep the current host/provider contracts as the stable seam.
2. Replace the `grim` bridge with direct wlroots
   `ext-image-copy-capture-v1`/`wlr-screencopy` buffer bindings behind the
   Wayland provider.
3. Add ScreenCast Portal + PipeWire for continuous window/region frames and
   long capture without repeated still-image requests.
4. Move Wayland clipboard ownership into a host-owned lifetime service.
5. Validate GNOME, KDE, niri, Xfce and UKUI/Kylin in a real-session matrix.

This sequence keeps each PR reviewable and leaves a working Linux build after
every step. A single “port everything” PR would be much harder to review and
would make regressions on one desktop environment difficult to isolate.

## NSH-derived design rules

The detailed plugin design is in [`docs/plugin-architecture.md`](plugin-architecture.md).
It applies four lessons from Native Shell:

- keep a platform-free core and a thin host/backend dependency direction;
- treat UI backends as hosts that mount shared components, not as capture
  policy;
- expose native integrations through typed, data-only components and events;
- make capabilities explicit and test the core headlessly, with platform
  contract tests on each target.

NSH's `AppView` model is a good fit for NuxShot's control center and settings,
but compositor-sensitive screen capture must remain an injected NuxShot
service. That separation lets the same shell run on Linux, Windows and macOS
without pretending that their capture and permission models are identical.
