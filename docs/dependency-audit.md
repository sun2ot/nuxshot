# NuxShot Rust 封装审计

## 规则

系统协议和多媒体接口优先使用成熟 Rust 封装。直接写 C FFI 只允许出现在没有足够等价封装、需要原生窗口句柄或必须与现有 UI ABI 对接的边界。每个例外必须写明范围、原因和替换条件。

## 已切换到 Rust 封装

| 子系统 | 依赖 | 用途 | 状态 |
| --- | --- | --- | --- |
| Cairo | `cairo-rs 0.22.11` | 图像表面、PNG、绘制上下文、像素缓冲 | 已接入 |
| GDK X11 | `gdk4-x11 0.11.5` | X11 surface 和 XID | 已接入 |
| GTK layer-shell | `gtk4-layer-shell 0.9.0` | Wayland layer-shell 窗口配置 | 已接入 |
| PipeWire | `pipewire 0.10.1` | main loop、context、core、registry、stream negotiation、MAP_BUFFERS、buffer dequeue、stream health、Portal remote FD | 已接入，真实 remote frame session 待验收 |
| libspa video/buffer | `pipewire 0.10.1` re-export | `VideoInfoRaw`、SPA raw format POD、chunk、data plane、BGRx/BGRA/RGBx/RGBA conversion boundary | 已接入 |
| Wayland | `wayland-client 0.31.15` | Registry、output、wl_shm、事件队列 | 已接入 |
| Wayland image copy | `wayland-protocols 0.32.13` staging | `ext-image-copy-capture-v1`、output image source、进程内 wl_shm 原始帧 | provider 已接入，真实 compositor session 待验收 |
| Wayland xx-hotkey | `wayland-scanner 0.31.11` + vendored upstream MIT XML | niri/Hyprland 原生全局快捷键注册和触发事件 | adapter 已接入。该协议尚未进入本项目固定的 `wayland-protocols` crate，保留 XML 和替换 TODO |
| wlroots | `wayland-protocols-wlr 0.3.12` | `zwlr-screencopy-v1` | 已接入 |
| D-Bus | `zbus 6.11.1` | Portal、Notifications、GlobalShortcuts、KGlobalAccel | 已接入 |
| X11 | `x11rb 0.14.0` | XGetImage、EWMH、窗口位置和属性 | 已接入 |
| 通用错误与序列化 | `anyhow 1.0.105`、`serde 1.0.230`、`serde_json 1.0.157` | 错误、配置和契约数据 | 已接入 |
| HTTP、摘要和编码 | `reqwest 0.13.6`、`sha2 0.11.3`、`base64 0.23.1` | 更新器、模型下载和制品校验 | 已接入 |
| PNG 和临时文件 | `image 0.25.10`、`tempfile 3.27.0` | 解码、临时缓冲和测试资源 | 已接入 |

## 原生边界例外

| 文件 | 当前边界 | 原因 | 后续条件 |
| --- | --- | --- | --- |
| `src/capture.rs` | 无 | GDK display backend 已使用 `gdk4` 的 `Display::backend()` | 已清除原生边界 |
| `src/graphics_cairo.rs` | `ImageSurface::create_for_data_unsafe` | Cairo Rust wrapper 需要把已有 Rust-owned buffer 绑定到表面，指针只在构造时交给 wrapper | 保持 buffer 所有权和 stride contract 测试 |
| `src/window.rs` | 无 GTK 原生声明，保留 `gtk4` callback trampoline 由 crate 管理 | GTK window、drawing area、controllers、signals、focus 和 input region 已切换到 Rust wrapper | 以窗口行为矩阵继续补真实 Wayland/X11 session 证据 |
| `src/win/` | Windows system callbacks | 原生窗口过程、DPI、输入和托盘需要 Windows ABI | 保持 `windows 0.101` API，逐项补 native runner smoke |

这些例外不能被写成“已完成 Rust 封装”。它们是明确的迁移队列。新增代码不得扩大原生 FFI 范围。

## 依赖验证

```bash
cargo tree --locked
cargo fmt --all -- --check
cargo check --locked
cargo test --locked
```

直接依赖声明使用当前 crates.io 稳定版本下限，`Cargo.lock` 记录实际解析版本。`rapidocr-core 0.3.1` 的传递依赖仍保留 reqwest 0.12 和 sha2 0.10，这是上游封装的兼容约束，不代表项目直接依赖回退。上游大版本升级必须完成 API 迁移并保留平台验收矩阵证据。
