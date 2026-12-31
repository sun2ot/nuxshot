#!/usr/bin/env bash
# Run Cargo with the local desktop runtime libraries when GTK development
# metadata is unavailable. The fallback is Linux-only and target-aware.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -f "$HOME/tools/env.sh" ]]; then
    # shellcheck disable=SC1090
    source "$HOME/tools/env.sh"
fi

source scripts/target-info.sh
target="${NUXSHOT_TARGET:-$(nuxshot_host_target)}"
target_arg="$(nuxshot_target_from_args "$@" || true)"
if [[ -n "$target_arg" ]]; then
    target="$target_arg"
fi

if [[ "$(nuxshot_target_os "$target")" == linux ]] \
    && [[ "$(uname -s)" == Linux ]] \
    && { ! command -v pkg-config >/dev/null 2>&1 || ! pkg-config --exists gtk4 pangocairo; }; then
    links="${CARGO_TARGET_DIR:-$PWD/target}/system-libs"
    mkdir -p "$links"
    multiarch="$(nuxshot_deb_multiarch "$target" || true)"
    libdir=""
    for candidate in \
        "${NUXSHOT_LIBRARY_DIR:-}" \
        "${multiarch:+/usr/lib/$multiarch}" \
        "/usr/lib"; do
        if [[ -n "$candidate" && -d "$candidate" ]]; then
            libdir="$candidate"
            break
        fi
    done
    if [[ -z "$libdir" ]]; then
        echo "无法为 $target 找到 GTK 运行库目录" >&2
        exit 1
    fi
    bind_library() {
        local key="$1" lib="$2" soname="$3"
        local path="$libdir/lib$lib.so.$soname"
        if [[ ! -f "$path" ]]; then
            echo "缺少 $path。请安装 GTK4、Pango、Cairo 和 Graphene 开发包，或设置 NUXSHOT_LIBRARY_DIR。" >&2
            exit 1
        fi
        ln -sfn "$path" "$links/lib$lib.so"
        export "SYSTEM_DEPS_${key}_NO_PKG_CONFIG=1"
        export "SYSTEM_DEPS_${key}_LIB=$lib"
        export "SYSTEM_DEPS_${key}_SEARCH_NATIVE=$links"
    }
    bind_library GLIB_2_0 glib-2.0 0
    bind_library GOBJECT_2_0 gobject-2.0 0
    bind_library GIO_2_0 gio-2.0 0
    bind_library CAIRO cairo 2
    bind_library CAIRO_GOBJECT cairo-gobject 2
    bind_library GDK_PIXBUF_2_0 gdk_pixbuf-2.0 0
    bind_library GRAPHENE_GOBJECT_1_0 graphene-1.0 0
    bind_library PANGO pango-1.0 0
    bind_library PANGOCAIRO pangocairo-1.0 0
    bind_library GTK4 gtk-4 1
    bind_library HARFBUZZ harfbuzz 0
    bind_library FONTCONFIG fontconfig 1
    bind_library PANGOFT2 pangoft2-1.0 0
fi
exec cargo "$@"
