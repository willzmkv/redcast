"""RobustVideoMatting on AMD GPUs through MIGraphX.

MIGraphX needs static graphs: RVM's Resize takes downsample_ratio as a runtime
input and its recurrent states change shape after frame 1. For each
(height, width, ratio) a fixed-shape copy of the model is built in a child
process (a hard ROCm abort cannot take the app down) and the session wrapper
routes each call to it, running the stock CPU session only while that copy is
still compiling for the first time.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import threading

from nvbroadcast.video import amd_ep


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
    """Child process: build the fixed model, compile it on MIGraphX, run once."""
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
    with open(meta, "w", encoding="utf-8") as handle:
        json.dump({"shapes": shapes}, handle)
    print("REDCAST_MIGRAPHX_OK")


class MigraphxRvmSession:
    """Drop-in for the RVM ORT session: GPU for known sizes, CPU while compiling."""

    def __init__(self, base_path: str, cpu_session, precision: str | None = None):
        self._base = str(base_path)
        self._cpu = cpu_session
        self._precision = precision or amd_ep.get_precision()
        self._gfx = amd_ep.detect_gfx()
        self._lock = threading.Lock()
        self._ready: dict[tuple, tuple] = {}
        self._building: set[tuple] = set()
        self._failed: set[tuple] = set()
        self._last_provider = "CPUExecutionProvider"

    # ORT-session surface used by the RVM backend
    def get_providers(self):
        if self._last_provider == "CPUExecutionProvider":
            return ["CPUExecutionProvider"]
        return [self._last_provider, "CPUExecutionProvider"]

    def get_inputs(self):
        return self._cpu.get_inputs()

    def get_outputs(self):
        return self._cpu.get_outputs()

    def run(self, output_names, inputs):
        import numpy as np

        src = inputs["src"]
        height, width = int(src.shape[2]), int(src.shape[3])
        ratio = round(float(np.asarray(inputs["downsample_ratio"]).reshape(-1)[0]), 4)
        key = (height, width, ratio)
        with self._lock:
            entry = self._ready.get(key)
            if entry is None and key not in self._building and key not in self._failed:
                self._building.add(key)
                threading.Thread(target=self._build, args=(key,), daemon=True,
                                 name="redcast-rvm-compile").start()
        if entry is None:
            self._last_provider = "CPUExecutionProvider"
            return self._cpu.run(output_names, inputs)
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
            with self._lock:
                self._ready.pop(key, None)
                self._failed.add(key)
            self._last_provider = "CPUExecutionProvider"
            return self._cpu.run(output_names, inputs)
        self._last_provider = "MIGraphXExecutionProvider"
        return outs

    def _build(self, key: tuple) -> None:
        import onnxruntime as ort

        height, width, ratio = key
        try:
            cache = (amd_ep._cache_dir() / "rvm" / self._precision
                     / f"{width}x{height}_ds{int(ratio * 1000)}")
            cache.mkdir(parents=True, exist_ok=True)
            fixed, meta = cache / "rvm_fixed.onnx", cache / "meta.json"
            if not meta.exists():
                done = subprocess.run(
                    [sys.executable, "-m", "nvbroadcast.video.amd_rvm", self._base,
                     str(height), str(width), str(ratio), str(fixed), str(cache),
                     self._precision, str(meta)],
                    env=amd_ep.child_env(self._gfx), capture_output=True, text=True,
                    timeout=amd_ep._MODEL_PROBE_TIMEOUT_S,
                    # Compiling uses every core; stay below the live pipeline.
                    preexec_fn=(lambda: os.nice(15)) if hasattr(os, "nice") else None,
                )
                if "REDCAST_MIGRAPHX_OK" not in done.stdout:
                    raise RuntimeError(f"code {done.returncode}: {done.stderr.strip()[-200:]}")
            shapes = json.loads(meta.read_text(encoding="utf-8"))["shapes"]
            amd_ep.apply_hsa_override(self._gfx)
            so = ort.SessionOptions()
            so.log_severity_level = 3
            session = ort.InferenceSession(str(fixed), so, providers=[
                ("MIGraphXExecutionProvider", {
                    "device_id": 0,
                    "migraphx_fp16_enable": int(self._precision == "fp16"),
                    "migraphx_model_cache_dir": str(cache),
                }), "CPUExecutionProvider"])
            with self._lock:
                self._ready[key] = (session, shapes)
            print(f"[RedCast] RVM {width}x{height} ratio {ratio} on GPU "
                  f"(MIGraphX, {self._precision})", flush=True)
        except Exception as exc:
            print(f"[RedCast] RVM GPU build failed for {key}: {exc}", flush=True)
            with self._lock:
                self._failed.add(key)
        finally:
            with self._lock:
                self._building.discard(key)


def rvm_gpu_enabled() -> bool:
    """True when RVM should run on a ROCm GPU through MIGraphX."""
    return amd_ep.gpu_inference_available()


if __name__ == "__main__":
    _child_main(sys.argv[1:])
