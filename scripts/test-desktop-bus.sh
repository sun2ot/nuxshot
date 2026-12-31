#!/usr/bin/env bash
set -Eeuo pipefail

# Contract smoke for the private D-Bus services used by isolated compositor
# tests. Every process and artifact belongs to this invocation.

root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d /tmp/opencode/nuxshot-desktop-bus.XXXXXX)"
cleanup() {
    BUS_TEST_DIR="$work" python3 -c '
import os
import shutil
shutil.rmtree(os.environ["BUS_TEST_DIR"], ignore_errors=True)
'
}
trap cleanup EXIT INT TERM

export NUXSHOT_MOCK_LOG="$work/mock.jsonl"
export NUXSHOT_MOCK_OUTPUT_DIR="$work/output"
export NUXSHOT_MOCK_ACTIVATE=capture

dbus-run-session -- bash -c '
    set -Eeuo pipefail
    root="$1"
    python3 "$root/scripts/mock-desktop-bus.py" >"$NUXSHOT_MOCK_LOG.stdout" 2>"$NUXSHOT_MOCK_LOG.stderr" &
    mock_pid=$!
    finish() {
        kill "$mock_pid" 2>/dev/null || true
        wait "$mock_pid" 2>/dev/null || true
    }
    trap finish EXIT INT TERM
    for _ in {1..100}; do
        grep -q "\"event\": \"ready\"" "$NUXSHOT_MOCK_LOG.stdout" 2>/dev/null && break
        sleep 0.05
    done
    grep -q "\"event\": \"ready\"" "$NUXSHOT_MOCK_LOG.stdout"

    gdbus introspect --session \
        --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop >"$NUXSHOT_MOCK_LOG.introspect"
    grep -q org.freedesktop.portal.GlobalShortcuts "$NUXSHOT_MOCK_LOG.introspect"
    grep -q org.freedesktop.portal.Screenshot "$NUXSHOT_MOCK_LOG.introspect"
    grep -q org.freedesktop.portal.ScreenCast "$NUXSHOT_MOCK_LOG.introspect"
    grep -q OpenPipeWireRemote "$NUXSHOT_MOCK_LOG.introspect"
    gdbus introspect --session \
        --dest org.freedesktop.Notifications \
        --object-path /org/freedesktop/Notifications | \
        grep -q org.freedesktop.Notifications
    gdbus introspect --session \
        --dest org.kde.kglobalaccel \
        --object-path /kglobalaccel | \
        grep -q org.kde.KGlobalAccel

    gdbus call --session --dest org.freedesktop.Notifications \
        --object-path /org/freedesktop/Notifications \
        --method org.freedesktop.Notifications.GetCapabilities >/dev/null
    gdbus call --session --dest org.freedesktop.Notifications \
        --object-path /org/freedesktop/Notifications \
        --method org.freedesktop.Notifications.Notify \
        nuxshot 0 "" smoke Smoke "[]" "{}" 1000 >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.Screenshot.Screenshot "" "{}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.GlobalShortcuts.BindShortcuts \
        /org/freedesktop/portal/desktop/session/mock_1 "[(\"capture\", {})]" "" "{}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.ScreenCast.CreateSession "{}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.ScreenCast.SelectSources \
        /org/freedesktop/portal/desktop/session/mock_1 \
        "{\"types\": <uint32 1>, \"multiple\": <false>}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.ScreenCast.Start \
        /org/freedesktop/portal/desktop/session/mock_1 "" "{}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.ScreenCast.OpenPipeWireRemote \
        /org/freedesktop/portal/desktop/session/mock_1 "{}" >/dev/null
    gdbus call --session --dest org.freedesktop.portal.Desktop \
        --object-path /org/freedesktop/portal/desktop/session/mock_1 \
        --method org.freedesktop.portal.Session.Close >/dev/null
    gdbus call --session --dest org.kde.kglobalaccel \
        --object-path /kglobalaccel \
        --method org.kde.KGlobalAccel.doRegister \
        "[\"nuxshot\", \"capture\", \"NuxShot\", \"区域截图\"]" >/dev/null
    gdbus call --session --dest org.kde.kglobalaccel \
        --object-path /kglobalaccel \
        --method org.kde.KGlobalAccel.setShortcut \
        "[\"nuxshot\", \"capture\", \"NuxShot\", \"区域截图\"]" "[123]" 6 >/dev/null
    sleep 0.8
    test -s "$NUXSHOT_MOCK_OUTPUT_DIR/portal-screenshot.png"
    for event in notification portal_screenshot portal_bind_shortcuts portal_activated portal_screencast_create_session portal_screencast_select_sources portal_screencast_start portal_screencast_open_pipewire_remote portal_close kglobalaccel_register kglobalaccel_set_shortcut kglobalaccel_activated; do
        grep -q "\"event\": \"$event\"" "$NUXSHOT_MOCK_LOG"
    done
' _ "$root"

printf 'PASS private desktop D-Bus contract smoke\n'
