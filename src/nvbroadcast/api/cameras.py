# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Camera directory: opaque ids for devices.

A device string of a phone is ``net:<url>`` and the url can hold credentials, so the API never shows
one. Ids are ``bridge0`` (host webcam piped in under WSL), ``dev<N>`` (``/dev/videoN``) and ``net<N>``
(position in the saved list, so they stay stable until a camera is removed).
"""

from __future__ import annotations

import re

COMMON_MODES = [
    {"w": 1920, "h": 1080, "fps": [30]},
    {"w": 1280, "h": 720, "fps": [30]},
    {"w": 640, "h": 480, "fps": [30]},
]


class CameraDirectory:
    """``lister`` returns ``[{"device", "name"}]`` (the app's camera list); ``usb_modes(device)`` the modes (``list_camera_modes``)."""

    def __init__(self, lister=None, usb_modes=None, bridge_device=None):
        if lister is None:
            from nvbroadcast.video import virtual_camera as vc

            lister = vc.list_camera_devices
            usb_modes = usb_modes or vc.list_camera_modes
            bridge_device = bridge_device or vc.BRIDGE_DEVICE
        self._lister = lister
        self._usb_modes = usb_modes
        self._bridge_device = bridge_device or "bridge:stdin"
        self._mode_cache: dict[str, list[dict]] = {}

    def refresh(self) -> None:
        clear = getattr(self._lister, "cache_clear", None)
        if clear:
            clear()
        self._mode_cache.clear()

    def entries(self) -> list[dict]:
        """``{"id", "label", "kind", "health", "modes", "device"}``; ``device`` must never be sent to a client."""
        out, net_index = [], 0
        for cam in self._lister():
            device, name = cam["device"], cam.get("name", "")
            if device == self._bridge_device:
                cid, kind = "bridge0", "bridge"
            elif device.startswith("net:"):
                cid, kind = f"net{net_index}", "network"
                net_index += 1
            else:
                match = re.search(r"(\d+)$", device)
                cid, kind = (f"dev{match.group(1)}" if match else f"dev{len(out)}"), "usb"
            modes = self._modes_for(device)
            out.append({"id": cid, "label": name or cid, "kind": kind, "health": "ok", "modes": modes, "device": device})
        return out

    def _modes_for(self, device: str) -> list[dict]:
        if device not in self._mode_cache:
            modes: list[dict] = []
            try:
                for m in (self._usb_modes(device) if self._usb_modes else []):
                    modes.append({"w": int(m["width"]), "h": int(m["height"]), "fps": sorted(int(f) for f in m.get("fps", [30]))})
            except Exception:
                modes = []
            self._mode_cache[device] = modes or [dict(m) for m in COMMON_MODES]
        return self._mode_cache[device]

    def id_for(self, device: str) -> str:
        for e in self.entries():
            if e["device"] == device:
                return e["id"]
        return ""

    def device_for(self, cam_id: str) -> str | None:
        for e in self.entries():
            if e["id"] == cam_id:
                return e["device"]
        return None

    @staticmethod
    def public(entries: list[dict]) -> list[dict]:
        return [{k: v for k, v in e.items() if k != "device"} for e in entries]
