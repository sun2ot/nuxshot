# NuxShot 跨平台总方案

## 文档用途

本文是 NuxShot 跨平台开发的总入口，记录架构边界、平台能力、环境识别、完整工作流、问题方案、TODO、阻塞条件和验收标准。

本文的判断以代码和工具检测结果为准。平台环境会变化，因此任何“当前阻塞”都必须写明解除条件。环境暂时不可用时，核心架构工作继续推进，平台专属验证移动到对应 runner 或真实设备。

当前版本以 `Cargo.toml` 为准。当前 Rust 工具链由 `rust-toolchain.toml` 固定。

## 必读文件

- `AGENTS.md` 记录全局开发规则。
- `docs/architecture.md` 记录模块边界和数据流。
- `docs/platform-linux.md` 记录 Linux 会话和后端。
- `docs/platform-windows-macos.md` 记录 Windows、macOS 和权限。
- `docs/ci-release.md` 记录 CI、制品和发布。
- `docs/diagnostics.md` 记录问题排查顺序。
- `docs/isolated-compositor-testing.md` 记录隔离合成器测试的环境边界、profile、场景和清理流程。
- `docs/acceptance-matrix.md` 记录业务、平台、桌面、版本和证据矩阵。
- `docs/todo.md` 记录可执行任务清单。
- `scripts/detect-environment.sh` 识别当前开发环境。
- `scripts/run-isolated-compositor.sh` 是 Linux Wayland 默认会话验证入口。
- `scripts/record-acceptance-environment.sh` 生成版本和环境证据清单。
- `scripts/benchmark-capture.sh` 运行隔离截图性能基线。
- `scripts/guard-ci-contract.sh` 和 `scripts/validate-release-assets.sh` 守护 CI 矩阵与发布完整性。

## 当前环境快照

快照必须通过以下命令重新生成。

```bash
scripts/detect-environment.sh
```

2026 年 12 月 31 日当前工作环境的关键事实如下。每次验收仍需用脚本生成新的 manifest，表内数据只描述本机能力边界。

| 项目 | 当前值 |
| --- | --- |
| 主机 | CachyOS Linux x86_64 |
| 会话 | Wayland |
| 桌面 | niri |
| Rust | 1.101.0 |
| Edition | 2024 |
| Linux 目标 | x86_64、aarch64 |
| Windows 目标 | x86_64-pc-windows-msvc、aarch64-pc-windows-msvc、x86_64-pc-windows-gnu |
| macOS 目标 | x86_64-apple-darwin、aarch64-apple-darwin |
| 可用 Linux 工具 | meson、ninja、clang、lld、gcc、MinGW、makepkg、dpkg-deb、rpmbuild、grim、Weston、Hyprland、niri、wayland-info、D-Bus session、GTK4 开发模块 |
| 当前缺少 | linuxdeploy、appimagetool、PowerShell、Xcode、codesign、notarytool、sway、labwc、虚拟 keyboard 工具 |
| 当前可以做 | Linux 核心、Wayland 隔离协议验证、niri nested 验证、Rust 测试、deb/rpm/Arch 打包准备 |
| 当前需要 runner | Windows MSVC、macOS 原生、Windows 签名、macOS 签名公证 |

环境判断规则如下。

1. `Linux + Wayland` 可以运行 Linux 核心验证和 Wayland 会话诊断。
2. `Linux + niri` 可以在隔离合成器 profile 中验证 niri 进程、Wayland registry、grim 和截图协议探测。宿主 niri 不作为测试目标。
3. `meson`、GTK4、gtk4-layer-shell、`dpkg-deb` 和 `rpmbuild` 已在当前主机可探测，Linux deb/rpm/Arch 任务可以继续。
4. 缺少 `linuxdeploy` 或 `appimagetool` 时，只有 AppImage 任务进入等待工具状态，不能修改核心架构。
5. Windows MSVC 构建必须在 Windows runner 验证，Linux 主机的 Rust target 只负责依赖解析和可选交叉检查。
6. macOS 编译、签名和公证必须在 macOS runner 完成。
7. 环境阻塞只影响对应平台任务，不能阻塞 `src/platform/core.rs`、`src/platform/sdk.rs`、host router、诊断、测试和文档。

## 隔离合成器验证

Linux Wayland 会话验证默认运行在独立合成器环境中。测试脚本创建私有运行目录、Wayland socket、D-Bus session、XDG 配置目录和进程组。宿主合成器只负责承载开发者桌面，不能成为测试目标。

```bash
scripts/run-isolated-compositor.sh --compositor all --scenario all
scripts/test-desktop-bus.sh
```

当前 profile 的判断按以下规则记录。

| Profile | 当前目标 | 当前状态 |
| --- | --- | --- |
| Weston headless | registry、seat、output、D-Bus 隔离和失败诊断 | 可运行，当前没有标准 screencopy 协议 |
| niri nested | niri socket、screencopy、grim、NuxShot full capture | 私有 Weston → niri 隔离 capture 已通过 |
| Hyprland headless | Aquamarine headless、screencopy、输入和截图 | 直接 Aquamarine headless BLOCKED，私有 KWin virtual parent capture 已通过 |
| sway headless | wlroots headless 和截图 | 工具存在时自动加入矩阵 |
| labwc headless | wlroots headless 和截图 | 工具存在时自动加入矩阵 |

profile 无法启动时不能切换到宿主 niri，也不能把探测结果写成 session verified。脚本会保留错误摘要到标准错误并回收会话，`all` 模式继续其他 profile。

长截图验证分为协议、应用和交互三个层级。协议和应用层可以在当前环境执行。交互层需要 Portal、虚拟输入协议和滚动 fixture，完成后才能把 niri 或 Hyprland 长截图标记为 `session-verified`。

## 核心架构规则

### 分层

```text
业务层
  -> PlatformServices
  -> SDK traits
  -> Host router / supervisor
  -> Platform adapters
  -> OS、桌面服务、协议和原生库
```

核心数据类型只能出现在平台无关层。

```text
CaptureRequest
CapturedFrame
DisplayInfo
PixelBuffer
PixelFormat
PixelBufferPool
ShortcutBinding
PlatformError
ShortcutHealth
BackendSelection
BackendSelectionTrace
ProviderAttempt
Desktop feedback sound
```

平台类型只能留在适配器内部。

```text
GdkMonitor
HWND
NSView
wl_surface
D-Bus Proxy
PipeWire node
KWin proxy
```

### 业务层禁用项

业务层不能直接调用以下内容。

- `grim`
- `notify-send`
- `busctl`
- KGlobalAccel
- Portal D-Bus
- Windows API
- macOS Carbon、Cocoa 或 CoreGraphics
- X11 原生句柄
- Wayland 原生对象

这些调用必须经过 provider、adapter 或 host supervisor。

### 回退规则

每次回退必须记录以下信息。

- 原始 provider
- 失败阶段
- 原始错误
- 选中的 provider
- 当前能力集合
- 可执行排查动作

桌面反馈由 `DesktopServices` 统一提供通知和提示音。通知、提示音、保存、
OCR 和长截图参数都必须从设置模型进入运行时，不能只停留在 UI。

禁止把回退后的成功状态写成“全平台支持”。

## 截图架构

### 当前路径

```text
CaptureService
  -> X11Capture
  -> WaylandEnhancement
       -> grim
       -> KWin ScreenShot2
  -> PortalCapture
       -> Portal Screenshot
       -> 文件读取
       -> PixelBuffer crop
```

`execute_stable()` 会在第一次成功捕获后固定 provider，长截图不会混合不同 provider。
`CapturedFrame` 现在统一携带 `scale`、`damage`，`PixelBuffer` 统一携带
`stride` 和 `PixelFormat`。`PixelBufferPool` 已提供有上限的 RGBA allocation
复用契约，direct frame provider 接入时可以直接使用。grim 的区域和显示器路径
已经直接输出 RGBA `PixelBuffer`，避免重复经过 Cairo BGRA 转换。

### 最终路径

```text
WaylandCaptureProvider
├── ExtImageCopyProvider
├── WlrScreencopyProvider
├── PortalPipeWireProvider
└── PortalScreenshotProvider
```

优先级如下。

```text
ext-image-copy
  -> wlr-screencopy direct
  -> grim bridge
  -> Portal ScreenCast + PipeWire
  -> Portal Screenshot
```

### ext-image-copy 当前实现

独立 Wayland provider 已落地，使用 `wayland-protocols 0.32.13` staging
Rust binding 和进程内 `wl_shm` buffer。

1. 扫描 `wl_registry`。
2. 创建 image copy source。
3. 接收 buffer constraints。
4. 第一阶段使用 `wl_shm` buffer pool。
5. 第二阶段加入 dmabuf。
6. 处理 frame ready、failed、damage 和尺寸变化。
7. 输出统一 `CapturedFrame`。
8. 保留 grim 作为兼容回退。

当前状态是代码和 host 路由已完成。niri 与 Hyprland 的私有隔离应用 capture 已通过，真实桌面通知、快捷键触发、长截图交互、dmabuf、多输出热插拔和 session 性能数据继续保留在后续队列。

### Portal ScreenCast + PipeWire 实现计划

Portal Screenshot 只作为低能力回退。持续长截图使用 ScreenCast session。

```text
CreateSession
  -> SelectSources
  -> Start
  -> OpenPipeWireRemote
  -> PipeWire stream node selection
  -> raw format negotiation
  -> mapped buffer dequeue
  -> RGBA frame conversion
  -> stream geometry and multi-display composition
  -> restore-token recovery
  -> CaptureFrame
```

必须保存和更新 restore token。每次恢复 session 后保存新 token。多显示器使用 stream metadata 计算位置、逻辑尺寸、像素尺寸和 scale。公共 PipeWire adapter 统一处理 stream state、buffer mapping、格式转换、hotplug 重建和诊断。Portal 控制面与 PipeWire raw-frame adapter 通过同一个 worker session 组合，Portal provider 对业务层只暴露 `CaptureProvider`，不暴露 D-Bus、PipeWire 或 `Rc` 句柄。连续采样复用 Portal session、restricted core 和按 node 缓存的 stream，node 或几何变化时才重建。

### 多显示器模型

禁止只依靠 GDK 显示器列表推断 Portal 像素坐标。统一使用以下数据。

```rust
pub struct StreamGeometry {
    pub source_id: String,
    pub logical_origin: Point,
    pub logical_size: Size,
    pub pixel_size: Size,
    pub scale: f64,
    pub source_type: SourceType,
}
```

验收必须覆盖负坐标、混合 DPI、不同分辨率、旋转显示器和热插拔。

## 长截图方案

### 算法层

现有 `scroll::Strip` 继续保留，负责以下能力。

- 多帧重叠检测
- 向下位移识别
- 向上滚动忽略
- 快速滚动参考帧更新
- 粘性区域裁剪
- 尺寸变化拒绝
- 最大高度保护
- 最大内存保护
- 预览帧更新

### 采样层

长截图不能直接调用具体桌面 API。采样必须使用：

```text
CaptureService::execute_stable(CaptureAction::Area)
```

### niri

niri 默认优先使用进程内 `ext-image-copy-capture`，随后回退到
`wlr-screencopy`、grim/KWin bridge 或 Portal ScreenCast + PipeWire。
性能数据必须通过 `NUXSHOT_PROFILE_CAPTURE=1` 记录。

### Hyprland

Hyprland 优先使用 ext-image-copy 或 wlr-screencopy。grim 作为过渡 bridge。长截图期间 provider 固定，不允许在 grim、Portal、其他 provider 之间切换。

### 长截图完成标准

- 单显示器连续滚动成功。
- 快速滚动不重复拼接。
- 向上滚动不污染结果。
- Sticky header 不产生重复带。
- Portal stream 和 compositor direct frame 都能输出相同尺寸合同。
- provider 断开时 UI 显示后端和恢复动作。
- niri 和 Hyprland 真实会话分别通过 30 秒连续滚动测试。

## 快捷键架构

### 当前接口

`ShortcutProvider` 是统一入口。Linux 由 Portal GlobalShortcuts 和 KDE KGlobalAccel 组成组合 provider。
接口已经增加 `detected_backend()`，`register()` 仍然返回统一的
`PlatformError`。listener 由 provider 返回 `JoinHandle`，由
`ShortcutSupervisor` 负责生命周期。

### 最终接口

```rust
pub trait ShortcutProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn detected_backend(&self) -> &'static str;
    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError>;
    fn unregister(&self) -> Result<(), PlatformError>;
}
```

健康状态至少包含：

- `Registered`
- `Degraded`
- `Disconnected`
- `Unsupported`

### ShortcutSupervisor

当前已实现一个平台无关的 listener supervisor，负责健康状态、自动重连和 UI 回传。Provider 继续拥有原生注册和消息流，supervisor 不把平台类型泄漏到业务层。

当前 supervisor 管理以下生命周期。

1. 连接 provider。
2. 注册 bindings。
3. 启动 listener。
4. 将事件转成业务 action。
5. 监测 listener 退出。
6. 发送健康状态到 UI。
7. 按指数退避最多连续尝试三次重新注册和重建 listener。
8. 回退时保留完整错误链。

### Linux provider 顺序

```text
Portal GlobalShortcuts
  -> native Wayland xx-hotkey-v1
  -> KDE KGlobalAccel
  -> compositor config bridge
  -> Unsupported with actionable error
```

niri 和 Hyprland 没有统一的原生全局快捷键注册协议。Portal 不可用时，配置桥接器负责生成用户可确认的 compositor 配置片段，默认不静默修改用户文件。

### 配置桥接器

计划新增：

```text
NiriShortcutAdapter
HyprlandShortcutAdapter
```

能力包括：

- 读取配置位置
- 检查重复快捷键
- 生成 `nuxshot capture`、`nuxshot full` 等命令
- 输出可复制配置片段
- 用户确认后写入
- 生成备份
- 支持回滚
- 配置 reload 后重新探测

### 诊断要求

诊断必须区分：

```text
detected_backend
registered_backend
listener_health
fallback_reason
```

单独运行 `nuxshot diagnose` 时，`registered_backend` 为空，`listener_health.state` 为 `NotStarted`。控制中心启动快捷键服务后，才会报告 `Registered` 或 `Disconnected`。

单独启动 `nuxshot diagnose` 时不能把“检测到 Portal 接口”误写成“本次注册成功”。

## 平台专属方案

### Linux

当前环境可以继续推进：

- Wayland Registry 探测
- grim provider
- Portal D-Bus provider
- 直接 Wayland provider 的契约和测试
- niri 会话诊断
- 快捷键 supervisor
- 多显示器几何模型
- Arch 打包
- 私有 niri 与 Hyprland capture session
- PipeWire benchmark 阶段化诊断和失败清理

需要额外环境：

- gtk4-layer-shell 本地重建需要 meson
- deb 需要 dpkg-deb
- rpm 需要 rpmbuild
- AppImage 需要 linuxdeploy 或 appimagetool
- niri 和 Hyprland 真实验证需要对应会话

### Windows

Windows 任务必须在 Windows runner 完成。

- x64 和 ARM64 MSVC 编译
- Windows SDK 链接
- MSIX 生成
- RegisterHotKey 验证
- Windows Toast 验证
- ARM64 OCR runtime 探测
- 安装后 smoke test
- 签名

如果 ARM64 OCR runtime 不可用，OCR provider 必须回报能力缺失，截图主功能继续工作。

### macOS

macOS 任务必须在 macOS runner 完成。

- x86_64 和 arm64 编译
- RegisterEventHotKey 或 CGEvent adapter
- Screen Recording 权限
- Accessibility 权限
- NSStatusItem
- codesign
- notarization
- Gatekeeper 验证

`MacOsShortcuts::register` 必须从保存 binding 升级为真正的全局注册和 listener supervisor。

## CI 和发布流程

### CI 五层

1. `check`
   - Rust fmt
   - Rust check
   - Rust test
   - TSX type check
   - desktop entry
2. `platform-build`
   - Linux x86_64
   - Linux arm64
   - Windows x64
   - Windows arm64
   - macOS x86_64
   - macOS arm64
3. `package`
   - deb
   - rpm
   - AppImage
   - Arch
   - MSIX
   - portable
   - macOS zip
4. `artifact-validate`
   - 结构
   - 版本
   - 架构
   - 许可证
   - SHA-256
   - smoke test
5. `release`
   - tag
   - 签名
   - 公证
   - GitHub Release

### 版本和制品命名

版本来源是 `Cargo.toml`。当前模板版本为 `0.6.24`。

```text
NuxShot-{version}-linux-x86_64.deb
NuxShot-{version}-linux-x86_64.rpm
NuxShot-{version}-linux-x86_64.AppImage
NuxShot-{version}-linux-x86_64.pkg.tar.zst
NuxShot-{version}-linux-arm64.deb
NuxShot-{version}-linux-arm64.rpm
NuxShot-{version}-linux-arm64.AppImage
NuxShot-{version}-linux-arm64.pkg.tar.zst
NuxShot-{version}-windows-x64.msix
NuxShot-{version}-windows-x64-portable.zip
NuxShot-{version}-windows-x64-setup.exe
NuxShot-{version}-windows-arm64.msix
NuxShot-{version}-windows-arm64-portable.zip
NuxShot-{version}-macos-arm64.zip
NuxShot-{version}-macos-x86_64.zip
```

每个可发布文件都必须有同名 `.sha256`。macOS Release 上传 zip，`.app` 作为构建目录产物保留。

## 当前 TODO

详细清单见 `docs/todo.md`。任务状态必须使用以下分类：

- `DONE` 已实现并有测试
- `ACTIVE` 当前可以继续开发
- `ENVIRONMENT` 需要对应系统或工具
- `SESSION` 需要真实桌面会话
- `RELEASE` 需要签名、公证或发布权限
- `DESIGN` 需要先完成核心设计

核心任务不能标记为 `ENVIRONMENT`。核心任务必须在当前环境继续完成，平台验证任务才可以等待环境。

## 工作结束检查

```bash
scripts/detect-environment.sh
cargo fmt --all -- --check
cargo check --locked
cargo test --locked
npx --yes --package typescript tsc --noEmit \
  --jsx preserve --skipLibCheck --moduleResolution bundler \
  --module esnext --target es2020 \
  tests/tsx-shim.d.ts ui/model.ts ui/App.tsx ui/Preview.tsx
desktop-file-validate packaging/nuxshot.desktop
git diff --check
git status --short --branch
```

所有一次性构建目录、进程和端口必须在任务结束前清理。系统中其他任务的进程和受保护服务不得被处理。
