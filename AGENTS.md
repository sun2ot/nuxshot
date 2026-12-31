# NuxShot 全局开发约定

## 项目目标

NuxShot 是跨平台截图、标注、OCR、条码识别和贴图工具。

代码必须保持平台边界清晰。业务层依赖平台契约，平台实现负责系统 API、权限、协议和打包差异。

## 文档层级

- 本文件定义全局规则、验证入口和平台矩阵。
- `docs/cross-platform-master-plan.md` 是跨平台总方案、环境判断、完整流程和验收标准。
- `docs/todo.md` 是唯一的跨平台 TODO 清单，任务必须标记环境依赖和解除条件。
- `docs/architecture.md` 定义模块边界和数据流。
- `docs/platform-linux.md` 定义 Linux 会话、Portal、通知、快捷键和截图后端。
- `docs/platform-windows-macos.md` 定义 Windows 与 macOS 的能力边界和打包要求。
- `docs/ci-release.md` 定义 CI、制品、架构和发布流程。
- `docs/diagnostics.md` 定义问题排查顺序和诊断输出。
- `docs/isolated-compositor-testing.md` 定义隔离合成器实验环境、profile、真实操作场景和清理流程。
- `docs/acceptance-matrix.md` 定义业务、平台、桌面、版本、证据和验收等级矩阵。
- `docs/performance-benchmark.md` 定义隔离截图性能基线、指标、输出和清理规则。
- `docs/dependency-audit.md` 记录成熟 Rust 封装、原生边界例外和替换条件。
- `scripts/detect-environment.sh` 输出当前开发环境快照和阻塞项。
- `scripts/run-isolated-compositor.sh` 是 Linux Wayland 的默认会话验证入口。
- `scripts/test-desktop-bus.sh` 是 Portal、Notifications 和 KGlobalAccel mock 的独立合约 smoke 入口。
- `scripts/guard-pipewire-contract.sh` 守护 Portal session 复用、PipeWire worker 线程、尺寸协商和 buffer dequeue 契约。
- `scripts/run-isolated-compositor.sh --scenario screencast` 是 Portal ScreenCast 到 PipeWire remote FD 的隔离控制面 smoke 入口。
- `scripts/run-isolated-compositor.sh --scenario screencast --portal-backend-root PATH` 是真实 xdg-desktop-portal-wlr、私有 PipeWire 和 raw frame 验收入口。PATH 指向解包后的后端根目录，不能指向宿主 portal session。
- `scripts/record-acceptance-environment.sh` 生成带版本、commit、桌面和工具链的验收清单。
- `scripts/benchmark-capture.sh` 是截图性能验收入口，默认使用真实 Portal/PipeWire 路径，不使用 D-Bus mock。
- benchmark 入口同时设置单帧 timeout 和总 timeout。Portal/PipeWire 阶段错误必须保留在 stderr，超时结果只能标记为 `BLOCKED` 或诊断数据。
- `scripts/guard-ci-contract.sh` 守护 CI 目标矩阵、制品矩阵、Rust 版本和发布权限。
- 目录内的 `AGENTS.md` 只补充该目录的局部规则，不能重复根目录内容。

修改平台行为时，必须同步更新对应文档和验证命令。

## 隔离合成器默认路径

- Linux Wayland 的会话测试默认运行在 `scripts/run-isolated-compositor.sh` 创建的私有环境中。
- 测试必须使用私有 `XDG_RUNTIME_DIR`、私有 Wayland socket、私有 D-Bus session 和私有 XDG 配置目录。
- 禁止把宿主 niri、Hyprland、GNOME、KDE 或其他合成器当作自动化测试目标。
- Weston headless 是基础 profile。niri、Hyprland、sway 和 labwc 由各自 profile 决定使用嵌套或原生 headless backend。
- profile 启动失败必须报告 `BLOCKED` 和原始日志，不能改用宿主合成器伪造通过。
- 每个 profile 结束时必须回收自己创建的进程组、Wayland socket、D-Bus session 和临时目录。
- 截图、通知、快捷键、窗口输入和长截图场景都必须记录实际 profile 与实际 backend。

默认验证命令如下。

```bash
scripts/detect-environment.sh
scripts/run-isolated-compositor.sh --compositor all --scenario all
```

开始任何跨平台任务前先运行 `scripts/detect-environment.sh`。环境变化不改变核心架构方向。当前主机无法验证的平台任务必须进入 `docs/todo.md` 的对应环境队列，不能把核心实现标记为阻塞。

## 当前平台矩阵

| 平台 | 目标 | 截图 | 快捷键 | 通知 | 发布状态 |
| --- | --- | --- | --- | --- | --- |
| Linux X11 | x86_64、aarch64 | X11 根窗口 | KDE KGlobalAccel | Notifications D-Bus | deb、rpm、AppImage、Arch |
| Linux Wayland | x86_64、aarch64 | Registry、grim、Portal、KWin | Portal、KGlobalAccel 回退 | Notifications D-Bus、notify-send 回退 | deb、rpm、AppImage、Arch |
| Windows | x86_64、aarch64 | Windows 原生后端 | RegisterHotKey | Windows Toast | MSIX、portable，x64 NSIS |
| macOS | arm64、x86_64 | screencapture 后端 | 当前实现有限 | osascript | app、zip、SHA-256 |

平台能力必须通过 `src/platform/core.rs` 和 `src/platform/sdk.rs` 表达。业务代码不能直接调用平台 API。

能力状态必须区分以下层次。

- `implemented` 代码和测试已经存在。
- `build-verified` 对应 target 已经编译通过。
- `session-verified` 在真实桌面会话通过。
- `release-verified` 已打包、安装、签名或公证并通过 smoke test。

没有真实 runner 或桌面会话时，只能报告已完成的层次，不能把代码存在写成运行时验证完成。

## 依赖规则

- 项目工具链固定为 Rust `1.101.0`，源码使用 Rust `2024` edition。
- 直接依赖使用当前稳定版本，受到上游兼容约束时记录原因。
- 系统协议优先使用成熟的官方或社区 Rust 封装。当前 Linux 直接使用 `cairo-rs 0.22.11`、`gdk4-x11 0.11.5`、`gtk4-layer-shell 0.9.0`、`pipewire 0.10.1`、`wayland-client 0.31.15`、`wayland-protocols 0.32.13`（staging `ext-image-copy-capture-v1`）、`wayland-protocols-wlr 0.3.12`、`x11rb 0.14.0` 和 `zbus 6.11.1`。通用依赖已提升到 `anyhow 1.0.105`、`serde 1.0.230`、`serde_json 1.0.158`、`tempfile 3.27.0`、`image 0.25.10`、`reqwest 0.13.6`、`sha2 0.11.3` 和 `base64 0.23.1`。新增原始 C FFI 必须写出缺少等价封装的理由，并建立替换 TODO。
- `Cargo.lock` 必须提交。
- 依赖升级必须运行 `cargo update`、`cargo check --locked` 和相关测试。
- 跨大版本升级必须完成 API 迁移，不能通过回退版本掩盖编译问题。
- Linux D-Bus 代码统一使用 zbus 6 异步 API。同步业务入口可以通过 `zbus::block_on` 过渡，但禁止恢复 `zbus::blocking`。
- `rapidocr-core 0.3.1` 仍会传递引入 reqwest 0.12 和 sha2 0.10。NuxShot 直接依赖已经使用 reqwest 0.13.6 和 sha2 0.11.3，两套 API 通过当前 Linux 构建验证并存。

## 常用验证

```bash
cargo fmt --all -- --check
cargo check --locked
cargo test --locked
npx --yes --package typescript tsc --noEmit \
  --jsx preserve --skipLibCheck --moduleResolution bundler \
  --module esnext --target es2020 \
  tests/tsx-shim.d.ts ui/model.ts ui/App.tsx ui/Preview.tsx
desktop-file-validate packaging/nuxshot.desktop
```

Linux 本地需要 GTK4、gtk4-layer-shell、X11、Wayland 和编译器开发包。构建产物使用临时 `CARGO_TARGET_DIR`，任务结束必须删除。

## 错误处理

- 不允许静默吞掉通知、快捷键、Portal、剪贴板或截图后端错误。
- 用户可见错误必须包含后端名称、失败阶段和可执行的排查方向。
- `nuxshot diagnose` 是所有平台问题的第一入口。
- 后端自动回退时必须记录原始错误，并在诊断输出中显示最终选中的后端。

## CI 与发布

CI 必须分为格式与单元测试、平台编译、制品构建、制品校验和发布五层。

每个发布制品必须同时记录目标三元组、架构、版本、提交 SHA、依赖许可证和校验和。

Linux 发布目标包括 x86_64 与 arm64 的 deb、rpm、AppImage 和 Arch 包。Windows 发布目标包括 x86_64 与 arm64。macOS 发布目标包括 arm64 与 x86_64。

当前工作流会生成 Linux 两架构的 deb、rpm、AppImage、Arch 包，Windows 两架构的 MSIX 和 portable zip，macOS 两架构的 app 和 zip。`v*` tag 会上传全部制品和校验文件。

签名、公证、真实桌面会话验证仍然需要发布环境完成。详细工作流见 `docs/ci-release.md`。

## 修改前检查

1. 运行 `scripts/detect-environment.sh` 并保存判断结果。
2. 先阅读本文件和相关目录文档。
3. 先确认平台契约和错误路径，再修改具体后端。
4. 先写可复现的诊断或测试，再调整回退逻辑。
5. 修改完成后运行最小验证，再运行完整验证。
6. 收工前检查进程、端口、临时目录和 Git 状态。

核心契约、host router、provider supervisor、诊断和测试属于环境独立工作，当前主机必须继续推进。真实桌面、原生 SDK、签名和公证属于平台环境工作，可以在对应 CI runner 完成。

## 当前工作分支

依赖与平台迁移工作在 `codex/modernize-dependencies` 分支进行。完成后应合并到 fork 的开发分支，再按发布文档建立版本分支。
