# RedCast - AMD fork of NVIDIA Broadcast for Linux, by willzmkv
# Original project: Copyright (c) 2026 doczeus (https://github.com/Hkshoonya), GPL-3.0-or-later
"""RobustVideoMatting on AMD GPUs through MIGraphX.

MIGraphX needs static graphs: RVM's Resize takes downsample_ratio as a runtime
input and its recurrent states change shape after frame 1. For each
(model, height, width, ratio, precision) a fixed-shape copy of the model is
compiled in a child process (a hard ROCm abort cannot take the app down) and
cached on disk. Ready sessions live in a process-wide registry, so changing the
quality preset reuses engines that already exist instead of rebuilding them.
While an engine is still compiling for the first time the stock CPU session
keeps the picture going.
"""

from __future__ import annotations

import atexit
import json
import os
import shutil
import subprocess
import sys
import threading

from nvbroadcast.video import amd_ep

_COMPILE_THREADS = "4"


def build_fixed_rvm(base_path: str, height: int, width: int, ratio: float,
                    out_path: str) -> list[list[int]]:
    """Write a static-shape RVM ONNX; return the recurrent state shapes."""
    import numpy as np
    import onnx
    import onnxruntime as ort
    from onnx import numpy_helper

    so = ort.SessionOptions()
    so.log_severity_level = 3
    cpu = ort.InferenceSession(base_path, so, providers=["CPUExecutionProvider"])
    zero = np.zeros((1, 1, 1, 1), np.float32)
    ds = np.array([ratio], np.float32)
    outs = cpu.run(["pha", "r1o", "r2o", "r3o", "r4o"], {
        "src": np.zeros((1, 3, height, width), np.float32),
        "r1i": zero, "r2i": zero, "r3i": zero, "r4i": zero,
        "downsample_ratio": ds,
    })
    shapes = [list(o.shape) for o in outs[1:]]

    model = onnx.load(base_path)
    graph = model.graph

    def set_shape(value_info, dims):
        del value_info.type.tensor_type.shape.dim[:]
        for dim in dims:
            value_info.type.tensor_type.shape.dim.add().dim_value = int(dim)

    kept = []
    for value_info in graph.input:
        if value_info.name == "src":
            set_shape(value_info, (1, 3, height, width))
            kept.append(value_info)
        elif value_info.name in ("r1i", "r2i", "r3i", "r4i"):
            set_shape(value_info, shapes[int(value_info.name[1]) - 1])
            kept.append(value_info)
        elif value_info.name == "downsample_ratio":
            graph.initializer.append(numpy_helper.from_array(ds, "downsample_ratio"))
    del graph.input[:]
    graph.input.extend(kept)
    for value_info in graph.output:
        if value_info.name == "pha":
            set_shape(value_info, (1, 1, height, width))
    onnx.save(model, out_path)
    return shapes


def _child_main(argv: list[str]) -> None:
    """Child process: build the fixed model, compile it on MIGraphX, run once.

    Exits with ``os._exit`` right after reporting: ROCm can abort while the
    interpreter tears the session down, and that must not lose the verdict.
    """
    import numpy as np
    import onnxruntime as ort

    base, h, w, ratio, fixed, cache, precision, meta = argv
    h, w, ratio = int(h), int(w), float(ratio)
    shapes = build_fixed_rvm(base, h, w, ratio, fixed)
    so = ort.SessionOptions()
    so.log_severity_level = 3
    session = ort.InferenceSession(fixed, so, providers=[("MIGraphXExecutionProvider", {
        "device_id": 0,
        "migraphx_fp16_enable": int(precision == "fp16"),
        "migraphx_model_cache_dir": cache,
    })])
    assert session.get_providers()[0] == "MIGraphXExecutionProvider"
    feeds = {"src": np.zeros((1, 3, h, w), np.float32)}
    for i, shape in enumerate(shapes, 1):
        feeds[f"r{i}i"] = np.zeros(shape, np.float32)
    session.run(None, feeds)
    tmp = meta + ".tmp"
    with open(tmp, "w", encoding="utf-8") as handle:
        json.dump({"shapes": shapes}, handle)
    os.replace(tmp, meta)          # the meta file is the "complete" marker
    print("REDCAST_MIGRAPHX_OK", flush=True)
    sys.stdout.flush()
    os._exit(0)


# ─── process-wide state ─────────────────────────────────────────────────────

_state_lock = threading.Lock()
_registry: dict[tuple, tuple] = {}      # engine key -> (ort session, state shapes)
_building: set[tuple] = set()
_failed: dict[tuple, str] = {}          # engine key -> reason (until reset_failures)
_compile_locks: dict[str, threading.Lock] = {}
_prewarmed: set[tuple] = set()
_children: set[subprocess.Popen] = set()


def _kill_children() -> None:
    for child in list(_children):
        try:
            child.terminate()
        except OSError:
            pass


atexit.register(_kill_children)


def engines_building() -> bool:
    """True while the live app waits on a GPU engine compile."""
    with _state_lock:
        return bool(_building)


def reset_failures() -> None:
    """Allow failed engines to be retried (UI "try the GPU again")."""
    with _state_lock:
        _failed.clear()


def cache_path(base_path: str, height: int, width: int, ratio: float,
               precision: str, gfx: str = ""):
    """Cache folder for one (runtime, GPU, model, size, ratio, precision) engine."""
    import onnxruntime as ort
    from pathlib import Path

    return (amd_ep._cache_dir() / "rvm" / f"ort{ort.__version__}" / (gfx or "gpu")
            / precision / Path(base_path).stem
            / f"{width}x{height}_ds{int(round(ratio * 1000))}")


def compile_cache(base_path: str, height: int, width: int, ratio: float,
                  precision: str, gfx: str):
    """Ensure the fixed-shape engine is compiled and cached; return its folder.

    Runs the compile in a niced child process in its own session. A
    per-combination lock keeps the live app and the background prewarm from
    compiling the same graph twice inside this process.
    """
    cache = cache_path(base_path, height, width, ratio, precision, gfx)
    with _state_lock:
        lock = _compile_locks.setdefault(str(cache), threading.Lock())
    with lock:
        cache.mkdir(parents=True, exist_ok=True)
        fixed, meta = cache / "rvm_fixed.onnx", cache / "meta.json"
        if meta.exists():
            try:
                json.loads(meta.read_text(encoding="utf-8"))
                return cache
            except ValueError:
                meta.unlink(missing_ok=True)       # truncated: rebuild
        cmd = [sys.executable, "-m", "nvbroadcast.video.amd_rvm", str(base_path),
               str(height), str(width), str(ratio), str(fixed), str(cache),
               precision, str(meta)]
        nice = shutil.which("nice")
        if nice:
            cmd = [nice, "-n", "15", *cmd]          # stay below the live pipeline
        child = subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            start_new_session=True,
            env={**amd_ep.child_env(gfx),
                 # Cap kernel-compile threads so the live app keeps its cores.
                 "MIGRAPHX_GPU_COMPILE_PARALLEL":
                     os.environ.get("MIGRAPHX_GPU_COMPILE_PARALLEL", _COMPILE_THREADS)},
        )
        _children.add(child)
        try:
            out, err = child.communicate(timeout=amd_ep._MODEL_PROBE_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise RuntimeError("compile timed out") from None
        finally:
            _children.discard(child)
        if "REDCAST_MIGRAPHX_OK" not in out or not meta.exists():
            raise RuntimeError(f"code {child.returncode}: {err.strip()[-200:]}")
    return cache


def _open_engine(cache, precision: str, gfx: str):
    import onnxruntime as ort

    shapes = json.loads((cache / "meta.json").read_text(encoding="utf-8"))["shapes"]
    amd_ep.apply_hsa_override(gfx)
    so = ort.SessionOptions()
    so.log_severity_level = 3
    # Everything heavy runs on the GPU; do not park CPU cores on spin-waits.
    so.intra_op_num_threads = 1
    so.inter_op_num_threads = 1
    so.add_session_config_entry("session.intra_op.allow_spinning", "0")
    so.add_session_config_entry("session.inter_op.allow_spinning", "0")
    session = ort.InferenceSession(str(cache / "rvm_fixed.onnx"), so, providers=[
        ("MIGraphXExecutionProvider", {
            "device_id": 0,
            "migraphx_fp16_enable": int(precision == "fp16"),
            "migraphx_model_cache_dir": str(cache),
        }), "CPUExecutionProvider"])
    return session, shapes


class MigraphxRvmSession:
    """Drop-in for the RVM ORT session: GPU engine when ready, CPU while compiling."""

    # While an engine is compiling for the first time the CPU session only
    # refreshes the matte every Nth frame; the other frames reuse the last one.
    _CPU_REFRESH_EVERY = 4

    def __init__(self, base_path: str, cpu_session, precision: str | None = None):
        self._base = str(base_path)
        self._cpu = cpu_session
        self._precision = precision or amd_ep.get_precision()
        self._gfx = amd_ep.detect_gfx()
        self._last_provider = "CPUExecutionProvider"
        self._last_key: tuple | None = None
        self._held: dict[tuple, tuple] = {}
        self._cpu_calls = 0
        self._closed = False

    # --- ORT-session surface used by the RVM backend ---
    def get_providers(self):
        if self._last_provider == "CPUExecutionProvider":
            return ["CPUExecutionProvider"]
        return [self._last_provider, "CPUExecutionProvider"]

    def get_inputs(self):
        return self._cpu.get_inputs()

    def get_outputs(self):
        return self._cpu.get_outputs()

    def close(self) -> None:
        """Stop starting new builds for this backend (engines stay cached)."""
        self._closed = True

    # --- engine bookkeeping ---
    def _engine_key(self, key: tuple) -> tuple:
        return (self._base, self._precision, self._gfx, *key)

    def gpu_ready(self) -> bool:
        key = self._last_key
        with _state_lock:
            return key is not None and self._engine_key(key) in _registry

    def wait_gpu_ready(self, cancel=None, timeout: float = 1800.0) -> bool:
        """Block until the engine for the last-used size is ready.

        Returns False on failure, cancel or timeout. The caller keeps serving
        the previous backend meanwhile, so this never shows a degraded picture.
        """
        import time

        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            key = self._last_key
            if key is not None:
                ekey = self._engine_key(key)
                with _state_lock:
                    if ekey in _registry:
                        return True
                    if ekey in _failed:
                        return False
            if cancel is not None and cancel():
                return False
            time.sleep(0.25)
        return False

    def run(self, output_names, inputs):
        import numpy as np

        src = inputs["src"]
        height, width = int(src.shape[2]), int(src.shape[3])
        ratio = round(float(np.asarray(inputs["downsample_ratio"]).reshape(-1)[0]), 4)
        key = (height, width, ratio)
        ekey = self._engine_key(key)
        self._last_key = key
        start_build = False
        with _state_lock:
            entry = _registry.get(ekey)
            failed = ekey in _failed
            building = ekey in _building
            if entry is None and not failed and not building and not self._closed:
                _building.add(ekey)
                start_build = True
        if start_build:
            threading.Thread(target=self._build, args=(key,), daemon=True,
                             name="redcast-rvm-compile").start()
            building = True
        if entry is None:
            self._last_provider = "CPUExecutionProvider"
            if building:
                return self._run_cpu_throttled(key, output_names, inputs)
            return self._cpu.run(output_names, inputs)   # failed: full-rate CPU
        session, shapes = entry
        feeds = {"src": src}
        for i, shape in enumerate(shapes, 1):
            state = inputs[f"r{i}i"]
            feeds[f"r{i}i"] = (state if list(state.shape) == shape
                               else np.zeros(shape, np.float32))
        try:
            outs = session.run(output_names, feeds)
        except Exception as exc:
            print(f"[RedCast] MIGraphX RVM failed, falling back to CPU: {exc}", flush=True)
            with _state_lock:
                _registry.pop(ekey, None)
                _failed[ekey] = str(exc)[:200]
            self._last_provider = "CPUExecutionProvider"
            return self._cpu.run(output_names, inputs)
        self._held.pop(key, None)
        self._last_provider = "MIGraphXExecutionProvider"
        return outs

    def _run_cpu_throttled(self, key, output_names, inputs):
        names = tuple(output_names)
        held = self._held.get(key)
        self._cpu_calls += 1
        if held is not None and held[0] == names and self._cpu_calls % self._CPU_REFRESH_EVERY:
            return held[1]
        outs = self._cpu.run(output_names, inputs)
        self._held[key] = (names, outs)
        return outs

    def _build(self, key: tuple) -> None:
        height, width, ratio = key
        ekey = self._engine_key(key)
        try:
            cache = compile_cache(self._base, height, width, ratio,
                                  self._precision, self._gfx)
            session, shapes = _open_engine(cache, self._precision, self._gfx)
            with _state_lock:
                _registry[ekey] = (session, shapes)
            print(f"[RedCast] RVM {width}x{height} ratio {ratio} on GPU "
                  f"(MIGraphX, {self._precision})", flush=True)
        except Exception as exc:
            print(f"[RedCast] RVM GPU build failed for {key}: {exc}", flush=True)
            with _state_lock:
                _failed[ekey] = str(exc)[:200]
            return
        finally:
            with _state_lock:
                _building.discard(ekey)
        # The mode in use is ready; prepare the other quality modes for this
        # size so switching quality later never waits for a compile.
        if not self._closed:
            prewarm_async(width, height, self._precision)


def _mode_presets() -> list[tuple[str, dict]]:
    """Quality presets reachable from the AMD GPU modes (no unused 'ultra')."""
    from nvbroadcast.video import effects

    names = ("performance", "balanced", "quality")
    return [(name, effects.QUALITY_PRESETS[name]) for name in names
            if name in effects.QUALITY_PRESETS]


def prewarm(width: int, height: int, precision: str | None = None) -> None:
    """Compile every AMD-mode RVM preset for a frame size and its half size."""
    from nvbroadcast.video import effects

    precision = precision or amd_ep.get_precision()
    gfx = amd_ep.detect_gfx()
    sizes = [(width, height)]
    if width % 4 == 0 and height % 4 == 0:
        sizes.append((width // 2, height // 2))
    for w, h in sizes:
        seen = set()
        for name, preset in _mode_presets():
            combo = (preset["model"], round(float(preset["downsample"]), 4))
            if combo in seen:
                continue
            seen.add(combo)
            try:
                base = str(effects._download_model(preset["model"], preset["url"],
                                                   preset["sha256"]))
                if (cache_path(base, h, w, combo[1], precision, gfx)
                        / "meta.json").exists():
                    continue
                print(f"[RedCast] Preparing GPU engine for '{name}' at {w}x{h} "
                      f"(one-time)", flush=True)
                compile_cache(base, h, w, combo[1], precision, gfx)
            except Exception as exc:
                print(f"[RedCast] GPU engine for '{name}' not prepared: {exc}", flush=True)
    print(f"[RedCast] GPU engines ready for {width}x{height} ({precision})", flush=True)


def prewarm_async(width: int, height: int, precision: str) -> None:
    key = (width, height, precision)
    with _state_lock:
        if key in _prewarmed:
            return
        _prewarmed.add(key)
    threading.Thread(target=prewarm, args=(width, height, precision), daemon=True,
                     name="redcast-rvm-prewarm").start()


def rvm_gpu_enabled() -> bool:
    """True when RVM should run on a ROCm GPU through MIGraphX."""
    return amd_ep.gpu_inference_available()


if __name__ == "__main__":
    if sys.argv[1:2] == ["prewarm"]:
        # python -m nvbroadcast.video.amd_rvm prewarm 1280 720 [fp32|fp16]
        prewarm(int(sys.argv[2]), int(sys.argv[3]),
                sys.argv[4] if len(sys.argv) > 4 else None)
    else:
        _child_main(sys.argv[1:])
