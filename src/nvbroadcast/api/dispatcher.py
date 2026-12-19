# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""API v1 methods and the semantics of docs/rust/API.md section 2.1.

Everything here runs on the GLib main thread (the server marshals each request there), so it may call
the app freely. State is snapshotted before and after a call; the difference is the ``state.patch``.
"""

from __future__ import annotations

import os
import re
import shutil
from pathlib import Path
from types import SimpleNamespace

from nvbroadcast.api.patch import diff, pointer_get
from nvbroadcast.api.setters import PAIR_PATHS, SETTERS
from nvbroadcast.api.state import Runtime, read_state
from nvbroadcast.api.validate import ApiError, is_resolution_path, validate

LENS_PRESET_NAMES = ("webcam", "phone", "portrait")
IMAGE_EXTENSIONS = (".png", ".jpg", ".jpeg", ".webp")
ADDRESS = re.compile(r"[A-Za-z][A-Za-z0-9+.-]*://\S+")


def _same(a, b) -> bool:
    return type(a) is type(b) and a == b


class ApiEngine:
    def __init__(self, app, rt: Runtime, cameras, hooks, cache_dir: Path | None = None):
        self.app = app
        self.rt = rt
        self.cameras = cameras
        self.hooks = hooks
        self.ctx = SimpleNamespace(app=app, cameras=cameras, rt=rt)
        self._cache_dir = cache_dir or Path.home() / ".cache" / "redcast" / "background"
        self._last: dict | None = None

    # -- state ---------------------------------------------------------------
    def snapshot(self) -> dict:
        return read_state(self.app, self.rt, self.cameras)

    def commit(self) -> list[dict]:
        """Diff against what clients last saw; the new snapshot becomes the reference."""
        new = self.snapshot()
        ops = diff(self._last, new) if self._last is not None else []
        self._last = new
        return ops

    def prime(self) -> None:
        self._last = self.snapshot()

    # -- dispatch ------------------------------------------------------------
    def handle(self, method: str, params) -> tuple[dict, list[dict]]:
        fn = getattr(self, "m_" + method.replace(".", "_"), None)
        if fn is None or method.startswith("_"):
            raise ApiError("unsupported", f"unknown method {method}")
        if params is None:
            params = {}
        if not isinstance(params, dict):
            raise ApiError("invalid_params", f"{method}: params must be an object")
        result = fn(params)
        return result, self.commit()

    # -- methods -------------------------------------------------------------
    def m_state_get(self, _p):
        self._last = self.snapshot()
        return self._last

    def m_set(self, p):
        return self._set([{"path": p.get("path"), "value": p.get("value", _MISSING)}], batch=False)

    def m_set_many(self, p):
        items = p.get("items")
        if not isinstance(items, list):
            raise ApiError("invalid_params", "set.many needs items")
        return self._set(items, batch=True)

    def m_lens_preset(self, p):
        name = p.get("name")
        if not isinstance(name, str):
            raise ApiError("invalid_params", "lens.preset needs a name")
        app, video = self.app, self.app.config.video
        if name == "off":
            app.set_lens(False)
            self._save_with(lambda c: setattr(c.video, "lens_preset", "off"))
            return {"ok": True}
        if name not in LENS_PRESET_NAMES:
            raise ApiError("invalid_value", "lens preset must be off, webcam, phone or portrait")
        was_enabled = bool(video.lens_enabled)
        app.set_lens_preset(name)
        if not was_enabled:
            app.set_lens(False)  # a preset sets values, it does not switch the lens on (API 2.1 rule 9)
        return {"ok": True}

    def m_stream_start(self, _p):
        if not self.rt.ready:
            raise ApiError("not_ready", "engines are still being prepared")
        app = self.app
        if getattr(app, "_streaming", False):
            return {"ok": True}
        cfg = app.config.video
        if not app.start_pipeline(cfg.camera_device, cfg.output_format) and not getattr(app, "_streaming", False):
            raise ApiError("camera_error", "the camera could not be opened")
        return {"ok": True}

    def m_stream_stop(self, _p):
        self.app.stop_pipeline()
        return {"ok": True}

    def m_camera_refresh(self, _p):
        self.cameras.refresh()
        return {"ok": True}

    def m_camera_select(self, p):
        device = p.get("device")
        if not isinstance(device, str):
            raise ApiError("invalid_params", "camera.select needs a device")
        self._set([{"path": "/video/camera", "value": device}], batch=False)
        return {"ok": True}

    def m_engine_prepare(self, p):
        only = p.get("only")
        if only is not None and not (isinstance(only, list) and all(isinstance(x, str) for x in only)):
            raise ApiError("invalid_params", "only must be a list of engine ids")
        return {"ok": True, "started": bool(self.hooks.prepare(only))}

    def m_engine_cancel_prepare(self, _p):
        self.hooks.cancel_prepare()
        return {"ok": True}

    def m_background_image(self, p):
        path = p.get("path")
        if not isinstance(path, str) or not path.lower().endswith(IMAGE_EXTENSIONS):
            raise ApiError("invalid_value", "background image must be a png, jpg or webp file")
        src = Path(path)
        if not src.is_file():
            raise ApiError("invalid_value", "background image file not found")
        self._cache_dir.mkdir(parents=True, exist_ok=True)
        dest = self._cache_dir / src.name
        if src.resolve() != dest.resolve():
            shutil.copyfile(src, dest)
        self.app.set_bg_image(str(dest))
        return {"ok": True, "image": str(dest)}

    def m_logs_tail(self, p):
        lines = p.get("lines")
        if isinstance(lines, bool) or not isinstance(lines, int) or lines < 0:
            raise ApiError("invalid_params", "lines must be a whole number")
        from nvbroadcast.core.constants import LOG_FILE

        try:
            text = Path(LOG_FILE).read_text(encoding="utf-8", errors="replace")
        except OSError:
            text = ""
        tail = text.splitlines()[-min(lines, 500):] if lines else []
        return {"lines": [ADDRESS.sub("<address>", line) for line in tail]}

    def m_shutdown(self, _p):
        self.hooks.shutdown()
        return {"ok": True}

    # -- set -----------------------------------------------------------------
    def _save_with(self, fn) -> None:
        from nvbroadcast.core.config import save_config

        fn(self.app.config)
        save_config(self.app.config)

    def _set(self, items: list, batch: bool) -> dict:
        checked: list[tuple[str, object]] = []
        for i, item in enumerate(items):
            try:
                if not isinstance(item, dict) or not isinstance(item.get("path"), str) or item.get("value", _MISSING) is _MISSING:
                    raise ApiError("invalid_params", "each item needs a path and a value")
                path = item["path"]
                value = validate(path, item["value"])
                if path == "/video/camera":
                    self._check_camera(value)
                checked.append((path, value))
            except ApiError as e:
                if batch:
                    e.data = {"index": i}
                raise
        self._check_resolution(items, checked, batch)

        old = self.snapshot()
        pair: dict[str, int] = {}
        for path, value in checked:
            if path in PAIR_PATHS:
                pair[path] = value
                continue
            if _same(pointer_get(old, path), value):
                continue  # API 2.1 rule 5: no change, no work, no patch
            self._apply(path, value)
        if pair and (pair["/video/width"], pair["/video/height"]) != (old["video"]["width"], old["video"]["height"]):
            self._guard("/video/width", lambda: self.app.set_resolution(pair["/video/width"], pair["/video/height"]))
        applied = [v for _, v in checked]
        return {"ok": True, "applied": applied if batch else applied[0]}

    def _apply(self, path: str, value) -> None:
        self._guard(path, lambda: SETTERS[path](self.ctx, value))

    @staticmethod
    def _guard(path: str, fn) -> None:
        try:
            fn()
        except ApiError:
            raise
        except Exception as exc:  # never forward exception text: it can carry a camera address
            print(f"[RedCast][api] setter for {path} failed: {type(exc).__name__}", flush=True)
            raise ApiError("internal", f"{path}: the engine could not apply this setting")

    def _check_camera(self, cam_id) -> None:
        entry = next((e for e in self.cameras.entries() if e["id"] == cam_id), None)
        if entry is None:
            raise ApiError("invalid_value", "unknown camera device")
        if entry["health"] == "error":
            raise ApiError("camera_error", "the camera is not available")

    def _check_resolution(self, items: list, checked: list, batch: bool) -> None:
        first = next((i for i, it in enumerate(items) if is_resolution_path(it.get("path", ""))), None)
        if first is None:
            return
        got = {path: value for path, value in checked}
        data = {"index": first} if batch else None
        if not batch or not all(p in got for p in PAIR_PATHS):
            raise ApiError("invalid_params", "width and height are only accepted together in one set.many", data)
        cam_id = got.get("/video/camera") or self.snapshot()["video"]["camera"]
        entry = next((e for e in self.cameras.entries() if e["id"] == cam_id), None)
        w, h = got["/video/width"], got["/video/height"]
        if not entry or not any(m["w"] == w and m["h"] == h for m in entry["modes"]):
            raise ApiError("invalid_value", f"{w}x{h} is not a mode of the selected camera", data)


_MISSING = object()


def default_cache_dir() -> Path:
    return Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "redcast" / "background"
