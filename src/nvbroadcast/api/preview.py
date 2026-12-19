# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Preview frames for API clients (docs/rust/API.md section 5).

The pipeline hands the processed BGRA frame to :meth:`PreviewHub.push` on the GLib thread. Encoding
happens on this hub's own thread so the engine never waits for a socket or a JPEG. Per client only the
newest frame is kept (latest wins). Frames are never written anywhere.
"""

from __future__ import annotations

import struct
import threading
import time

HEADER = struct.Struct("<BBHIIQI")  # kind, stream, reserved, width, height, timestamp_us, seq  (24 bytes)
assert HEADER.size == 24

KIND_JPEG, KIND_BGRA8 = 1, 2
STREAM_PROCESSED = 0

MIN_FPS, MAX_FPS = 1, 60
MIN_WIDTH, MAX_WIDTH = 160, 3840
JPEG_QUALITY = 80


class ClientPreview:
    """What one connection asked for, and the newest frame waiting to be sent to it."""

    def __init__(self):
        self.cfg: dict | None = None
        self._frame: bytes | None = None
        self._lock = threading.Lock()
        self.seq = 0
        self.last_sent = 0.0

    def take(self) -> bytes | None:
        with self._lock:
            frame, self._frame = self._frame, None
            return frame

    def put(self, frame: bytes) -> None:
        with self._lock:
            self._frame = frame


def clamp_config(params: dict) -> dict:
    """Clamp a ``preview.configure`` request to what the engine will send."""
    from nvbroadcast.api.validate import ApiError

    fmt = params.get("format")
    if fmt not in ("jpeg", "bgra8"):
        raise ApiError("invalid_value", "format must be jpeg or bgra8")
    try:
        fps = int(params.get("max_fps"))
        width = int(params.get("max_width"))
    except (TypeError, ValueError):
        raise ApiError("invalid_params", "max_fps and max_width must be whole numbers")
    return {
        "max_fps": max(MIN_FPS, min(MAX_FPS, fps)),
        "max_width": max(MIN_WIDTH, min(MAX_WIDTH, width)),
        "format": fmt,
        # no raw source stream yet, so compare is not offered (features has no "compare")
        "compare": False,
    }


class PreviewHub:
    def __init__(self, is_live=lambda: True, on_demand_change=None):
        self._clients: dict[int, ClientPreview] = {}
        self._lock = threading.Lock()
        self._cv = threading.Condition()
        self._latest: tuple[bytes, int, int] | None = None
        self._is_live = is_live
        self._on_demand_change = on_demand_change
        self._started = time.monotonic()
        self._stop = False
        self._thread = threading.Thread(target=self._loop, name="api-preview", daemon=True)
        self._thread.start()

    # -- clients -------------------------------------------------------------
    def add(self, client_id: int) -> ClientPreview:
        cp = ClientPreview()
        with self._lock:
            self._clients[client_id] = cp
        return cp

    def remove(self, client_id: int) -> None:
        with self._lock:
            self._clients.pop(client_id, None)
        self._demand_changed()

    def configure(self, client_id: int, cfg: dict) -> None:
        with self._lock:
            cp = self._clients.get(client_id)
            if cp is not None:
                cp.cfg = cfg
        self._demand_changed()

    def wanted(self) -> bool:
        with self._lock:
            return any(c.cfg is not None for c in self._clients.values())

    def _demand_changed(self) -> None:
        if self._on_demand_change:
            self._on_demand_change(self.wanted())

    # -- frames --------------------------------------------------------------
    def push(self, frame: bytes, width: int, height: int) -> None:
        """Called on the GLib thread with a BGRA frame; keeps only the newest."""
        with self._cv:
            self._latest = (frame, width, height)
            self._cv.notify()

    def stop(self) -> None:
        self._stop = True
        with self._cv:
            self._cv.notify_all()

    def _loop(self) -> None:
        import cv2
        import numpy as np

        while not self._stop:
            with self._cv:
                while self._latest is None and not self._stop:
                    self._cv.wait(0.5)
                item, self._latest = self._latest, None
            if item is None or not self._is_live():
                continue
            frame, width, height = item
            now = time.monotonic()
            with self._lock:
                due = [c for c in self._clients.values()
                       if c.cfg and now - c.last_sent >= 1.0 / c.cfg["max_fps"]]
            if not due:
                continue
            try:
                bgra = np.frombuffer(frame, dtype=np.uint8).reshape(height, width, 4)
            except ValueError:
                continue
            cache: dict[tuple[int, str], tuple[int, bytes, int, int]] = {}
            for cp in due:
                cfg = cp.cfg
                key = (cfg["max_width"], cfg["format"])
                if key not in cache:
                    img = bgra
                    if width > cfg["max_width"]:
                        w = cfg["max_width"]
                        h = max(1, round(height * w / width))
                        img = cv2.resize(bgra, (w, h), interpolation=cv2.INTER_AREA)
                    h, w = img.shape[:2]
                    if cfg["format"] == "jpeg":
                        ok, buf = cv2.imencode(".jpg", np.ascontiguousarray(img[:, :, :3]), [cv2.IMWRITE_JPEG_QUALITY, JPEG_QUALITY])
                        if not ok:
                            continue
                        cache[key] = (KIND_JPEG, buf.tobytes(), w, h)
                    else:
                        cache[key] = (KIND_BGRA8, np.ascontiguousarray(img).tobytes(), w, h)
                kind, payload, w, h = cache[key]
                cp.seq = (cp.seq + 1) & 0xFFFFFFFF
                ts = int((time.monotonic() - self._started) * 1_000_000)
                cp.put(HEADER.pack(kind, STREAM_PROCESSED, 0, w, h, ts, cp.seq) + payload)
                cp.last_sent = now
