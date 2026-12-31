#!/usr/bin/env bash
set -Eeuo pipefail

assets_dir="${1:?usage: validate-release-assets.sh DIRECTORY VERSION}"
version="${2:?usage: validate-release-assets.sh DIRECTORY VERSION}"
[[ -d "$assets_dir" ]] || { echo "制品目录不存在：$assets_dir" >&2; exit 1; }

ASSETS_DIR="$assets_dir" VERSION="$version" python3 - <<'PY'
from pathlib import Path
import hashlib
import os
import sys
import json

root = Path(os.environ["ASSETS_DIR"])
version = os.environ["VERSION"].removeprefix("v")

required = [
    f"NuxShot-{version}-linux-x86_64.deb",
    f"NuxShot-{version}-linux-x86_64.rpm",
    f"NuxShot-{version}-linux-x86_64.AppImage",
    f"NuxShot-{version}-linux-x86_64.pkg.tar.zst",
    f"NuxShot-{version}-linux-arm64.deb",
    f"NuxShot-{version}-linux-arm64.rpm",
    f"NuxShot-{version}-linux-arm64.AppImage",
    f"NuxShot-{version}-linux-arm64.pkg.tar.zst",
    f"NuxShot-{version}-windows-x64.msix",
    f"NuxShot-{version}-windows-x64-portable.zip",
    f"NuxShot-{version}-windows-x64-setup.exe",
    f"NuxShot-{version}-windows-arm64.msix",
    f"NuxShot-{version}-windows-arm64-portable.zip",
    f"NuxShot-{version}-macos-arm64.zip",
    f"NuxShot-{version}-macos-x86_64.zip",
]

missing = []
inventory = []
targets = {
    "linux-x86_64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "macos-x86_64": "x86_64-apple-darwin",
    "macos-arm64": "aarch64-apple-darwin",
    "windows-x64": "x86_64-pc-windows-msvc",
    "windows-arm64": "aarch64-pc-windows-msvc",
}

for name in required:
    path = root / name
    if not path.is_file() or path.stat().st_size == 0:
        missing.append(name)
        continue
    checksum = root / f"{name}.sha256"
    if not checksum.is_file() or checksum.stat().st_size == 0:
        missing.append(f"{name}.sha256")
        continue
    fields = checksum.read_text(encoding="utf-8").split()
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if len(fields) != 2 or fields[1] != name or fields[0].lower() != digest:
        missing.append(f"{name}.sha256 (checksum mismatch)")

    platform = next(key for key in targets if f"-{key}" in name)
    inventory.append(dict(name=name, target=targets[platform], arch=platform.split("-")[1],
                          version=version, sha256=digest, bytes=path.stat().st_size,
                          commit=os.environ.get("GITHUB_SHA"), licenses="THIRD-PARTY-LICENSES.txt"))

if missing:
    for item in missing:
        print(f"RELEASE_ASSET_MISSING {item}", file=sys.stderr)
    raise SystemExit(1)

if os.environ.get("GITHUB_SHA"):
    (root / "release-manifest.json").write_text(json.dumps(inventory, indent=2) + "\n")
print(f"PASS release assets version={version} count={len(required)}")
PY
