#!/usr/bin/env bash
set -Eeuo pipefail

# Performance entry point for an isolated compositor. The default provider is
# PipeWire and the default D-Bus mode is real service activation. A desktop-bus
# mock is deliberately not selected because it cannot produce raw video frames.

root="$(cd "$(dirname "$0")/.." && pwd)"
compositor="weston"
provider="pipewire"
frames=60
interval_ms=100
timeout_ms=2000
hard_timeout_ms=120000
binary=""
width=1280
height=720
portal_backend_root="${NUXSHOT_PORTAL_BACKEND_ROOT:-}"

usage() {
    cat <<'USAGE'
用法：scripts/benchmark-capture.sh [选项]

  --compositor NAME       weston、niri、hyprland、sway 或 labwc，默认 weston
  --provider NAME         pipewire、grim 或 nuxshot，默认 pipewire
  --frames COUNT          连续采样次数，默认 60
  --interval-ms MS        grim/nuxshot 采样间隔，默认 100
  --timeout-ms MS         PipeWire 单帧超时，默认 2000
  --hard-timeout-ms MS    整个 benchmark 总超时，默认 120000
  --binary PATH           使用已有 Linux nuxshot 二进制
  --portal-backend-root PATH
                          使用解包后的 xdg-desktop-portal-wlr 做真实 PipeWire 验收
  --width PIXELS          虚拟输出宽度，默认 1280
  --height PIXELS         虚拟输出高度，默认 720
USAGE
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --compositor) compositor="${2:?--compositor 需要值}"; shift 2 ;;
        --provider) provider="${2:?--provider 需要值}"; shift 2 ;;
        --frames) frames="${2:?--frames 需要值}"; shift 2 ;;
        --interval-ms) interval_ms="${2:?--interval-ms 需要值}"; shift 2 ;;
        --timeout-ms) timeout_ms="${2:?--timeout-ms 需要值}"; shift 2 ;;
        --hard-timeout-ms) hard_timeout_ms="${2:?--hard-timeout-ms 需要值}"; shift 2 ;;
        --binary) binary="${2:?--binary 需要值}"; shift 2 ;;
        --portal-backend-root) portal_backend_root="${2:?--portal-backend-root 需要值}"; shift 2 ;;
        --width) width="${2:?--width 需要值}"; shift 2 ;;
        --height) height="${2:?--height 需要值}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "未知参数：$1" >&2; usage >&2; exit 2 ;;
    esac
done

[[ "$frames" =~ ^[1-9][0-9]*$ ]] || { echo 'frames 必须是正整数' >&2; exit 2; }
[[ "$interval_ms" =~ ^[1-9][0-9]*$ ]] || { echo 'interval-ms 必须是正整数' >&2; exit 2; }
[[ "$timeout_ms" =~ ^[1-9][0-9]*$ ]] || { echo 'timeout-ms 必须是正整数' >&2; exit 2; }
[[ "$hard_timeout_ms" =~ ^[1-9][0-9]*$ ]] || { echo 'hard-timeout-ms 必须是正整数' >&2; exit 2; }

args=(
    --compositor "$compositor"
    --scenario benchmark
    --benchmark-provider "$provider"
    --benchmark-frames "$frames"
    --benchmark-interval-ms "$interval_ms"
    --benchmark-timeout-ms "$timeout_ms"
    --benchmark-hard-timeout-ms "$hard_timeout_ms"
    --width "$width"
    --height "$height"
    --no-mock-desktop-bus
)
if [[ -n "$binary" ]]; then
    args+=(--binary "$binary")
fi
if [[ -n "$portal_backend_root" ]]; then
    args+=(--portal-backend-root "$portal_backend_root")
fi
exec "$root/scripts/run-isolated-compositor.sh" "${args[@]}"
