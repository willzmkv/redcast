# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""``python -m nvbroadcast.api``: the engine without a window, speaking API v1 on 127.0.0.1.

The GLib main loop runs here on the main thread and owns the app; WebSocket threads hand every call
over with ``call_main``. The camera is started by the client (``stream.start``), never by the daemon.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import secrets
import signal
import sys
import threading
import time
from pathlib import Path

DEFAULT_PORT = 43117


def _write_engine_json(directory: Path, port: int, token: str) -> Path:
    from nvbroadcast.api import API_VERSION

    directory.mkdir(parents=True, exist_ok=True)
    path = directory / "engine.json"
    body = json.dumps({"pid": os.getpid(), "port": port, "token": token, "api": API_VERSION})
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)  # mode means nothing on /mnt/c (WSL)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(body)
    return path


def _slug(label: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", label.lower()).strip("-")[:60] or "engine"


class _Prepare:
    """Runs engine preparation (models, MIGraphX engines, GPU kernels) on a worker thread."""

    def __init__(self, rt, call_main):
        self.rt, self.call_main = rt, call_main
        self._thread: threading.Thread | None = None
        self._cancel = False

    def start(self, only=None) -> bool:
        from nvbroadcast.video import engine_prep

        if self._thread is not None and self._thread.is_alive():
            return False
        todo = engine_prep.needed_at_startup()
        if only is not None:
            todo = [e for e in todo if _slug(e.label) in only]
        if not todo:
            self.rt.prepare_needed, self.rt.prepare_progress, self.rt.ready = False, 1.0, True
            return False
        self._cancel = False
        self.rt.ready = False
        self.rt.prepare_needed = True
        self.rt.prepare_engines = [{"id": _slug(e.label), "label": e.label, "state": "waiting"} for e in todo]
        self._thread = threading.Thread(target=self._run, args=(todo,), name="api-prepare", daemon=True)
        self._thread.start()
        return True

    def cancel(self) -> None:
        self._cancel = True

    def _set(self, fn) -> None:
        self.call_main(fn)

    def _run(self, todo) -> None:
        from nvbroadcast.video import engine_prep

        rt = self.rt

        def progress(index: int, total: int, label: str) -> None:
            def apply():
                for i, e in enumerate(rt.prepare_engines):
                    e["state"] = "done" if i < index else ("running" if i == index and label else e["state"])
                rt.prepare_progress = round(index / max(total, 1), 2)

            self._set(apply)

        failed = engine_prep.prepare(todo, on_progress=progress, cancel=lambda: self._cancel)

        def finish():
            for e in rt.prepare_engines:
                e["state"] = "failed" if e["label"] in failed else ("done" if e["state"] != "waiting" else "waiting")
            if not self._cancel:
                rt.prepare_needed = False
                rt.prepare_progress = 1.0
                rt.ready = True

        self._set(finish)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="python -m nvbroadcast.api")
    parser.add_argument("--port", type=int, default=DEFAULT_PORT)
    parser.add_argument("--engine-json", type=Path, default=None, help="directory that receives engine.json")
    parser.add_argument("--no-auto-prepare", action="store_true")
    args = parser.parse_args(argv)

    import gi

    gi.require_version("Gtk", "4.0")
    gi.require_version("Adw", "1")
    gi.require_version("Gst", "1.0")
    from gi.repository import GLib, Gst

    from nvbroadcast import __version__
    from nvbroadcast.api.cameras import CameraDirectory
    from nvbroadcast.api.dispatcher import ApiEngine
    from nvbroadcast.api.null_window import NullWindow
    from nvbroadcast.api.preview import PreviewHub
    from nvbroadcast.api.server import ApiServer
    from nvbroadcast.api.state import Runtime
    from nvbroadcast.app import NVBroadcastApp

    def call_main(fn, timeout: float = 60.0):
        fut: concurrent.futures.Future = concurrent.futures.Future()

        def run():
            try:
                fut.set_result(fn())
            except BaseException as exc:  # handed back to the calling thread
                fut.set_exception(exc)
            return False

        GLib.idle_add(run)
        return fut.result(timeout)

    class DaemonApp(NVBroadcastApp):
        """The app with no window: ``_window`` is a NullWindow and activation is replaced by boot()."""

        def apply_first_run_defaults(self) -> None:
            """What the setup wizard would pick, without a wizard.

            Skipping the wizard used to leave a fresh config in CPU mode (``compositing = cpu``, no mode key,
            about 5 fps with the GPU idle). With a usable AMD GPU the wizard's choice is Max Quality + Vulkan
            compositing + GPU focus; otherwise the CPU light profile.
            """
            from nvbroadcast.core.config import apply_performance_profile, save_config
            from nvbroadcast.ui.window import NVBroadcastWindow

            cfg = self.config
            if not cfg.first_run:
                return
            gpu = bool(self._amd_gpu_inference())
            profile, compositing = ("max_quality", "vulkan") if gpu else ("balanced", "cpu")
            cfg.auto_mode = False
            cfg.compute_focus = "gpu" if gpu else "cpu"
            apply_performance_profile(cfg, profile)
            cfg.compositing = compositing
            cfg.current_profile = profile
            cfg.mode_key = NVBroadcastWindow._profile_and_comp_to_mode(profile, compositing)
            cfg.first_run = False
            save_config(cfg)
            print(f"[RedCast][api] first run: {profile} / {compositing} compositing / GPU={gpu}", flush=True)

        def boot(self) -> None:
            from nvbroadcast.core.meeting_store import cleanup_old_sessions
            from nvbroadcast.video.virtual_camera import ensure_virtual_camera

            self._window = NullWindow()
            Gst.init([])
            cleanup_old_sessions()
            self._stop_headless_vcam_service()
            try:
                self._vcam_device = ensure_virtual_camera(self._preferred_vcam_device())
                self._vcam_available = True
            except RuntimeError as exc:
                print(f"[RedCast] Virtual camera unavailable: {exc}", flush=True)
            self._perf_monitor.start()
            GLib.timeout_add(2500, self._auto_tune_tick)
            self.apply_first_run_defaults()
            self._restoring = True
            try:
                self._restore_settings()
            finally:
                self._restoring = False

    app = DaemonApp()
    app.boot()

    rt = Runtime(version=__version__)
    try:
        from nvbroadcast.core.amd_gpu import detect_amd_gpus

        gpus = detect_amd_gpus()
        if gpus:
            rt.gpu_name = str(gpus[min(app.config.compute_gpu, len(gpus) - 1)].name)
            rt.gpu_backend = "migraphx"
    except Exception:
        pass
    rt.first_run = bool(app.config.first_run)

    def on_demand(wanted: bool) -> None:
        def apply():
            app._window.preview_wanted = wanted
            if app._video_pipeline is not None:
                app._video_pipeline.set_preview_enabled(wanted)
            return False

        GLib.idle_add(apply)

    hub = PreviewHub(is_live=lambda: rt.ready and bool(getattr(app, "_streaming", False)), on_demand_change=on_demand)
    frame_count = {"n": 0, "t": time.monotonic()}

    def tap(frame, width, height):
        frame_count["n"] += 1
        hub.push(frame, width, height)

    app._frame_tap = tap

    loop = GLib.MainLoop()
    prep = _Prepare(rt, call_main)

    class Hooks:
        prepare = staticmethod(prep.start)
        cancel_prepare = staticmethod(prep.cancel)

        @staticmethod
        def shutdown():
            GLib.idle_add(loop.quit)

    engine = ApiEngine(app, rt, CameraDirectory(), Hooks)
    token = secrets.token_hex(16)
    server = ApiServer(engine, hub, call_main, token, port=args.port)
    engine.prime()

    # patches for changes nobody asked for (pipeline restarts, fps, stats): 4 per second at most
    cpu_state = {"t": os.times()}

    def tick():
        now = os.times()
        before = cpu_state["t"]
        dt = max(now.elapsed - before.elapsed, 1e-6)
        rt.cpu_pct = ((now.user + now.system) - (before.user + before.system)) / dt * 100.0
        cpu_state["t"] = now
        perf = getattr(app, "_perf_monitor", None)
        # the app's own counter only runs while effects process frames; the frame tap sees every delivered frame
        elapsed = time.monotonic() - frame_count["t"]
        tap_fps = frame_count["n"] / elapsed if elapsed > 0 else 0.0
        frame_count["n"], frame_count["t"] = 0, time.monotonic()
        rt.fps = float(getattr(perf, "fps", 0.0) or 0.0) or tap_fps
        server.broadcast_patch(engine.commit())
        return True

    GLib.timeout_add(250, tick)

    port = server.start()
    if args.engine_json:
        _write_engine_json(args.engine_json, port, token)
    print(f"[RedCast][api] listening on 127.0.0.1:{port} (api 1)", flush=True)

    if not args.no_auto_prepare:
        prep.start()
    else:
        rt.ready = not bool(__import__("nvbroadcast.video.engine_prep", fromlist=["x"]).needed_at_startup())

    for sig in (signal.SIGINT, signal.SIGTERM):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, lambda: (loop.quit(), False)[1])
    try:
        loop.run()
    finally:
        server.stop()
        hub.stop()
        try:
            app.do_shutdown()
        except Exception as exc:
            print(f"[RedCast][api] shutdown: {type(exc).__name__}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
