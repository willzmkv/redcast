# RedCast - AMD fork of NV Broadcast
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya) - original NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
# Original author: doczeus | AI Powered
#
"""Preparation step for the GPU matte post-processing (CuPy on ROCm).

CuPy compiles each kernel with hiprtc the first time it runs, and the cupyx
filters are specialised by footprint and kernel length, so every Dilate /
Softness / blur-strength slider value is a separate kernel. This module runs
the whole blur-mode pipeline once, over every slider value the UI allows, on
tiny dummy frames (kernels do not depend on the frame size) so that the
persistent kernel cache is full before the app opens. Nothing compiles in a
live session afterwards.

``python -m nvbroadcast.video.gpu_post_prep`` is the child process that
``engine_prep`` starts; a HIP failure can hard-abort, so it never runs in the
caller.
"""

from __future__ import annotations

import hashlib
import inspect
import json
import os
import subprocess
import sys
import time
from pathlib import Path

from nvbroadcast.video import amd_ep

# Bump when the prewarm sweep changes shape.
_SWEEP_VERSION = 1
_PROBE_SIZE = 128


def _cupy_build() -> str:
    from importlib import metadata

    for dist in metadata.distributions():
        name = (dist.metadata["Name"] or "").lower()
        if name.startswith("cupy-rocm"):
            return f"{name}=={dist.version}"
    return ""


def stamp() -> str:
    """Identity of everything the prewarmed kernels depend on."""
    from nvbroadcast.video import effects

    names = ("_refine_alpha_full_gpu", "_fill_small_internal_holes_gpu",
             "_gpu_gaussian2d", "_temporal_smooth_gpu", "_gpu_blur_bgra",
             "_composite_fused_gpu", "_blend_cupy_on_device")
    digest = hashlib.sha256()
    digest.update(effects._FUSED_COMPOSITE_KERNEL.encode())
    for name in names:
        digest.update(inspect.getsource(getattr(effects.VideoEffects, name)).encode())
    digest.update(f"{_SWEEP_VERSION}|{_cupy_build()}|{amd_ep.detect_gfx()}".encode())
    return digest.hexdigest()[:24]


def _marker() -> Path:
    return amd_ep.cupy_cache_dir() / "prepared.json"


def ready() -> bool:
    if not amd_ep.gpu_post_available():
        return True          # nothing to prepare: the app stays on the CPU path
    try:
        return json.loads(_marker().read_text(encoding="utf-8")).get("stamp") == stamp()
    except (OSError, ValueError):
        return False


def build() -> None:
    """Run the sweep in a child process and fail if it did not finish."""
    env = amd_ep.child_env(amd_ep.detect_gfx())
    done = subprocess.run([sys.executable, "-m", "nvbroadcast.video.gpu_post_prep"],
                          env=env, capture_output=True, text=True, timeout=3600)
    if "REDCAST_GPU_POST_PREPARED" not in done.stdout:
        tail = (done.stderr or done.stdout).strip()[-300:]
        raise RuntimeError(f"GPU post-processing kernels failed to compile: {tail}")


def _alpha_with_holes(np, size: int):
    a = np.zeros((size, size), np.float32)
    a[size // 8: size - size // 8, size // 4: size - size // 4] = 1.0
    a[size // 2, size // 2: size // 2 + 3] = 0.1        # tiny interior holes
    a[size // 3: size // 3 + 2, size // 2] = 0.05
    a[size // 8, ::7] = 0.5                              # ragged edge
    return a


def sweep() -> int:
    """Exercise every kernel the blur-mode GPU path can reach. Returns the count."""
    import numpy as np
    from nvbroadcast.video.effects import VideoEffects

    fx = VideoEffects(compositing="cpu")
    fx.set_compositing("vulkan")
    if not fx._gpu_post:
        raise RuntimeError("CuPy-ROCm is not active")
    cp = fx._cupy
    fx._bg_mode = "blur"
    size = _PROBE_SIZE
    alpha = cp.asarray(_alpha_with_holes(np, size))
    frame = cp.asarray(np.random.randint(0, 255, (size, size, 4), dtype=np.uint8))
    calls = 0
    with cp.cuda.Device(fx._gpu_index):
        # Edge refine: every Dilate (0..15) x Softness (1..25) the sliders allow.
        for dilate in range(0, 16):
            for softness in range(1, 26):
                fx.update_edge_params(dilate_size=dilate, blur_size=softness)
                fx._refine_alpha_full_gpu(alpha)
                calls += 1
        fx.update_edge_params(dilate_size=3, blur_size=5)

        # Temporal smoothing: first frame seeds, second runs the kernels.
        fx._prev_alpha_gpu = None
        fx._temporal_smooth_gpu(alpha)
        fx._temporal_smooth_gpu(cp.clip(alpha * 0.9, 0, 1))

        # Background blur strength is continuous; each radius is its own kernel.
        for dim, desat in ((0.0, 0.0), (0.5, 0.5)):
            fx._blur_dim, fx._blur_desaturate = dim, desat
            for step in range(0, 401):
                fx.intensity = step / 400.0
                fx._composite_fused_gpu(frame, alpha, size, size)
                calls += 1
        fx._blur_dim = fx._blur_desaturate = 0.0
        # Odd frame sizes blur at full resolution with the large radii.
        odd = cp.asarray(np.random.randint(0, 255, (size - 2, size - 2, 4), dtype=np.uint8))
        odd_alpha = cp.asarray(_alpha_with_holes(np, size - 2))
        for step in range(0, 401, 4):
            fx.intensity = step / 400.0
            fx._composite_fused_gpu(odd, odd_alpha, size - 2, size - 2)
            calls += 1

        # Remaining pieces: mirror flip, matte download, blend, u8 conversion.
        fx._composite_fused_gpu(frame, alpha, size, size, mirror=True)
        fx._store_final_matte_gpu(alpha, size, size, None)
        fx.latest_final_matte_u8(size, size)
        fx._blend_cupy_on_device(
            np.zeros((size, size, 4), np.uint8), np.zeros((size, size, 4), np.uint8),
            np.zeros((size, size), np.float32))
        cp.cuda.Stream.null.synchronize()
    return calls


def main() -> int:
    amd_ep.prepare_cupy_env()
    amd_ep.apply_hsa_override(amd_ep.detect_gfx())
    t0 = time.time()
    calls = sweep()
    _marker().write_text(json.dumps({"stamp": stamp(), "calls": calls,
                                     "seconds": round(time.time() - t0, 1)}),
                         encoding="utf-8")
    print(f"REDCAST_GPU_POST_PREPARED calls={calls} in {time.time() - t0:.1f}s", flush=True)
    sys.stdout.flush()
    os._exit(0)


if __name__ == "__main__":
    sys.exit(main())
