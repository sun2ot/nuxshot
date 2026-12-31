# 隔离合成器验证方案

## 目标

NuxShot 的 Linux 会话验证必须和宿主桌面隔离。自动化测试不能直接在用户当前的 niri、Hyprland、GNOME、KDE 或其他合成器中创建窗口、注册快捷键、发送通知或采集屏幕。

测试环境由四部分组成。

```text
独立进程组
  -> 独立 XDG_RUNTIME_DIR
  -> 独立 Wayland socket
  -> 独立 D-Bus session
  -> 合成器 profile、场景 fixture、NuxShot 和诊断命令
```

测试完成后，所有进程和目录都必须回收。日志只在测试期间保存在 `/tmp/opencode`，默认不会留在工作区。

## 唯一入口

开始 Linux Wayland 会话验证前运行以下命令。

```bash
scripts/detect-environment.sh
scripts/run-isolated-compositor.sh --compositor all --scenario all
```

单独验证某个 profile 时使用以下命令。

```bash
scripts/run-isolated-compositor.sh --compositor niri --scenario all
scripts/run-isolated-compositor.sh --compositor hyprland --scenario protocols
scripts/run-isolated-compositor.sh --compositor weston --scenario protocols
```

`diagnose`、`capture` 和 `all` 默认会在该私有 D-Bus 中启动
`scripts/mock-desktop-bus.py`。它提供 Portal GlobalShortcuts、Screenshot、
ScreenCast、Notifications 和 KDE KGlobalAccel 的最小可测试接口，并把调用记录到本次临时目录。Portal request smoke 会覆盖快速 idle Response，防止订阅时序回归。
需要观察没有 Portal 的失败路径时，可以显式传入
`--no-mock-desktop-bus`。

`--scenario` 支持以下值。

| 场景 | 内容 |
| --- | --- |
| `protocols` | Wayland registry、seat、output 和截图协议探测 |
| `diagnose` | 在隔离 session 中运行 `nuxshot diagnose` |
| `screencast` | 在隔离 session 中运行 `nuxshot screencast-probe`，验证 Portal ScreenCast、remote core、node selection、raw format negotiation、buffer dequeue 和首帧。mock 环境只验证 FD 接收，不能标记 raw frame passed |
| `benchmark` | 在同一隔离合成器中运行连续采样性能测试。`pipewire` provider 不使用 mock，输出 P50、P95、峰值 RSS 和 PipeWire 计数 |
| `capture` | 启动可见测试画面，运行 `nuxshot full`、`grim` 和 PNG 校验 |
| `all` | 按顺序执行协议、诊断和截图场景 |

`diagnose`、`capture` 和 `all` 场景会编译当前 Linux 二进制。`protocols` 场景只启动合成器和协议探测，不触发 Cargo 编译。编译 target 位于本次临时目录，不写入仓库 `target/`。已有二进制可以通过 `--binary` 传入。

脚本在没有宿主 D-Bus session 时会先通过 `dbus-run-session` 重新进入一次。重入使用启动时保存的完整参数数组，因此 `--compositor`、`--scenario`、尺寸和 benchmark 参数不会在 CI 或裸终端环境中丢失。该路径由 `scripts/guard-ci-contract.sh` 静态守护。

需要真实 Portal/PipeWire 时，可以将解包后的 `xdg-desktop-portal-wlr` 根目录传给 `--portal-backend-root`。脚本会启动私有 PipeWire、私有 wlr portal backend 和私有 `xdg-desktop-portal`，并把 `chooser_type=none`、线性 modifier 和 30 FPS 写入私有配置。该模式仍然使用隔离 Wayland socket、D-Bus session、XDG 目录和进程组。

## 隔离边界

脚本会覆盖以下变量。

```text
HOME
XDG_CONFIG_HOME
XDG_DATA_HOME
XDG_CACHE_HOME
XDG_STATE_HOME
XDG_RUNTIME_DIR
WAYLAND_DISPLAY
DISPLAY
XDG_SESSION_TYPE
XDG_SESSION_DESKTOP
XDG_CURRENT_DESKTOP
DBUS_SESSION_BUS_ADDRESS
```

Cargo 编译在进入隔离会话前使用宿主 Rust 安装目录。合成器、测试 fixture 和 NuxShot 进程只使用隔离环境变量。这样不会因为 rustup 需要宿主工具链目录而把测试 socket 泄漏回宿主。

## Profile 规则

### Weston

Weston 使用 headless backend 和 pixman renderer，创建私有虚拟输出和 fake seat。该 profile 用于验证基础 Wayland client、seat、output、D-Bus 隔离和失败诊断。

当前 Weston headless profile 没有提供 NuxShot 当前优先使用的 `zwlr-screencopy` 或 `ext-image-copy-capture`。因此它可以完成协议探测和环境诊断，截图场景会明确标记为 `SKIP`。

### niri

niri 作为 Weston headless 会话中的嵌套合成器启动。NuxShot、grim 和画面 fixture 都连接 niri 创建的子 socket。宿主 `WAYLAND_DISPLAY` 不会作为 NuxShot 的输入。

niri profile 必须验证以下内容。

- `wl_output` 尺寸和 scale
- `zwlr-screencopy-manager-v1`
- Wayland seat 和键盘能力
- `nuxshot diagnose` 选择的 backend
- `nuxshot full` 与 grim 的同尺寸 PNG
- 私有 D-Bus 上 Portal 缺失时的错误链和快捷键回退状态

### Hyprland

Hyprland profile 默认使用私有 runtime，并且允许通过 `--hyprland-library-dir PATH` 只对 Hyprland 子进程注入临时 Aquamarine 库。目录必须包含 `libaquamarine.so.15`。当前系统 Hyprland 0.57.2 会同时注册 headless、DRM 和 Wayland。Aquamarine 0.16.0 系统库首先在 DRM-less 环境缺少 SHM allocator，临时补丁可以越过这个阶段，但 Hyprland 自身的 OpenGL 初始化随后仍要求 DRM render node。任何一种失败都必须返回 `BLOCKED`，并输出原始 Hyprland crash report 和日志。脚本不会把 socket 出现后立即崩溃的进程算作 PASS。

Hyprland 不能用宿主 niri 代替。解除条件是以下条件同时成立。

- Aquamarine headless allocator 可以在 DRM-less 环境工作。
- Hyprland renderer 可以在没有 DRM render node 的 headless session 中完成初始化，或 runner 提供可控的 DRM render node。
- CI runner 或本机隔离环境能持续运行 Hyprland，并通过进程存活、Wayland protocol、capture 和长截图验收。

Hyprland profile 恢复后必须验证 `zwlr-screencopy-manager-v1`、`ext-image-copy-capture-manager-v1`、输入注入、快捷键 adapter、全屏截图和长截图 30 秒场景。

### sway 和 labwc

如果命令存在，脚本会尝试使用 wlroots headless backend。当前环境没有这两个可执行文件时只输出 `SKIP`，不会阻塞 niri、Weston 或核心测试。

## 真实操作场景

验证分为三个层级。

### 协议层

协议层不启动 NuxShot UI，只验证合成器输出的 registry、seat、output、capture manager、Wayland socket 和退出状态。

### 应用层

应用层启动 `weston-flower` 作为可见画面 fixture，然后在相同 profile 内运行 NuxShot。

```text
fixture surface
  -> nuxshot diagnose
  -> nuxshot full <temporary PNG>
  -> grim <temporary PNG>
  -> PNG header and size check
```

截图结果必须至少满足以下条件。

- 文件存在且非空
- PNG 签名正确
- 宽度和高度大于零
- NuxShot 和 grim 的输出尺寸被分别记录
- `NUXSHOT_PROFILE_CAPTURE=1` 的耗时日志保留在本次临时会话中

### 交互层

交互层在应用层通过后再启用。

- compositor config bridge 生成的快捷键片段
- Portal GlobalShortcuts mock 的注册和 Activated signal
- 通知 D-Bus mock 的 Notify 调用
- 虚拟 pointer 和 keyboard 输入
- 有滚动容器的 fixture
- 长截图连续采样、向上滚动、快速滚动、sticky header 和尺寸变化

交互层必须使用合成器 profile 暴露的虚拟输入协议或 compositor IPC。没有虚拟输入工具时，测试结果只能写成 `implemented` 或 `build-verified`，不能写成 `session-verified`。

## D-Bus 规则

每个 profile 使用 `dbus-run-session`。宿主 session bus 不得被测试调用。

独立验证 D-Bus mock 合约时运行以下命令。

```bash
scripts/test-desktop-bus.sh
```

Portal、Notifications、KGlobalAccel 和测试 mock 都必须注册在这个私有 bus。

当前 mock 服务由一个进程统一提供，后续可以按故障注入需求拆分进程。

```text
desktop-bus-mock
  -> Screenshot
  -> ScreenCast
  -> GlobalShortcuts
  -> org.freedesktop.Notifications.Notify
  -> org.kde.kglobalaccel
```

mock 只实现测试所需接口，并把每次调用记录到临时 JSONL。生产代码不能依赖 mock 特有行为。
Portal Request 对象会通过 `Response` signal 返回成功结果，Screenshot mock 会生成
临时 PNG URI，便于验证真实 zbus adapter 的请求、等待和文件读取链路。
设置 `NUXSHOT_MOCK_DISABLE_PORTAL=1` 可以关闭 Portal name owner，专门验证
LinuxShortcuts 回退到 KGlobalAccel 的路径。设置 `NUXSHOT_MOCK_ACTIVATE=capture`
会在绑定完成后发送一次虚拟激活信号。

## 进程和资源清理

脚本维护自己启动的进程 PID。每个 PID 会先检查进程组是否仍由脚本创建，然后执行以下顺序。

```text
TERM 进程组
等待最多 5 秒
KILL 仍存活的进程组
wait 回收子进程
删除临时目录
```

清理范围只包括本次记录的 PID、PID 对应的进程组和本次创建的 `/tmp/opencode/nuxshot-isolated-*` 目录。脚本不使用全局 `pkill`，也不扫描和清理宿主服务。

中断、测试失败、合成器崩溃和截图失败都必须经过同一清理 trap。临时目录残留表示验证流程未完成。

## CI 使用方式

Linux Wayland 集成 job 应在独立 runner 或容器中安装以下工具。

```text
weston
dbus-run-session
wayland-info
grim
```

job 先运行 `scripts/detect-environment.sh`，再运行单 profile 矩阵。

```text
weston
niri
Hyprland
sway
labwc
```

缺少某个 compositor 时该矩阵项为 `SKIP`。已安装但 backend 无法启动时为 `BLOCKED`，并上传日志。核心 Rust check、provider contract test 和长截图算法测试不受单个 compositor profile 阻塞。

## 最近一次本机结果

2026 年 12 月 29 日在 CachyOS、Wayland、宿主 niri 会话中运行了：

```bash
scripts/run-isolated-compositor.sh --compositor all --scenario protocols
scripts/test-desktop-bus.sh
```

结果必须同时记录 profile 存活状态和协议探测状态。Hyprland 的当前 BLOCKED 原因是系统 Aquamarine allocator 缺失，以及临时 allocator 下 Hyprland OpenGL headless renderer 仍要求 DRM render node。该结果只更新隔离 profile 状态，不改变宿主会话，也不影响核心 PipeWire 代码和其他平台任务。

## 验收状态

只有同时满足以下条件，profile 才能标记为 `session-verified`。

- 合成器在独立环境启动成功
- NuxShot 使用独立 Wayland socket
- NuxShot 使用独立 D-Bus session
- fixture surface 实际可见并能被捕获
- 诊断输出和选中的 backend 与 registry 一致
- 截图或交互场景完成
- 进程、socket 和临时目录已清理

单纯启动过 compositor、检测到协议名称或拥有交叉编译产物，都不能替代 `session-verified`。

## 2026-12-31 更新

每个 profile 设置私有 XDG 环境后直接启动 `dbus-daemon --session --nofork`。显式覆盖 D-Bus、PipeWire、PulseAudio 地址，清除继承的 Wayland、X11、合成器 IPC 变量，并将 libseat 指到私有空 socket。使用 `SO_PEERCRED` 校验子合成器 PID，禁止误选父级的 restricted socket。独立 capture 缺协议时返回 77，成功时核对 grim 和应用 PNG 尺寸。

Hyprland 优先使用 `kwin_wayland --virtual` 作为私有父级。系统 Weston 的 xdg_wm_base v5 低于当前 Aquamarine 请求的 v6，嵌套 niri 的 linux-dmabuf v3 低于请求的 v4。私有 KWin 路径已通过协议探测和应用截图验收。快捷键绑定和触发仍需独立的 `xx-hotkey-v1` 会话证据，不能从 capture 结果推断。
