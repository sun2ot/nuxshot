# NuxShot cross-platform architecture

This document proposes a path from the current Linux/KDE implementation to a
single application that can support Linux (Wayland and X11), Windows, and
macOS without putting desktop-specific assumptions into the capture/editor
logic.

## Why a boundary is needed

The current binary is a good Linux prototype, but platform code is wired into
nearly every layer:

- `src/capture.rs` enumerates monitors through GDK, captures X11 root windows
  directly, calls KWin's D-Bus screenshot API, and shells out to Spectacle.
- `src/shortcuts.rs` only knows KDE's `KGlobalAccel` protocol.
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

1. **Wayland/freedesktop path (default)**
   - Use `xdg-desktop-portal` for screenshot and screen/window selection.
   - Use the portal global-shortcuts API when available.
   - Keep all portal calls in one async adapter and translate responses into
     `CapturedFrame` and `PlatformError`.
2. **X11 path**
   - Keep direct X11 capture and window placement in an isolated X11 adapter.
   - Detect X11 once at startup; do not spread `if x11()` checks through the
     editor or command dispatcher.
3. **Desktop enhancements (optional)**
   - KDE KWin/KGlobalAccel can remain an optional enhancement, not the required
     path. GNOME, Cinnamon, XFCE, and other desktops must still work through
     the portal/X11 adapters.
   - Spectacle should be a last-resort compatibility helper, never the core
     capture API.
4. **Shell integration**
   - Put tray, notification, config-directory, and single-instance behavior
     behind their own traits. A missing tray implementation must not prevent
     capture mode from starting.

This makes “Linux support” testable as a matrix of capabilities rather than a
list of desktop names. The startup diagnostic should report the selected
backend (for example `wayland + portal`, `x11`, or `kde enhancement`) and the
capabilities that are unavailable.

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
| KDE on X11 | X11 root capture, KWin window/area capture, Spectacle fallback | KGlobalAccel and StatusNotifierItem | Supported legacy path; KWin is optional for full-screen capture |
| KDE on Wayland | KWin `ScreenShot2` for the editor, portal for host full/window actions | KGlobalAccel and StatusNotifierItem | Supported when KWin, portal and session services are available |
| niri on Wayland | xdg-desktop-portal for host actions; no KWin provider | No niri-specific shortcut or tray provider | Full/window host actions can work with a portal; custom overlay, long capture and shortcuts need a follow-up backend |
| 银河麒麟 X11 | X11 root capture and the KDE/Spectacle compatibility probes | KGlobalAccel only when its service is present; StatusNotifierItem when a host is present | The X11 capture path is usable, but there is no UKUI-specific integration |
| 银河麒麟 Wayland | xdg-desktop-portal when the session bus provides it | Depends on the desktop services | Portal-backed host actions are available; editor parity is not guaranteed without a compositor provider |

The Windows port is isolated behind `cfg(windows)` and does not change the
Linux capture, clipboard, shortcut, or tray modules. Linux regression risk is
therefore in shared UI/data contracts rather than native capture code. The
remaining Linux gap is architectural rather than a Windows regression:
`linux_main::capture_ui` still enters the legacy overlay directly, while
`CaptureService` is used by `full` and `window`. The next platform work should
inject an interactive capture provider into that overlay instead of adding
more desktop-name branches.

## Architecture health

The project is suitable for continued multi-platform development, with a
healthy but incomplete boundary:

- **Healthy**: data-only capture contracts, typed platform errors, capability
  grants, provider selection, and target-specific dependencies are already in
  place; the Windows control center and Linux host share the same settings UI.
- **Needs consolidation**: Linux region capture, long capture, active-window
  semantics, and display enumeration still bypass or exceed the provider
  contract in the legacy modules.
- **Desktop coverage debt**: niri and UKUI/银河麒麟 have no native shortcut,
  tray, or compositor adapters; portal fallback is intentionally limited.
- **Recommended direction**: finish the interactive capture seam, add portal
  display/selection contract tests, then implement desktop adapters one at a
  time. Do not move platform calls back into the editor or duplicate Windows
  behavior in Linux modules.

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

1. Introduce the platform traits and `PlatformServices`; wrap the existing
   Linux code as the first backend with no behavior change.
2. Move clipboard, notifications, paths, tray, and shortcuts behind traits.
3. Add the freedesktop portal adapter and make it the Wayland default; keep
   KWin/X11 as isolated optional backends.
4. Add Windows and macOS adapters and target-specific packaging.
5. Replace the direct GTK/NSH assumptions in the overlay/settings UI, or keep
   them behind a UI adapter if a native frontend is preferred.
6. Remove compatibility shell-outs once the corresponding adapter has parity.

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
