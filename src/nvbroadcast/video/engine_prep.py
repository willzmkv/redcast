# RedCast - AMD fork of NVIDIA Broadcast for Linux, by willzmkv
# Original project: Copyright (c) 2026 doczeus (https://github.com/Hkshoonya), GPL-3.0-or-later
"""One-time preparation of the AMD GPU engines (runs BEFORE the app opens).

MIGraphX compiles a graph per input shape, which takes minutes. The live app
therefore never compiles: it only loads engines this step already built. The
step runs from the launcher (``python -m nvbroadcast.video.engine_prep``) or
from the start-up screen in the app, and its results are cached on disk, so it
only repeats after a driver / ONNX Runtime / model change.
"""

from __future__ import annotations

import os
import sys
from dataclasses import dataclass
from typing import Callable

from nvbroadcast.video import amd_ep, amd_rvm

# Quality presets reachable from the AMD GPU modes (no unused "ultra").
_MODE_PRESETS = ("performance", "balanced", "quality")
_PRECISIONS = ("fp32", "fp16")
_PREP_COMPILE_THREADS = "12"        # nothing else is running during preparation


@dataclass
class Engine:
    label: str
    ready: Callable[[], bool]
    build: Callable[[], None]


def infer_sizes(width: int, height: int) -> list[tuple[int, int]]:
    """Frame sizes the live pipeline can ask the matting network for.

    Inference never exceeds 720p; the lighter profiles run at half size.
    """
    base_h = min(max(height, 2), 720)
    base_w = int(round(width * base_h / max(height, 1))) & ~1
    base_h &= ~1
    sizes = [(base_w, base_h), (base_w // 2 & ~1, base_h // 2 & ~1)]
    src_half = (int(width) // 2 & ~1, int(height) // 2 & ~1)
    if src_half[1] <= 720:
        sizes.append(src_half)
    seen, ordered = set(), []
    for size in sizes:
        if size not in seen and size[0] >= 64 and size[1] >= 64:
            seen.add(size)
            ordered.append(size)
    return ordered


def rvm_engines(width: int, height: int,
                precisions: tuple[str, ...] = _PRECISIONS) -> list[Engine]:
    from nvbroadcast.video import effects

    gfx = amd_ep.detect_gfx()
    engines: list[Engine] = []
    for precision in precisions:
        for w, h in infer_sizes(width, height):
            seen = set()
            for name in _MODE_PRESETS:
                preset = effects.QUALITY_PRESETS[name]
                ratio = round(float(preset["downsample"]), 4)
                if (preset["model"], ratio) in seen:
                    continue
                seen.add((preset["model"], ratio))

                def base(p=preset):
                    return str(effects._download_model(p["model"], p["url"], p["sha256"]))

                def ready(p=preset, w=w, h=h, r=ratio, prec=precision):
                    return (amd_rvm.cache_path(base(p), h, w, r, prec, gfx)
                            / "meta.json").exists()

                def build(p=preset, w=w, h=h, r=ratio, prec=precision):
                    amd_rvm.compile_cache(base(p), h, w, r, prec, gfx,
                                          threads=_PREP_COMPILE_THREADS)

                engines.append(Engine(
                    f"RVM {name} {w}x{h} {precision}", ready, build))
    return engines


def gpu_post_engines() -> list[Engine]:
    """CuPy kernels of the GPU matte post-processing (hiprtc, cached on disk)."""
    from nvbroadcast.video import gpu_post_prep

    return [Engine("GPU post-processing kernels", gpu_post_prep.ready, gpu_post_prep.build)]


def single_frame_engine(model_key: str, precision: str) -> Engine:
    """Engine for IS-Net / BiRefNet (selected on demand, never at start-up)."""
    from nvbroadcast.video import effects

    info = effects.MODELS[model_key]

    def path():
        return str(effects._download_model(info["model"], info["url"], info["sha256"]))

    def ready():
        return amd_ep.single_frame_ready(path(), precision)

    def build():
        model = path()
        cache = amd_ep.single_frame_cache(model, precision)
        if not amd_ep._model_usable(model, cache, amd_ep.detect_gfx(), precision):
            raise RuntimeError(f"{info['name']} cannot run on this GPU")

    return Engine(f"{info['name']} {precision}", ready, build)


def missing(engines: list[Engine]) -> list[Engine]:
    out = []
    for engine in engines:
        try:
            if not engine.ready():
                out.append(engine)
        except Exception:
            out.append(engine)
    return out


def prepare(engines: list[Engine],
            on_progress: Callable[[int, int, str], None] | None = None,
            cancel: Callable[[], bool] | None = None) -> list[str]:
    """Build every engine in ``engines``; returns the labels that failed."""
    failed: list[str] = []
    total = len(engines)
    for index, engine in enumerate(engines):
        if cancel is not None and cancel():
            break
        if on_progress:
            on_progress(index, total, engine.label)
        try:
            engine.build()
        except Exception as exc:
            print(f"[RedCast] engine '{engine.label}' failed: {exc}", flush=True)
            failed.append(engine.label)
    if on_progress and not (cancel is not None and cancel()):
        on_progress(total, total, "")
    return failed


def camera_size_from_config() -> tuple[int, int]:
    try:
        from nvbroadcast.core.config import load_config

        video = load_config().video
        return int(video.width), int(video.height)
    except Exception:
        return 1280, 720


def needed_at_startup() -> list[Engine]:
    """Engines the app needs before its first window (empty if all prepared)."""
    if not amd_ep.gpu_inference_available():
        return []
    width, height = camera_size_from_config()
    return missing(rvm_engines(width, height) + gpu_post_engines())


def main(argv: list[str]) -> int:
    """``python -m nvbroadcast.video.engine_prep [--check] [WIDTH HEIGHT]``"""
    check_only = "--check" in argv
    sizes = [a for a in argv if a.isdigit()]
    width, height = ((int(sizes[0]), int(sizes[1])) if len(sizes) >= 2
                     else camera_size_from_config())
    if not amd_ep.gpu_inference_available():
        print("[RedCast] No usable AMD GPU runtime (ROCm/MIGraphX): nothing to prepare.")
        return 0
    todo = missing(rvm_engines(width, height) + gpu_post_engines())
    print(f"[RedCast] GPU engines: {len(todo)} to prepare for {width}x{height}")
    if check_only or not todo:
        return 1 if (check_only and todo) else 0

    def show(index, total, label):
        if label:
            print(f"[RedCast] [{index + 1}/{total}] preparing {label} ...", flush=True)

    failed = prepare(todo, on_progress=show)
    print("[RedCast] GPU engines ready" if not failed else
          f"[RedCast] failed: {', '.join(failed)}")
    return 1 if failed else 0


if __name__ == "__main__":
    os.environ.setdefault("MIGRAPHX_GPU_COMPILE_PARALLEL", _PREP_COMPILE_THREADS)
    sys.exit(main(sys.argv[1:]))
