#!/usr/bin/env python3
"""Private D-Bus services for isolated NuxShot integration tests.

This process is intended to run under dbus-run-session. It owns only the
private test bus names below and records calls as JSONL when NUXSHOT_MOCK_LOG
is set.
"""

from __future__ import annotations

import json
import os
import socket
import sys
from pathlib import Path

from gi.repository import Gio, GLib


PORTAL_NAME = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
PORTAL_INTERFACE = "org.freedesktop.portal.GlobalShortcuts"
SCREENSHOT_INTERFACE = "org.freedesktop.portal.Screenshot"
SCREENCAST_INTERFACE = "org.freedesktop.portal.ScreenCast"
REQUEST_INTERFACE = "org.freedesktop.portal.Request"
SESSION_INTERFACE = "org.freedesktop.portal.Session"
NOTIFICATIONS_NAME = "org.freedesktop.Notifications"
NOTIFICATIONS_PATH = "/org/freedesktop/Notifications"
NOTIFICATIONS_INTERFACE = "org.freedesktop.Notifications"
KGLOBALACCEL_NAME = "org.kde.kglobalaccel"
KGLOBALACCEL_PATH = "/kglobalaccel"
KGLOBALACCEL_INTERFACE = "org.kde.KGlobalAccel"
KGLOBALACCEL_COMPONENT_PATH = "/component/nuxshot"
KGLOBALACCEL_COMPONENT_INTERFACE = "org.kde.kglobalaccel.Component"

PORTAL_XML = f"""
<node>
  <interface name="{PORTAL_INTERFACE}">
    <method name="CreateSession">
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
    <method name="BindShortcuts">
      <arg name="session_handle" type="o" direction="in"/>
      <arg name="shortcuts" type="a(sa{{sv}})" direction="in"/>
      <arg name="parent_window" type="s" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
    <signal name="Activated">
      <arg name="session_handle" type="o"/>
      <arg name="shortcut_id" type="s"/>
      <arg name="timestamp" type="t"/>
      <arg name="options" type="a{{sv}}"/>
    </signal>
  </interface>
</node>
"""

SCREENSHOT_XML = f"""
<node>
  <interface name="{SCREENSHOT_INTERFACE}">
    <method name="Screenshot">
      <arg name="window" type="s" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
  </interface>
</node>
"""

SCREENCAST_XML = f"""
<node>
  <interface name="{SCREENCAST_INTERFACE}">
    <method name="CreateSession">
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
    <method name="SelectSources">
      <arg name="session_handle" type="o" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
    <method name="Start">
      <arg name="session_handle" type="o" direction="in"/>
      <arg name="parent_window" type="s" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="request" type="o" direction="out"/>
    </method>
    <method name="OpenPipeWireRemote">
      <arg name="session_handle" type="o" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
      <arg name="fd" type="h" direction="out"/>
    </method>
  </interface>
</node>
"""

REQUEST_XML = f"""
<node>
  <interface name="{REQUEST_INTERFACE}">
    <signal name="Response">
      <arg name="response" type="u"/>
      <arg name="results" type="a{{sv}}"/>
    </signal>
  </interface>
</node>
"""

SESSION_XML = f"""
<node>
  <interface name="{SESSION_INTERFACE}">
    <method name="Close"/>
  </interface>
</node>
"""

NOTIFICATIONS_XML = f"""
<node>
  <interface name="{NOTIFICATIONS_INTERFACE}">
    <method name="Notify">
      <arg name="app_name" type="s" direction="in"/>
      <arg name="replaces_id" type="u" direction="in"/>
      <arg name="app_icon" type="s" direction="in"/>
      <arg name="summary" type="s" direction="in"/>
      <arg name="body" type="s" direction="in"/>
      <arg name="actions" type="as" direction="in"/>
      <arg name="hints" type="a{{sv}}" direction="in"/>
      <arg name="expire_timeout" type="i" direction="in"/>
      <arg name="id" type="u" direction="out"/>
    </method>
    <method name="GetCapabilities">
      <arg name="capabilities" type="as" direction="out"/>
    </method>
    <method name="GetServerInformation">
      <arg name="name" type="s" direction="out"/>
      <arg name="vendor" type="s" direction="out"/>
      <arg name="version" type="s" direction="out"/>
      <arg name="spec_version" type="s" direction="out"/>
    </method>
  </interface>
</node>
"""

KGLOBALACCEL_XML = f"""
<node>
  <interface name="{KGLOBALACCEL_INTERFACE}">
    <method name="shortcut">
      <arg name="component" type="as" direction="in"/>
      <arg name="shortcut" type="ai" direction="out"/>
    </method>
    <method name="setForeignShortcut">
      <arg name="component" type="as" direction="in"/>
      <arg name="keys" type="ai" direction="in"/>
    </method>
    <method name="doRegister">
      <arg name="component" type="as" direction="in"/>
    </method>
    <method name="setShortcut">
      <arg name="component" type="as" direction="in"/>
      <arg name="keys" type="ai" direction="in"/>
      <arg name="flags" type="u" direction="in"/>
      <arg name="applied" type="ai" direction="out"/>
    </method>
  </interface>
</node>
"""

KGLOBALACCEL_COMPONENT_XML = f"""
<node>
  <interface name="{KGLOBALACCEL_COMPONENT_INTERFACE}">
    <signal name="globalShortcutPressed">
      <arg name="component" type="s"/>
      <arg name="shortcut" type="s"/>
      <arg name="timestamp" type="x"/>
    </signal>
  </interface>
</node>
"""


class MockBus:
    def __init__(self) -> None:
        self.connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        self.loop = GLib.MainLoop()
        self.next_request = 1
        self.next_session = 1
        self.next_notification = 1
        self.sessions: set[str] = set()
        self.log_path = os.environ.get("NUXSHOT_MOCK_LOG")
        self.response_code = int(os.environ.get("NUXSHOT_MOCK_RESPONSE_CODE", "0"))
        self.fail_pipewire_remote = os.environ.get("NUXSHOT_MOCK_PIPEWIRE_FAILURE", "") in {
            "1",
            "true",
            "yes",
        }
        self.activate_action = os.environ.get("NUXSHOT_MOCK_ACTIVATE", "")
        self.disable_portal = os.environ.get("NUXSHOT_MOCK_DISABLE_PORTAL", "") in {
            "1",
            "true",
            "yes",
        }
        self.registration_ids: list[int] = []
        self.owner_ids: list[int] = []

        self.portal_info = Gio.DBusNodeInfo.new_for_xml(PORTAL_XML)
        self.screenshot_info = Gio.DBusNodeInfo.new_for_xml(SCREENSHOT_XML)
        self.screencast_info = Gio.DBusNodeInfo.new_for_xml(SCREENCAST_XML)
        self.request_info = Gio.DBusNodeInfo.new_for_xml(REQUEST_XML)
        self.session_info = Gio.DBusNodeInfo.new_for_xml(SESSION_XML)
        self.notifications_info = Gio.DBusNodeInfo.new_for_xml(NOTIFICATIONS_XML)
        self.kglobalaccel_info = Gio.DBusNodeInfo.new_for_xml(KGLOBALACCEL_XML)
        self.kglobalaccel_component_info = Gio.DBusNodeInfo.new_for_xml(
            KGLOBALACCEL_COMPONENT_XML
        )

        self.connection.signal_subscribe(
            None,
            "org.freedesktop.DBus",
            "NameOwnerChanged",
            "/org/freedesktop/DBus",
            None,
            Gio.DBusSignalFlags.NONE,
            self._name_owner_changed,
        )

        if not self.disable_portal:
            self._own_name(PORTAL_NAME)
        self._own_name(NOTIFICATIONS_NAME)
        self._own_name(KGLOBALACCEL_NAME)
        if not self.disable_portal:
            self._register(PORTAL_PATH, self.portal_info.interfaces[0], self._portal_call)
            self._register(
                PORTAL_PATH,
                self.screenshot_info.interfaces[0],
                self._portal_call,
            )
            self._register(
                PORTAL_PATH,
                self.screencast_info.interfaces[0],
                self._portal_call,
            )
        self._register(
            NOTIFICATIONS_PATH,
            self.notifications_info.interfaces[0],
            self._notifications_call,
        )
        self._register(
            KGLOBALACCEL_PATH,
            self.kglobalaccel_info.interfaces[0],
            self._kglobalaccel_call,
        )
        self._register(
            KGLOBALACCEL_COMPONENT_PATH,
            self.kglobalaccel_component_info.interfaces[0],
            lambda *_args: None,
        )
        names = [NOTIFICATIONS_NAME, KGLOBALACCEL_NAME]
        if not self.disable_portal:
            names.insert(0, PORTAL_NAME)
        self.log("ready", names=names)

    def _own_name(self, name: str) -> None:
        owner_id = Gio.bus_own_name_on_connection(
            self.connection, name, Gio.BusNameOwnerFlags.NONE, None, None
        )
        self.owner_ids.append(owner_id)

    def _register(self, path: str, interface, callback) -> None:
        registration_id = self.connection.register_object(path, interface, callback)
        self.registration_ids.append(registration_id)

    def log(self, event: str, **fields) -> None:
        record = {"event": event, **fields}
        line = json.dumps(record, ensure_ascii=False)
        print(line, flush=True)
        if self.log_path:
            Path(self.log_path).parent.mkdir(parents=True, exist_ok=True)
            with Path(self.log_path).open("a", encoding="utf-8") as handle:
                handle.write(line + "\n")

    def _name_owner_changed(self, *_args) -> None:
        return None

    def _introspect(self, invocation, xml: str) -> None:
        invocation.return_value(GLib.Variant("(s)", (xml,)))

    def _request_path(self) -> str:
        path = f"{PORTAL_PATH}/request/mock_{self.next_request}"
        self.next_request += 1
        return path

    def _mock_png_uri(self) -> str:
        output_dir = Path(
            os.environ.get("NUXSHOT_MOCK_OUTPUT_DIR", "/tmp/nuxshot-mock-output")
        )
        output_dir.mkdir(parents=True, exist_ok=True)
        path = output_dir / "portal-screenshot.png"
        if not path.exists():
            import struct
            import zlib

            rows = b"\x00\xff\x20\x40\xff\xff\x20\x40\xff"
            payload = zlib.compress(rows)

            def chunk(kind: bytes, data: bytes) -> bytes:
                return (
                    struct.pack(">I", len(data))
                    + kind
                    + data
                    + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
                )

            path.write_bytes(
                b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 6, 0, 0, 0))
                + chunk(b"IDAT", payload)
                + chunk(b"IEND", b"")
            )
        return path.resolve().as_uri()

    def _session_path(self) -> str:
        path = f"{PORTAL_PATH}/session/mock_{self.next_session}"
        self.next_session += 1
        self.sessions.add(path)
        return path

    def _register_request(self, path: str, results: dict[str, GLib.Variant]) -> None:
        info = self.request_info.interfaces[0]
        self._register(path, info, lambda *_args: None)

        def emit_response() -> bool:
            self.connection.emit_signal(
                None,
                path,
                REQUEST_INTERFACE,
                "Response",
                GLib.Variant("(ua{sv})", (self.response_code, results)),
            )
            return GLib.SOURCE_REMOVE

        GLib.idle_add(emit_response)

    def _schedule_activation(self, session: str) -> None:
        if not self.activate_action:
            return

        def emit_activation() -> bool:
            self.connection.emit_signal(
                None,
                PORTAL_PATH,
                PORTAL_INTERFACE,
                "Activated",
                GLib.Variant(
                    "(ost a{sv})".replace(" ", ""),
                    (session, self.activate_action, 0, {}),
                ),
            )
            self.log(
                "portal_activated",
                session=session,
                action=self.activate_action,
            )
            return GLib.SOURCE_REMOVE

        GLib.timeout_add(500, emit_activation)

    def _register_session(self, path: str) -> None:
        info = self.session_info.interfaces[0]

        def session_call(_connection, _sender, _object_path, _interface, method, _params, invocation):
            if method == "Close":
                self.sessions.discard(path)
                self.log("portal_close", session=path)
                invocation.return_value(GLib.Variant("()", ()))
                return
            invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method)

        self._register(path, info, session_call)

    def _portal_call(
        self,
        _connection,
        sender,
        _object_path,
        interface,
        method,
        parameters,
        invocation,
    ) -> None:
        if interface == PORTAL_INTERFACE and method == "CreateSession":
            options = parameters.unpack()[0]
            session = self._session_path()
            self._register_session(session)
            request = self._request_path()
            self._register_request(
                request,
                {"session_handle": GLib.Variant("o", session)},
            )
            self.log("portal_create_session", sender=sender, options=repr(options), session=session)
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == PORTAL_INTERFACE and method == "BindShortcuts":
            session, shortcuts, parent, options = parameters.unpack()
            request = self._request_path()
            self._register_request(request, {})
            self.log(
                "portal_bind_shortcuts",
                sender=sender,
                session=session,
                shortcuts=repr(shortcuts),
                parent=parent,
                options=repr(options),
            )
            self._schedule_activation(session)
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == SCREENSHOT_INTERFACE and method == "Screenshot":
            window, options = parameters.unpack()
            request = self._request_path()
            self._register_request(
                request,
                {"uri": GLib.Variant("s", self._mock_png_uri())},
            )
            self.log(
                "portal_screenshot",
                sender=sender,
                window=window,
                options=repr(options),
                request=request,
            )
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == SCREENCAST_INTERFACE and method == "CreateSession":
            options = parameters.unpack()[0]
            session = self._session_path()
            self._register_session(session)
            request = self._request_path()
            self._register_request(
                request,
                {"session_handle": GLib.Variant("o", session)},
            )
            self.log("portal_screencast_create_session", sender=sender, options=repr(options), session=session)
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == SCREENCAST_INTERFACE and method == "SelectSources":
            session, options = parameters.unpack()
            request = self._request_path()
            self._register_request(request, {})
            self.log(
                "portal_screencast_select_sources",
                sender=sender,
                session=session,
                options=repr(options),
            )
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == SCREENCAST_INTERFACE and method == "Start":
            session, parent, options = parameters.unpack()
            request = self._request_path()
            stream_properties = {
                "position": GLib.Variant("(ii)", (0, 0)),
                "size": GLib.Variant("(uu)", (1280, 720)),
                "source_type": GLib.Variant("u", 1),
                "source_id": GLib.Variant("u", 42),
                "mapping_id": GLib.Variant("s", "mock-output-0"),
                "restore_token": GLib.Variant("s", "mock-restore-token-v1"),
            }
            self._register_request(
                request,
                {
                    "streams": GLib.Variant(
                        "a(ua{sv})", [(42, stream_properties)]
                    )
                },
            )
            self.log(
                "portal_screencast_start",
                sender=sender,
                session=session,
                parent=parent,
                options=repr(options),
            )
            invocation.return_value(GLib.Variant("(o)", (request,)))
            return
        if interface == SCREENCAST_INTERFACE and method == "OpenPipeWireRemote":
            session, options = parameters.unpack()
            self.log(
                "portal_screencast_open_pipewire_remote",
                sender=sender,
                session=session,
                options=repr(options),
            )
            if self.fail_pipewire_remote:
                invocation.return_dbus_error(
                    "org.freedesktop.portal.Error.Failed",
                    "mock PipeWire remote failure",
                )
                return
            local, peer = socket.socketpair()
            try:
                fd_list = Gio.UnixFDList.new()
                index = fd_list.append(local.fileno())
                invocation.return_value_with_unix_fd_list(
                    GLib.Variant("(h)", (index,)),
                    fd_list,
                )
            finally:
                local.close()
                peer.close()
            return
        invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method)

    def _notifications_call(
        self,
        _connection,
        sender,
        _object_path,
        interface,
        method,
        parameters,
        invocation,
    ) -> None:
        if method == "Notify":
            values = parameters.unpack()
            notification_id = self.next_notification
            self.next_notification += 1
            self.log("notification", sender=sender, id=notification_id, values=repr(values))
            invocation.return_value(GLib.Variant("(u)", (notification_id,)))
            return
        if method == "GetCapabilities":
            invocation.return_value(GLib.Variant("(as)", (["body", "actions"],)))
            return
        if method == "GetServerInformation":
            invocation.return_value(GLib.Variant("(ssss)", ("nuxshot-mock", "NuxShot", "1", "1.2")))
            return
        invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method)

    def _kglobalaccel_call(
        self,
        _connection,
        sender,
        _object_path,
        _interface,
        method,
        parameters,
        invocation,
    ) -> None:
        if method == "shortcut":
            descriptor = parameters.unpack()[0]
            self.log(
                "kglobalaccel_shortcut",
                sender=sender,
                descriptor=repr(descriptor),
            )
            invocation.return_value(GLib.Variant("(ai)", ([],)))
            return
        if method == "setForeignShortcut":
            descriptor, keys = parameters.unpack()
            self.log(
                "kglobalaccel_set_foreign_shortcut",
                sender=sender,
                descriptor=repr(descriptor),
                keys=repr(keys),
            )
            invocation.return_value(GLib.Variant("()", ()))
            return
        if method == "doRegister":
            descriptor = parameters.unpack()[0]
            self.log(
                "kglobalaccel_register",
                sender=sender,
                descriptor=repr(descriptor),
            )
            invocation.return_value(GLib.Variant("()", ()))
            return
        if method == "setShortcut":
            descriptor, keys, flags = parameters.unpack()
            self.log(
                "kglobalaccel_set_shortcut",
                sender=sender,
                descriptor=repr(descriptor),
                keys=repr(keys),
                flags=flags,
            )
            if self.activate_action and len(descriptor) > 1:
                def emit_activation() -> bool:
                    self.connection.emit_signal(
                        None,
                        KGLOBALACCEL_COMPONENT_PATH,
                        KGLOBALACCEL_COMPONENT_INTERFACE,
                        "globalShortcutPressed",
                        GLib.Variant(
                            "(ssx)",
                            ("nuxshot", self.activate_action, 0),
                        ),
                    )
                    self.log(
                        "kglobalaccel_activated",
                        action=self.activate_action,
                    )
                    return GLib.SOURCE_REMOVE

                GLib.timeout_add(500, emit_activation)
            invocation.return_value(GLib.Variant("(ai)", (keys,)))
            return
        invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method)

    def run(self) -> int:
        self.loop.run()
        return 0


def main() -> int:
    try:
        return MockBus().run()
    except Exception as error:
        print(f"mock desktop bus failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
