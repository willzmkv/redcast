# RedCast - AMD fork of NVIDIA Broadcast for Linux, by willzmkv
# Original project: Copyright (c) 2026 doczeus (https://github.com/Hkshoonya), GPL-3.0-or-later
"""AMD GPU detection and live statistics.

Native Linux exposes everything through the amdgpu sysfs interface. Under WSL2
there is no DRM sysfs, so the GPU is described through rocminfo instead and live
utilisation is unavailable.
"""

from __future__ import annotations

import functools
import os
import re
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

_AMD_VENDOR = "0x1002"
_DRM = Path("/sys/class/drm")


@dataclass
class AmdGpu:
    index: int
    name: str
    memory_total_mb: int
    gfx: str
    driver_version: str
    sysfs: str = ""


def _read(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8", errors="replace").strip()
    except OSError:
        return ""


def _read_int(path: Path) -> int | None:
    value = _read(path)
    try:
        return int(value)
    except ValueError:
        return None


def _lspci_name(pci_slot: str) -> str:
    exe = shutil.which("lspci")
    if not exe or not pci_slot:
        return ""
    try:
        out = subprocess.run([exe, "-s", pci_slot, "-mm"], capture_output=True,
                             text=True, timeout=3).stdout
    except (OSError, subprocess.SubprocessError):
        return ""
    fields = re.findall(r'"([^"]*)"', out)
    # vendor, device are fields 2 and 3 of the machine-readable line
    return fields[2].strip() if len(fields) >= 3 else ""


def _rocminfo_gpus() -> list[dict]:
    exe = shutil.which("rocminfo") or "/opt/rocm/bin/rocminfo"
    try:
        out = subprocess.run([exe], capture_output=True, text=True, timeout=20).stdout
    except (OSError, subprocess.SubprocessError):
        return []
    gpus = []
    for block in re.split(r"\n\*{5,}\s*\n", out):
        if not re.search(r"Device Type:\s+GPU", block):
            continue
        name = re.search(r"Marketing Name:\s+(.+)", block)
        gfx = re.search(r"Name:\s+(gfx\w+)", block)
        pool = re.search(r"Segment:\s+GLOBAL; FLAGS: COARSE GRAINED\s+Size:\s+(\d+)", block)
        gpus.append({
            "name": name.group(1).strip() if name else "AMD GPU",
            "gfx": gfx.group(1) if gfx else "",
            "mb": int(pool.group(1)) // 1024 if pool else 0,
        })
    return gpus


def _sysfs_cards() -> list[Path]:
    cards = []
    for card in sorted(_DRM.glob("card[0-9]*")):
        if card.name.count("-"):
            continue
        if _read(card / "device" / "vendor").lower() == _AMD_VENDOR:
            cards.append(card)
    return cards


@functools.lru_cache(maxsize=1)
def _detect_amd_gpus_cached() -> tuple[AmdGpu, ...]:
    return tuple(_detect_amd_gpus())


def detect_amd_gpus() -> list[AmdGpu]:
    """AMD GPUs; hardware does not change at runtime, so rocminfo runs once."""
    return list(_detect_amd_gpus_cached())


def _detect_amd_gpus() -> list[AmdGpu]:
    """AMD GPUs, discrete first (largest VRAM), as used for the GPU selector."""
    roc = _rocminfo_gpus()
    gpus: list[AmdGpu] = []
    for card in _sysfs_cards():
        dev = card / "device"
        total = _read_int(dev / "mem_info_vram_total") or 0
        slot = os.path.basename(os.path.realpath(dev))
        name = _read(dev / "product_name") or _lspci_name(slot.split(":", 1)[-1])
        gfx = ""
        if len(roc) == len(_sysfs_cards()):
            match = roc[len(gpus)] if len(gpus) < len(roc) else {}
            gfx = match.get("gfx", "")
            name = name or match.get("name", "")
        gpus.append(AmdGpu(0, name or "AMD GPU", total >> 20, gfx,
                           _read(dev / "driver" / "module" / "version") or "amdgpu",
                           str(card)))
    if not gpus:  # WSL2 / no DRM sysfs
        for item in roc:
            gpus.append(AmdGpu(0, item["name"], item["mb"], item["gfx"], "ROCm"))
    gpus.sort(key=lambda g: g.memory_total_mb, reverse=True)
    for index, gpu in enumerate(gpus):
        gpu.index = index
    return gpus


def read_amd_stats(gpu: AmdGpu) -> tuple[int, int, int, int] | None:
    """(gpu_util_pct, vram_used_mb, vram_total_mb, temp_c), or None if unreadable."""
    if not gpu.sysfs:
        return None
    dev = Path(gpu.sysfs) / "device"
    util = _read_int(dev / "gpu_busy_percent")
    used = _read_int(dev / "mem_info_vram_used")
    total = _read_int(dev / "mem_info_vram_total")
    if util is None or used is None or total is None:
        return None
    temp = 0
    for hwmon in sorted(dev.glob("hwmon/hwmon*")):
        value = _read_int(hwmon / "temp1_input")
        if value is not None:
            temp = value // 1000
            break
    return util, used >> 20, total >> 20, temp
