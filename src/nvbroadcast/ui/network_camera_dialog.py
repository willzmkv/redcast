# RedCast - AMD fork of NVIDIA Broadcast for Linux, by willzmkv
# Original project: Copyright (c) 2026 doczeus (https://github.com/Hkshoonya), GPL-3.0-or-later
"""Dialog to add a smartphone / IP camera as a video source."""

from __future__ import annotations

import threading

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

from nvbroadcast.core.config import save_config  # noqa: E402
from nvbroadcast.video import network_camera  # noqa: E402

_CUSTOM = "Custom address"


class NetworkCameraDialog(Gtk.Window):
    """Add, test and remove phone / IP cameras. Addresses are never logged."""

    def __init__(self, parent: Gtk.Window, app) -> None:
        super().__init__(title="Phone / network camera", transient_for=parent,
                         modal=True, default_width=460)
        self._app = app
        self._testing = False
        self._presets = [name for name, _ in network_camera.PRESETS] + [_CUSTOM]

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8,
                      margin_top=14, margin_bottom=14, margin_start=14, margin_end=14)
        self.set_child(box)

        hint = Gtk.Label(
            label=("On the phone, open a camera-server app (IP Webcam, DroidCam or "
                   "an RTSP app), connect it to the same Wi-Fi and start the "
                   "stream. Then enter the phone's IP address here."),
            wrap=True, xalign=0)
        hint.add_css_class("dim-label")
        box.append(hint)

        self._name = Gtk.Entry(placeholder_text="Name (for example: My phone)")
        box.append(self._name)

        self._preset = Gtk.DropDown.new_from_strings(self._presets)
        self._preset.connect("notify::selected", self._on_preset_changed)
        box.append(self._preset)

        self._host = Gtk.Entry(placeholder_text="Phone IP address (for example: 192.168.1.50)")
        self._host.connect("changed", self._on_preset_changed)
        box.append(self._host)

        self._url = Gtk.Entry(placeholder_text="Address (http:// or rtsp://)")
        self._url.set_input_purpose(Gtk.InputPurpose.URL)
        box.append(self._url)

        self._status = Gtk.Label(label="", wrap=True, xalign=0)
        box.append(self._status)

        buttons = Gtk.Box(spacing=6, halign=Gtk.Align.END)
        self._test_btn = Gtk.Button(label="Test connection")
        self._test_btn.connect("clicked", self._on_test)
        buttons.append(self._test_btn)
        add_btn = Gtk.Button(label="Add camera")
        add_btn.add_css_class("suggested-action")
        add_btn.connect("clicked", self._on_add)
        buttons.append(add_btn)
        close_btn = Gtk.Button(label="Close")
        close_btn.connect("clicked", lambda _b: self.close())
        buttons.append(close_btn)
        box.append(buttons)

        box.append(Gtk.Separator())
        self._saved_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        box.append(self._saved_box)
        self._rebuild_saved()
        self._on_preset_changed()

    # ── helpers ────────────────────────────────────────────────────────────
    def _set_status(self, text: str, error: bool = False) -> None:
        self._status.set_text(text)
        if error:
            self._status.add_css_class("error")
        else:
            self._status.remove_css_class("error")

    def _on_preset_changed(self, *_args) -> None:
        index = self._preset.get_selected()
        if index >= len(network_camera.PRESETS):
            return                                    # custom: leave the address alone
        host = self._host.get_text().strip()
        if not host:
            return
        template = network_camera.PRESETS[index][1]
        try:
            self._url.set_text(network_camera.fill_preset(template, host))
        except ValueError:
            pass

    def _current_url(self) -> str | None:
        try:
            return network_camera.normalize_url(self._url.get_text())
        except ValueError as exc:
            self._set_status(str(exc), error=True)
            return None

    # ── actions ────────────────────────────────────────────────────────────
    def _on_test(self, _button) -> None:
        url = self._current_url()
        if url is None or self._testing:
            return
        self._testing = True
        self._test_btn.set_sensitive(False)
        self._set_status("Connecting...")

        def work():
            ok, message = network_camera.probe(url)
            GLib.idle_add(self._test_done, ok, message)

        threading.Thread(target=work, daemon=True, name="redcast-net-probe").start()

    def _test_done(self, ok: bool, message: str) -> bool:
        self._testing = False
        self._test_btn.set_sensitive(True)
        self._set_status(message, error=not ok)
        return False

    def _on_add(self, _button) -> None:
        url = self._current_url()
        if url is None:
            return
        video = self._app.config.video
        existing = {network_camera.decode_saved(e) for e in video.network_cameras}
        if any(parsed and parsed[1] == url for parsed in existing):
            self._set_status("This camera is already in the list.", error=True)
            return
        if len(video.network_cameras) >= 32:
            self._set_status("Remove a camera before adding another.", error=True)
            return
        video.network_cameras.append(
            network_camera.encode_saved(self._name.get_text(), url))
        save_config(self._app.config)
        self._rebuild_saved()
        self._set_status("Camera added. Selecting it now.")
        self._select_camera(url)

    def _select_camera(self, url: str) -> None:
        window = getattr(self._app, "_window", None)
        if window is not None:
            window._request_camera_refresh("manual")
        self._app.switch_camera(network_camera.device_for(url))

    def _remove(self, url: str) -> None:
        video = self._app.config.video
        video.network_cameras = [
            entry for entry in video.network_cameras
            if (network_camera.decode_saved(entry) or ("", ""))[1] != url
        ]
        save_config(self._app.config)
        self._rebuild_saved()
        window = getattr(self._app, "_window", None)
        if window is not None:
            window._request_camera_refresh("manual")

    def _rebuild_saved(self) -> None:
        child = self._saved_box.get_first_child()
        while child is not None:
            following = child.get_next_sibling()
            self._saved_box.remove(child)
            child = following
        for entry in self._app.config.video.network_cameras:
            parsed = network_camera.decode_saved(entry)
            if parsed is None:
                continue
            name, url = parsed
            row = Gtk.Box(spacing=6)
            label = Gtk.Label(label=f"{name}  -  {network_camera.redact(url)}",
                              xalign=0, hexpand=True, ellipsize=3)
            row.append(label)
            remove = Gtk.Button(icon_name="user-trash-symbolic",
                                tooltip_text="Remove this camera")
            remove.add_css_class("flat")
            remove.connect("clicked", lambda _b, u=url: self._remove(u))
            row.append(remove)
            self._saved_box.append(row)
