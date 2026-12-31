#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/target-info.sh

target="${1:-$(nuxshot_host_target)}"
case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) echo "Unsupported macOS target: $target" >&2; exit 2 ;;
esac
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)"
arch="$(nuxshot_arch "$target")"
export NUXSHOT_TARGET="$target"
bash scripts/cargo.sh build --release --locked --target "$target"
binary="${CARGO_TARGET_DIR:-$PWD/target}/$target/release/nuxshot"
[[ -x "$binary" ]] || { echo "Missing macOS binary: $binary" >&2; exit 1; }
lipo "$binary" -verify_arch "$arch"
[[ "$("$binary" --version)" == "NuxShot $version" ]] || {
    echo 'Compiled macOS binary failed its version check' >&2
    exit 1
}

bundle="$PWD/dist/NuxShot-$version-macos-$arch.app"
work="$(mktemp -d "${TMPDIR:-/tmp}/nuxshot-macos-package.XXXXXXXX")"
cleanup() { rm -rf -- "$work"; }
trap cleanup EXIT
python3 - "$bundle" <<'PY'
from pathlib import Path
import shutil, sys
path = Path(sys.argv[1])
if path.exists():
    shutil.rmtree(path)
path.parent.mkdir(parents=True, exist_ok=True)
PY
install -d "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m755 "$binary" "$bundle/Contents/MacOS/nuxshot"
install -m644 LICENSE "$bundle/Contents/Resources/LICENSE"
bash scripts/cargo.sh metadata --offline --locked --format-version 1 \
    --filter-platform "$target" | python3 scripts/licenses.py > \
    "$bundle/Contents/Resources/THIRD-PARTY-LICENSES.txt"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$bundle/Contents/Info.plist"

if [[ -n "${APPLE_SIGN_IDENTITY:-}" ]]; then
    codesign --force --deep --options runtime --timestamp \
        --sign "$APPLE_SIGN_IDENTITY" "$bundle"
fi
archive="$PWD/dist/NuxShot-$version-macos-$arch.zip"
plutil -lint "$bundle/Contents/Info.plist"
ditto -c -k --sequesterRsrc --keepParent "$bundle" "$archive" >/dev/null
if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$archive" | sed "s#  .*#  $(basename "$archive")#" > "$archive.sha256"
else
    sha256sum "$archive" | sed "s#  .*#  $(basename "$archive")#" > "$archive.sha256"
fi
printf '%s\n' "$archive"
