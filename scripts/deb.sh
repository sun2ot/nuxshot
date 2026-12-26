#!/usr/bin/env bash
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
version=$(awk -F'"' '/^version = / {print $2;exit}' Cargo.toml)
arch=$(dpkg --print-architecture)
test "$arch" = amd64
bash scripts/cargo.sh build --release --locked --offline
desktop-file-validate packaging/nuxshot.desktop
mkdir -p dist
work=$(mktemp -d "$PWD/target/deb.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
stage="$work/debian/nuxshot"
install -d "$stage/DEBIAN"
install -Dm755 target/release/nuxshot "$stage/usr/bin/nuxshot"
install -Dm644 packaging/nuxshot.desktop "$stage/usr/share/applications/nuxshot.desktop"
install -d "$stage/usr/share/kglobalaccel"
ln -s ../applications/nuxshot.desktop "$stage/usr/share/kglobalaccel/nuxshot.desktop"
install -Dm644 assets/icons/nuxshot.svg "$stage/usr/share/icons/hicolor/scalable/apps/nuxshot.svg"
install -Dm644 assets/icons/nuxshot-tray-dark.svg "$stage/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-dark.svg"
install -Dm644 assets/icons/nuxshot-tray-light.svg "$stage/usr/share/icons/hicolor/scalable/apps/nuxshot-tray-light.svg"
ln -s nuxshot.svg "$stage/usr/share/icons/hicolor/scalable/apps/io.github.sun2ot.nuxshot.svg"
doc="$stage/usr/share/doc/nuxshot"
install -Dm644 LICENSE "$doc/LICENSE"
if [[ -f CHANGELOG.md ]]; then
    install -m644 CHANGELOG.md "$doc/"
fi
if [[ -f NOTICE ]]; then
    install -m644 NOTICE "$doc/"
    cat NOTICE LICENSE > "$doc/copyright"
else
    install -m644 LICENSE "$doc/copyright"
fi
bash scripts/cargo.sh metadata --offline --locked --format-version 1 \
    --filter-platform x86_64-unknown-linux-gnu | python3 scripts/licenses.py | \
    gzip -n -9 > "$doc/THIRD-PARTY-LICENSES.gz"
size=$(du -sk "$stage/usr" | cut -f1)
# Resolve minimum library versions from the actual linked symbols.
cat > "$work/debian/control" <<EOF
Source: nuxshot

Package: nuxshot
Architecture: $arch
EOF
echo 'libgtk4-layer-shell 0 libgtk4-layer-shell0' > "$work/debian/shlibs.local"
deps=$(cd "$work" && dpkg-shlibdeps -O debian/nuxshot/usr/bin/nuxshot)
[[ "$deps" == shlibs:Depends=* ]]
cat > "$stage/DEBIAN/control" <<EOF
Package: nuxshot
Version: $version
Architecture: $arch
Section: graphics
Priority: optional
Maintainer: sun2ot <84566015+sun2ot@users.noreply.github.com>
Installed-Size: $size
Depends: ${deps#shlibs:Depends=}, wl-clipboard, xclip, libnotify-bin, xdg-utils, librsvg2-common
Recommends: tesseract-ocr, tesseract-ocr-eng, tesseract-ocr-chi-sim, fonts-noto-cjk
Suggests: kde-spectacle
Description: Rust and Native Shell screenshot tool
 Select, annotate, copy and pin screenshots on Linux desktops.
 Supports portal and legacy capture, manual scrolling, offline OCR and barcodes.
EOF
"$stage/usr/bin/nuxshot" --version
dpkg-deb --root-owner-group -Zxz -z6 --build "$stage" "dist/nuxshot_${version}_${arch}.deb"
