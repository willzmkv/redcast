"""AMD execution-provider selection (ROCm/MIGraphX) with a crash-safe probe.

GPU failures on ROCm are often hard aborts (XNACK assertion, missing kernels),
not Python exceptions, so usability is decided in a throw-away child process
and the verdict is cached on disk per (onnxruntime build, gfx target).
"""

from __future__ import annotations

import functools
import json
import threading
import os
import shutil
import subprocess
import sys
from pathlib import Path

# Integrated Vega reports gfx90c, which ROCm kernels do not ship for;
# gfx900 kernels run on it.
_HSA_OVERRIDES = {"gfx90c": "9.0.0"}

_PROBE_TIMEOUT_S = 120
PRECISIONS = ("fp32", "fp16")
_precision = "fp32"


def set_precision(precision: str) -> None:
    """Select the numeric precision used by MIGraphX sessions (default fp32)."""
    global _precision
    _precision = precision if precision in PRECISIONS else "fp32"


def get_precision() -> str:
    return _precision

_MODEL_PROBE_TIMEOUT_S = 1200  # first MIGraphX graph compile of a 1024px model
_MODEL_CHILD_CODE = (
    "import sys, numpy as np, onnxruntime as ort\n"
    "so = ort.SessionOptions(); so.log_severity_level = 3\n"
    "s = ort.InferenceSession(sys.argv[1], so, providers=[('MIGraphXExecutionProvider', "
    "{'device_id': 0, 'migraphx_fp16_enable': int(sys.argv[3] == 'fp16'), "
    "'migraphx_model_cache_dir': sys.argv[2]})])\n"
    "assert s.get_providers()[0] == 'MIGraphXExecutionProvider'\n"
    "i = s.get_inputs()[0]\n"
    "shape = [d if isinstance(d, int) else 1 for d in i.shape]\n"
    "s.run(None, {i.name: np.zeros(shape, np.float32)})\n"
    "print('REDCAST_MIGRAPHX_OK', flush=True)\n"
    "import os; os._exit(0)\n"
)
_CHILD_CODE = (
    "import numpy as np, onnxruntime as ort\n"
    "from nvbroadcast.runtime.probe import probe_model_bytes\n"
    "so = ort.SessionOptions(); so.log_severity_level = 3\n"
    "s = ort.InferenceSession(probe_model_bytes(), so, "
    "providers=['MIGraphXExecutionProvider'])\n"
    "assert s.get_providers()[0] == 'MIGraphXExecutionProvider'\n"
    "s.run(None, {'input': np.zeros((1, 4), np.float32)})\n"
    "print('REDCAST_MIGRAPHX_OK', flush=True)\n"
    "import os; os._exit(0)\n"
)


def _cache_dir() -> Path:
    base = os.environ.get("XDG_CACHE_HOME") or str(Path.home() / ".cache")
    path = Path(base) / "redcast" / "migraphx"
    path.mkdir(parents=True, exist_ok=True)
    return path


@functools.lru_cache(maxsize=1)
def detect_gfx() -> str:
    """Return the first AMD gfx target reported by rocminfo ('' if none)."""
    exe = shutil.which("rocminfo") or "/opt/rocm/bin/rocminfo"
    try:
        out = subprocess.run([exe], capture_output=True, text=True, timeout=20).stdout
    except (OSError, subprocess.SubprocessError):
        return ""
    for line in out.splitlines():
        token = line.strip().split()[-1] if line.strip() else ""
        if line.strip().startswith("Name:") and token.startswith("gfx") and token != "gfx000":
            return token
    return ""


def child_env(gfx: str) -> dict[str, str]:
    env = dict(os.environ)
    prepare_cupy_env()
    if "CUPY_CACHE_DIR" in os.environ:
        env["CUPY_CACHE_DIR"] = os.environ["CUPY_CACHE_DIR"]
    override = _HSA_OVERRIDES.get(gfx)
    if override and "HSA_OVERRIDE_GFX_VERSION" not in env:
        env["HSA_OVERRIDE_GFX_VERSION"] = override
    return env


def apply_hsa_override(gfx: str) -> None:
    """Set the HSA override in this process; must run before ORT loads ROCm."""
    override = _HSA_OVERRIDES.get(gfx)
    if override:
        os.environ.setdefault("HSA_OVERRIDE_GFX_VERSION", override)


_availability_lock = threading.Lock()
_availability: bool | None = None


def gpu_inference_known() -> bool:
    """True once the availability verdict exists (no probing)."""
    return _availability is not None


def gpu_inference_available() -> bool:
    """True when neural inference can run on a ROCm GPU through MIGraphX.

    Single-flight: concurrent callers (the startup warm-up thread and the first
    effects construction) share one probe instead of launching two children.
    """
    global _availability
    if _availability is not None:
        return _availability
    with _availability_lock:
        if _availability is None:
            if os.environ.get("REDCAST_AMD_EP", "1") == "0":
                _availability = False
            else:
                _availability = migraphx_usable()[0]
        return _availability


_NEGATIVE_TTL_S = 3600.0   # a failed probe is retried after an hour


def _read_verdict(path: Path, key: str) -> bool | None:
    """Cached verdict for ``key``; failures expire so a transient error heals."""
    import time

    try:
        cached = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if cached.get("key") != key:
        return None
    if cached.get("ok"):
        return True
    if time.time() - float(cached.get("ts", 0)) > _NEGATIVE_TTL_S:
        return None
    return False


def _write_verdict(path: Path, key: str, ok: bool, detail: str = "") -> None:
    import time

    try:
        path.write_text(json.dumps({"key": key, "ok": ok, "detail": detail,
                                    "ts": time.time()}), encoding="utf-8")
    except OSError:
        pass


def warm_probe_async() -> None:
    """Resolve the AMD GPU verdict in the background at app start."""
    import threading

    threading.Thread(target=gpu_inference_available, daemon=True,
                     name="redcast-amd-probe").start()


def migraphx_usable() -> tuple[bool, str]:
    """True when MIGraphX EP can run a tiny graph; verdict cached on disk."""
    try:
        import onnxruntime as ort
    except ImportError:
        return False, "onnxruntime ausente"
    if "MIGraphXExecutionProvider" not in ort.get_available_providers():
        return False, "MIGraphX EP indisponível neste onnxruntime"
    gfx = detect_gfx()
    if not gfx:
        return False, "nenhuma GPU ROCm detectada"
    key = f"{ort.__version__}|{gfx}"
    verdict_file = _cache_dir() / "probe.json"
    known = _read_verdict(verdict_file, key)
    if known is not None:
        return known, "cache"
    try:
        done = subprocess.run(
            [sys.executable, "-c", _CHILD_CODE], env=child_env(gfx),
            capture_output=True, text=True, timeout=_PROBE_TIMEOUT_S,
        )
        ok = "REDCAST_MIGRAPHX_OK" in done.stdout
        detail = "ok" if ok else f"código {done.returncode}: {done.stderr.strip()[-200:]}"
    except subprocess.TimeoutExpired:
        ok, detail = False, "timeout na sonda"  # negative verdicts expire (TTL)
    _write_verdict(verdict_file, key, ok, detail)
    return ok, detail


def _model_stamp(model_path: str, gfx: str, precision: str) -> str:
    import onnxruntime as ort

    return f"{Path(model_path).stat().st_size}|{gfx}|{precision}|{ort.__version__}"


def single_frame_cache(model_path: str, precision: str) -> Path:
    cache = _cache_dir() / Path(model_path).stem / precision
    cache.mkdir(parents=True, exist_ok=True)
    return cache


def single_frame_ready(model_path: str, precision: str | None = None) -> bool:
    """True when the engine for this model was compiled by the preparation step."""
    precision = precision or _precision
    gfx = detect_gfx()
    if not gfx or not Path(model_path).exists():
        return False
    cache = single_frame_cache(model_path, precision)
    return _read_verdict(cache / f"probe-{precision}.json",
                         _model_stamp(model_path, gfx, precision)) is True


def _model_usable(model_path: str, cache: Path, gfx: str, precision: str) -> bool:
    """Compile+run the real model once in a child (PREPARATION STEP ONLY).

    Never call this from the live app: a 1024px graph takes minutes to compile.
    A hard abort only kills the child.
    """
    verdict_file = cache / f"probe-{precision}.json"
    stamp = _model_stamp(model_path, gfx, precision)
    known = _read_verdict(verdict_file, stamp)
    if known is not None:
        return known
    try:
        done = subprocess.run(
            [sys.executable, "-c", _MODEL_CHILD_CODE, str(model_path), str(cache), precision],
            env=child_env(gfx), capture_output=True, text=True,
            timeout=_MODEL_PROBE_TIMEOUT_S,
        )
        ok = "REDCAST_MIGRAPHX_OK" in done.stdout
    except subprocess.TimeoutExpired:
        return False                            # not cached: retried next start
    _write_verdict(verdict_file, stamp, ok)
    return ok


def migraphx_providers(model_path: str, precision: str | None = None) -> list | None:
    """Provider list [MIGraphX, CPU] for a heavy model, or None when unusable."""
    ok, _detail = migraphx_usable()
    if not ok:
        return None
    gfx = detect_gfx()
    precision = precision or _precision
    cache = single_frame_cache(model_path, precision)
    if not single_frame_ready(model_path, precision):
        return None      # not prepared: CPU until the preparation step runs
    apply_hsa_override(gfx)
    return [
        ("MIGraphXExecutionProvider", {
            "device_id": 0,
            "migraphx_fp16_enable": int(precision == "fp16"),
            "migraphx_model_cache_dir": str(cache),
        }),
        "CPUExecutionProvider",
    ]


# ─── GPU post-processing (CuPy on ROCm) ─────────────────────────────────────

_POST_CHILD_CODE = (
    "import numpy as np, cupy as cp\n"
    "from cupyx.scipy import ndimage as cndi\n"
    "assert cp.cuda.runtime.is_hip, 'CuPy sem backend ROCm'\n"
    "a = cp.asarray(np.random.rand(64, 64).astype(np.float32))\n"
    "a8 = cp.clip(a * 255, 0, 255).astype(cp.uint8)\n"
    "a8 = cndi.grey_closing(a8, footprint=cp.ones((5, 5), bool))\n"
    "b = cndi.gaussian_filter(a8.astype(cp.float32), sigma=1.5, mode='mirror')\n"
    "cndi.binary_fill_holes(a8 > 30); cndi.label(a8 > 30)\n"
    "k = cp.RawKernel('extern \"C\" __global__ void k(float* x){x[threadIdx.x]*=2.0f;}', 'k')\n"
    "k((1,), (32,), (b,))\n"
    "cp.cuda.Stream.null.synchronize(); cp.asnumpy(b)\n"
    "print('REDCAST_CUPY_OK', flush=True)\n"
    "import os; os._exit(0)\n"
)

_post_lock = threading.Lock()
_post_available: bool | None = None


def cupy_cache_dir() -> Path:
    """Persistent CuPy kernel cache so hiprtc never compiles in a live session."""
    base = os.environ.get("XDG_CACHE_HOME") or str(Path.home() / ".cache")
    path = Path(base) / "redcast" / "cupy"
    path.mkdir(parents=True, exist_ok=True)
    return path


def prepare_cupy_env() -> None:
    """Point CuPy's kernel cache at the preparation-step cache (before import)."""
    if "CUPY_CACHE_DIR" not in os.environ:
        try:
            os.environ["CUPY_CACHE_DIR"] = str(cupy_cache_dir())
        except OSError:
            pass


def gpu_post_available() -> bool:
    """True when matte post-processing can run on the ROCm GPU through CuPy.

    Decided in a throw-away child (a HIP failure can hard-abort) and cached on
    disk per (CuPy build, gfx target); a negative verdict expires after an hour.
    ``REDCAST_GPU_POST=0`` forces the CPU path.
    """
    global _post_available
    if _post_available is not None:
        return _post_available
    with _post_lock:
        if _post_available is not None:
            return _post_available
        if os.environ.get("REDCAST_GPU_POST", "1") == "0" or not gpu_inference_available():
            _post_available = False
            return False
        build = ""
        try:
            from importlib import metadata
            for dist in metadata.distributions():
                name = (dist.metadata["Name"] or "").lower()
                if name.startswith("cupy-rocm"):
                    build = f"{name}=={dist.version}"
                    break
        except Exception:
            build = ""
        if not build:
            _post_available = False
            return False
        gfx = detect_gfx()
        key = f"{build}|{gfx}"
        verdict_file = _cache_dir() / "probe-cupy.json"
        known = _read_verdict(verdict_file, key)
        if known is None:
            prepare_cupy_env()
            try:
                done = subprocess.run(
                    [sys.executable, "-c", _POST_CHILD_CODE], env=child_env(gfx),
                    capture_output=True, text=True, timeout=_PROBE_TIMEOUT_S)
                known = "REDCAST_CUPY_OK" in done.stdout
                detail = "ok" if known else f"código {done.returncode}: {done.stderr.strip()[-200:]}"
            except subprocess.TimeoutExpired:
                known, detail = False, "timeout na sonda"
            _write_verdict(verdict_file, key, known, detail)
        _post_available = bool(known)
        return _post_available
