#!/usr/bin/env bash
set -euo pipefail
artifact="${1:?usage: validate-artifact.sh FILE}"
[[ -f "$artifact" ]] || { echo "制品不存在：$artifact" >&2; exit 1; }
trap 'echo "制品校验失败 $artifact (line $LINENO, $BASH_COMMAND)" >&2' ERR
read -r expected member < "$artifact.sha256"
member="${member%$'\r'}"
[[ "$member" == "$(basename "$artifact")" ]]
if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$artifact")"
else
    actual="$(shasum -a 256 "$artifact")"
fi
[[ "$expected" == "${actual%% *}" ]]
case "$artifact" in
    *.deb)
        dpkg-deb --info "$artifact" >/dev/null
        deb_contents="$(dpkg-deb --contents "$artifact")"
        grep -q '/usr/bin/nuxshot' <<<"$deb_contents"
        grep -q 'THIRD-PARTY-LICENSES.txt' <<<"$deb_contents"
        ;;
    *.rpm)
        rpm_contents="$(rpm -qpl "$artifact")"
        grep -qx '/usr/bin/nuxshot' <<<"$rpm_contents"
        grep -q 'THIRD-PARTY-LICENSES.txt' <<<"$rpm_contents"
        ;;
    *.AppImage)
        file "$artifact" | grep -qi 'appimage\|elf'
        ;;
    *.pkg.tar.*)
        arch_contents="$(bsdtar -tf "$artifact")"
        grep -Eq '(^|/)usr/bin/nuxshot$' <<<"$arch_contents"
        grep -q 'THIRD-PARTY-LICENSES.txt' <<<"$arch_contents"
        grep -Eq '(^|/)\.PKGINFO$' <<<"$arch_contents"
        grep -Eq '(^|/)\.BUILDINFO$' <<<"$arch_contents"
        grep -Eq '(^|/)\.MTREE$' <<<"$arch_contents"
        pkginfo="$(bsdtar -xOf "$artifact" .PKGINFO)"
        grep -q '^pkgname = nuxshot$' <<<"$pkginfo"
        buildinfo="$(bsdtar -xOf "$artifact" .BUILDINFO)"
        grep -q '^pkgname = nuxshot$' <<<"$buildinfo"
        (
            mtree_tmp="$(mktemp)"
            trap 'rm -f -- "$mtree_tmp"' EXIT
            bsdtar -xOf "$artifact" .MTREE >"$mtree_tmp"
            gzip -dc "$mtree_tmp" | grep -E '^\./usr/bin/nuxshot[[:space:]]' >/dev/null
        )
        ;;
    *.msix|*.zip)
        unzip -t "$artifact" >/dev/null
        contents="$(unzip -Z1 "$artifact")"
        grep -Eq '(^|/)THIRD-PARTY-LICENSES.txt$' <<<"$contents"
        case "$artifact" in
            *.msix) grep -Fxq 'AppxManifest.xml' <<<"$contents"
                    grep -Fxq 'nuxshot.exe' <<<"$contents" ;;
            *-portable.zip) grep -Fxq 'nuxshot.exe' <<<"$contents" ;;
            *-macos-*.zip) grep -Eq '\.app/Contents/MacOS/nuxshot$' <<<"$contents"
                            grep -Eq '\.app/Contents/Info.plist$' <<<"$contents" ;;
            *) exit 2 ;;
        esac
        ;;
    *)
        echo "未识别制品类型：$artifact" >&2
        exit 2
        ;;
esac
printf 'validated %s\n' "$artifact"
