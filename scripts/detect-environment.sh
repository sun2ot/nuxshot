#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

host_os="$(uname -s 2>/dev/null || printf unknown)"
host_arch="$(uname -m 2>/dev/null || printf unknown)"
rustc_version="$(rustc --version 2>/dev/null || printf missing)"
cargo_version="$(cargo --version 2>/dev/null || printf missing)"
rustup_toolchain="$(rustup show active-toolchain 2>/dev/null || printf missing)"
if command -v rustup >/dev/null 2>&1; then
    rust_targets="$(rustup target list --installed 2>/dev/null | sort | tr '\n' ',' | sed 's/,$//')"
else
    rust_targets=""
fi

wayland_display="${WAYLAND_DISPLAY:-}"
x11_display="${DISPLAY:-}"
xdg_session_type="${XDG_SESSION_TYPE:-}"
current_desktop="${XDG_CURRENT_DESKTOP:-}"

command_available() {
    command -v "$1" >/dev/null 2>&1
}

python3 - \
    "$host_os" "$host_arch" "$rustc_version" "$cargo_version" "$rustup_toolchain" \
    "$rust_targets" "$wayland_display" "$x11_display" "$xdg_session_type" "$current_desktop" \
    "$PWD" <<'PY'
import json
import os
import platform
import shutil
import subprocess
import sys

(
    host_os,
    host_arch,
    rustc_version,
    cargo_version,
    rustup_toolchain,
    rust_targets,
    wayland_display,
    x11_display,
    xdg_session_type,
    current_desktop,
    root,
) = sys.argv[1:]

tool_names = [
    "cargo", "rustc", "rustup", "pkg-config", "meson", "ninja", "clang", "lld",
    "gcc", "x86_64-w64-mingw32-gcc", "clang-cl", "lld-link", "makepkg", "rpmbuild",
    "dpkg-deb", "appimagetool", "linuxdeploy", "pwsh", "powershell.exe",
    "xcodebuild", "codesign", "notarytool", "grim", "busctl", "desktop-file-validate",
    "g-ir-scanner", "g-ir-compiler", "weston", "hyprland", "niri", "sway", "labwc",
    "cage", "dbus-run-session", "wayland-info", "wtype", "ydotool",
]
tools = {name: shutil.which(name) for name in tool_names}

pkg_config_modules = [
    "gtk4", "gtk4-layer-shell-0", "graphene-1.0", "pango", "pangocairo", "cairo",
    "wayland-client",
]
pkg_config_modules_ready = {}
for module in pkg_config_modules:
    if tools["pkg-config"] is None:
        pkg_config_modules_ready[module] = False
        continue
    pkg_config_modules_ready[module] = subprocess.run(
        [tools["pkg-config"], "--exists", module],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    ).returncode == 0

def target_list(value):
    return [item for item in value.split(",") if item]

targets = target_list(rust_targets)
is_linux = host_os == "Linux"
is_macos = host_os == "Darwin"
is_windows = host_os == "Windows_NT"
is_wayland = bool(wayland_display) or xdg_session_type.lower() == "wayland"
is_x11 = bool(x11_display) or xdg_session_type.lower() == "x11"

blockers = []
ready = []
if is_linux:
    ready.append("linux-core-development")
    if is_wayland:
        ready.append("wayland-session")
    if tools["weston"] and tools["dbus-run-session"]:
        ready.append("isolated-wayland-compositor-harness")
    else:
        blockers.append({
            "scope": "linux-session",
            "item": "isolated Wayland compositor harness",
            "reason": "weston and dbus-run-session are both required",
        })
    if tools["meson"] is None:
        blockers.append({"scope": "linux", "item": "gtk4-layer-shell", "reason": "meson is unavailable"})
    if tools["dpkg-deb"] is None:
        blockers.append({"scope": "linux-packaging", "item": "deb", "reason": "dpkg-deb is unavailable"})
    if tools["rpmbuild"] is None:
        blockers.append({"scope": "linux-packaging", "item": "rpm", "reason": "rpmbuild is unavailable"})
    if tools["appimagetool"] is None and tools["linuxdeploy"] is None:
        blockers.append({"scope": "linux-packaging", "item": "AppImage", "reason": "linuxdeploy and appimagetool are unavailable"})
    missing_pkg_config = [module for module, available in pkg_config_modules_ready.items() if not available]
    if missing_pkg_config:
        blockers.append({
            "scope": "linux-development",
            "item": "pkg-config development modules",
            "reason": ", ".join(missing_pkg_config),
        })
else:
    blockers.append({"scope": "linux", "item": "native Linux validation", "reason": "current host is not Linux"})

if not is_windows:
    blockers.append({"scope": "windows", "item": "MSVC build", "reason": "current host is not Windows"})
if not is_macos:
    blockers.append({"scope": "macos", "item": "native build and signing", "reason": "current host is not macOS"})
if "aarch64-pc-windows-msvc" not in targets:
    blockers.append({"scope": "windows-arm64", "item": "Rust target", "reason": "aarch64-pc-windows-msvc is not installed"})
if "aarch64-apple-darwin" not in targets:
    blockers.append({"scope": "macos-arm64", "item": "Rust target", "reason": "aarch64-apple-darwin is not installed"})

result = {
    "project_root": root,
    "host": {
        "os": host_os,
        "arch": host_arch,
        "kernel": platform.release(),
    },
    "session": {
        "type": xdg_session_type,
        "desktop": current_desktop,
        "wayland_display": wayland_display,
        "x11_display": x11_display,
        "wayland": is_wayland,
        "x11": is_x11,
    },
    "toolchain": {
        "rustc": rustc_version,
        "cargo": cargo_version,
        "active": rustup_toolchain,
        "targets": targets,
    },
    "tools": tools,
    "pkg_config_modules": pkg_config_modules_ready,
    "isolated_compositors": [
        name for name in ["weston", "hyprland", "niri", "sway", "labwc"]
        if tools[name] is not None
    ],
    "ready": ready,
    "blockers": blockers,
    "policy": {
        "core_architecture_must_not_wait_for_platform_host": True,
        "platform_tasks_may_wait_for_native_runner": True,
    },
}
print(json.dumps(result, ensure_ascii=False, indent=2))
PY
