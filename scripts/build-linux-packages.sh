#!/usr/bin/env bash
set -euo pipefail
shopt -s inherit_errexit
umask 022
cd "$(dirname "$0")/.."
source scripts/target-info.sh

target="${NUXSHOT_TARGET:-$(nuxshot_host_target)}"
profile="default"
formats="deb,rpm,appimage,arch"
output_dir="$PWD/dist"
binary=""
third_party_input=""
arch_package_mode="auto"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --target) target="$2"; shift 2 ;;
        --profile) profile="$2"; shift 2 ;;
        --format) formats="$2"; shift 2 ;;
        --output-dir) output_dir="$2"; shift 2 ;;
        --binary) binary="$2"; shift 2 ;;
        --third-party) third_party_input="$2"; shift 2 ;;
        --arch-package-mode) arch_package_mode="$2"; shift 2 ;;
        -h|--help)
            cat <<'USAGE'
用法：scripts/build-linux-packages.sh [选项]

  --target TRIPLE       目标三元组，默认使用当前 Rust 主机
  --profile PROFILE     default 或 niri
  --format LIST         deb,rpm,appimage,arch 或 all
  --output-dir DIR      制品目录，默认 dist
  --binary PATH         使用已编译二进制，跳过 Rust 构建
  --third-party PATH    使用已生成的第三方许可证清单
  --arch-package-mode M Arch 使用 auto、makepkg 或 portable，默认 auto
USAGE
            exit 0
            ;;
        *) echo "未知参数：$1" >&2; exit 2 ;;
    esac
done

if [[ "$(nuxshot_target_os "$target")" != linux ]]; then
    echo "Linux 打包脚本收到非 Linux 目标：$target" >&2
    exit 2
fi
case "$profile" in
    default|niri) ;;
    *) echo "profile 必须是 default 或 niri" >&2; exit 2 ;;
esac
case "$arch_package_mode" in
    auto|makepkg|portable) ;;
    *) echo "arch-package-mode 必须是 auto、makepkg 或 portable" >&2; exit 2 ;;
esac
[[ "$formats" == all ]] && formats="deb,rpm,appimage,arch"

version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)"
deb_arch="$(nuxshot_deb_arch "$target")"
rpm_arch="$(nuxshot_rpm_arch "$target")"
archlinux_arch="$(nuxshot_archlinux_arch "$target")"
package_arch="$(nuxshot_arch "$target")"
mkdir -p "$output_dir"
output_dir="$(cd "$output_dir" && pwd)"

if [[ -z "$binary" ]]; then
    export NUXSHOT_TARGET="$target"
    bash scripts/cargo.sh build --release --locked --target "$target"
    binary="${CARGO_TARGET_DIR:-$PWD/target}/$target/release/nuxshot"
elif [[ "$binary" != /* ]]; then
    binary="$PWD/$binary"
fi
if [[ ! -x "$binary" ]]; then
    echo "找不到可执行二进制：$binary" >&2
    exit 1
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/nuxshot-linux-package.XXXXXXXX")"
cleanup() { rm -rf -- "$work"; }
trap cleanup EXIT

if [[ -n "$third_party_input" ]]; then
    [[ "$third_party_input" == /* ]] || third_party_input="$PWD/$third_party_input"
    [[ -f "$third_party_input" ]] || { echo "找不到第三方许可证清单：$third_party_input" >&2; exit 1; }
    third_party="$third_party_input"
else
    third_party="$work/THIRD-PARTY-LICENSES.txt"
    bash scripts/cargo.sh metadata --offline --locked --format-version 1 \
        --filter-platform "$target" | python3 scripts/licenses.py > "$third_party"
fi

desktop_file_validate() {
    command -v desktop-file-validate >/dev/null 2>&1 || return 0
    desktop-file-validate packaging/nuxshot.desktop
}

install_common_tree() {
    local root="$1"
    install -Dm755 "$binary" "$root/usr/bin/nuxshot"
    install -Dm644 packaging/nuxshot.desktop "$root/usr/share/applications/nuxshot.desktop"
    install -Dm644 assets/icons/nuxshot.svg \
        "$root/usr/share/icons/hicolor/scalable/apps/nuxshot.svg"
    install -Dm644 assets/icons/nuxshot-tray-dark.svg \
        "$root/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg"
    install -Dm644 assets/icons/nuxshot-tray-light.svg \
        "$root/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-light.svg"
    ln -s nuxshot.svg \
        "$root/usr/share/icons/hicolor/scalable/apps/io.github.sun2ot.nuxshot.svg"
    install -Dm644 LICENSE "$root/usr/share/doc/nuxshot/LICENSE"
    install -Dm644 "$third_party" \
        "$root/usr/share/doc/nuxshot/THIRD-PARTY-LICENSES.txt"
}

build_deb() {
    command -v dpkg-deb >/dev/null 2>&1 || {
        echo 'deb 打包需要 dpkg-deb' >&2
        return 1
    }
    local deb_work="$work/deb"
    local stage="$deb_work/debian/nuxshot"
    mkdir -p "$deb_work/debian"
    install_common_tree "$stage"
    install -d "$stage/usr/share/kglobalaccel"
    ln -s ../applications/nuxshot.desktop "$stage/usr/share/kglobalaccel/nuxshot.desktop"
    local extra_deps=''
    [[ "$profile" == niri ]] && extra_deps=', grim, xdg-desktop-portal, xdg-desktop-portal-gnome'
    local deps=''
    if command -v dpkg-shlibdeps >/dev/null 2>&1; then
        cat > "$deb_work/debian/control" <<CONTROL
Source: nuxshot

Package: nuxshot
Architecture: $deb_arch
CONTROL
        echo 'libgtk4-layer-shell 0 libgtk4-layer-shell0' > "$deb_work/debian/shlibs.local"
        deps="$(cd "$deb_work" && dpkg-shlibdeps -O debian/nuxshot/usr/bin/nuxshot 2>/dev/null \
            | sed -n 's/^shlibs:Depends=//p' || true)"
    fi
    [[ -n "$deps" ]] || deps='libgtk-4-1, libgtk4-layer-shell0, libglib2.0-0, libcairo2, libpipewire-0.3-0'
    local size
    size="$(du -sk "$stage/usr" | cut -f1)"
    mkdir -p "$stage/DEBIAN"
    cat > "$stage/DEBIAN/control" <<CONTROL
Package: nuxshot
Version: $version
Architecture: $deb_arch
Section: graphics
Priority: optional
Maintainer: sun2ot <84566015+sun2ot@users.noreply.github.com>
Installed-Size: $size
Depends: $deps, wl-clipboard, xclip, libnotify-bin, xdg-utils, librsvg2-common$extra_deps
Recommends: tesseract-ocr, tesseract-ocr-eng, tesseract-ocr-chi-sim, fonts-noto-cjk
Description: Rust and Native Shell screenshot tool
 Select, annotate, copy and pin screenshots on Linux desktops.
 Supports Wayland protocol and X11 capture, manual scrolling, offline OCR and barcodes.
CONTROL
    local output="$output_dir/NuxShot-$version-linux-$package_arch.deb"
    dpkg-deb --root-owner-group -Zxz -z6 --build "$stage" "$output" >/dev/null
    printf '%s\n' "$output"
}

build_rpm() {
    command -v rpmbuild >/dev/null 2>&1 || {
        echo 'rpm 打包需要 rpmbuild' >&2
        return 1
    }
    local rpm_top="$work/rpm"
    mkdir -p "$rpm_top"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
    install -Dm755 "$binary" "$rpm_top/SOURCES/nuxshot"
    install -Dm644 LICENSE "$rpm_top/SOURCES/LICENSE"
    install -Dm644 "$third_party" "$rpm_top/SOURCES/THIRD-PARTY-LICENSES.txt"
    install -Dm644 packaging/nuxshot.desktop "$rpm_top/SOURCES/nuxshot.desktop"
    install -Dm644 assets/icons/nuxshot.svg "$rpm_top/SOURCES/nuxshot.svg"
    install -Dm644 assets/icons/nuxshot-tray-dark.svg "$rpm_top/SOURCES/nuxshot-tray-dark.svg"
    install -Dm644 assets/icons/nuxshot-tray-light.svg "$rpm_top/SOURCES/nuxshot-tray-light.svg"
    local requires='gtk4 gtk4-layer-shell pipewire-libs glib2 cairo wl-clipboard xclip libnotify xdg-utils librsvg2'
    [[ "$profile" == niri ]] && requires="$requires grim xdg-desktop-portal xdg-desktop-portal-gnome"
    cat > "$rpm_top/SPECS/nuxshot.spec" <<SPEC
Name: nuxshot
Version: $version
Release: 1%{?dist}
Summary: Screenshot, annotation and pinning tool
License: LicenseRef-MITNC-1.1
BuildArch: $rpm_arch
Requires: $requires

%description
Rust and Native Shell screenshot tool for Linux desktops.

%install
install -Dpm0755 %{_sourcedir}/nuxshot %{buildroot}%{_bindir}/nuxshot
install -Dpm0644 %{_sourcedir}/nuxshot.desktop %{buildroot}%{_datadir}/applications/nuxshot.desktop
install -Dpm0644 %{_sourcedir}/nuxshot.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/nuxshot.svg
install -Dpm0644 %{_sourcedir}/nuxshot-tray-dark.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg
install -Dpm0644 %{_sourcedir}/nuxshot-tray-light.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/nuxshot-tray-light.svg
install -Dpm0644 %{_sourcedir}/LICENSE %{buildroot}%{_datadir}/doc/nuxshot/LICENSE
install -Dpm0644 %{_sourcedir}/THIRD-PARTY-LICENSES.txt %{buildroot}%{_datadir}/doc/nuxshot/THIRD-PARTY-LICENSES.txt

%files
%license %{_datadir}/doc/nuxshot/LICENSE
%doc %{_datadir}/doc/nuxshot/THIRD-PARTY-LICENSES.txt
%{_bindir}/nuxshot
%{_datadir}/applications/nuxshot.desktop
%{_datadir}/icons/hicolor/scalable/apps/nuxshot.svg
%{_datadir}/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg
%{_datadir}/icons/hicolor/scalable/apps/nuxshot-tray-light.svg

%changelog
* Thu Jan 01 2026 NuxShot Maintainers - $version-1
- Automated multi-architecture package
SPEC
    rpmbuild --define "_topdir $rpm_top" --target "$rpm_arch" -bb "$rpm_top/SPECS/nuxshot.spec" >/dev/null
    local built
    built="$(find "$rpm_top/RPMS" -type f -name '*.rpm' -print -quit)"
    [[ -s "$built" ]] || { echo 'rpmbuild 未生成 rpm' >&2; return 1; }
    local output="$output_dir/NuxShot-$version-linux-$package_arch.rpm"
    mv "$built" "$output"
    printf '%s\n' "$output"
}

build_appimage() {
    local appdir="$work/appimage/AppDir"
    mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" \
        "$appdir/usr/share/icons/hicolor/scalable/apps" "$appdir/usr/share/doc/nuxshot"
    install -Dm755 "$binary" "$appdir/usr/bin/nuxshot"
    install -Dm644 assets/icons/nuxshot.svg \
        "$appdir/usr/share/icons/hicolor/scalable/apps/nuxshot.svg"
    install -Dm644 LICENSE "$appdir/usr/share/doc/nuxshot/LICENSE"
    install -Dm644 "$third_party" "$appdir/usr/share/doc/nuxshot/THIRD-PARTY-LICENSES.txt"
    sed -e 's#^Exec=.*#Exec=nuxshot#' -e 's#^TryExec=.*#TryExec=nuxshot#' \
        packaging/nuxshot.desktop > "$appdir/usr/share/applications/nuxshot.desktop"
    ln -s usr/share/icons/hicolor/scalable/apps/nuxshot.svg "$appdir/nuxshot.svg"
    cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
exec "$APPDIR/usr/bin/nuxshot" "$@"
APPRUN
    chmod +x "$appdir/AppRun"
    local output="$output_dir/NuxShot-$version-linux-$package_arch.AppImage"
    if command -v linuxdeploy >/dev/null 2>&1; then
        deploy_args=()
        if command -v linuxdeploy-plugin-gtk.sh >/dev/null 2>&1; then
            deploy_args+=(--plugin gtk)
        fi
        linuxdeploy --appdir "$appdir" \
            --desktop-file "$appdir/usr/share/applications/nuxshot.desktop" \
            --icon-file "$appdir/usr/share/icons/hicolor/scalable/apps/nuxshot.svg" \
            "${deploy_args[@]}" >/dev/null
        (cd "$work" && APPIMAGE_EXTRACT_AND_RUN=1 linuxdeploy --appdir "$appdir" --output appimage >/dev/null)
        local generated
        generated="$(find "$work" -maxdepth 1 -type f -name '*.AppImage' -print -quit)"
        [[ -n "$generated" ]] || { echo 'linuxdeploy 未生成 AppImage' >&2; return 1; }
        mv "$generated" "$output"
    elif command -v appimagetool >/dev/null 2>&1; then
        APPIMAGE_EXTRACT_AND_RUN=1 appimagetool "$appdir" "$output" >/dev/null
    else
        echo 'AppImage 打包需要 linuxdeploy 或 appimagetool' >&2
        return 1
    fi
    printf '%s\n' "$output"
}

build_arch() {
    local arch_dir="$work/arch"
    mkdir -p "$arch_dir"
    install -Dm755 "$binary" "$arch_dir/nuxshot"
    install -Dm644 LICENSE "$arch_dir/LICENSE"
    install -Dm644 "$third_party" "$arch_dir/THIRD-PARTY-LICENSES.txt"
    install -Dm644 packaging/nuxshot.desktop "$arch_dir/nuxshot.desktop"
    install -Dm644 assets/icons/nuxshot.svg "$arch_dir/nuxshot.svg"
    install -Dm644 assets/icons/nuxshot-tray-dark.svg "$arch_dir/nuxshot-tray-dark.svg"
    install -Dm644 assets/icons/nuxshot-tray-light.svg "$arch_dir/nuxshot-tray-light.svg"
    local depends="'gtk4' 'gtk4-layer-shell' 'libpipewire' 'wl-clipboard' 'xclip' 'libnotify' 'xdg-utils' 'librsvg'"
    [[ "$profile" == niri ]] && depends="$depends 'grim' 'xdg-desktop-portal' 'xdg-desktop-portal-gnome'"
    cat > "$arch_dir/PKGBUILD" <<PKGBUILD
pkgname=nuxshot
pkgver=$version
pkgrel=1
pkgdesc='Screenshot, annotation and pinning tool'
arch=('$archlinux_arch')
license=('LicenseRef-MITNC-1.1')
options=('!debug' '!strip')
depends=($depends)
source=('nuxshot' 'LICENSE' 'THIRD-PARTY-LICENSES.txt' 'nuxshot.desktop' 'nuxshot.svg' 'nuxshot-tray-dark.svg' 'nuxshot-tray-light.svg')
sha256sums=('SKIP' 'SKIP' 'SKIP' 'SKIP' 'SKIP' 'SKIP' 'SKIP')

package() {
    install -Dm755 "\$srcdir/nuxshot" "\$pkgdir/usr/bin/nuxshot"
    install -Dm644 "\$srcdir/nuxshot.desktop" "\$pkgdir/usr/share/applications/nuxshot.desktop"
    install -Dm644 "\$srcdir/nuxshot.svg" "\$pkgdir/usr/share/icons/hicolor/scalable/apps/nuxshot.svg"
    install -Dm644 "\$srcdir/nuxshot-tray-dark.svg" "\$pkgdir/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg"
    install -Dm644 "\$srcdir/nuxshot-tray-light.svg" "\$pkgdir/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-light.svg"
    install -Dm644 "\$srcdir/LICENSE" "\$pkgdir/usr/share/licenses/nuxshot/LICENSE"
    install -Dm644 "\$srcdir/THIRD-PARTY-LICENSES.txt" "\$pkgdir/usr/share/doc/nuxshot/THIRD-PARTY-LICENSES.txt"
}
PKGBUILD
    local output="$output_dir/NuxShot-$version-linux-$package_arch.pkg.tar.zst"
    local use_makepkg=0
    case "$arch_package_mode" in
        makepkg) use_makepkg=1 ;;
        auto) command -v makepkg >/dev/null 2>&1 && use_makepkg=1 || true ;;
    esac
    if (( use_makepkg )); then
        (cd "$arch_dir" && PKGDEST="$arch_dir" PKGEXT=.pkg.tar.zst makepkg --nodeps --force --clean --noconfirm >/dev/null)
        local built="$arch_dir/nuxshot-$version-1-$archlinux_arch.pkg.tar.zst"
        [[ -s "$built" ]] || { echo 'makepkg 未生成 Arch 包' >&2; return 1; }
        mv "$built" "$output"
    else
        build_arch_portable "$arch_dir" "$output"
    fi
    printf '%s\n' "$output"
}

build_arch_portable() {
    local arch_dir="$1"
    local output="$2"
    command -v zstd >/dev/null 2>&1 || {
        echo 'portable Arch 打包需要 zstd' >&2
        return 1
    }
    command -v tar >/dev/null 2>&1 || {
        echo 'portable Arch 打包需要 tar' >&2
        return 1
    }
    local portable_dir="$work/arch-portable"
    local package_root="$portable_dir/root"
    local archive_root="$portable_dir/archive"
    local metadata="$portable_dir/metadata"
    rm -rf "$portable_dir"
    mkdir -p "$package_root" "$archive_root" "$metadata"
    install -Dm755 "$binary" "$package_root/usr/bin/nuxshot"
    install -Dm644 "$arch_dir/nuxshot.desktop" \
        "$package_root/usr/share/applications/nuxshot.desktop"
    install -Dm644 "$arch_dir/nuxshot.svg" \
        "$package_root/usr/share/icons/hicolor/scalable/apps/nuxshot.svg"
    install -Dm644 "$arch_dir/nuxshot-tray-dark.svg" \
        "$package_root/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg"
    install -Dm644 "$arch_dir/nuxshot-tray-light.svg" \
        "$package_root/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-light.svg"
    install -Dm644 "$arch_dir/LICENSE" \
        "$package_root/usr/share/licenses/nuxshot/LICENSE"
    install -Dm644 "$arch_dir/THIRD-PARTY-LICENSES.txt" \
        "$package_root/usr/share/doc/nuxshot/THIRD-PARTY-LICENSES.txt"

    local build_date package_size
    build_date="$(date +%s)"
    package_size="$(du -sk "$package_root" | awk '{print $1 * 1024}')"
    cat > "$metadata/.PKGINFO" <<PKGINFO
pkgname = nuxshot
pkgbase = nuxshot
xdata = pkgtype=pkg
pkgver = $version-1
pkgdesc = Screenshot, annotation and pinning tool
url = https://github.com/sun2ot/nuxshot
builddate = $build_date
packager = NuxShot Maintainers
size = $package_size
arch = $archlinux_arch
license = LicenseRef-MITNC-1.1
depend = gtk4
depend = gtk4-layer-shell
depend = libpipewire
depend = wl-clipboard
depend = xclip
depend = libnotify
depend = xdg-utils
depend = librsvg
PKGINFO
    cat > "$metadata/.BUILDINFO" <<BUILDINFO
format = 1
pkgname = nuxshot
pkgbase = nuxshot
pkgver = $version-1
builddate = $build_date
builddir = /build/nuxshot
startdir = /build/nuxshot
BUILDINFO
    cp "$metadata/.PKGINFO" "$archive_root/.PKGINFO"
    cp "$metadata/.BUILDINFO" "$archive_root/.BUILDINFO"
    cp -a "$package_root/." "$archive_root/"
    (cd "$archive_root" && bsdtar --format=mtree -cf - \
        --options '!all,type,mode,size,sha256' . | gzip -n > "$metadata/.MTREE")
    cp "$metadata/.MTREE" "$archive_root/.MTREE"
    (cd "$archive_root" && find . -mindepth 1 -printf '%P\0' | \
        tar --no-recursion --null --files-from=- --format=posix --numeric-owner --owner=0 --group=0 \
        -cf - | zstd -q -T0 -19 -o "$output")
}

desktop_file_validate
IFS=',' read -r -a requested_formats <<< "$formats"
artifacts=()
for format in "${requested_formats[@]}"; do
    case "$format" in
        deb) artifacts+=("$(build_deb)") ;;
        rpm) artifacts+=("$(build_rpm)") ;;
        appimage) artifacts+=("$(build_appimage)") ;;
        arch) artifacts+=("$(build_arch)") ;;
        *) echo "未知 Linux 制品格式：$format" >&2; exit 2 ;;
    esac
done
for artifact in "${artifacts[@]}"; do
    (cd "$(dirname "$artifact")" && sha256sum "$(basename "$artifact")" > "$(basename "$artifact").sha256")
done
printf '%s\n' "已生成 ${#artifacts[@]} 个 Linux 制品："
printf '  %s\n' "${artifacts[@]}"
