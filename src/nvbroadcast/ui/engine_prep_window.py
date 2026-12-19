# RedCast - AMD fork of NVIDIA Broadcast for Linux, by willzmkv
# Original project: Copyright (c) 2026 doczeus (https://github.com/Hkshoonya), GPL-3.0-or-later
"""Start-up screen for the one-time AMD GPU engine preparation."""

from __future__ import annotations

import threading

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gio, GLib, Gtk  # noqa: E402

from nvbroadcast.video import engine_prep  # noqa: E402


class _PrepApp(Adw.Application):
    def __init__(self, engines):
        super().__init__(application_id="dev.willzmkv.RedCast.Prepare",
                         flags=Gio.ApplicationFlags.NON_UNIQUE)
        self._engines = engines
        self._cancelled = False
        self.failed: list[str] = []
        self.connect("activate", self._on_activate)

    def _on_activate(self, app):
        window = Adw.ApplicationWindow(application=app)
        window.set_title("RedCast")
        window.set_default_size(520, 300)
        window.set_resizable(False)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        for side in ("top", "bottom", "start", "end"):
            getattr(box, f"set_margin_{side}")(28)
        title = Gtk.Label(label="Preparing your AMD GPU", xalign=0)
        title.add_css_class("title-2")
        note = Gtk.Label(
            label=("One-time setup: compiling the AI engines for your GPU so that "
                   "RedCast never has to compile while you use it. This can take "
                   "several minutes and is only repeated after a driver or model "
                   "update."),
            wrap=True, xalign=0)
        self._status = Gtk.Label(label="Starting...", xalign=0)
        self._bar = Gtk.ProgressBar(show_text=True)
        skip = Gtk.Button(label="Skip (use the CPU for now)")
        skip.set_halign(Gtk.Align.END)
        skip.connect("clicked", self._on_skip)
        for widget in (title, note, self._status, self._bar, skip):
            box.append(widget)
        window.set_content(box)
        window.present()
        threading.Thread(target=self._work, daemon=True, name="redcast-engine-prep").start()

    def _on_skip(self, _button):
        self._cancelled = True
        self._status.set_text("Stopping after the current engine...")

    def _progress(self, index: int, total: int, label: str):
        def update():
            self._bar.set_fraction(index / max(total, 1))
            self._bar.set_text(f"{min(index + 1, total)} / {total}" if label else "Done")
            self._status.set_text(f"Compiling {label}" if label else "Finished")
            return GLib.SOURCE_REMOVE
        GLib.idle_add(update)

    def _work(self):
        try:
            self.failed = engine_prep.prepare(
                self._engines, on_progress=self._progress,
                cancel=lambda: self._cancelled)
        finally:
            GLib.idle_add(self.quit)


def run_blocking(engines) -> list[str]:
    """Show the preparation screen and return when it finishes or is skipped."""
    app = _PrepApp(engines)
    app.run([])
    return app.failed
