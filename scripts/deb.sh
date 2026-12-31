#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Keep the historical entry point for packagers and downstream scripts. The
# implementation lives in the multi-format builder so architecture mapping,
# metadata and checksums cannot drift between package formats.
target="${NUXSHOT_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}"
profile="${1:-default}"
exec bash scripts/build-linux-packages.sh \
    --target "$target" \
    --profile "$profile" \
    --format deb
