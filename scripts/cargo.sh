#!/usr/bin/env bash
# Build with the desktop's runtime libraries on a machine without GTK headers.
set -eo pipefail
cd "$(dirname "$0")/.."
if [[ -f "$HOME/tools/env.sh" ]]; then
    source "$HOME/tools/env.sh"
fi
set -u
if ! command -v pkg-config >/dev/null || ! pkg-config --exists gtk4 pangocairo; then
    links="$PWD/target/system-libs"
    mkdir -p "$links"
    bind_library() {
        local key="$1" lib="$2" soname="$3"
        local path="/usr/lib/x86_64-linux-gnu/lib$lib.so.$soname"
        if [[ ! -f "$path" ]]; then
            echo "Missing $path" >&2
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
