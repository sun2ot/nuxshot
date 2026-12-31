# NuxShot 全平台业务验收矩阵

## 文档目的

这份文档是 NuxShot 的验收总表。每一项结果都必须绑定到以下信息。

```text
业务能力
平台和桌面
NuxShot 版本
Git commit
工具链和 compositor 版本
验证等级
证据文件
已知缺陷和解除条件
```

禁止只写“已验证”。必须写清楚验证的是哪个版本、在哪个环境、通过了哪一层。

## 验收等级

| 等级 | 含义 | 允许写入的结论 |
| --- | --- | --- |
| `contract-verified` | trait、数据模型、错误契约和单元测试通过 | 契约成立 |
| `build-verified` | 指定 target 的完整 Cargo check 或 build 通过 | 该 target 可编译 |
| `isolated-verified` | 私有 compositor、私有 D-Bus、私有 XDG 环境通过 | 隔离环境成立 |
| `session-verified` | 真实桌面会话和真实操作完成 | 该桌面会话通过 |
| `performance-verified` | 固定分辨率、帧数、耗时和内存指标达到门槛 | 性能达到当前门槛 |
| `release-verified` | 安装、启动、诊断、签名或公证完成 | 该制品可发布 |

`implemented` 只表示代码存在。它不能替代上面的任何验证等级。

## 版本证据

每次矩阵运行前生成环境清单。

```bash
scripts/record-acceptance-environment.sh \
  /tmp/opencode/nuxshot-acceptance-manifest.json
```

清单至少包含：

- NuxShot version
- Git branch、commit 和 working tree 状态
- Rust 和 Cargo 版本
- 当前 session 类型和 desktop
- niri、Hyprland、Weston、grim、wayland-info 版本
- D-Bus、声音播放器和打包工具版本

CI 必须把清单作为验收 artifact 保存。结果引用格式如下。

```text
manifest: nuxshot-acceptance-manifest.json
project: 0.6.24 @ <git-commit>
environment: CachyOS / Wayland / niri 26.04
level: isolated-verified
evidence: logs/weston-protocols.txt
```

当前工作基线记录于 2026 年 12 月 31 日。

| 项目 | 当前值 |
| --- | --- |
| NuxShot | 0.6.24 |
| Git branch | `codex/modernize-dependencies` |
| Git commit | 以每次 `record-acceptance-environment.sh` 生成的 manifest 为准 |
| 工作树 | 以对应 manifest 为准，禁止引用过期基线 |
| Rust | 1.101.0 |
| Edition | 2024 |
| niri | 26.12 (`v26.12`) |
| Hyprland | 0.57.2，Aquamarine 0.16.0 |
| Weston | 16.0.93 |
| Session | Wayland / niri |

这个基线只代表工具版本和代码版本。它不代表每一项业务已经通过验收。

## 业务能力总矩阵

| 业务能力 | Linux X11 | Linux Wayland | Windows x64/ARM64 | macOS Intel/Apple Silicon | 核心验收证据 |
| --- | --- | --- | --- | --- | --- |
| 区域截图 | X11 session | compositor-specific session | Windows native session | ScreenCapture session | PNG 尺寸、来源、耗时 |
| 全屏截图 | X11 root | direct、grim、Portal、PipeWire 按后端 | GDI/Windows capture | screencapture/ScreenCaptureKit | PNG、frame metadata |
| 活动窗口 | EWMH/X11 | KWin、Portal 或桌面能力 | HWND/GDI | window capture permission | 窗口边界和装饰选项 |
| 多显示器 | 负坐标和 DPI | 负坐标、混合 DPI、热插拔 | DPI 和虚拟桌面 | display ID 和权限 | 显示器布局 manifest |
| 长截图 | 连续采样和 Strip | grim/direct/PipeWire 稳定 provider | overlay 连续采样 | capture session 连续采样 | 30 秒、拼接结果、重复率 |
| 剪贴板图片 | X11 clipboard | Wayland clipboard | Windows clipboard | NSPasteboard | RGBA 尺寸和回读 |
| OCR | Tesseract/RapidOCR | Tesseract/RapidOCR | Windows OCR/RapidOCR | Tesseract/RapidOCR | 语言、模型、结果 |
| 二维码和条码 | rxing | rxing | rxing | rxing | 固定样本集 |
| 全局快捷键 | KGlobalAccel 或 X11 backend | Portal、KGlobalAccel、配置桥接 | RegisterHotKey | RegisterEventHotKey/CGEvent | 注册、激活、断线恢复 |
| 通知 | Notifications D-Bus | Notifications D-Bus、notify-send | Toast、balloon | osascript notification | 调用、fallback、失败原因 |
| 提示音 | DesktopServices sound | canberra、PipeWire、PulseAudio、ALSA | Windows Beep | afplay | sound preference 和播放器日志 |
| 托盘 | StatusNotifier/X11 | StatusNotifier | notification area | NSStatusItem | start、click、退出 |
| 设置保存 | settings.ini | settings.ini | settings.ini | settings.ini | round-trip 和实时生效 |
| 制品 | deb/rpm/AppImage/Arch | deb/rpm/AppImage/Arch | MSIX/portable | app/zip | 安装和 diagnose |

## Linux 桌面矩阵

| 桌面/合成器 | Session | 截图主路径 | 长截图 | 快捷键 | 通知/提示音 | 当前等级 |
| --- | --- | --- | --- | --- | --- | --- |
| X11 generic | X11 | X11Capture | `execute_stable` + X11 | X11/KGlobalAccel | Notifications + sound adapter | contract-verified |
| GNOME Mutter Wayland | Wayland | Portal、PipeWire、future direct | Portal ScreenCast | Portal GlobalShortcuts | Notifications + sound adapter | planned session |
| KDE Plasma Wayland | Wayland | KWin enhancement、Portal | KWin stable area | Portal -> KGlobalAccel | Notifications + sound adapter | contract-verified |
| niri | Wayland | ext-image-copy、wlr-screencopy、grim bridge、Portal、Portal ScreenCast + PipeWire | ext-image-copy/wlr/direct/PipeWire raw stream，滚动拼接待验收 | Portal、future niri bridge | Notifications daemon + sound adapter | isolated capture verified，Portal raw-frame session verified |
| Hyprland | Wayland | ext-image-copy、wlr-screencopy、grim bridge、Portal、Portal ScreenCast + PipeWire | grim/direct/PipeWire | Portal、future Hyprland bridge | Notifications daemon + sound adapter | isolated capture verified through KWin virtual parent，direct Aquamarine headless blocked |
| sway | Wayland | grim/wlr-screencopy | grim/direct | Portal/config bridge | Notifications daemon + sound adapter | tool unavailable |
| labwc | Wayland | grim/wlr-screencopy | grim/direct | Portal/config bridge | Notifications daemon + sound adapter | tool unavailable |

桌面名称不能被当成通知服务名称。niri、Hyprland、sway 和 labwc 本身通常不负责提供
`org.freedesktop.Notifications`。通知验收必须同时记录通知 daemon 的名称和版本。

## Windows 矩阵

| 目标 | Capture | Shortcut | Notification | Sound | Package | 当前等级 |
| --- | --- | --- | --- | --- | --- | --- |
| x86_64-pc-windows-msvc | Windows native | RegisterHotKey | Toast + balloon | Console Beep adapter | MSIX + portable + NSIS | runner required |
| aarch64-pc-windows-msvc | Windows native ARM64 | RegisterHotKey | Toast + balloon | Console Beep adapter | MSIX + portable | runner required |

Windows ARM64 OCR runtime 仍然需要单独验收。OCR 能力缺失不能影响截图、剪贴板、通知和快捷键主路径。

## macOS 矩阵

| 目标 | Capture | Shortcut | Permission | Notification | Sound | Package | 当前等级 |
| --- | --- | --- | --- | --- | --- | --- |
| x86_64-apple-darwin | screencapture/ScreenCaptureKit | RegisterEventHotKey/CGEvent | Screen Recording + Accessibility | osascript | afplay | app + zip | runner required |
| aarch64-apple-darwin | screencapture/ScreenCaptureKit | RegisterEventHotKey/CGEvent | Screen Recording + Accessibility | osascript | afplay | app + zip | runner required |

签名、公证、stapling 和 Gatekeeper 必须在同一制品上验证，不能用本地 unsigned app 代替。

## niri 已报告问题的闭环矩阵

### niri 通知问题

| 项目 | 当前处理 | 当前证据 | 仍需完成 |
| --- | --- | --- | --- |
| 通知调用 | `DesktopServices::notify` 走 Notifications D-Bus | desktop D-Bus mock contract smoke | niri 真实 session 配置通知 daemon |
| D-Bus fallback | 失败后执行 notify-send，并保留错误 | mock 和静态检查 | 真实 niri session 运行 NuxShot |
| 成功通知配置 | `notifications` 设置项贯通运行时 | settings code path | 真实 UI 运行验收 |
| 失败反馈 | 错误通知和 stderr 保留 | source-level verified | 真实 daemon 不存在时验收 |
| 提示音 | `sounds` 设置项、Linux sound fallback | source-level verified | 隔离 session 播放器 smoke |

结论：通知架构已经扩展，niri 真实通知问题尚未标记为彻底解决。必须把通知 daemon
作为独立测试对象记录，不能把 niri profile 启动成功当成通知通过。

### niri 长截图割裂问题

| 层级 | 当前状态 | 说明 |
| --- | --- | --- |
| Strip overlap matcher | 已有 | 双向位移、重叠置信度、反向滚动忽略、sticky seam 防护 |
| Stable provider | 已有 | `CaptureSession` 固定首次成功 provider，并记录 samples、耗时、frame size 和 source |
| Provider contract mock | 已有 | contract suite 覆盖首次成功后固定 provider、模拟断线错误和尺寸变化输入 |
| Frame metadata | 已有 | stride、format、scale、damage 契约 |
| Raw Wayland frame | 已实现 wlroots shm path | 进程内 Rust provider 覆盖单显示器桌面、显示器和区域，失败时回退 grim/KWin/Portal |
| PipeWire stream | 已实现代码契约，真实 session 待验收 | stream node selection、raw format negotiation、buffer dequeue、RGBA conversion、multi-display compose、health 和 recovery 已有 Rust 实现 |
| niri nested protocol | 已验证 | `zwlr_screencopy-manager-v1` 在隔离 niri 出现 |
| niri full capture | isolated-verified | 私有 Weston → niri nested session 中，NuxShot 选择 `linux-wayland/ext-image-copy-capture/desktop`，与 grim 均输出 `1280x800` |
| niri long screenshot | 未完成 | 需要真实滚动 fixture 和 30 秒连续采样 |

结论：算法和 provider 稳定性有提升，割裂问题不能写成彻底解决。当前最可能的剩余风险
是 grim 采样、窗口输入穿透、尺寸变化、动画帧和真实 niri session 的采样时序。

### niri 快捷键问题

| 项目 | 当前处理 | 当前等级 |
| --- | --- | --- |
| Portal detection | introspection 检查 GlobalShortcuts | contract-verified |
| Portal registration | CreateSession、BindShortcuts、Response | contract-verified |
| Registration backend report | `ShortcutRegistration` separates detected and registered backend, including Portal→KGlobalAccel fallback | contract-verified |
| listener health | Registered、Degraded、Disconnected | contract-verified |
| rebind | Portal session 重建和 bindings 重新注册 | source-level verified |
| Wayland native hotkey | `xx-hotkey-v1` manager、key trigger、bound/denied、triggered、revoked | code implemented，真实 niri/Hyprland session 待验收 |
| compositor bridge | `nuxshot shortcut-snippet niri|hyprland` | contract-verified |
| UI | backend、状态、detail、retry count | TypeScript verified |
| Activated event | mock signal 已验证 | D-Bus contract verified |
| niri real session | Portal/`xx-hotkey-v1` 代码路径已扩展，真实 session 尚未完成 | session required，需记录实际注册后端和 Activated 事件 |

结论：快捷键的底层架构和失败恢复已经扩展，niri 真实桌面快捷键还不能标记为彻底解决。

## Hyprland 隔离会话闭环

| 路径 | 当前状态 | 证据和边界 |
| --- | --- | --- |
| Aquamarine 直接 headless | `BLOCKED` | Hyprland 0.57.2 在当前 Aquamarine 0.16.0 下仍要求 DRM render node，不能伪造为通过 |
| 私有 KWin virtual parent | `isolated-verified` | NuxShot 选择 `linux-wayland/ext-image-copy-capture/desktop`，与 grim 均输出 `1280x720`，无宿主合成器参与 |
| Hyprland raw Portal/PipeWire | `implemented`，待真实 session | 代码路径与 node、format、buffer、恢复契约已完成，仍需可用 Portal backend 的 Hyprland runner |
| Hyprland 全局快捷键 | `implemented`，待真实 session | Portal → `xx-hotkey-v1` → KDE 适配器链已接入，必须记录 bound/triggered/revoked 事件 |

隔离验证命令如下。每次运行必须使用该命令生成新的 manifest 和日志，不能把当前宿主桌面当作证据。

```bash
scripts/run-isolated-compositor.sh \
  --compositor niri --scenario capture --binary PATH --mock-desktop-bus
scripts/run-isolated-compositor.sh \
  --compositor hyprland --scenario capture --binary PATH --mock-desktop-bus
```

## PipeWire 验收矩阵

| 阶段 | 代码状态 | 验收证据 | 完成条件 |
| --- | --- | --- | --- |
| ScreenCast CreateSession | 已实现 | Portal mock log | Response session handle 正确 |
| SelectSources | 已实现 | Portal mock log | source type 和 options 正确 |
| Start | 已实现 | Portal mock log | streams metadata 返回 |
| PipeWire runtime core | 已实现 | Linux PipeWire probe | main loop、context、core 可建立并释放 |
| PipeWire registry nodes | 已实现 | `PipeWireConnection::enumerate_nodes` contract/build evidence | sync barrier、超时、media.class、node.name、node.id 元数据可复制 |
| OpenPipeWireRemote | 已实现 | `scripts/run-isolated-compositor.sh --compositor weston --scenario screencast` | 连接到 Portal 提供的 remote FD，并把 FD ownership 转移给 PipeWire |
| stream node selection | 真实 niri session 通过 | Portal node descriptor 与 remote registry 精确匹配，真实 node count=1，缺失和 stale node 有明确错误 |
| stream negotiation | 真实 niri session 通过 | 真实 Portal stream 进入 size-aware format pod，BGRx、linear modifier=0、stride=12800 已观察 |
| frame queue and raw mapping | 真实 niri session 通过 | 真实 MAP_BUFFERS dequeue、linear DMA-BUF FD mmap、stride×height 读取和自动归还通过，真实首帧 3200×2000 已转换为 RGBA |
| frame conversion | 已实现代码，contract tests passed | 四种四字节格式转统一 RGBA，截断、stride、overflow 和不支持格式拒绝 |
| geometry mapping | 真实 niri session 通过 | 真实 stream position、size、scale、modifier、timestamp 和 source metadata 进入 frame contract |
| restore token | 已实现代码，真实 session 待验收 | 保存 token，重建时重放，失效后重新 CreateSession |
| disconnect recovery | 已实现代码，真实 session 待验收 | core/stream health、bounded retry、重新枚举 node 和重新协商格式 |
| multi-display and hotplug | 已实现代码，真实 session 待验收 | 多 stream、负坐标和混合 DPI compose，缓存 stream 绑定 position/size/scale，几何变化重建，node remove 后走 session 重建路径 |
| long screenshot | 代码已优化，真实性能未验收 | worker 复用 Portal session、restricted core 和按 node 缓存的 stream，health 记录 frame/dequeue/copy counters。30 秒连续采样、拼接、P50/P95、峰值 RSS 和 copy count 尚无真实 PipeWire 证据 |

当前结论分成代码和证据两层。代码已经覆盖 node enumeration、format negotiation、buffer dequeue、raw frame mapping、转换、metadata、restore token 和恢复。真实 raw frame 仍必须在可用 Portal remote 上完成 session verification。隔离 mock 只验证 FD 接收和所有权转移，不能把 `remote-fd-received` 写成 `raw-frame-verified`。

## 性能验收矩阵

### 固定测试参数

每次性能测试必须固定：

- compositor 和版本
- 运行方式
- 输出尺寸
- 选区尺寸
- 显示器 scale
- frame count
- scroll interval
- provider
- PNG 是否经过
- 总耗时、P50、P95、峰值内存和复制次数

### 性能对比路径

| 路径 | 目标 | 当前状态 |
| --- | --- | --- |
| grim PNG | 兼容基线，区域和显示器路径直接进入 PixelBuffer | 可测 |
| KWin raw pipe | KDE 基线 | 可测 |
| Portal Screenshot | 低能力基线 | 可测 |
| Portal ScreenCast + PipeWire | 流式性能目标 | 首帧和 60 帧 debug 数据已采集，release 性能门槛待验收 |
| wlr-screencopy direct | wlroots 性能目标 | 已实现，待真实 session 和性能数据 |
| ext-image-copy direct | niri/modern Wayland 性能目标 | provider 已实现，待真实 compositor session 和性能数据 |

性能运行入口统一为：

```bash
scripts/benchmark-capture.sh \
  --compositor <profile> \
  --provider <pipewire|grim|nuxshot> \
  --frames 60
```

该入口在私有合成器和私有 D-Bus 中运行。`pipewire` provider 不使用 desktop mock，无法启动真实 Portal backend 时必须记录 `BLOCKED`。输出中的 P50、P95、峰值 RSS 和 PipeWire counters 要与 acceptance manifest 一起保存。

底层不重构时，性能提升只能来自局部优化，收益有限。当前可安全进行的优化包括：

1. 复用 `PixelBufferPool`。
2. 让 provider 直接输出统一 buffer，减少 PNG 中间层。
3. 把截图和帧转换从 UI 线程移出。
4. 只在 damage 区域更新预览。
5. 复用长截图拼接 buffer，避免重复扩容。
6. 固定 provider，避免 grim、Portal、KWin 混采。
7. 通过 `CaptureSessionMetrics` 记录每次 session 的 samples、失败次数、总耗时和平均耗时。

真正的性能跃迁需要进程内 Wayland raw frame 或 PipeWire stream。保持现有 host 和 trait
边界可以做到这一点，不需要破坏 Windows、macOS、X11 和 KDE provider。

## 每次验收的记录模板

```markdown
### A-<id> <业务能力>

- manifest: <path>
- NuxShot: <version>
- commit: <sha>
- platform: <target>
- desktop/compositor: <name and version>
- provider: <active provider>
- level: contract-verified | build-verified | isolated-verified | session-verified | performance-verified | release-verified
- command: `<command>`
- result: PASS | BLOCKED | SKIP | FAIL
- evidence: <log/png/json/trace path>
- known issue: <none or exact issue>
- next condition: <解除条件>
```

## 最近一次性能基线

## 2026-12-31 隔离 capture 证据

以下结果来自本次工作树的 release binary。每次 profile 使用私有 Wayland socket、私有 D-Bus、私有 XDG 目录和独立进程组，结束后由脚本清理。它们属于 `isolated-verified`，不等同于宿主桌面 `session-verified`。

### niri

```text
command: scripts/run-isolated-compositor.sh --compositor niri --scenario capture --binary <release-binary> --mock-desktop-bus
profile: private Weston -> niri nested
backend: linux-wayland/ext-image-copy-capture/desktop
nuxshot: 1280x800
grim: 1280x800
result: PASS
level: isolated-verified
```

### Hyprland

```text
command: scripts/run-isolated-compositor.sh --compositor hyprland --scenario capture --binary <release-binary> --mock-desktop-bus
profile: private KWin virtual parent -> Hyprland 0.57.2
backend: linux-wayland/ext-image-copy-capture/desktop
nuxshot: 1280x720, scale=2
grim: 1280x720
result: PASS
level: isolated-verified
boundary: direct Aquamarine headless remains BLOCKED because the renderer requires a DRM render node
```

### Local verification

```text
rust: cargo check --locked --offline
tests: cargo test --locked --offline -j 6, 77 passed
guards: guard-pipewire-contract.sh, guard-ci-contract.sh
desktop bus: test-desktop-bus.sh
ui: TypeScript tsc --noEmit
result: PASS
```

The real PipeWire benchmark was deliberately not promoted to `performance-verified`. On this host the 1-minute load average was 42.87 with 16 logical CPUs, and a one-frame retry was refused by the isolated Portal with `CreateSession response code 2`. The benchmark now reports `connect-portal` and per-sample stages, applies an independent hard timeout, preserves stderr, and returns `BLOCKED` with cleanup. This is a diagnostic improvement and a truthful acceptance boundary. A clean runner must provide a working `xdg-desktop-portal-wlr` selection path and uncontended CPU load before performance can be promoted.

2026 年 12 月 29 日在私有 niri nested profile、1280×800 输出中运行了 5 次 grim 文件路径基线。

```text
command: scripts/benchmark-capture.sh --compositor niri --provider grim --frames 5 --interval-ms 50
provider: grim
average: 44.63 ms
p50: 36.05 ms
p95: 82.42 ms
peak RSS: 12352 KiB
compressed bytes: 485950
level: performance-verified for the grim compatibility baseline
```

这条数据只代表 niri 隔离会话中的 grim 兼容路径。它不能替代 Portal ScreenCast + PipeWire 的真实性能证据，也不能代表长截图拼接性能。

## Portal ScreenCast 真实会话证据

2026 年 12 月 30 日在私有 Weston outer compositor、私有 niri 26.12 nested compositor、私有 D-Bus、私有 PipeWire 和解包的 `xdg-desktop-portal-wlr 0.8.4-1.1` 中完成真实首帧验证。

```text
command: scripts/run-isolated-compositor.sh --compositor niri --scenario screencast --binary <release-or-debug-binary> --portal-backend-root <isolated-wlr-root>
portal: real xdg-desktop-portal + xdg-desktop-portal-wlr
pipewire: portal-remote
node_count: 1
frames: 1
observed format: BGRx
observed geometry: 3200x2000, stride=12800, modifier=0
data plane: linear DMA-BUF fd mmap
level: session-verified for raw-frame capture
```

这条证据证明真实 Portal control plane、remote core、node selection、format negotiation、buffer dequeue、linear DMA-BUF mapping 和首帧转换已经闭环。它不代表 niri 快捷键、通知或滚动拼接已经完成，也不代表 release 性能门槛已经通过。

本机 2026 年 12 月 30 日的 60 帧 release benchmark 输出了真实计数，但运行时宿主 1 分钟 load average 约为 45，且存在受保护的高 CPU 服务。该结果只能作为负载污染诊断数据，不能作为 `performance-verified` 证据。复测条件是每 CPU load 回到 1 以下，并保留同样的 compositor、分辨率、帧数和 provider。

## 当前总判定

当前已经完成：

- 跨平台 host 和 trait 扩展
- D-Bus mock 和隔离合成器框架
- Portal Screenshot、GlobalShortcuts 和 ScreenCast 控制面
- 快捷键 listener health 和重连机制
- 通知错误链和提示音适配器
- 帧 metadata 和 buffer pool 契约

近期性能修复已将 PipeWire 单帧交付和单显示器合成路径改为移动所有权，避免在 worker 到业务层之间再次复制整帧 RGBA。该优化有单元编译和静态守卫证据，仍需真实 Portal/PipeWire benchmark 证明端到端收益。

当前不能标记为完成：

- niri 真实通知 session
- niri 真实长截图
- niri 真实快捷键 session
- niri/Hyprland 真实桌面快捷键 bound/triggered/revoked session
- niri/Hyprland 真实滚动长截图 session
- PipeWire 多显示器 hotplug 和长截图性能门槛
- Hyprland 直接 Aquamarine headless session
- Windows/macOS 原生 runner 验收
- Windows/macOS 原生 runner build-verified 与 release-verified

这份矩阵以 `docs/todo.md` 为执行队列，以每次生成的 acceptance manifest 和证据文件为事实依据。
