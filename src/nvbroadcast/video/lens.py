# RedCast - AMD fork of NV Broadcast
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya) - original NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
# Original author: doczeus | AI Powered
#
"""Lens correction: webcam / phone optics closer to a prime lens on a camera body.

What it does (all optional, all sliders):

* distortion: undoes the barrel distortion of wide-angle webcam and phone lenses
  with a two-term radial (Brown) model, so straight lines stay straight and
  faces near the edges stop stretching;
* zoom: an equivalent-focal-length crop (longer lens, narrower view). It is a
  crop, not optics, so quality is best when the camera sends more pixels than
  the output size (a phone at 1080p feeding a 720p output loses nothing);
* vignette: darkens (positive) or lifts (negative) the corners;
* sharpen: a light 3x3 unsharp mask to bring back detail the lens and the MJPEG
  codec took away.

Not included: lateral chromatic aberration and per-lens calibration. They need
a measured profile of the specific lens.

The output frame has the same size as the input, so the matting engines
(compiled for fixed shapes) are unaffected. The remap is computed once per
parameter or size change on the host and applied per frame by one GPU kernel
(CuPy on ROCm) or ``cv2.remap`` when no GPU path is available.
"""

from __future__ import annotations

import threading

import cv2
import numpy as np

# Brown coefficients at distortion = +1 (normalised radius: 1 = image corner).
_K1_AT_FULL = -0.30
_K2_AT_FULL = 0.08
_VIGNETTE_AT_FULL = 0.45

PRESETS: dict[str, dict[str, float]] = {
    "off": dict(distortion=0.0, zoom=1.0, vignette=0.0, sharpen=0.0),
    "webcam": dict(distortion=0.45, zoom=1.0, vignette=-0.2, sharpen=0.25),
    "phone": dict(distortion=0.85, zoom=1.05, vignette=-0.3, sharpen=0.30),
    "portrait": dict(distortion=0.5, zoom=1.45, vignette=0.2, sharpen=0.30),
}
PRESET_LABELS = {
    "off": "Off",
    "webcam": "Webcam wide-angle fix",
    "phone": "Phone ultra-wide fix",
    "portrait": "DSLR portrait look (85 mm crop)",
}

_REMAP_KERNEL = r'''
extern "C" __global__ void lens_remap(
    const unsigned char* src, unsigned char* dst,
    const float* mx, const float* my, const float* gain,
    int width, int height, int use_gain)
{
    int idx = blockIdx.x * blockDim.x + threadIdx.x;
    if (idx >= width * height) return;
    float x = fminf(fmaxf(mx[idx], 0.0f), (float)(width - 1));
    float y = fminf(fmaxf(my[idx], 0.0f), (float)(height - 1));
    int x0 = (int)x, y0 = (int)y;
    int x1 = x0 + 1 < width ? x0 + 1 : x0;
    int y1 = y0 + 1 < height ? y0 + 1 : y0;
    float tx = x - (float)x0, ty = y - (float)y0;
    float g = use_gain ? gain[idx] : 1.0f;
    for (int c = 0; c < 3; ++c) {
        float v00 = (float)src[(y0 * width + x0) * 4 + c];
        float v01 = (float)src[(y0 * width + x1) * 4 + c];
        float v10 = (float)src[(y1 * width + x0) * 4 + c];
        float v11 = (float)src[(y1 * width + x1) * 4 + c];
        float top = v00 + (v01 - v00) * tx;
        float bottom = v10 + (v11 - v10) * tx;
        float v = (top + (bottom - top) * ty) * g;
        dst[idx * 4 + c] = (unsigned char)fminf(fmaxf(v + 0.5f, 0.0f), 255.0f);
    }
    dst[idx * 4 + 3] = 255;
}
'''

_SHARPEN_KERNEL = r'''
extern "C" __global__ void lens_sharpen(
    const unsigned char* src, unsigned char* dst,
    int width, int height, float amount)
{
    int idx = blockIdx.x * blockDim.x + threadIdx.x;
    if (idx >= width * height) return;
    int x = idx % width, y = idx / width;
    int xl = x > 0 ? x - 1 : x, xr = x + 1 < width ? x + 1 : x;
    int yu = y > 0 ? y - 1 : y, yd = y + 1 < height ? y + 1 : y;
    for (int c = 0; c < 3; ++c) {
        float center = (float)src[idx * 4 + c];
        float blur = (
            (float)src[(yu * width + xl) * 4 + c] + 2.0f * (float)src[(yu * width + x) * 4 + c]
            + (float)src[(yu * width + xr) * 4 + c]
            + 2.0f * (float)src[(y * width + xl) * 4 + c] + 4.0f * center
            + 2.0f * (float)src[(y * width + xr) * 4 + c]
            + (float)src[(yd * width + xl) * 4 + c] + 2.0f * (float)src[(yd * width + x) * 4 + c]
            + (float)src[(yd * width + xr) * 4 + c]
        ) * (1.0f / 16.0f);
        float v = center + amount * (center - blur);
        dst[idx * 4 + c] = (unsigned char)fminf(fmaxf(v + 0.5f, 0.0f), 255.0f);
    }
    dst[idx * 4 + 3] = 255;
}
'''

_kernels: dict[str, object] = {}
_kernel_lock = threading.Lock()


def _kernel(cp, name: str, source: str):
    with _kernel_lock:
        kernel = _kernels.get(name)
        if kernel is None:
            kernel = _kernels[name] = cp.RawKernel(source, name)
        return kernel


def brown_coefficients(distortion: float) -> tuple[float, float]:
    """(k1, k2) for a distortion slider in [-1, 1] (positive fixes barrel)."""
    d = float(np.clip(distortion, -1.0, 1.0))
    return _K1_AT_FULL * d, _K2_AT_FULL * d


def fill_zoom(k1: float, k2: float) -> float:
    """Smallest zoom that leaves no empty border for these coefficients."""
    return max(1.0, 1.0 + k1 + k2)


def build_maps(width: int, height: int, distortion: float, zoom: float,
               vignette: float) -> tuple[np.ndarray, np.ndarray, np.ndarray | None]:
    """Sampling maps (source x, source y) and an optional per-pixel gain.

    The output pixel at normalised radius r (image corner = 1) samples the
    source at r * (1 + k1 r^2 + k2 r^4) / zoom around the centre.
    """
    k1, k2 = brown_coefficients(distortion)
    z = max(1.0, float(zoom)) * fill_zoom(k1, k2)
    xs = (np.arange(width, dtype=np.float32) + 0.5 - width / 2.0)
    ys = (np.arange(height, dtype=np.float32) + 0.5 - height / 2.0)
    half_diagonal = float(np.hypot(width, height)) / 2.0
    dx = xs[None, :] / half_diagonal
    dy = ys[:, None] / half_diagonal
    r2 = dx * dx + dy * dy
    scale = (1.0 + k1 * r2 + k2 * r2 * r2) / z
    map_x = (dx * scale * half_diagonal + width / 2.0 - 0.5).astype(np.float32)
    map_y = (dy * scale * half_diagonal + height / 2.0 - 0.5).astype(np.float32)
    gain = None
    if abs(vignette) > 1e-3:
        gain = np.clip(1.0 - _VIGNETTE_AT_FULL * float(vignette) * r2, 0.0, 2.0
                       ).astype(np.float32)
    return map_x, map_y, gain


class LensCorrector:
    """Applies the lens settings to BGRA frames (numpy in, numpy out)."""

    def __init__(self, gpu_index: int = 0) -> None:
        self._gpu_index = gpu_index
        self._lock = threading.Lock()
        self.enabled = False
        self.distortion = 0.0
        self.zoom = 1.0
        self.vignette = 0.0
        self.sharpen = 0.0
        self._cupy = None
        self._gpu_tried = False
        self._maps_key: tuple | None = None
        self._maps_cpu: tuple | None = None
        self._maps_gpu: tuple | None = None
        self._gpu_failed = False

    # ── configuration ──────────────────────────────────────────────────────
    def configure(self, *, enabled: bool | None = None, distortion: float | None = None,
                  zoom: float | None = None, vignette: float | None = None,
                  sharpen: float | None = None) -> None:
        if enabled is not None:
            self.enabled = bool(enabled)
        if distortion is not None:
            self.distortion = float(np.clip(distortion, -1.0, 1.0))
        if zoom is not None:
            self.zoom = float(np.clip(zoom, 1.0, 2.5))
        if vignette is not None:
            self.vignette = float(np.clip(vignette, -1.0, 1.0))
        if sharpen is not None:
            self.sharpen = float(np.clip(sharpen, 0.0, 1.0))

    @property
    def is_identity(self) -> bool:
        return (abs(self.distortion) < 1e-3 and self.zoom <= 1.0 + 1e-3
                and abs(self.vignette) < 1e-3 and self.sharpen < 1e-3)

    # ── GPU path ───────────────────────────────────────────────────────────
    def _gpu_module(self):
        """CuPy when the AMD GPU post-processing path was proven, else None."""
        if self._gpu_tried:
            return self._cupy
        self._gpu_tried = True
        try:
            from nvbroadcast.video import amd_ep
            if amd_ep.gpu_post_available():
                amd_ep.prepare_cupy_env()
                import cupy
                self._cupy = cupy
        except Exception as exc:
            print(f"[RedCast] Lens correction GPU path unavailable: {exc}", flush=True)
            self._cupy = None
        return self._cupy

    def _maps(self, width: int, height: int):
        key = (width, height, round(self.distortion, 4), round(self.zoom, 4),
               round(self.vignette, 4))
        if key != self._maps_key:
            self._maps_cpu = build_maps(width, height, self.distortion, self.zoom,
                                        self.vignette)
            self._maps_gpu = None
            self._maps_key = key
        return self._maps_cpu

    def _apply_gpu(self, cp, frame: np.ndarray, width: int, height: int,
                   map_x, map_y, gain) -> np.ndarray:
        with cp.cuda.Device(self._gpu_index):
            if self._maps_gpu is None:
                self._maps_gpu = (
                    cp.asarray(map_x), cp.asarray(map_y),
                    cp.asarray(gain) if gain is not None else cp.zeros(1, cp.float32),
                )
            gx, gy, gg = self._maps_gpu
            src = cp.asarray(np.ascontiguousarray(frame))
            dst = cp.empty_like(src)
            total = width * height
            blocks = (total + 255) // 256
            _kernel(cp, "lens_remap", _REMAP_KERNEL)(
                (blocks,), (256,),
                (src, dst, gx, gy, gg, np.int32(width), np.int32(height),
                 np.int32(1 if gain is not None else 0)))
            if self.sharpen >= 1e-3:
                out = cp.empty_like(dst)
                _kernel(cp, "lens_sharpen", _SHARPEN_KERNEL)(
                    (blocks,), (256,),
                    (dst, out, np.int32(width), np.int32(height),
                     np.float32(self.sharpen)))
                dst = out
            return cp.asnumpy(dst)

    # ── CPU path ───────────────────────────────────────────────────────────
    def _apply_cpu(self, frame: np.ndarray, map_x, map_y, gain) -> np.ndarray:
        out = cv2.remap(frame, map_x, map_y, cv2.INTER_LINEAR,
                        borderMode=cv2.BORDER_REPLICATE)
        if gain is not None:
            out[:, :, :3] = np.clip(
                out[:, :, :3].astype(np.float32) * gain[:, :, None] + 0.5, 0, 255
            ).astype(np.uint8)
        if self.sharpen >= 1e-3:
            blur = cv2.GaussianBlur(out, (3, 3), 0)
            out = cv2.addWeighted(out, 1.0 + self.sharpen, blur, -self.sharpen, 0)
        out[:, :, 3] = 255
        return out

    # ── public ─────────────────────────────────────────────────────────────
    def process_frame_array(self, frame: np.ndarray, width: int, height: int) -> np.ndarray:
        """Return the corrected BGRA frame (the input itself when disabled)."""
        if not self.enabled or self.is_identity:
            return frame
        with self._lock:
            map_x, map_y, gain = self._maps(width, height)
            cp = None if self._gpu_failed else self._gpu_module()
            if cp is not None:
                try:
                    return self._apply_gpu(cp, frame, width, height, map_x, map_y, gain)
                except Exception as exc:
                    self._gpu_failed = True
                    print(f"[RedCast] Lens correction GPU failed, using CPU: {exc}",
                          flush=True)
            return self._apply_cpu(frame, map_x, map_y, gain)
