#!/usr/bin/env bash
set -Eeuo pipefail

# Run NuxShot inside a private Wayland compositor stack.
#
# Each profile owns its bus, runtime and sockets. niri runs on headless
# Weston. Hyprland uses a virtual KWin parent when available so it can
# negotiate DMA-BUF without acquiring the host seat.

root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p /tmp/opencode

usage() {
    cat <<'USAGE'
用法：scripts/run-isolated-compositor.sh [选项]

  --compositor NAME   weston、hyprland、niri、sway、labwc 或 all，默认 all
  --scenario NAME     protocols、diagnose、capture、screencast、benchmark 或 all，默认 all
  --binary PATH       使用已有 Linux nuxshot 二进制
  --hyprland-library-dir PATH
                      仅对 Hyprland 子进程注入 Aquamarine 运行库目录
  --portal-backend-root PATH
                      使用解包后的 xdg-desktop-portal-wlr 根目录做真实 Portal/PipeWire 验收
  --mock-desktop-bus  在私有 D-Bus 中启动 Portal/Notifications mock
  --no-mock-desktop-bus
                      禁用 diagnose/capture/all 默认启用的 D-Bus mock
  --width PIXELS      虚拟输出宽度，默认 1280
  --height PIXELS     虚拟输出高度，默认 720
  --benchmark-provider NAME
                      pipewire、grim 或 nuxshot，默认 pipewire
  --benchmark-frames COUNT
                      连续采样帧数，默认 60
  --benchmark-interval-ms MS
                      grim/nuxshot 采样间隔，默认 100
  --benchmark-timeout-ms MS
                      PipeWire 单帧超时，默认 2000
  --benchmark-hard-timeout-ms MS
                      整个 benchmark 总超时，默认 120000
  -h、--help          显示帮助

默认路径会创建私有 D-Bus 会话、私有 XDG 目录和独立 Wayland socket。
测试结束后会按 TERM、等待、KILL 的顺序回收本脚本创建的进程组，并删除
所有临时目录。失败详情会在清理前写入标准错误。
USAGE
}

compositor="all"
scenario="all"
binary=""
width=1280
height=720
benchmark_provider="pipewire"
benchmark_frames=60
benchmark_interval_ms=100
benchmark_timeout_ms=2000
benchmark_hard_timeout_ms=120000
mock_desktop_bus=0
mock_desktop_bus_explicit=0
hyprland_library_dir="${NUXSHOT_HYPRLAND_LIBRARY_DIR:-}"
portal_backend_root="${NUXSHOT_PORTAL_BACKEND_ROOT:-}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --compositor)
            compositor="${2:?--compositor 需要值}"
            shift 2
            ;;
        --scenario)
            scenario="${2:?--scenario 需要值}"
            shift 2
            ;;
        --binary)
            binary="${2:?--binary 需要值}"
            shift 2
            ;;
        --hyprland-library-dir)
            hyprland_library_dir="${2:?--hyprland-library-dir 需要值}"
            shift 2
            ;;
        --portal-backend-root)
            portal_backend_root="${2:?--portal-backend-root 需要值}"
            shift 2
            ;;
        --mock-desktop-bus)
            mock_desktop_bus=1
            mock_desktop_bus_explicit=1
            shift
            ;;
        --no-mock-desktop-bus)
            mock_desktop_bus=0
            mock_desktop_bus_explicit=1
            shift
            ;;
        --width)
            width="${2:?--width 需要值}"
            shift 2
            ;;
        --height)
            height="${2:?--height 需要值}"
            shift 2
            ;;
        --benchmark-provider)
            benchmark_provider="${2:?--benchmark-provider 需要值}"
            shift 2
            ;;
        --benchmark-frames)
            benchmark_frames="${2:?--benchmark-frames 需要值}"
            shift 2
            ;;
        --benchmark-interval-ms)
            benchmark_interval_ms="${2:?--benchmark-interval-ms 需要值}"
            shift 2
            ;;
        --benchmark-timeout-ms)
            benchmark_timeout_ms="${2:?--benchmark-timeout-ms 需要值}"
            shift 2
            ;;
        --benchmark-hard-timeout-ms)
            benchmark_hard_timeout_ms="${2:?--benchmark-hard-timeout-ms 需要值}"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "未知参数：$1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ "$mock_desktop_bus_explicit" == 0 && -z "$portal_backend_root" ]] \
    && [[ "$scenario" == diagnose || "$scenario" == capture || "$scenario" == screencast || "$scenario" == all ]]; then
    mock_desktop_bus=1
fi

case "$scenario" in
    protocols|diagnose|capture|screencast|benchmark|all) ;;
    *) echo "未知场景：$scenario" >&2; exit 2 ;;
esac

case "$compositor" in
    weston|hyprland|niri|sway|labwc|all) ;;
    *) echo "未知合成器：$compositor" >&2; exit 2 ;;
esac

case "$benchmark_provider" in
    pipewire|grim|nuxshot) ;;
    *) echo "未知 benchmark provider：$benchmark_provider" >&2; exit 2 ;;
esac
[[ "$benchmark_frames" =~ ^[1-9][0-9]*$ ]] || {
    echo "benchmark frames 必须是正整数" >&2
    exit 2
}
[[ "$benchmark_interval_ms" =~ ^[1-9][0-9]*$ ]] || {
    echo "benchmark interval 必须是正整数" >&2
    exit 2
}
[[ "$benchmark_timeout_ms" =~ ^[1-9][0-9]*$ ]] || {
    echo "benchmark timeout 必须是正整数" >&2
    exit 2
}
[[ "$benchmark_hard_timeout_ms" =~ ^[1-9][0-9]*$ ]] || {
    echo "benchmark hard timeout 必须是正整数" >&2
    exit 2
}
benchmark_hard_timeout_seconds="$(awk -v milliseconds="$benchmark_hard_timeout_ms" \
    'BEGIN { printf "%.3fs", milliseconds / 1000 }')"

command_available() {
    command -v "$1" >/dev/null 2>&1
}

remove_tree() {
    local path="$1"
    [[ -n "$path" && -d "$path" ]] || return 0
    REMOVE_TREE_PATH="$path" python3 -c '
import os
import shutil
shutil.rmtree(os.environ["REMOVE_TREE_PATH"], ignore_errors=True)
'
}

if [[ "$compositor" == all ]]; then
    work="$(mktemp -d /tmp/opencode/nuxshot-isolated-all.XXXXXX)"
    root_cleanup() {
        remove_tree "$work"
    }
    trap root_cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    if [[ "$scenario" == diagnose || "$scenario" == capture || "$scenario" == screencast || "$scenario" == all || ("$scenario" == benchmark && "$benchmark_provider" != grim) ]] && [[ -z "$binary" ]]; then
        build_dir="$work/cargo-target"
        CARGO_TARGET_DIR="$build_dir" bash "$root/scripts/cargo.sh" build --locked --quiet
        binary="$build_dir/debug/nuxshot"
    elif [[ -n "$binary" && "$binary" != /* ]]; then
        binary="$root/$binary"
    fi
    [[ -z "$binary" || ( -f "$binary" && -x "$binary" ) ]] || {
        echo "找不到可执行二进制：$binary" >&2
        exit 1
    }

    binary_args=()
    if [[ -n "$binary" ]]; then binary_args=(--binary "$binary"); fi
    profiles=(weston hyprland niri sway labwc)
    hyprland_args=()
    if [[ -n "$hyprland_library_dir" ]]; then
        hyprland_args=(--hyprland-library-dir "$hyprland_library_dir")
    fi
    portal_args=()
    if [[ -n "$portal_backend_root" ]]; then
        portal_args=(--portal-backend-root "$portal_backend_root")
    fi
    ran=0
    for profile in "${profiles[@]}"; do
        if ! command_available "$profile"; then
            printf 'SKIP compositor=%s reason=executable-unavailable\n' "$profile"
            continue
        fi
        ran=$((ran + 1))
        printf '\n===== isolated compositor %s =====\n' "$profile"
        set +e
        "$0" --compositor "$profile" --scenario "$scenario" \
            "${binary_args[@]}" --width "$width" --height "$height" \
            --benchmark-provider "$benchmark_provider" --benchmark-frames "$benchmark_frames" \
            --benchmark-interval-ms "$benchmark_interval_ms" --benchmark-timeout-ms "$benchmark_timeout_ms" \
            --benchmark-hard-timeout-ms "$benchmark_hard_timeout_ms" \
            "${hyprland_args[@]}" \
            "${portal_args[@]}" \
            "$([[ "$mock_desktop_bus" == 1 ]] && printf '%s' --mock-desktop-bus || printf '%s' --no-mock-desktop-bus)"
        status=$?
        set -e
        if [[ "$status" == 77 ]]; then
            printf 'BLOCKED compositor=%s reason=isolated-backend-unavailable\n' "$profile"
            continue
        fi
        [[ "$status" == 0 ]] || exit "$status"
    done
    if [[ "$ran" == 0 ]]; then
        echo '没有可用的隔离合成器可执行文件' >&2
        exit 1
    fi
    exit 0
fi

work="$(mktemp -d /tmp/opencode/nuxshot-isolated-${compositor}.XXXXXX)"
# Hyprland appends a commit and timestamp to its IPC socket path. Keep the
# private runtime directory short enough for AF_UNIX's 108-byte path limit.
runtime="$(mktemp -d /tmp/nuxshot-rt.XXXXXX)"
host_home="${HOME:-}"
host_path="$PATH"
host_runtime="${XDG_RUNTIME_DIR:-}"
host_config_home="${XDG_CONFIG_HOME:-}"
mkdir -p "$runtime" "$work/home" "$work/config" "$work/data" "$work/cache" "$work/state"
chmod 700 "$runtime" "$work/home"

started_pids=()
mock_bus_pid=""
child_compositor_pid=""
stop_process() {
    local pid="$1"
    # All jobs are created by setsid. A group can outlive its leader.
    kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
    for _ in {1..50}; do
        kill -0 -- "-$pid" 2>/dev/null || break
        sleep 0.05
    done
    kill -KILL -- "-$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    for _ in {1..20}; do
        kill -0 -- "-$pid" 2>/dev/null || return 0
        sleep 0.05
    done
    echo "未能回收隔离进程组 $pid" >&2
    return 1
}

cleanup() {
    local pid failed=0
    for ((pid=${#started_pids[@]} - 1; pid >= 0; pid--)); do
        stop_process "${started_pids[$pid]}" || failed=1
    done
    remove_tree "$work"
    remove_tree "$runtime"
    if ((failed)); then exit 1; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

export HOME="$work/home"
export XDG_CONFIG_HOME="$work/config"
export XDG_DATA_HOME="$work/data"
export XDG_CACHE_HOME="$work/cache"
export XDG_STATE_HOME="$work/state"
export XDG_RUNTIME_DIR="$runtime"
export XDG_SESSION_TYPE=wayland
export XDG_SESSION_DESKTOP="$compositor"
export XDG_CURRENT_DESKTOP="$compositor"
export NUXSHOT_ISOLATED_COMPOSITOR="$compositor"
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET HYPRLAND_INSTANCE_SIGNATURE NIRI_SOCKET SWAYSOCK I3SOCK
unset DBUS_STARTER_ADDRESS DBUS_STARTER_BUS_TYPE PIPEWIRE_SERVER PIPEWIRE_CORE PIPEWIRE_CONFIG_DIR
export DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
export PIPEWIRE_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=pipewire-0
export PULSE_SERVER="unix:$runtime/pulse/native" XDG_CONFIG_DIRS=/etc/xdg
export XDG_DATA_DIRS=/usr/local/share:/usr/share
export LIBSEAT_BACKEND=seatd SEATD_SOCK="$runtime/no-seat"
export NUXSHOT_ISOLATED_BUS=1
ulimit -c 0
export HYPRLAND_NO_SD_NOTIFY=1
export HYPRLAND_NO_SD_VARS=1
export HYPRLAND_NO_SD_TARGET=1
export GDK_BACKEND=wayland

start_mock_desktop_bus() {
    local log="$work/mock-desktop-bus.jsonl"
    local output_dir="$work/mock-output"
    mkdir -p "$output_dir"
    start_process mock-desktop-bus \
        env NUXSHOT_MOCK_LOG="$log" \
        NUXSHOT_MOCK_OUTPUT_DIR="$output_dir" \
        python3 "$root/scripts/mock-desktop-bus.py"
    mock_bus_pid="$LAST_PID"
    for _ in {1..100}; do
        if grep -q '"event": "ready"' "$work/mock-desktop-bus.log" 2>/dev/null; then
            export NUXSHOT_MOCK_LOG="$log"
            export NUXSHOT_MOCK_OUTPUT_DIR="$output_dir"
            printf 'isolated desktop bus=mock log=%s\n' "$log"
            return 0
        fi
        if ! kill -0 "$mock_bus_pid" 2>/dev/null; then
            echo 'D-Bus mock 进程已退出' >&2
            tail -120 "$work/mock-desktop-bus.log" >&2 || true
            return 1
        fi
        sleep 0.05
    done
    echo '等待 D-Bus mock 就绪超时' >&2
    return 1
}

start_real_portal_backend() {
    [[ "$mock_desktop_bus" == 0 ]] || {
        echo '真实 Portal backend 不能和 desktop-bus mock 同时启用' >&2
        return 2
    }
    [[ -n "$portal_backend_root" && -d "$portal_backend_root" ]] || {
        echo "真实 Portal backend 根目录不存在：$portal_backend_root" >&2
        return 77
    }
    local backend="$portal_backend_root/usr/lib/xdg-desktop-portal-wlr"
    [[ -x "$backend" ]] || {
        echo "缺少 xdg-desktop-portal-wlr：$backend" >&2
        return 77
    }
    export XDG_DATA_DIRS="$portal_backend_root/usr/share:/usr/local/share:/usr/share"
    mkdir -p "$work/config/xdg-desktop-portal-wlr" "$work/config/xdg-desktop-portal"
    cat > "$work/config/xdg-desktop-portal-wlr/config" <<'CONF'
[screencast]
chooser_type=none
max_fps=30
force_mod_linear=1
CONF
    cat > "$work/config/xdg-desktop-portal/${compositor}-portals.conf" <<'CONF'
[preferred]
default=wlr
CONF
    start_process pipewire \
        env PIPEWIRE_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=pipewire-0 pipewire
    local pipewire_pid="$LAST_PID"
    for _ in {1..100}; do
        [[ -S "$runtime/pipewire-0" ]] && break
        if ! kill -0 "$pipewire_pid" 2>/dev/null; then
            echo '私有 PipeWire 进程已退出' >&2
            tail -120 "$work/pipewire.log" >&2 || true
            return 77
        fi
        sleep 0.05
    done
    [[ -S "$runtime/pipewire-0" ]] || {
        echo '等待私有 PipeWire socket 超时' >&2
        tail -120 "$work/pipewire.log" >&2 || true
        return 77
    }
    start_process portal-wlr \
        env PIPEWIRE_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=pipewire-0 \
        "$backend" -l DEBUG
    local wlr_pid="$LAST_PID"
    sleep 0.2
    if ! kill -0 "$wlr_pid" 2>/dev/null; then
        echo 'xdg-desktop-portal-wlr 进程已退出' >&2
        tail -160 "$work/portal-wlr.log" >&2 || true
        return 77
    fi
    start_process portal \
        env PIPEWIRE_RUNTIME_DIR="$runtime" PIPEWIRE_REMOTE=pipewire-0 \
        /usr/lib/xdg-desktop-portal -v
    local portal_pid="$LAST_PID"
    for _ in {1..100}; do
        if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus NameHasOwner s org.freedesktop.portal.Desktop 2>/dev/null | grep -x 'b true' >/dev/null; then
            printf 'isolated desktop bus=real portal_backend=wlr pipewire=private\n'
            return 0
        fi
        if ! kill -0 "$portal_pid" 2>/dev/null; then
            echo 'xdg-desktop-portal 进程已退出' >&2
            tail -160 "$work/portal.log" >&2 || true
            return 77
        fi
        sleep 0.05
    done
    echo '等待真实 xdg-desktop-portal service 超时' >&2
    tail -160 "$work/portal.log" >&2 || true
    return 77
}

start_process() {
    local name="$1"
    shift
    local log="$work/$name.log"
    setsid --wait "$@" >"$log" 2>&1 &
    LAST_PID=$!
    started_pids+=("$LAST_PID")
}

wait_for_socket() {
    local socket="$1"
    for _ in {1..200}; do
        [[ -S "$runtime/$socket" ]] && return 0
        sleep 0.05
    done
    echo "等待 Wayland socket 超时：$runtime/$socket" >&2
    return 1
}

wait_for_child_socket() {
    local parent="$1"
    local pid="$2"
    local socket
    for _ in {1..240}; do
        if ! kill -0 "$pid" 2>/dev/null; then
            echo "子合成器进程已退出：$compositor" >&2
            if [[ -f "$work/$compositor.log" ]]; then
                printf '%s\n' "--- $compositor log tail ---" >&2
                tail -120 "$work/$compositor.log" >&2 || true
            fi
            while IFS= read -r detail_log; do
                printf '%s\n' "--- $(basename "$detail_log") tail ---" >&2
                tail -120 "$detail_log" >&2 || true
            done < <(find "$runtime" "$work/cache" -type f \
                \( -name 'hyprland.log' -o -name 'hyprlandCrashReport*.txt' \) \
                -print 2>/dev/null | sort)
            return 77
        fi
        # A parent can publish multiple sockets. Check the actual server PID.
        socket="$(python3 - "$runtime" "$pid" "$parent" <<'PYTHON'
from pathlib import Path
import socket, struct, sys
for path in sorted(Path(sys.argv[1]).glob("wayland-*")):
    if path.name == sys.argv[3] or not path.is_socket():
        continue
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(0.2)
        try:
            client.connect(str(path))
            peer = client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
        except OSError:
            continue
        if struct.unpack("3i", peer)[0] == int(sys.argv[2]):
            print(path.name)
            break
PYTHON
)"
        if [[ -n "$socket" ]]; then
            printf '%s\n' "$socket"
            return 0
        fi
        sleep 0.05
    done
    echo '等待子合成器 Wayland socket 超时' >&2
    tail -60 "$work/$compositor.log" >&2
    return 77
}

start_weston() {
    local pid
    start_process weston \
        env -u WAYLAND_DISPLAY -u DISPLAY \
        XDG_RUNTIME_DIR="$runtime" \
        weston --backend=headless-backend.so --renderer=pixman \
            --width="$width" --height="$height" --socket=wayland-0 \
            --no-config --log="$work/weston-runtime.log"
    pid="$LAST_PID"
    wait_for_socket wayland-0
    printf '%s\n' "$pid"
}

write_hyprland_config() {
    mkdir -p "$work/config/hypr"
    cat > "$work/config/hypr/hyprland.conf" <<'CONF'
monitor = , preferred, auto, 1
animations { enabled = false }
decoration { blur { enabled = false } }
input { kb_layout = us }
misc { disable_hyprland_logo = true; disable_splash_rendering = true; enable_swallow = false }
CONF
}

write_niri_config() {
    cat > "$work/config/niri.kdl" <<'CONF'
input {
    keyboard {
        xkb {
            layout "us"
        }
    }
}
layout {
    gaps 0
    default-column-width {
        proportion 0.8
    }
}
prefer-no-csd
CONF
}

start_child_compositor() {
    local parent_display=wayland-0
    local parent_socket=__no_parent__
    local pid
    case "$compositor" in
        hyprland)
            write_hyprland_config
            hyprland_env=()
            if [[ -n "$hyprland_library_dir" ]]; then
                [[ -d "$hyprland_library_dir" ]] || {
                    echo "Hyprland Aquamarine library directory does not exist: $hyprland_library_dir" >&2
                    return 77
                }
                [[ -e "$hyprland_library_dir/libaquamarine.so.15" ]] || {
                    echo "Hyprland Aquamarine library is missing: $hyprland_library_dir/libaquamarine.so.15" >&2
                    return 77
                }
                hyprland_env+=("LD_LIBRARY_PATH=$hyprland_library_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}")
            fi
            if command_available kwin_wayland; then
                start_process parent env QT_QPA_PLATFORM=offscreen kwin_wayland --virtual --no-lockscreen --width "$width" --height "$height" --socket "$parent_display"
                wait_for_socket "$parent_display" || { tail -60 "$work/parent.log" >&2; return 77; }
                parent_socket="$parent_display"
                printf 'Hyprland private parent=kwin-virtual\n' >&2
            else
                start_weston || return 77
                parent_socket="$parent_display"
            fi
            start_process hyprland \
                env -u DISPLAY WAYLAND_DISPLAY="$parent_display" \
                "${hyprland_env[@]}" \
                AQ_BACKENDS=wayland AQ_DRM_DEVICES="$runtime/no-kms" \
                hyprland --config "$work/config/hypr/hyprland.conf"
            pid="$LAST_PID"
            ;;
        niri)
            write_niri_config
            start_process niri \
                env WAYLAND_DISPLAY="$parent_display" \
                niri --config "$work/config/niri.kdl"
            pid="$LAST_PID"
            parent_socket="$parent_display"
            ;;
        sway)
            start_process sway \
                env -u WAYLAND_DISPLAY -u DISPLAY \
                WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 \
                WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
                sway --config /dev/null
            pid="$LAST_PID"
            ;;
        labwc)
            mkdir -p "$work/config/labwc"
            cat > "$work/config/labwc/rc.xml" <<'CONF'
<?xml version="1.0" encoding="UTF-8"?>
<labwc_config>
  <core><decoration><font>Sans 10</font></decoration></core>
</labwc_config>
CONF
            start_process labwc \
                env -u WAYLAND_DISPLAY -u DISPLAY \
                WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 \
                WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
                labwc -C "$work/config/labwc"
            pid="$LAST_PID"
            ;;
        *)
            return 0
            ;;
    esac
    local child_socket
    child_socket="$(wait_for_child_socket "$parent_socket" "$pid")" || return $?
    child_compositor_pid="$pid"
    export WAYLAND_DISPLAY="$child_socket"
    printf '%s\n' "$pid"
}

assert_child_compositor_alive() {
    [[ -n "$child_compositor_pid" ]] || return 0
    local process_state
    process_state="$(ps -o stat= -p "$child_compositor_pid" 2>/dev/null | tr -d ' ' || true)"
    if kill -0 "$child_compositor_pid" 2>/dev/null && [[ -n "$process_state" && "$process_state" != Z* ]]; then
        return 0
    fi
    echo "隔离合成器进程已在取得 socket 后退出：$compositor" >&2
    if [[ -f "$work/$compositor.log" ]]; then
        printf '%s\n' "--- $compositor log tail ---" >&2
        tail -160 "$work/$compositor.log" >&2 || true
    fi
    while IFS= read -r detail_log; do
        printf '%s\n' "--- $(basename "$detail_log") tail ---" >&2
        tail -160 "$detail_log" >&2 || true
    done < <(find "$runtime" "$work/cache" -type f \
        \( -name 'hyprland.log' -o -name 'hyprlandCrashReport*.txt' \) \
        -print 2>/dev/null | sort)
    return 77
}

start_scene() {
    local pid
    if command_available weston-flower; then
        start_process scene env WAYLAND_DISPLAY="$WAYLAND_DISPLAY" weston-flower
    else
        start_process scene env WAYLAND_DISPLAY="$WAYLAND_DISPLAY" weston-simple-shm
    fi
    pid="$LAST_PID"
    sleep 1
}

run_logged() {
    local name="$1"
    shift
    local output="$work/$name.out"
    local error="$work/$name.err"
    if "$@" >"$output" 2>"$error"; then
        cat "$output"
        cat "$error" >&2
        return 0
    else
        local status=$?
        printf '失败命令：%q' "$1" >&2
        printf ' %q' "${@:2}" >&2
        printf '\n--- stdout ---\n' >&2
        cat "$output" >&2 || true
        printf '%s\n' '--- stderr ---' >&2
        cat "$error" >&2 || true
        return "$status"
    fi
}

validate_png() {
    local path="$1"
    [[ -s "$path" ]] || { echo "截图文件为空：$path" >&2; return 1; }
    PNG_PATH="$path" python3 - <<'PY'
import os
import struct
from pathlib import Path

path = Path(os.environ["PNG_PATH"])
data = path.read_bytes()
if data[:8] != b"\x89PNG\r\n\x1a\n":
    raise SystemExit("不是 PNG 文件")
width, height = struct.unpack(">II", data[16:24])
if width <= 0 or height <= 0:
    raise SystemExit("截图尺寸无效")
print(f"png={path} size={width}x{height}")
PY
}

# Only activate services after isolating their environment.
start_process session-bus dbus-daemon --session --nofork --nopidfile --address="$DBUS_SESSION_BUS_ADDRESS"
wait_for_socket bus
case "$compositor" in
    weston)
        start_weston >/dev/null
        export WAYLAND_DISPLAY=wayland-0
        ;;
    niri)
        start_weston >/dev/null
        start_child_compositor >/dev/null || exit $?
        ;;
    *)
        start_child_compositor >/dev/null || exit $?
        ;;
esac

assert_child_compositor_alive || exit $?

if [[ "$mock_desktop_bus" == 1 ]]; then
    start_mock_desktop_bus
fi
if [[ -n "$portal_backend_root" ]]; then
    start_real_portal_backend || exit $?
fi

printf 'isolated compositor=%s wayland_display=%s runtime=%s\n' \
    "$compositor" "$WAYLAND_DISPLAY" "$XDG_RUNTIME_DIR"
if [[ "$compositor" == hyprland ]]; then
    printf 'hyprland_version=%s aquamarine_library_dir=%s\n' \
        "$(hyprland --version 2>/dev/null | head -n1 || true)" \
        "${hyprland_library_dir:-system}"
fi

if [[ "$scenario" == protocols || "$scenario" == all ]]; then
    run_logged protocols timeout 15 wayland-info || { assert_child_compositor_alive || exit $?; exit 1; }
    assert_child_compositor_alive || exit $?
fi

start_scene >/dev/null
assert_child_compositor_alive || exit $?

if [[ "$scenario" == diagnose || "$scenario" == all ]]; then
    [[ -n "$binary" ]] || {
        build_dir="$work/cargo-target"
        HOME="$host_home" PATH="$host_path" XDG_RUNTIME_DIR="$host_runtime" \
            XDG_CONFIG_HOME="$host_config_home" \
            CARGO_TARGET_DIR="$build_dir" bash "$root/scripts/cargo.sh" build --locked --quiet
        binary="$build_dir/debug/nuxshot"
    }
    [[ "$binary" != /* ]] && binary="$root/$binary"
    [[ -x "$binary" ]] || { echo "找不到可执行二进制：$binary" >&2; exit 1; }
    run_logged diagnose "$binary" diagnose
fi

if [[ "$scenario" == screencast || "$scenario" == all ]]; then
    [[ -n "$binary" ]] || {
        build_dir="$work/cargo-target"
        HOME="$host_home" PATH="$host_path" XDG_RUNTIME_DIR="$host_runtime" \
            XDG_CONFIG_HOME="$host_config_home" \
            CARGO_TARGET_DIR="$build_dir" bash "$root/scripts/cargo.sh" build --locked --quiet
        binary="$build_dir/debug/nuxshot"
    }
    [[ "$binary" != /* ]] && binary="$root/$binary"
    [[ -x "$binary" ]] || { echo "找不到可执行二进制：$binary" >&2; exit 1; }
    run_logged screencast "$binary" screencast-probe
fi

if [[ "$scenario" == benchmark || "$scenario" == all ]]; then
    if [[ "$benchmark_provider" != grim ]]; then
        [[ -n "$binary" ]] || {
            build_dir="$work/cargo-target"
            HOME="$host_home" PATH="$host_path" XDG_RUNTIME_DIR="$host_runtime" \
                XDG_CONFIG_HOME="$host_config_home" \
                CARGO_TARGET_DIR="$build_dir" bash "$root/scripts/cargo.sh" build --locked --quiet
            binary="$build_dir/debug/nuxshot"
        }
        [[ "$binary" != /* ]] && binary="$root/$binary"
        [[ -x "$binary" ]] || { echo "找不到可执行二进制：$binary" >&2; exit 1; }
    fi
    if [[ "$benchmark_provider" == pipewire && -z "$portal_backend_root" ]]; then
        printf 'BLOCKED compositor=%s reason=private-pipewire-backend-required\n' "$compositor"
        [[ "$scenario" == all ]] || exit 77
    else
    case "$benchmark_provider" in
        pipewire)
            run_logged benchmark timeout --signal=TERM --kill-after=5s \
                "$benchmark_hard_timeout_seconds" "$binary" screencast-benchmark \
                "$benchmark_frames" "$benchmark_timeout_ms" || {
                status=$?
                if [[ "$status" == 124 ]]; then
                    printf 'BLOCKED compositor=%s reason=benchmark-hard-timeout timeout_ms=%s\n' \
                        "$compositor" "$benchmark_hard_timeout_ms"
                    exit 77
                fi
                exit "$status"
            }
            ;;
        grim|nuxshot)
            BENCHMARK_PROVIDER="$benchmark_provider" \
            BENCHMARK_FRAMES="$benchmark_frames" \
            BENCHMARK_INTERVAL_MS="$benchmark_interval_ms" \
            BENCHMARK_TIMEOUT_MS="$benchmark_timeout_ms" \
            BENCHMARK_BINARY="$binary" BENCHMARK_WORK="$work" \
                python3 - <<'PY'
import json
import os
import pathlib
import subprocess
import sys
import time

provider = os.environ["BENCHMARK_PROVIDER"]
frames = int(os.environ["BENCHMARK_FRAMES"])
interval_ms = int(os.environ["BENCHMARK_INTERVAL_MS"])
timeout_ms = int(os.environ["BENCHMARK_TIMEOUT_MS"])
binary = os.environ["BENCHMARK_BINARY"]
work = pathlib.Path(os.environ["BENCHMARK_WORK"])
samples = []
peak_rss_kib = 0
bytes_read = 0

for index in range(frames):
    destination = work / f"benchmark-{index:04d}.png"
    command = ["grim", "-t", "png", str(destination)] if provider == "grim" else [binary, "full", str(destination)]
    started = time.monotonic()
    process = subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    )
    deadline = started + timeout_ms / 1000.0
    while process.poll() is None and time.monotonic() < deadline:
        status_path = pathlib.Path(f"/proc/{process.pid}/status")
        try:
            for line in status_path.read_text().splitlines():
                if line.startswith("VmRSS:"):
                    peak_rss_kib = max(peak_rss_kib, int(line.split()[1]))
                    break
        except (FileNotFoundError, ValueError):
            pass
        time.sleep(0.005)
    if process.poll() is None:
        import signal
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=0.5)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        print(
            f"{provider} benchmark timed out after {timeout_ms} ms at sample {index}",
            file=sys.stderr,
        )
        raise SystemExit(77)
    stdout, stderr = process.communicate()
    if process.returncode != 0:
        raise SystemExit(
            f"{provider} benchmark failed at sample {index}: "
            f"{stderr.decode(errors='replace').strip()}"
        )
    if provider == "grim":
        stdout = destination.read_bytes() if destination.exists() else b""
        if not stdout.startswith(b"\x89PNG\r\n\x1a\n"):
            raise SystemExit(f"grim returned a non-PNG payload at sample {index}")
        bytes_read += len(stdout)
    samples.append((time.monotonic() - started) * 1000.0)
    if interval_ms and index + 1 < frames:
        time.sleep(interval_ms / 1000.0)

samples.sort()
percentile = lambda fraction: samples[round((len(samples) - 1) * fraction)]
print(json.dumps({
    "provider": provider,
    "frames_requested": frames,
    "samples": len(samples),
    "average_ms": sum(samples) / len(samples),
    "p50_ms": percentile(0.50),
    "p95_ms": percentile(0.95),
    "peak_rss_kib": peak_rss_kib,
    "compressed_bytes": bytes_read if provider == "grim" else None,
}, ensure_ascii=False))
PY
            ;;
    esac
    fi
fi

if [[ "$scenario" == capture || "$scenario" == all ]]; then
    protocol_output="$work/protocols-for-capture.out"
    wayland-info >"$protocol_output" 2>&1
    if ! grep -Eq "zwlr_screencopy_manager_v1|ext_image_copy_capture_manager_v1" "$protocol_output"; then
        printf 'SKIP compositor=%s reason=no-standard-screencopy-protocol\n' "$compositor"
        printf 'PASS isolated compositor=%s scenario=%s\n' "$compositor" "$scenario"
        exit 0
    fi
    [[ -n "$binary" ]] || {
        build_dir="$work/cargo-target"
        HOME="$host_home" PATH="$host_path" XDG_RUNTIME_DIR="$host_runtime" \
            XDG_CONFIG_HOME="$host_config_home" \
            CARGO_TARGET_DIR="$build_dir" bash "$root/scripts/cargo.sh" build --locked --quiet
        binary="$build_dir/debug/nuxshot"
    }
    [[ "$binary" != /* ]] && binary="$root/$binary"
    [[ -x "$binary" ]] || { echo "找不到可执行二进制：$binary" >&2; exit 1; }
    NUXSHOT_PROFILE_CAPTURE=1 run_logged capture "$binary" full "$work/nuxshot-full.png"
    validate_png "$work/nuxshot-full.png"
    run_logged grim grim -t png "$work/grim.png"
    validate_png "$work/grim.png"
    python3 - "$work/nuxshot-full.png" "$work/grim.png" <<'PYTHON'
import sys
def dimensions(path):
    with open(path, "rb") as f:
        return f.read(24)[16:]
if dimensions(sys.argv[1]) != dimensions(sys.argv[2]):
    raise SystemExit("NuxShot and grim dimensions differ")
PYTHON
fi

printf 'PASS isolated compositor=%s scenario=%s\n' "$compositor" "$scenario"
