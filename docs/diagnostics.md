# 诊断与排错

## 第一入口

```bash
scripts/detect-environment.sh
nuxshot diagnose
nuxshot --version
```

`scripts/detect-environment.sh` 负责判断当前主机、桌面会话、Rust targets、打包工具和平台阻塞项。它只报告环境，不会修改用户配置，也不会因为某个平台不可用而跳过核心架构任务。

Wayland 会话自动化使用隔离合成器入口。

```bash
scripts/run-isolated-compositor.sh --compositor all --scenario all
```

该入口的 `BLOCKED` 只表示对应 compositor profile 当前无法在隔离环境启动。它不能被宿主 niri 的结果替代。

诊断输出包含会话类型、截图后端、后端原因、实际 provider 链、PipeWire runtime、快捷键 detected backend、registration、health、通知后端、托盘状态和能力列表。`capture_backend_trace` 进一步列出检测结果、策略选择、实际 active provider、fallback 顺序、被拒绝的 direct provider 和 capability bits。`nuxshot diagnose` 本身不会注册快捷键，因此 `shortcut_health.state=NotStarted` 是正确结果，不代表 listener 失败。

需要截图耗时数据时使用以下方式启动。

```bash
NUXSHOT_PROFILE_CAPTURE=1 nuxshot full
NUXSHOT_PROFILE_CAPTURE=1 nuxshot capture
```

日志会记录 grim、KWin、Portal、像素转换和编辑器首帧的耗时、尺寸与原始像素量。日志只写 stderr，不改变默认输出。

连续截图性能使用独立入口，避免把一次截图耗时误当成 PipeWire 流性能。

```bash
scripts/benchmark-capture.sh --compositor niri --provider pipewire --frames 60
```

该命令默认关闭桌面 D-Bus mock。输出中的 `raw-frame-verified`、PipeWire counters 和 P50/P95 只有在真实 Portal remote 与真实 PipeWire graph 可用时才有意义。

## 通知不生效

1. 检查 `nuxshot diagnose` 的通知后端。
2. 运行 `busctl --user list` 检查 `org.freedesktop.Notifications`。
3. 运行 `command -v notify-send` 和 `notify-send NuxShot test`。
4. 查看 stderr 中的 D-Bus 原因和 `notify-send` stderr。
5. 确认偏好设置没有关闭通知。

## 快捷键不生效

1. 检查诊断中的最终快捷键后端。
2. 检查 Portal introspection 是否包含 `org.freedesktop.portal.GlobalShortcuts`。
3. 检查设置页返回的 warning。
4. 检查配置文件中的快捷键格式和重复项。
5. KDE 会话检查 KGlobalAccel 服务和组件注册。
6. niri 会话检查实际使用的 Portal backend 是否实现 GlobalShortcuts。
7. 设置页收到 `shortcutHealth` 后，`Registered` 表示 listener 已建立，`Degraded` 表示正在按退避策略重连，`Disconnected` 表示三次重连都失败。UI 会同时显示 backend、detail 和 retry count。
8. Portal 不可用时运行 `nuxshot shortcut-snippet niri`，由用户确认后将片段加入 niri 配置。

在隔离环境中复现 Portal 路径可以直接运行以下命令。

```bash
NUXSHOT_MOCK_ACTIVATE=capture \
  scripts/run-isolated-compositor.sh --compositor weston --scenario diagnose
```

需要验证 KDE 回退时使用 `NUXSHOT_MOCK_DISABLE_PORTAL=1`。mock 的 JSONL 记录位于本次临时会话目录，进程退出后会自动清理。

## 截图慢

先记录以下数据再改代码。

- 会话与 compositor。
- 显示器数量、逻辑尺寸、物理尺寸和缩放倍数。
- capture source。
- grim 进程、PNG 解码、KWin pipe、Portal 文件读取、像素转换和 UI 首帧耗时。
- 全屏复制、裁剪和合成的内存峰值。

Wayland Registry 探测到 `ext-image-copy-capture-manager-v1` 时，host 会优先选择进程内 Rust provider。该 provider 当前使用 `wl_shm`、按单输出服务，并在请求不支持时继续回退到 wlr-screencopy、grim、KWin 或 Portal。多输出、旋转输出、dmabuf 直映射和真实 compositor session 仍要单独验收。Portal 区域截图仍然是整桌面截图后裁剪。Portal Screenshot、ScreenCast 和 GlobalShortcuts 的 Response 等待统一经过 `portal_request` 公共层。该层在方法调用前安装 match stream，按 request object path 匹配结果，并提供 10 秒有界超时，避免快速响应竞态造成假性超时。Portal ScreenCast 已完成 CreateSession、SelectSources、Start、OpenPipeWireRemote、stream negotiation、buffer dequeue、MemPtr/MemFd/linear DMA-BUF raw frame mapping、格式转换、restore token 和有界重连代码。连续采样通过独立 PipeWire worker 复用 Portal session，worker 退出时主动 Close session。PipeWire health 还记录 `frames_captured`、`buffers_dequeued` 和 `bytes_copied`，用于性能验收。隔离 mock 只验证控制面和 FD ownership，不能证明真实 PipeWire 帧。真实验证必须运行隔离合成器并记录 Portal backend、PipeWire graph、node id、format、modifier、stream state、frame count 和 session 创建次数。

Linux 协议代码优先走 Rust 封装。当前 PipeWire runtime core 使用 `pipewire 0.10.1`，Wayland Registry 和 wlroots screencopy 使用 `wayland-client 0.31.15` 与 `wayland-protocols-wlr 0.3.12`。GTK、Cairo、X11 和 Windows 原生回调仍保留在系统 UI 或原生窗口边界，替换这些边界前必须保持窗口行为和发布目标不变。

## CI 与发布

CI 失败先区分 Rust 依赖、系统开发库、目标架构工具链、打包工具、包元数据、签名权限和上传权限。制品生成后先运行 `scripts/validate-artifact.sh`，再检查安装后的 `nuxshot diagnose`。
