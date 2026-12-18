# RedCast - AMD/Vulkan fork of NV Broadcast
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya) - original NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
# Original author: doczeus | AI Powered
#
# RedCast additions: Vulkan compute compositing for AMD / Intel / any Vulkan GPU.
# Project: https://github.com/Hkshoonya/nvidia-broadcast-linux (upstream)
#
"""Vulkan compute alpha blend for GPUs without CUDA (AMD, Intel, ...).

One compute shader blends a BGRA foreground over a BGRA background with a
single-channel matte. Measured on a Radeon Vega 8 (Ryzen 7 5825U, Mesa RADV)
at 1080p: ~6 ms end to end (upload + dispatch + readback) against ~28 ms for
OpenCV on the CPU; most of that time is memory copies, not the shader itself.

The module never raises on import. ``vulkan_available()`` probes the system
once and every failure degrades to the CPU compositor in the caller.
"""

from __future__ import annotations

import os
import threading

import numpy as np

_WORKGROUP = 16

_WGSL = """
@group(0) @binding(0) var<storage, read> fg: array<u32>;
@group(0) @binding(1) var<storage, read> bg: array<u32>;
@group(0) @binding(2) var<storage, read> matte: array<u32>;   // u8 packed, 4 per word
@group(0) @binding(3) var<storage, read_write> outp: array<u32>;
struct Dim { w: u32, h: u32 };
@group(0) @binding(4) var<uniform> dim: Dim;

fn byte_of(p: u32, k: u32) -> f32 { return f32((p >> (8u * k)) & 255u); }

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= dim.w || g.y >= dim.h) { return; }
  let i = g.y * dim.w + g.x;
  let a = f32((matte[i >> 2u] >> (8u * (i & 3u))) & 255u) / 255.0;
  let f = fg[i];
  let b = bg[i];
  var packed = 0u;
  for (var k = 0u; k < 4u; k = k + 1u) {
    let v = byte_of(f, k) * a + byte_of(b, k) * (1.0 - a);
    packed = packed | (u32(clamp(v + 0.5, 0.0, 255.0)) << (8u * k));
  }
  outp[i] = packed;
}
"""

_probe_lock = threading.Lock()
_probe_result: tuple[bool, str] | None = None


def _pick_adapter(wgpu_module):
    """Choose the Vulkan adapter, honouring REDCAST_VULKAN_ADAPTER (index)."""
    adapters = [
        a for a in wgpu_module.gpu.enumerate_adapters_sync()
        if str(a.info.get("backend_type", "")) == "Vulkan"
    ]
    if not adapters:
        return None
    want = os.environ.get("REDCAST_VULKAN_ADAPTER", "").strip()
    if want.isdigit() and int(want) < len(adapters):
        return adapters[int(want)]
    # Prefer a discrete GPU, then integrated; never a CPU (llvmpipe) adapter.
    order = {"DiscreteGPU": 0, "IntegratedGPU": 1, "VirtualGPU": 2}
    usable = [a for a in adapters if str(a.info.get("adapter_type", "")) in order]
    usable.sort(key=lambda a: order[str(a.info.get("adapter_type", ""))])
    return usable[0] if usable else None


def vulkan_available() -> tuple[bool, str]:
    """Return (available, description). Cached; safe to call from any thread."""
    global _probe_result
    with _probe_lock:
        if _probe_result is not None:
            return _probe_result
        try:
            import wgpu  # noqa: F401
            adapter = _pick_adapter(wgpu)
            if adapter is None:
                _probe_result = (False, "no Vulkan GPU adapter found")
            else:
                _probe_result = (True, str(adapter.info.get("device", "Vulkan GPU")))
        except Exception as exc:  # wgpu missing, no loader, driver problem
            _probe_result = (False, f"{type(exc).__name__}: {exc}")
        return _probe_result


class VulkanBlender:
    """Alpha blend ``fg * a + bg * (1 - a)`` on the GPU for BGRA uint8 frames."""

    def __init__(self) -> None:
        import wgpu

        adapter = _pick_adapter(wgpu)
        if adapter is None:
            raise RuntimeError("no Vulkan GPU adapter found")
        self._wgpu = wgpu
        self.device_name = str(adapter.info.get("device", "Vulkan GPU"))
        self._dev = adapter.request_device_sync()
        usage = wgpu.BufferUsage
        self._usage = usage
        module = self._dev.create_shader_module(code=_WGSL)
        self._pipe = self._dev.create_compute_pipeline(
            layout="auto", compute={"module": module, "entry_point": "main"})
        self._size: tuple[int, int] | None = None
        self._buffers = None
        self._bind = None
        self._lock = threading.Lock()

    def _ensure(self, w: int, h: int) -> None:
        if self._size == (w, h):
            return
        u = self._usage
        n = w * h
        dev = self._dev
        b_fg = dev.create_buffer(size=n * 4, usage=u.STORAGE | u.COPY_DST)
        b_bg = dev.create_buffer(size=n * 4, usage=u.STORAGE | u.COPY_DST)
        b_a = dev.create_buffer(size=((n + 3) // 4) * 4, usage=u.STORAGE | u.COPY_DST)
        b_out = dev.create_buffer(size=n * 4, usage=u.STORAGE | u.COPY_SRC)
        b_dim = dev.create_buffer(size=16, usage=u.UNIFORM | u.COPY_DST)
        dev.queue.write_buffer(b_dim, 0, np.array([w, h, 0, 0], np.uint32).tobytes())
        entries = [
            {"binding": i, "resource": {"buffer": b, "offset": 0, "size": b.size}}
            for i, b in enumerate([b_fg, b_bg, b_a, b_out, b_dim])
        ]
        self._bind = dev.create_bind_group(
            layout=self._pipe.get_bind_group_layout(0), entries=entries)
        self._buffers = (b_fg, b_bg, b_a, b_out)
        self._size = (w, h)

    def blend(self, fg: np.ndarray, bg: np.ndarray, alpha: np.ndarray) -> np.ndarray:
        """Blend and return a new BGRA uint8 array (same shape as ``fg``)."""
        h, w = fg.shape[:2]
        if fg.shape != (h, w, 4) or bg.shape != (h, w, 4) or fg.dtype != np.uint8:
            raise ValueError("fg/bg must be HxWx4 uint8 and the same size")
        a8 = (np.clip(alpha, 0.0, 1.0) * 255.0).astype(np.uint8)
        if a8.shape != (h, w):
            raise ValueError("matte must be HxW")
        with self._lock:
            self._ensure(w, h)
            b_fg, b_bg, b_a, b_out = self._buffers
            q = self._dev.queue
            q.write_buffer(b_fg, 0, np.ascontiguousarray(fg))
            q.write_buffer(b_bg, 0, np.ascontiguousarray(bg))
            flat = a8.reshape(-1)
            pad = (-flat.size) % 4  # wgpu requires 4-byte aligned copies
            if pad:
                flat = np.concatenate([flat, np.zeros(pad, np.uint8)])
            q.write_buffer(b_a, 0, np.ascontiguousarray(flat))
            enc = self._dev.create_command_encoder()
            cp = enc.begin_compute_pass()
            cp.set_pipeline(self._pipe)
            cp.set_bind_group(0, self._bind)
            cp.dispatch_workgroups(
                (w + _WORKGROUP - 1) // _WORKGROUP, (h + _WORKGROUP - 1) // _WORKGROUP)
            cp.end()
            q.submit([enc.finish()])
            data = q.read_buffer(b_out)
        return np.frombuffer(data, dtype=np.uint8).reshape(h, w, 4).copy()
