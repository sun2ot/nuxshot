#!/usr/bin/env bash
set -Eeuo pipefail

# Static guard for the cross-platform build matrix. It intentionally checks
# the workflow source instead of claiming that a runner has already produced
# an artifact. Runtime build and install validation remains in CI itself.

root="$(cd "$(dirname "$0")/.." && pwd)"
workflow="$root/.github/workflows/ci.yml"
isolated="$root/scripts/run-isolated-compositor.sh"
python3 - "$workflow" "$root/Cargo.toml" "$isolated" "$root/packaging/windows/build-msix.ps1" "$root/packaging/windows/build.ps1" "$root/src/platform.rs" "$root/src/platform/host.rs" "$root/scripts/build-linux-packages.sh" "$root/scripts/benchmark-capture.sh" "$root/src/linux_main.rs" <<'PY'
from pathlib import Path
import re
import sys

workflow = Path(sys.argv[1]).read_text(encoding="utf-8")
cargo = Path(sys.argv[2]).read_text(encoding="utf-8")
isolated = Path(sys.argv[3]).read_text(encoding="utf-8")
windows_script = Path(sys.argv[4]).read_text(encoding="utf-8")
windows_nsis_script = Path(sys.argv[5]).read_text(encoding="utf-8")
platform = Path(sys.argv[6]).read_text(encoding="utf-8")
host = Path(sys.argv[7]).read_text(encoding="utf-8")
linux_packages = Path(sys.argv[8]).read_text(encoding="utf-8")
benchmark_script = Path(sys.argv[9]).read_text(encoding="utf-8")
linux_main = Path(sys.argv[10]).read_text(encoding="utf-8")

required_fragments = {
    "check job": "  check:\n",
    "linux package job": "  linux-packages:\n",
    "windows build job": "  windows-build:\n",
    "macOS build job": "  macos-build:\n",
    "aggregate verification job": "  verify-assets:\n",
    "release requires verification": "needs: verify-assets",
    "verified release bundle": "name: verified-release",
    "release job": "  release:\n",
    "Rust 1.101 toolchain": "dtolnay/rust-toolchain@1.101.0",
    "Rust edition 2024": 'edition = "2024"',
    "Rust minimum version": 'rust-version = "1.101"',
    "locked check": "cargo check --locked",
    "locked tests": "cargo test --locked",
    "format check": "cargo fmt --all -- --check",
    "PipeWire guard": "scripts/guard-pipewire-contract.sh",
    "CI guard": "scripts/guard-ci-contract.sh",
    "Portal response smoke": "Portal ScreenCast response smoke",
    "ext-image-copy Rust provider": "pub mod wayland_ext",
    "ext-image-copy staging binding": 'wayland-protocols = { version = "0.32.13", features = ["client", "staging"] }',
    "ext-image-copy host route": "ExtImageCopyCapture",
    "Linux deb": "--format deb,rpm,appimage",
    "Linux Arch": "--format arch",
    "portable Arch arm64 mode": "--arch-package-mode portable",
    "Arch package runtime metadata": "pkgname = nuxshot",
    "Linux artifact validation": "scripts/validate-artifact.sh",
    "AppImage latest release": "releases/latest/download/linuxdeploy-${APPIMAGE_ARCH}.AppImage",
    "AppImage GTK plugin pinned source": "raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/${LINUXDEPLOY_GTK_REF}/linuxdeploy-plugin-gtk.sh",
    "Windows MSIX": "packaging/windows/build-msix.ps1",
    "Windows MSIX target": '<TargetDeviceFamily Name="Windows.Desktop"',
    "Windows PE architecture validation": "Get-PortableExecutableMachine",
    "Windows ARM64 non-execution rule": "Skipping ARM64 executable launch",
    "Windows NSIS": "packaging/windows/build.ps1",
    "Windows NSIS path resolution": "NSIS compiler '$MakeNSIS' was not found",
    "macOS app": "packaging/macos/build-app.sh",
    "release artifact download": "actions/download-artifact@v4",
    "release checkout": "actions/checkout@v4",
    "release asset validator": "scripts/validate-release-assets.sh",
    "release write permission": "      contents: write",
    "benchmark hard timeout": "--benchmark-hard-timeout-ms",
    "benchmark stage diagnostics": "NuxShot benchmark stage=",
    "CLI diagnostic no-notify path": "should_notify_cli_error",
}

import xml.etree.ElementTree as ET
manifest = ET.fromstring(windows_script.split('<?xml', 1)[1].split('?>', 1)[1].split('</Package>', 1)[0] + '</Package>')
visual = manifest.find('.//{*}VisualElements')
if visual is None or not visual.get('BackgroundColor'):
    raise SystemExit('MSIX requires VisualElements.BackgroundColor')
root = Path(sys.argv[2]).parent
for icon in [manifest.findtext('.//{*}Logo'), visual.get("Square150x150Logo"), visual.get("Square44x44Logo")]:
    if not icon or icon not in windows_script.split('Copy-Item LICENSE',1)[0]:
        raise SystemExit(f'MSIX asset has no export step {icon}')
if 'lipo "$binary" -verify_arch "$arch"' not in (root / "packaging/macos/build-app.sh").read_text():
    raise SystemExit("macOS packaging must verify binary architecture")
sources = workflow + cargo + windows_script + windows_nsis_script + platform + host + linux_packages + benchmark_script + linux_main
missing = [label for label, fragment in required_fragments.items() if fragment not in sources]

expected_targets = {
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
}
targets = set(re.findall(r"(?:x86_64|aarch64)(?:-unknown-linux-gnu|-pc-windows-msvc|-apple-darwin)", workflow))
missing_targets = sorted(expected_targets - targets)

matrix_artifacts = {
    "linux x86_64": "name: linux-${{ matrix.arch }}",
    "Windows matrix": "name: windows-${{ matrix.arch }}",
    "macOS matrix": "name: macos-${{ matrix.arch }}",
}
missing_artifacts = [label for label, fragment in matrix_artifacts.items() if fragment not in workflow]

if missing or missing_targets or missing_artifacts:
    for item in missing:
        print(f"CI_CONTRACT_MISSING {item}", file=sys.stderr)
    for target in missing_targets:
        print(f"CI_CONTRACT_MISSING target {target}", file=sys.stderr)
    for item in missing_artifacts:
        print(f"CI_CONTRACT_MISSING artifact matrix {item}", file=sys.stderr)
    raise SystemExit(1)

required_isolated = (
    'start_process session-bus dbus-daemon --session --nofork',
    'DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"',
    'unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET',
    'socket.SO_PEERCRED',
    "--portal-backend-root",
    'PIPEWIRE_REMOTE=pipewire-0',
    'xdg-desktop-portal-wlr',
)
if any(fragment not in isolated for fragment in required_isolated):
    print(
        "CI_CONTRACT_MISSING private compositor, bus and PipeWire isolation",
        file=sys.stderr,
    )
    raise SystemExit(1)

print("PASS CI and release contract guard")
PY
