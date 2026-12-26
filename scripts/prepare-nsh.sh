#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
exec bash scripts/cargo.sh fetch --locked --target x86_64-unknown-linux-gnu
