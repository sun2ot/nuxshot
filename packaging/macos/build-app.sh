#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
target="${1:-aarch64-apple-darwin}"
bash scripts/cargo.sh build --release --target "$target"
bundle="dist/NuxShot.app"
rm -rf "$bundle"
install -d "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -Dm755 "target/$target/release/nuxshot" "$bundle/Contents/MacOS/nuxshot"
install -Dm644 packaging/macos/Info.plist "$bundle/Contents/Info.plist"
