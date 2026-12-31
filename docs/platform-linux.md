# Linux 平台说明

完整跨平台总方案和任务状态见 `docs/cross-platform-master-plan.md` 与 `docs/todo.md`。

Linux 当前环境先运行 `scripts/detect-environment.sh`。niri、Hyprland、GNOME、KDE 和其他发行版的真实会话验证必须记录会话、compositor、Portal backend、显示器布局和实际 provider。

自动化会话默认使用 `scripts/run-isolated-compositor.sh`。该脚本创建独立 Wayland socket、独立 D-Bus session、独立 XDG 目录和独立进程组。宿主 niri 不参与测试目标选择。

## 会话选择

`CaptureService::linux()` 根据 `WAYLAND_DISPLAY`、`DISPLAY`、`XDG_SESSION_TYPE`、沙箱状态和 Wayland Registry 能力选择后端。

后端优先级如下。诊断中的 `capture_backend_trace` 显示最终实际 provider，避免把协议探测误认为已经完成进程内捕获。

- X11 使用 X11 根窗口和活动窗口捕获。
- Wayland 先通过 `wayland-client` 探测 Registry 能力。广告 `zwlr-screencopy-manager-v1` 时优先进程内 wl_shm provider，单显示器不支持的目标继续回退 grim/KWin/Portal。
- KDE 使用 KWin ScreenShot2。
- wlroots 使用 grim，并保留 KWin 作为可用时的回退。
- Portal 作为沙箱和协议缺失时的能力回退。

Portal ScreenCast 的控制面 adapter 已经实现 CreateSession、SelectSources、Start、
Response、OpenPipeWireRemote 和 Close。Screenshot、ScreenCast 与 GlobalShortcuts 的
Response 等待统一由 `portal_request` 公共层负责。它在请求方法前注册 match stream，
按 request object path 过滤信号，并在 10 秒后返回带阶段信息的错误。PipeWire remote core 通过官方 Rust binding 接入，并通过 registry sync barrier 枚举 remote node。`PortalPipeWireConnection` 现在按 Portal stream descriptor 精确选择 node，协商 BGRx、BGRA、RGBx、RGBA，使用 `MAP_BUFFERS` dequeue buffer，校验 chunk offset、size、stride 和数据范围，直接使用已映射的 MemPtr，必要时 mmap MemFd 或 linear DMA-BUF，再统一转换为 RGBA `PixelBuffer`。非线性 DMA-BUF modifier 明确返回 GPU import 未实现，避免把 tiled layout 当作线性像素读取。帧同时携带 node id、position、logical size、scale、modifier、stride、timestamp、source id 和 restore token。缓存 stream 同时绑定 Portal 的 position、size、scale，几何或 DPI 变化会销毁旧 stream 并重新协商，防止热插拔后沿用旧格式。混合 DPI 合成使用整数 nearest-neighbor 索引，避免在每个像素上重复执行浮点除法。`PortalPipeWireSession` 负责保存 restore token、报告健康状态，并在断线后重新执行 Start、OpenPipeWireRemote、node enumeration 和 format negotiation。`PortalPipeWireCapture` 通过专用 `nuxshot-pipewire-capture` worker 复用一个 Portal session 和 restricted PipeWire core，连续采样不会每帧重新申请 ScreenCast 权限。worker 是唯一持有 PipeWire `Rc` 句柄的线程，业务线程只通过 `CaptureProvider` 收发平台无关的帧。

代码级 raw-frame contract 已完成。真实 niri 隔离 session 已通过 `xdg-desktop-portal`、PipeWire graph、node selection、linear DMA-BUF 首帧映射和 RGBA 转换。多显示器 hotplug、滚动拼接和 release 性能仍必须继续验收，不能把 mock D-Bus 的 FD smoke 当作真实帧证据。

## 全局快捷键

快捷键启动时会先检查 `org.freedesktop.portal.Desktop` 是否提供 `GlobalShortcuts` 接口。

Portal 注册失败时，Wayland 会话优先尝试 `xx-hotkey-v1`，再回退到 KDE KGlobalAccel。
该 adapter 通过 `wayland-scanner` 生成客户端绑定，监听器线程独占 Wayland queue，初始绑定
必须收到 `bound` 或 `denied` 响应后才报告成功。Portal 注册成功后，如果 Portal listener
本身启动失败，也会沿同一条链路重建到 native Wayland，再到 KDE，并保留每一级原始错误。
最终后端通过 `nuxshot diagnose` 和控制中心状态上报。只有 compositor 实际广告
`xx_hotkey_manager_v1` 时才进入 native Wayland 路径。niri 和 Hyprland 的支持取决于当前
版本与配置，不能由桌面名称推断。真实 niri/Hyprland listener session 仍需要隔离会话证据。

niri 或 Hyprland 没有可用 Portal 时，可以生成不写入用户文件的配置片段。

```bash
nuxshot shortcut-snippet niri
nuxshot shortcut-snippet hyprland
```

用户确认片段后再手动写入配置，之后重新运行 `nuxshot diagnose` 和快捷键 session smoke。

监听线程必须持续运行。Portal 消息流或 Wayland queue 结束时必须写入 stderr，并且不能让
控制中心继续显示成功状态。

`ShortcutSupervisor` 已经管理 listener 生命周期、健康状态、指数退避重连和 UI 回传。Portal 与 KGlobalAccel 重连都会重新注册绑定并重建 listener。重连本身失败时才报告 `Disconnected`，并保留失败次数和原始错误。

## 通知

通知优先调用 `org.freedesktop.Notifications` 的 `Notify` 方法。D-Bus 失败后调用 `notify-send`。

两条路径都失败时，错误必须保留 D-Bus 原因和 `notify-send` 的 stderr。禁止只返回“通知失败”。

桌面反馈现在还包含独立的提示音开关。Linux 优先使用 `canberra-gtk-play`，随后尝试
PipeWire、PulseAudio 和 ALSA 播放器。保存成功播放 `complete`，失败反馈播放 `bell`。
通知和提示音分别受 `notifications`、`sounds` 配置控制。

## niri 验证顺序

隔离 profile 的验证顺序如下。

```bash
scripts/run-isolated-compositor.sh --compositor niri --scenario all
```

先看 profile 是否启动成功，再看 Wayland registry 和 `nuxshot diagnose`。测试通过后才进入真实 niri session 的补充验证。

```bash
nuxshot diagnose
busctl --user list | grep -E 'portal|Notifications'
busctl --user introspect org.freedesktop.portal.Desktop \
  /org/freedesktop/portal/desktop \
  org.freedesktop.DBus.Introspectable
command -v grim
command -v notify-send
```

重点检查以下项目。

- Portal 服务是否运行。
- Portal backend 是否支持 Screenshot 和 GlobalShortcuts。
- `org.freedesktop.Notifications` 是否有通知服务提供方。
- grim 是否能在当前 niri 会话中独立生成 PNG。
- 应用是否启动了 `tray` 或 `open`，快捷键监听线程是否已建立。
- 配置文件中的快捷键是否重复或格式无效。

## 性能重点

截图链路中的高风险位置如下。

- Wayland 通过 grim 时会经过子进程、PNG stdout 和 PNG 解码。区域和显示器 capture 现在直接把解码后的 RGBA 写入 `PixelBuffer`，避免再经过 Cairo BGRA 的中间转换。子进程和 PNG 编解码成本仍然存在。
- Portal area capture 当前是整桌面截图后再裁剪。
- 多显示器桌面合成会复制每个屏幕像素并进行一次缩放。
- KWin 通过 Unix pipe 传递原始像素，读取线程必须先于 D-Bus 回复排空 pipe。
- `Image::from_rgba` 会把像素从 RGBA 转成 Cairo 使用的 BGRA，可能产生额外复制。

Cairo 表面、PNG 和绘制上下文现在统一由 `cairo-rs` 管理，应用自己的 `Image` buffer
仍保持 packed BGRA contract，避免在编辑阶段重复创建表面。窗口边界使用
`gtk4-layer-shell 0.9.0` 和 `gdk4-x11 0.11.5`。GDK display backend 判断、layer-shell
anchor、keyboard mode、monitor 和 X11 surface XID 都不再由项目手写协议 FFI 实现。
窗口控件构造、drawing area、controllers 和历史 signal callback 已切换到 `gtk4` Rust
wrapper。仍需在真实 Wayland/X11 session 中验证窗口行为，见 `docs/dependency-audit.md`。

性能修复必须记录捕获源、分辨率、耗时、像素复制次数和是否经过压缩编码。PipeWire 长截图还必须记录 Portal session 创建次数、remote 重连次数、stream node 数量、format、modifier、buffer dequeue 次数、`frames_captured`、`bytes_copied` 和 P50/P95。

每次修改 PipeWire provider 后运行以下守卫。

```bash
scripts/guard-pipewire-contract.sh
```

设置 `NUXSHOT_PROFILE_CAPTURE=1` 可以输出当前阶段耗时。下一步优先比较进程内
wl_shm、grim PNG、KWin raw pipe 和 Portal 文件读取的真实数据，再继续实现 PipeWire
stream frame mapping。

最终捕获顺序是进程内 `ext-image-copy-capture-v1`、进程内 `wlr-screencopy`、grim bridge、Portal ScreenCast + PipeWire、Portal Screenshot。`ext-image-copy-capture-v1` 使用 `wayland-protocols 0.32.13` 的 staging Rust binding 和客户端 `wl_shm` buffer，当前按单输出服务并把多输出交给后续 provider。niri nested 和 Hyprland 私有 KWin virtual parent 的应用 capture 已完成隔离 session 验收。核心 provider 契约和长截图算法仍可以在没有真实桌面会话的主机上继续开发，真实 niri/Hyprland 通知、快捷键触发、长截图交互和 PipeWire hotplug/性能仍是后续 session 验收任务。Hyprland 直接 Aquamarine headless 仍被 renderer 阻塞，必须保留 BLOCKED 原因。

隔离 profile 与宿主 session 的验收边界见 `docs/isolated-compositor-testing.md`。profile 启动失败时必须记录为环境状态，并继续推进 provider contract、协议绑定、诊断和算法测试。
