# NuxShot pluggable architecture

This is the detailed design for making NuxShot cross-platform while keeping the
Linux desktop integrations replaceable. It is intentionally modeled after the
parts of [Native Shell (NSH)](https://nsh.dev/docs/architecture/) that scale
well: a platform-free core, thin platform backends, a host that owns policy,
small typed bridges, and explicit capabilities.

## 1. What to take from NSH

NSH is not cross-platform because GTK, AppKit, and Win32 are interchangeable.
It succeeds by keeping them below a stable engine boundary:

- `nsh-core` owns geometry, layout, state and rendering primitives and has no
  platform or JavaScript dependency.
- `nsh-engine` owns the runtime and hands work to a selected platform backend.
- Each platform crate owns its native view, text, input and accessibility
  integration. The API above it stays shared.
- A host can embed an `AppView`, load a Rust root or a bundle, and register
  native components before loading the UI.
- Native components cross the boundary with data props/events and commands,
  not leaked native handles.
- Capabilities are declared by the app and reduced by the host. A missing
  capability fails as a typed runtime error instead of silently falling back.
- The same core has headless tests; platform tests run on the platform that
  owns the backend.

NuxShot should copy those boundaries, not copy NSH's implementation. NSH should
be the UI shell and component runtime, while screenshot capture and desktop
integration remain NuxShot-owned services.

## 2. Proposed workspace

```text
nuxshot/
  crates/
    core/          # pure domain types and image/annotation operations
    ui/            # editor state machine and UI-facing view model
    sdk/           # versioned plugin contracts and capability types
    host/          # application policy, resolver, lifecycle and diagnostics
    nsh-shell/     # NSH AppView, control center and settings UI
    plugins/
      linux-portal/
      linux-x11/
      linux-kde/
      windows/
      macos/
      clipboard/
      filesystem/
      notifications/
      hotkeys/
  packaging/
    linux/
    windows/
    macos/
```

The first migration can keep this structure as modules in one Cargo package;
extract crates only when a boundary is proven. The dependency rule is strict:

```text
core <- ui <- sdk <- host <- nsh-shell
                         \<- platform plugins
```

`core`, `ui`, and `sdk` must compile on every target without GTK, X11, D-Bus,
Win32, Cocoa, or environment-variable assumptions. Only the host and plugins
may depend on a platform SDK.

## 3. Service contracts

The plugin API should describe user intent and results, not implementation
objects. A minimal contract looks like this:

```rust
pub trait Plugin {
    fn manifest(&self) -> &Manifest;
    fn capabilities(&self) -> CapabilitySet;
}

pub trait CaptureProvider: Plugin {
    fn enumerate(&self) -> Result<Vec<DisplayInfo>, PlatformError>;
    fn capture(&self, request: CaptureRequest) -> CaptureFuture;
}

pub trait OverlayProvider: Plugin {
    fn present(&self, model: OverlayModel) -> Result<OverlayHandle, PlatformError>;
}

pub trait InputProvider: Plugin {
    fn register(&mut self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError>;
    fn events(&mut self) -> EventStream<InputEvent>;
}

pub trait DesktopServices: Plugin {
    fn clipboard(&self) -> &dyn Clipboard;
    fn tray(&self) -> &dyn Tray;
    fn notifications(&self) -> &dyn Notifier;
    fn paths(&self) -> &dyn UserPaths;
}
```

A plugin must never return `GdkMonitor`, `HWND`, `NSView`, `wl_surface`, X11
IDs, D-Bus proxies, or a GTK widget through these traits. Those values stay
inside the plugin. The shared types are plain, serializable data:

```rust
pub struct CaptureRequest {
    pub target: CaptureTarget,       // all, display(id), window(id), area(rect)
    pub include_cursor: bool,
    pub include_decoration: bool,
    pub scale: ScalePolicy,
}

pub struct CapturedFrame {
    pub image: Image,
    pub origin: Point,
    pub scale: PixelScale,
    pub source: SourceInfo,
}

pub enum PlatformError {
    PermissionDenied { capability: Capability },
    UserCancelled,
    Unsupported { operation: Operation, reason: String },
    TemporarilyUnavailable { retry_after: Option<Duration> },
    Backend { plugin: PluginId, message: String },
}
```

For large images, the contract should use an owned `Image` in-process and a
versioned `FrameRef` (temporary file or shared-memory handle) across a process
boundary. Never serialize a multi-megapixel frame as repeated JSON props.

## 4. Plugins are selected by capabilities, not desktop names

At startup, the host gathers facts once:

```rust
pub struct PlatformFacts {
    pub os: Os,
    pub session: SessionKind,       // wayland, x11, windows, macos
    pub compositor: Option<String>, // diagnostic only
    pub permissions: PermissionSet,
    pub display_server: DisplayServer,
}
```

Each plugin advertises a score and requirements. The resolver chooses the
highest-ranked provider whose requirements are satisfied, then records the
choice in diagnostics:

```rust
pub trait ProviderSelector<T> {
    fn select(&self, facts: &PlatformFacts, requested: Operation)
        -> Result<Selected<T>, ResolveError>;
}
```

Example Linux order:

| Capability | Wayland | X11 | KDE/wlroots enhancement | Fallback |
|---|---:|---:|---:|---:|
| Desktop/display screenshot | Portal 100 | X11 100 | KWin/grim 90 | None |
| Fixed area screenshot | Portal 0 | X11 100 | KWin/grim 90 | ScreenCast phase |
| Window screenshot | Portal selector 100 | X11/EWMH 100 | KWin active-window 110 | ScreenCast phase |
| Global shortcuts | Portal 100 | Portal/KDE 90 | KGlobalAccel 90 | CLI binding |
| Tray | StatusNotifier 80 | StatusNotifier 80 | Desktop shell 90 | No tray |

The numbers are policy defaults, not hard-coded `if KDE` branches. Users can
override a provider in preferences, and a provider can be disabled without
changing the rest of the application.

This is the key Linux rule: GNOME, KDE, Cinnamon, XFCE and tiling compositors
are all environments that provide different capabilities. They are not
separate application architectures.

## 5. Linux backend decomposition

### Wayland/freedesktop

`linux-portal` owns all `xdg-desktop-portal` calls, request handles,
permission/cancellation handling and URI-to-frame conversion. It is the
mandatory route in a sandbox and the capability fallback for Wayland sessions
without a capture manager in `wl_registry`.

The overlay is a normal NSH/GTK window that edits the returned frozen frame;
it does not assume that it can capture the desktop pixels underneath it. For
interactive capture, the portal request is responsible for selecting the
screen/window/area and the host receives a `CapturedFrame`.

### X11

`linux-x11` owns root-window capture, monitor geometry, EWMH active-window
lookup and always-on-top placement. It is initialized once when the session is
X11; the rest of the app only sees the shared contracts.

### KDE

`linux-kde` is an optional enhancement for KWin's ScreenShot2 and
KGlobalAccel. It may win for operations it supports, but it must not be the
only implementation. If the KWin service disappears, the resolver can select
portal or X11 for the next request.

### Wayland enhancements

`linux-wayland-wlroots-enhancement` uses `grim` as the current screencopy
bridge after the host confirms a supported registry manager. KDE's KWin
ScreenShot2 is an enhancement only when the KDE service is present. Both are
optional and can be absent without changing the portal fallback route.

## 6. NSH shell versus native platform plugins

Use NSH for the control center, settings, command palette and annotation
controls. Keep the capture backend and compositor-sensitive overlay in
platform plugins.

```text
NuxShot host
  ├─ NSH AppView (settings/control center)
  ├─ NSH component registry (toolbar, color picker, OCR status)
  ├─ CaptureProvider selected by resolver
  ├─ OverlayProvider selected by resolver
  └─ DesktopServices selected by resolver
```

The shell should follow NSH's host rules:

1. Register NuxShot native components before loading the AppView.
2. Expose JSON/typed props, events and small commands. Pass IDs and metadata,
   not GTK or native handles.
3. Keep shared behavior in the UI component library and use explicit desktop
   modules only for real platform capabilities.
4. Keep each AppView independent so settings, editor and future plugin views
   can be mounted or stopped without global state leaks.
5. Let the host grant capabilities to a view. A settings view should not gain
   capture or filesystem access merely because it is rendered by the shell.

This gives us a stable UI even if the screenshot backend changes from GTK to a
native Windows or macOS overlay later.

## 7. Extension and trust model

There are two plugin classes:

### Built-in trusted plugins

Compiled into the release and selected by target-specific Cargo features.
These can use native SDKs and zero-copy image buffers. They implement the
platform adapters shipped by NuxShot.

### External plugins

Loaded as a separate process through a versioned JSON/MessagePack protocol.
They can provide upload sinks, OCR engines, annotation tools or custom export
formats, but cannot call native APIs directly. The host grants capabilities
such as:

```toml
id = "com.example.nuxshot.imgur"
api = "1"
entry = "nuxshot-plugin"

[capabilities]
read_frames = true
network_hosts = ["api.example.com"]
write_files = false
receive_clipboard = false
```

Do not use Rust trait-object ABI or `libloading` as the public plugin ABI.
Rust's ABI is not stable across compiler versions. Use a versioned protocol
for external plugins and keep the trait API for in-process, built-in plugins.

A plugin handshake should include `api_version`, `plugin_id`, requested
capabilities and supported operations. The host returns the granted subset;
unsupported operations fail with `PermissionDenied` or `Unsupported` rather
than panicking.

## 8. Event and lifecycle model

The host owns one event loop and routes events to the active session:

```text
platform event -> host event router -> ui state machine -> effect request
                                           ^                    |
                                           |                    v
                                     captured frame <- provider result
```

Effects are explicit (`CopyFrame`, `SaveFrame`, `RunOcr`, `PinFrame`, `OpenUrl`)
and dispatched to services. The editor never starts a process, touches the
clipboard, or calls D-Bus directly.

Every provider must support cancellation. A second capture request cancels the
first, and a closed overlay releases the portal request, D-Bus stream and
shared image buffer. This prevents leaked screenshot sessions under Wayland
and stale global shortcuts when settings reload.

## 9. Configuration and diagnostics

Use a versioned host configuration, not scattered environment-variable reads:

```toml
schema = 1
capture_provider = "auto"
overlay_provider = "auto"
hotkey_provider = "auto"

[plugins.linux-kde]
enabled = true
priority = 90

[permissions]
allow_screen_capture = true
allow_global_shortcuts = true
```

`nuxshot --diagnose` should print:

- OS, session and compositor (for context only)
- selected provider for every capability
- rejected providers and their reason
- granted/denied permissions
- plugin API versions and health
- instructions for fixing missing portal, tray or shortcut support

This is more useful than a generic “capture failed” when a report comes from
another Linux desktop.

## 10. Testing contract

### Core and host

Run on every target without a display:

- property tests for selection geometry, scale/origin transforms and annotation
  operations;
- resolver tests with fake `PlatformFacts` and fake provider manifests;
- capability tests proving a denied operation never reaches a plugin;
- lifecycle tests for cancellation and provider restart;
- headless UI tests using the NSH engine and fake services.

### Provider contract tests

Every built-in provider runs the same contract suite:

- enumerate displays;
- capture display/area/window where supported;
- return typed errors for permission and cancellation;
- copy/paste a frame without changing pixel format;
- release resources after cancellation.

### Environment matrix

- Linux X11: Xvfb plus an X11 provider smoke test.
- Linux Wayland: a nested compositor plus portal mocks and a real screenshot
  request on at least one CI job.
- KDE: KWin/KGlobalAccel integration tests are optional and must not gate the
  portal/X11 core.
- Windows: Windows Graphics Capture and `RegisterHotKey` tests on a Windows
  runner.
- macOS: ScreenCaptureKit permission/cancellation tests on a macOS runner.

## 11. Migration PR sequence

1. **Contracts**: add `core`, `sdk`, `PlatformFacts`, `PlatformError`, provider
   manifests and fake-service tests. No behavior change.
2. **Host extraction**: move current `main.rs` orchestration into `host` and
   inject a `PlatformServices` bundle.
3. **Linux adapters**: wrap current X11, KWin and wlroots code as independent
   providers; move GTK/NSH settings into `nsh-shell`.
4. **Portal-first**: implement `linux-portal`, resolver scoring and diagnostics.
5. **Desktop services**: extract clipboard, paths, notifications, tray and
   shortcuts into plugins.
6. **External extension protocol**: add process isolation and one sample export
   plugin, such as a file-format sink.
7. **Windows/macOS**: add the native providers and per-target packaging/CI.
8. **Remove coupling**: delete direct platform calls from `core`, `ui` and
   `host`; enforce the dependency graph in CI.

The desired end state is not “one giant cross-platform backend”. It is a small
host plus a set of independently testable providers, with NSH supplying a
shared native UI shell and each desktop supplying only the APIs it owns.

## Current implementation status

The first implementation slices are now present in `src/platform/`:

- Rust 2024 module layout uses `src/platform.rs` plus explicit child paths; no
  `mod.rs` files are used.

- `core.rs` contains data-only requests, frames, capabilities and typed errors;
  `sdk.rs` contains provider traits; `host.rs` owns composition and capture
  capability checks; `plugins.rs` validates manifests and computes grants.
- `linux.rs` owns Linux session detection and backend status reporting.
- `linux_capture.rs` contains the native X11 provider and the Wayland
  compositor enhancement provider. Session routing is owned by
  `CaptureService`; the `full`, `window`, region and editor-freeze paths all
  enter through `CaptureService -> CaptureRequest -> PixelBuffer`.
- `linux_desktop.rs` adapts notifications, XDG picture paths and `xdg-open`.
- `linux_clipboard.rs` adapts X11/Wayland image and text clipboard operations.
- `linux_shortcuts.rs` adapts KGlobalAccel; settings become data-only
  `ShortcutBinding` values before reaching the provider.
- `linux_portal.rs` implements the xdg-desktop-portal Screenshot request and
  response lifecycle; the host selects it as the Wayland primary and routes
  unsupported fixed-area requests to compositor enhancements.
- `host::CaptureService::execute` is the business facade for desktop/display/
  window/area capture, so command code no longer hand-builds provider requests.
- `plugins.rs` now includes a versioned JSON message protocol and a host-side
  `PluginSession` lifecycle with capability authorization and shutdown.
- `ui/App.tsx` uses a typed host API for save, directory selection and launch
  intents, keeping platform side effects in Rust.
- `macos.rs` uses `screencapture`, `pbpaste`/`pbcopy`, `osascript` and `open`;
  `windows.rs` uses PowerShell/.NET screen, clipboard and shell bridges. Global
  hotkey registration and full display enumeration still need their native
  event-loop bindings.
- `src/main.rs` and `build.rs` isolate Linux-only NSH/GTK dependencies, so the
  Windows/macOS host now cross-checks without pulling Linux libraries.
- `.github/workflows/ci.yml` validates Linux build/test/TSX and runs real
  `cargo check --target` jobs on Windows/macOS; WiX and `.app` manifests are
  checked in.

The direct wlroots protocol bindings, ScreenCast+PipeWire stream provider,
Wayland clipboard lifetime service and real desktop integration tests remain
open. These are explicit Phase 2/3 follow-ups, not alternate capture
architectures.
