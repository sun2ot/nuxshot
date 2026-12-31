#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
target="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
export NUXSHOT_TARGET="$target"
exec bash scripts/cargo.sh fetch --locked --target "$target"
