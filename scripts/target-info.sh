#!/usr/bin/env bash

# Shared target and package-architecture mapping. Source this file from build
# scripts instead of duplicating architecture strings in each packaging path.

nuxshot_host_target() {
    rustc -vV | sed -n 's/^host: //p'
}

nuxshot_target_from_args() {
    local previous=''
    local argument
    for argument in "$@"; do
        if [[ "$previous" == '--target' ]]; then
            printf '%s\n' "$argument"
            return 0
        fi
        case "$argument" in
            --target=*)
                printf '%s\n' "${argument#--target=}"
                return 0
                ;;
        esac
        previous="$argument"
    done
    return 1
}

nuxshot_target_os() {
    case "$1" in
        *-linux-*) printf '%s\n' linux ;;
        *-windows-*) printf '%s\n' windows ;;
        *-apple-darwin) printf '%s\n' macos ;;
        *) printf '%s\n' unknown ;;
    esac
}

nuxshot_arch() {
    case "$1" in
        x86_64-*) printf '%s\n' x86_64 ;;
        aarch64-*) printf '%s\n' arm64 ;;
        arm*-*) printf '%s\n' armhf ;;
        *) printf '%s\n' unknown ;;
    esac
}

nuxshot_deb_arch() {
    case "$1" in
        x86_64-*) printf '%s\n' amd64 ;;
        aarch64-*) printf '%s\n' arm64 ;;
        arm*-*) printf '%s\n' armhf ;;
        *) return 1 ;;
    esac
}

nuxshot_rpm_arch() {
    case "$1" in
        x86_64-*) printf '%s\n' x86_64 ;;
        aarch64-*) printf '%s\n' aarch64 ;;
        armv7*-*) printf '%s\n' armv7hl ;;
        *) return 1 ;;
    esac
}

nuxshot_archlinux_arch() {
    case "$1" in
        x86_64-*) printf '%s\n' x86_64 ;;
        aarch64-*) printf '%s\n' aarch64 ;;
        *) return 1 ;;
    esac
}

nuxshot_deb_multiarch() {
    case "$1" in
        x86_64-*) printf '%s\n' x86_64-linux-gnu ;;
        aarch64-*) printf '%s\n' aarch64-linux-gnu ;;
        armv7*-*) printf '%s\n' arm-linux-gnueabihf ;;
        *) return 1 ;;
    esac
}
