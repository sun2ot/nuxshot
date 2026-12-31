# NuxShot TODO

## 使用方式

开始工作前运行：

```bash
scripts/detect-environment.sh
```

根据检测结果执行当前环境可以完成的任务。环境阻塞项必须记录解除条件，不能改变核心架构方向。

## DONE

- [x] Rust 1.101.0 工具链固定
- [x] Rust 2024 edition
- [x] zbus 6 迁移
- [x] Linux Portal 快捷键接口探测
- [x] Portal 快捷键失败回退 KDE KGlobalAccel
- [x] 通知 D-Bus 和 notify-send 错误链
- [x] Linux、Windows、macOS 桌面提示音适配器
- [x] 提示音设置项和成功/失败反馈分流
- [x] CaptureProvider、ShortcutProvider、DesktopServices trait
- [x] `execute_stable` 长截图 provider 固定
- [x] grim 内存解码
- [x] Linux x86_64、arm64 打包入口
- [x] Linux deb、rpm、AppImage、Arch 工作流定义
- [x] Windows x64、arm64 MSIX 和 portable 工作流定义
- [x] macOS arm64、x86_64 app 和 zip 工作流定义
- [x] SHA-256 制品校验
- [x] 顶层 AGENTS 和平台文档
- [x] 环境识别脚本
- [x] 隔离合成器验证入口
- [x] 私有 Wayland socket、D-Bus session 和 XDG 目录
- [x] Weston headless 基础 profile
- [x] niri nested profile 协议验证
- [x] profile 进程组 TERM、等待、KILL 清理
- [x] 私有 D-Bus desktop mock 基础服务
- [x] Portal Request Response signal 和临时 Screenshot URI
- [x] KDE KGlobalAccel mock 注册和 setShortcut
- [x] 独立 desktop D-Bus contract smoke
- [x] 验收环境 manifest 生成脚本
- [x] 隔离截图性能基准入口和指标输出
- [x] CI 目标矩阵、制品矩阵和发布权限静态守卫

## ACTIVE 核心架构

### Capture

- [x] `CaptureFrame` 增加统一 stride、format、scale 和 damage 元数据
- [x] 新增 `CaptureSession`，管理持续采样生命周期、provider 固定和采样指标
- [x] 新增并接入 `PixelBufferPool`，限制 PipeWire 多显示器合成的临时内存峰值
- [x] 将 raw PipeWire conversion 输出接入可回收 frame ownership，避免每帧转换重新分配
- [x] grim 区域/显示器路径避免 RGBA 与 Cairo BGRA 往返转换
- [x] Cairo image surface、PNG、绘制上下文迁移到 `cairo-rs`
- [x] GTK window、drawing area、input controllers 和 signal 迁移到 `gtk4` wrapper
- [ ] 将 compositor provider 与长截图 `Strip` 完全解耦
- [x] 增加 provider contract mock，覆盖失败、重连和尺寸变化
- [x] 增加 `BackendSelectionTrace`，记录 detected、active、fallback chain

### Wayland direct

- [x] 通过 `wayland-protocols 0.32.13` staging binding 生成 `ext-image-copy-capture-v1` Rust bindings
- [x] 使用 `wayland-client` Rust binding 读取 Registry capability
- [x] 实现 wl_shm buffer pool
- [x] 实现 frame ready、failed、damage 和 resize
- [x] 实现 `zwlr-screencopy-v1` direct provider
- [x] 保留 grim bridge 作为兼容 fallback
- [ ] 增加 dmabuf provider
- [ ] 增加 compositor capability tests
- [x] 增加 `ExtImageCopyCapture` 进程内 wl_shm provider，并接入 host router
- [ ] 将隔离合成器 fixture 接入 CaptureProvider contract suite
- [ ] 在隔离 session 中记录标准化 frame size、scale、damage 和 backend chain

### Portal PipeWire

- [x] 实现 ScreenCast CreateSession
- [x] 实现 SelectSources 和 Start
- [x] PipeWire main loop、context、core runtime ownership probe
- [x] 使用官方 `pipewire 0.10.1` Rust binding，移除 runtime core 自写 C FFI
- [x] 实现 OpenPipeWireRemote 和 Unix FD ownership transfer
- [x] 增加 Portal + PipeWire remote FD 隔离 control-plane smoke
- [x] 接入 PipeWire raw stream negotiation，限定 BGRx、BGRA、RGBx、RGBA
- [x] 选择 Portal stream node，拒绝缺失、重复或不存在的 node id
- [x] 映射 stream position、size、scale、modifier、stride 和 capture timestamp
- [x] dequeue buffer、校验 chunk offset/size/stride、映射 MemPtr/MemFd/linear DMA-BUF 数据并自动归还 buffer
- [x] 统一 RGBA 输出，明确拒绝不能映射的数据平面和未知像素格式
- [x] 实现 restore token 保存、重放和失效后的完整重建路径
- [x] 实现 PipeWire core/stream health、断线诊断和一次有界恢复
- [x] 实现多 stream 捕获、负坐标合成和混合 DPI rescale
- [x] 用专用 worker 复用 Portal session 和 restricted PipeWire core，避免长截图每帧重建 session
- [x] 让 format negotiation 使用 Portal stream size，并固定 linear modifier 以保证 MAP_BUFFERS 可映射
- [x] 将临时 dequeue 空 buffer 视为可恢复状态，并在 timeout 诊断中报告 stream state 和计数
- [x] 拒绝重复的 Portal stream node 匹配，避免把 stale graph 误映射到错误显示器
- [x] 将缓存 stream 绑定到 position、size、scale，几何变化时销毁并重新协商，避免 hotplug/DPI 变化继续复用旧格式
- [x] PipeWire 混合 DPI 重采样改用整数 nearest-neighbor 索引，减少逐像素浮点换算
- [x] 统一 Portal Response 订阅顺序，修复快速响应导致的 ScreenCast、Screenshot、GlobalShortcuts 假性超时
- [x] 增加 `scripts/guard-pipewire-contract.sh` 守护 session 复用和 raw-frame 公共边界
- [x] PipeWire 单帧交付和单 stream 合成移除不必要的整帧 clone
- [x] 在真实 niri Portal remote 上完成 stream node、format、buffer 和首帧 session 验收
- [x] ext-image-copy provider 代码、host 路由和回退链已完成，仍需 compositor session 验收
- [ ] 在真实 Portal remote 上完成 node remove、显示器 hotplug 和恢复 session 验收
- [ ] 运行 Portal ScreenCast + PipeWire 长截图性能对比并记录 P50/P95、峰值 RSS 和复制次数
- [x] 在真实 niri Portal remote 上运行 `scripts/benchmark-capture.sh --provider pipewire`，debug 结果已记录，release 结果待采集
- [x] benchmark 入口增加独立总超时和 Portal/PipeWire 阶段诊断，超时后保留失败等级和清理路径

### Shortcut supervisor

- [x] 扩展 `ShortcutProvider` 返回 registration
- [x] 增加 ShortcutHealth
- [x] 增加 listener supervisor
- [x] 将 listener 退出传回 UI
- [x] listener 断线后 Portal/KGlobalAccel 自动重新注册
- [x] 区分 detected backend 和 registered backend
- [x] 增加 Portal session rebind
- [x] 增加 KDE session rebind
- [x] 增加 niri 配置片段生成器
- [x] 增加 Hyprland 配置片段生成器
- [x] 增加 Wayland `xx-hotkey-v1` adapter，优先于 KDE 回退并返回真实 bound/denied 状态
- [x] 为实验性 `xx-hotkey-v1` 保留上游 MIT XML、`wayland-scanner` 版本和替换边界
- [x] 增加配置备份和回滚
- [x] 在私有 D-Bus session 中加入 Portal GlobalShortcuts mock
- [x] 在私有 D-Bus session 中加入 KGlobalAccel mock
- [ ] 通过虚拟 keyboard 发送 Activated 事件并验证 UI health 回传

## SESSION Linux 真实会话

- [ ] Weston profile 作为协议和失败路径基线
- [x] niri nested profile 启动并探测 `zwlr-screencopy-manager-v1`
- [ ] niri nested profile 运行 `nuxshot diagnose`
- [x] niri nested profile 运行 `nuxshot full` 和 grim 同尺寸校验
- [ ] Hyprland headless profile 解除 Aquamarine allocator 和 Hyprland DRM-renderer 阻塞
- [ ] sway headless profile
- [ ] labwc headless profile
- [ ] niri + grim 区域长截图
- [ ] niri + Portal Screenshot 长截图
- [ ] niri + Portal ScreenCast 长截图
- [x] 隔离 session Portal ScreenCast + PipeWire remote FD probe
- [ ] niri Portal GlobalShortcuts
- [ ] niri `xx-hotkey-v1` bound/triggered/revoked 真实会话
- [x] Hyprland + ext-image-copy（私有 KWin virtual parent）
- [ ] Hyprland + wlr-screencopy
- [x] Hyprland + grim（私有 KWin virtual parent）
- [ ] Hyprland `xx-hotkey-v1` bound/triggered 真实会话
- [ ] GNOME Portal GlobalShortcuts
- [ ] KDE Portal 和 KGlobalAccel 回退
- [ ] 多显示器负坐标
- [ ] 混合 DPI
- [ ] 显示器热插拔
- [ ] 长截图 30 秒连续滚动

## ENVIRONMENT Linux 工具

- [x] 安装 Weston headless 和 dbus-run-session
- [x] 隔离合成器脚本自动发现可用 profile
- [x] 安装 meson、ninja 和 GTK4 开发模块
- [x] 探测 gtk4-layer-shell、gobject-introspection 和 Wayland 开发模块
- [x] 安装 dpkg-dev 和 dpkg-deb
- [x] 安装 rpmbuild
- [ ] 安装 linuxdeploy
- [ ] 安装 linuxdeploy GTK plugin
- [ ] 生成真实 deb、rpm、AppImage、Arch 制品
- [x] Arch arm64 使用 portable `.pkg.tar.zst` 路径，包含 `.PKGINFO`、`.BUILDINFO` 和 `.MTREE`，等待 CI runner 真实验证
- [x] 制品校验器避免 `pipefail` 与 `grep -q` SIGPIPE 导致的 deb/rpm/Arch 假失败
- [x] Windows 绘制适配器使用 `mem::take` 适配带 Drop 回收句柄的 `PixelBuffer`
- [x] Windows MSIX 脚本兼容 PowerShell `ApplicationInfo.Path` 与文件对象 `FullName`
- [x] Windows MSIX manifest 补齐 `uap:VisualElements BackgroundColor`，通过 Windows SDK schema 校验
- [ ] 执行目标发行版安装 smoke test

## CI 修复记录

- [x] 无宿主 D-Bus session 时隔离脚本重入保留完整参数
- [x] AppImage GTK plugin 改用固定源码提交，移除失效的 `continuous` release URL
- [x] 隔离脚本支持私有 xdg-desktop-portal-wlr、PipeWire 和真实 Portal 控制面

## ENVIRONMENT Windows

- [ ] Windows x64 MSVC runner 编译
- [ ] Windows ARM64 MSVC runner 编译
- [x] Windows MSIX x64 版本校验与 ARM64 PE machine 校验
- [ ] Windows SDK ARM64 linker
- [ ] Windows ARM64 OCR runtime
- [ ] Windows RegisterHotKey smoke test
- [ ] Windows Toast smoke test
- [ ] Windows MSIX install test
- [ ] Windows portable smoke test
- [ ] Windows exe 和 MSIX 签名

## ENVIRONMENT macOS

- [ ] macOS arm64 runner 编译
- [ ] macOS x86_64 runner 编译
- [ ] RegisterEventHotKey adapter
- [ ] Accessibility permission flow
- [ ] Screen Recording permission flow
- [ ] NSStatusItem smoke test
- [ ] Developer ID 签名
- [ ] notarization
- [ ] stapling 和 Gatekeeper test

## RELEASE

- [x] release job 读取 tag 版本并只对 `v*` tag 发布
- [x] 制品版本与 Cargo 版本一致的构建脚本检查
- [x] 制品架构与 target 一致的矩阵和命名
- [x] 所有制品包含许可证和第三方许可证清单
- [x] Linux、Windows、macOS 归档生成 SHA-256
- [x] CI 静态守卫检查目标、格式、版本、制品和发布权限
- [ ] Linux 安装后 `nuxshot diagnose`
- [ ] Windows 安装后 `nuxshot diagnose`
- [ ] macOS 安装后 `nuxshot diagnose`
- [ ] Windows 签名验证
- [ ] macOS 签名验证
- [ ] macOS 公证验证
- [ ] GitHub Release 上传完整矩阵

## 解除条件

| 任务 | 当前阻塞 | 解除条件 |
| --- | --- | --- |
| Linux gtk4-layer-shell | 当前主机已具备 meson、ninja、GTK4 和 gtk4-layer-shell | 进入真实构建与安装 smoke test |
| Linux deb | 当前主机已具备 dpkg-deb | 运行 Linux deb 构建和安装 smoke test |
| Linux rpm | 当前主机已具备 rpmbuild | 运行 Linux rpm 构建和安装 smoke test |
| Linux AppImage | 当前主机缺少 linuxdeploy 或 appimagetool | 安装对应工具或在 CI runner 下载 |
| Windows MSVC | 当前主机是 Linux | Windows runner 和 Windows SDK |
| Windows ARM64 OCR | ort-sys 需要目标运行库 | 提供 ARM64 runtime 或实现 OCR capability fallback |
| macOS 原生 | 当前主机不是 macOS | macOS runner |
| Windows 签名 | 需要证书 | Release secrets |
| macOS 公证 | 需要 Apple 团队凭据 | Release secrets 和 notarization 权限 |
| niri 长截图 | 需要真实 session | niri runner 或设备会话 |
| Hyprland 长截图 | 需要真实 session | Hyprland runner 或设备会话 |
| Hyprland 隔离 headless | 2026-12-29 已定位为两个层次：系统 Aquamarine 0.16.0 没有 DRM-less SHM allocator，临时 allocator 可继续启动但 Hyprland 0.57.2 的 OpenGL 初始化仍要求 DRM render node | 上游 Aquamarine SHM allocator、Hyprland headless renderer 支持或专用 runner。脚本必须把崩溃记录为 BLOCKED |
| niri 隔离应用截图 | 协议 profile 已通过，应用层仍需首次临时编译和截图执行 | 运行 `scripts/run-isolated-compositor.sh --compositor niri --scenario capture` |
