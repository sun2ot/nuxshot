#!/usr/bin/env bash
set -Eeuo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
output="${1:--}"

ROOT="$root" OUTPUT="$output" python3 - <<'PY'
import json
import os
import re
import shutil
import subprocess
from datetime import datetime, timezone
from pathlib import Path

root = Path(os.environ["ROOT"])
output = os.environ["OUTPUT"]


def command_text(command):
    try:
        return subprocess.check_output(
            command,
            cwd=root,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=10,
        ).strip()
    except (OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        return f"unavailable: {error}"


def executable(name):
    path = shutil.which(name)
    return {"path": path, "version": command_text([name, "--version"]) if path else None}


manifest_text = (root / "Cargo.toml").read_text(encoding="utf-8")
version = re.search(r'^version\s*=\s*"([^"]+)"', manifest_text, re.MULTILINE)
git_status = command_text(["git", "status", "--porcelain"])

manifest = {
    "schema": 1,
    "generated_at_utc": datetime.now(timezone.utc).isoformat(),
    "project": {
        "name": "nuxshot",
        "version": version.group(1) if version else "unknown",
        "root": str(root),
        "branch": command_text(["git", "branch", "--show-current"]),
        "commit": command_text(["git", "rev-parse", "HEAD"]),
        "working_tree": "dirty" if git_status else "clean",
    },
    "toolchain": {
        "rustc": command_text(["rustc", "--version"]),
        "cargo": command_text(["cargo", "--version"]),
        "rust_toolchain_file": (root / "rust-toolchain.toml").read_text(encoding="utf-8")
        if (root / "rust-toolchain.toml").exists()
        else None,
    },
    "session": {
        "type": os.environ.get("XDG_SESSION_TYPE"),
        "desktop": os.environ.get("XDG_CURRENT_DESKTOP"),
        "isolated_compositor": os.environ.get("NUXSHOT_ISOLATED_COMPOSITOR"),
        "wayland_display": os.environ.get("WAYLAND_DISPLAY"),
        "x11_display": os.environ.get("DISPLAY"),
        "pipewire_remote": os.environ.get("PIPEWIRE_REMOTE"),
        "pipewire_runtime_dir": os.environ.get("PIPEWIRE_RUNTIME_DIR"),
        "portal_backend_root": os.environ.get("NUXSHOT_PORTAL_BACKEND_ROOT"),
    },
    "tools": {
        name: executable(name)
        for name in [
            "niri",
            "hyprland",
            "weston",
            "sway",
            "labwc",
            "grim",
            "wayland-info",
            "dbus-run-session",
            "canberra-gtk-play",
            "pw-play",
            "paplay",
            "aplay",
            "linuxdeploy",
            "appimagetool",
        ]
    },
}

payload = json.dumps(manifest, ensure_ascii=False, indent=2) + "\n"
if output == "-":
    print(payload, end="")
else:
    path = Path(output)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(payload, encoding="utf-8")
    print(path)
PY
