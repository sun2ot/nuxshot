# CI 与发布

## 工作流

`.github/workflows/ci.yml` 按五层执行任务。

所有 Rust job 固定使用 Rust `1.101.0`。`Cargo.toml` 的 `rust-version` 同步为 `1.101`，`edition` 为 `2024`。

当前直接依赖使用 `reqwest 0.13.6`、`sha2 0.11.3`、`base64 0.23.1`、`windows 0.101.0` 和 `windows-sys 0.101.0`。OCR 与 NSH 上游仍会传递引入旧主版本，锁文件保留这些独立版本以维持上游兼容。

1. `check` 运行格式检查、Rust 检查、测试、TSX 类型检查和 desktop entry 校验。
2. `linux-packages` 在 x86_64 和 arm64 runner 上编译真实二进制，生成 deb、rpm、AppImage 和 Arch 包。x86_64 使用 Arch `base-devel` 的 `makepkg`，arm64 使用 runner 上的 portable Arch archive 路径生成带 `.PKGINFO`、`.BUILDINFO` 和 `.MTREE` 的标准 `.pkg.tar.zst`，避免依赖没有 arm64 manifest 的 Arch Docker 镜像。
3. `windows-build` 编译 x64 与 arm64，生成 MSIX、portable zip，x64 额外生成 NSIS 安装程序。x64 runner 对 x64 PE 执行 `--version` smoke，ARM64 runner 在 x64 宿主上做 PE machine 校验，原生 ARM64 启动验证必须在 Windows ARM64 runner 或设备完成。
4. `macos-build` 编译 arm64 与 x86_64，生成 `.app`、zip 和校验文件。
5. `release` 只响应 `v*` tag，把所有 runner 的制品上传到 GitHub Release。

`check` 还会运行 `scripts/guard-pipewire-contract.sh` 和
`scripts/guard-ci-contract.sh`。发布 job flatten 完成后运行
`scripts/validate-release-assets.sh`，要求 15 个目标制品和对应 SHA-256 文件全部存在。

## 本地入口

Linux 全格式打包使用以下命令。

```bash
scripts/build-linux-packages.sh \
  --target x86_64-unknown-linux-gnu \
  --format all
```

单独保留旧入口时可以使用 `scripts/deb.sh [default|niri]`。两个入口都会按目标三元组映射包架构，并生成 SHA-256 文件。

Windows 使用 PowerShell 7.4、Windows SDK、图标转换工具和 NSIS。NSIS 脚本会主动解析当前 PATH、Chocolatey、`Program Files (x86)\\NSIS` 和 `Program Files\\NSIS` 中的 `makensis.exe`，避免安装步骤结束后 PowerShell 尚未刷新 PATH 导致 x64 安装器假失败。

```powershell
./packaging/windows/build-msix.ps1 -Target x86_64-pc-windows-msvc
./packaging/windows/build-msix.ps1 -Target aarch64-pc-windows-msvc
./packaging/windows/build.ps1 -Target x86_64-pc-windows-msvc
```

macOS 使用以下命令构建两个目标。

```bash
packaging/macos/build-app.sh aarch64-apple-darwin
packaging/macos/build-app.sh x86_64-apple-darwin
```

## 制品内容

每个制品都包含版本和架构。Linux 包、Windows 包和 macOS bundle 都包含项目许可证与第三方许可证清单。Linux、Windows 安装包、Windows portable 和 macOS zip 会生成同名 `.sha256` 文件。Release 上传 macOS zip，避免把 `.app` 目录拆成独立文件。

CI 会使用 `scripts/validate-artifact.sh` 检查归档完整性、二进制路径、许可证和校验和。校验器会先完整读取 deb、rpm 和 Arch 文件清单，再执行匹配，避免 `pipefail` 与 `grep -q` 的 SIGPIPE 把合法制品判为失败。Arch 包还必须包含 `.PKGINFO` 并声明 `pkgname = nuxshot`。Windows runner 还使用 PowerShell 读取归档并校验 SHA-256，macOS runner 使用同一验证脚本。发布阶段会再次检查完整矩阵。Linux AppImage 使用 `linuxdeploy`，检测到 GTK 插件时会尝试把 GTK 运行库一并收集。

## 制品命名

制品名称统一使用 `NuxShot-<Cargo版本>-<平台>-<架构>.<格式>`。

| 平台 | 制品名模式 |
| --- | --- |
| Linux x86_64 | `NuxShot-<version>-linux-x86_64.deb`、`.rpm`、`.AppImage`、`.pkg.tar.zst` |
| Linux arm64 | `NuxShot-<version>-linux-arm64.deb`、`.rpm`、`.AppImage`、`.pkg.tar.zst` |
| Windows x64 | `NuxShot-<version>-windows-x64.msix`、`-portable.zip`、`-setup.exe` |
| Windows arm64 | `NuxShot-<version>-windows-arm64.msix`、`-portable.zip` |
| macOS arm64 | `NuxShot-<version>-macos-arm64.zip`，内部为 `.app` bundle |
| macOS x86_64 | `NuxShot-<version>-macos-x86_64.zip`，内部为 `.app` bundle |

每个制品旁边都有同名 `.sha256` 文件，校验文件只写制品 basename，因此从 Release 下载后可以在任意目录复核。

## 发布边界

当前发布上传未签名制品。Windows MSIX 需要发布证书，macOS 需要签名、公证和团队凭据。Linux AppImage 的运行时兼容性需要在目标发行版安装后验证。

当前代码仍有三类需要真实环境确认的事项。

- niri Portal backend 是否提供 GlobalShortcuts。
- KDE、GNOME、niri 和银河麒麟会话中的通知、快捷键和托盘行为。
- Windows ARM64、macOS Intel 和 Linux arm64 的 OCR、系统权限与显示缩放行为。

## Environment-aware execution

Run `scripts/detect-environment.sh` before local work. It reports the current host, desktop session, Rust targets, packaging tools and blockers. A blocker only moves the corresponding platform task into the environment queue. It does not block core contracts, host routing, provider supervisors, diagnostics, tests or documentation.

The complete dependency and acceptance plan is in `docs/cross-platform-master-plan.md`. The active checklist is in `docs/todo.md`.

## 发布前的整体验收

分支 push、PR、手动运行和版本标签都执行 `verify-assets`。它只收集六个打包任务的输出，拒绝重名、空文件、错误版本、缺少校验文件、校验文件指向其他制品或摘要不匹配。通过后生成 `verified-release`，包含 15 个制品、配套 SHA-256 和 `release-manifest.json`。清单逐项记录目标、架构、版本、提交、字节数、摘要和许可证清单名。标签必须与 Cargo 版本一致，发布任务只接收复验通过的整包。

Arch 原生构建只选择预期的主包，禁止随机取第一个调试包。portable 模式要求 bsdtar 生成真实 MTREE。两种模式都检查压缩清单中的可执行文件。macOS 校验 Mach-O 架构、plist 和归档目录，Windows 检查 PE machine、MSIX 清单和归档内容。编译和校验成功仍需另做安装、签名、公证与桌面验收。
