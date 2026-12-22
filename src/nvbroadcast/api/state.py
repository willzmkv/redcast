# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Build the API ``EngineState`` (docs/rust/API.md section 4) from the app's config and live runtime.

Everything here only reads. Types are kept stable (floats stay floats, ints stay ints) so two reads of an
unchanged engine diff to nothing.
"""

from __future__ import annotations

import sys
from dataclasses import dataclass, field

from nvbroadcast.api import API_VERSION

# Only what this engine really implements; the UI hides the rest (API 6).
FEATURES = ["lens", "gpu_post", "preview", "background", "auto_frame", "eye_contact", "relighting", "beauty"]
MODE_KEYS = ("quality", "balanced", "fast")


@dataclass
class Runtime:
    """Facts the config does not hold. The daemon updates it; readers only look."""

    version: str = ""
    ready: bool = False
    prepare_needed: bool = False
    prepare_progress: float = 1.0
    prepare_engines: list = field(default_factory=list)
    gpu_name: str = ""
    gpu_backend: str = ""
    status: str = ""
    cpu_pct: float = 0.0
    fps: float = 0.0
    latency_ms: float = 0.0
    compiles_live: int = 0
    first_run: bool = False


def mode_of(config) -> str:
    """API quality mode from the app's ``mode_key`` / ``auto_mode``."""
    if config.auto_mode:
        return "auto"
    key = config.mode_key or ""
    for name in MODE_KEYS:
        if key.endswith("_" + name):
            return name
    if key.endswith("_perf") or key.endswith("_performance"):
        return "fast"
    return "quality"


def _f(value) -> float:
    return float(value)


def read_state(app, rt: Runtime, cameras) -> dict:
    cfg, v, a, h = app.config, app.config.video, app.config.audio, app.config.hotkeys
    entries = cameras.entries()
    public = cameras.public(entries)
    cam_id = next((e["id"] for e in entries if e["device"] == v.camera_device), "")
    if not cam_id and entries:
        cam_id = entries[0]["id"]  # the saved camera is gone: the app falls back to the first usable one
    pipeline = getattr(app, "_video_pipeline", None)
    running = bool(getattr(app, "_streaming", False)) and pipeline is not None
    perf = getattr(app, "_perf_monitor", None)
    gpu_pct = float(getattr(perf, "gpu_util", 0) or 0)
    vram = int(getattr(perf, "vram_total_mb", 0) or 0)
    cpu_mode = cfg.compositing == "cpu" or cfg.compute_focus == "cpu"
    return {
        "api": API_VERSION,
        "engine": {
            "name": "redcast-engine-py",
            "version": rt.version,
            "platform": "linux" if sys.platform.startswith("linux") else sys.platform,
            "gpu": {"name": rt.gpu_name, "backend": rt.gpu_backend, "precision": v.ai_precision, "vram_mb": vram},
            "ready": bool(rt.ready),
            "features": list(FEATURES),
            "modes": [{"key": k, "available": True, "reason": ""} for k in (*MODE_KEYS, "auto")],
        },
        "stream": {
            "capturing": running,  # this engine has one switch for both
            "running": running,
            "fps": round(_f(rt.fps), 1) if running else 0.0,
            "latency_ms": round(_f(rt.latency_ms), 1) if running else 0.0,
            "vcam": {"name": "RedCast Camera", "live": bool(running and getattr(app, "_vcam_available", False))},
            "bridge": {"url": "", "clients": 0},
            "width": int(v.width),
            "height": int(v.height),
            "cpu_mode": bool(cpu_mode),
            "engine_provider": "MIGraphXExecutionProvider" if not cpu_mode else "CPUExecutionProvider",
        },
        "stats": {
            "gpu_pct": gpu_pct,
            "cpu_pct": round(_f(rt.cpu_pct), 1),
            "compiles_live": int(rt.compiles_live),
        },
        "cameras": public,
        "prepare": {
            "needed": bool(rt.prepare_needed),
            "progress": _f(rt.prepare_progress),
            "engines": [dict(e) for e in rt.prepare_engines],
        },
        "video": {
            "camera": cam_id,
            "width": int(v.width), "height": int(v.height), "fps": int(v.fps),
            "mirror": bool(v.mirror), "shutter": "auto",
            "output_format": v.output_format, "vcam_device": v.vcam_device, "model": v.model,
            "quality": {"mode": mode_of(cfg), "preset": v.quality_preset, "precision": v.ai_precision},
            "background": {
                "enabled": bool(v.background_removal), "mode": v.background_mode, "image": v.background_image,
                "blur_intensity": _f(v.blur_intensity), "blur_dim": _f(v.blur_dim), "blur_desaturate": _f(v.blur_desaturate), "blur_kind": "gaussian",
                "edge": {
                    "dilate_size": int(v.edge.dilate_size), "blur_size": int(v.edge.blur_size),
                    "sigmoid_strength": _f(v.edge.sigmoid_strength), "sigmoid_midpoint": _f(v.edge.sigmoid_midpoint),
                },
                "edge_refine": bool(cfg.premium_edge_refine),
            },
            "auto_frame": {"enabled": bool(v.auto_frame), "zoom": _f(v.auto_frame_zoom), "mode": v.auto_frame_mode},
            "eye_contact": {
                "enabled": bool(v.eye_contact), "intensity": _f(v.eye_contact_intensity),
                "mode": v.eye_contact_mode, "status": _eye_status(app),
            },
            "relighting": {"enabled": bool(v.relighting), "intensity": _f(v.relighting_intensity)},
            "beauty": {
                "enabled": bool(v.beauty.enabled), "preset": v.beauty.preset,
                "skin_smooth": _f(v.beauty.skin_smooth), "denoise": _f(v.beauty.denoise),
                "enhance": _f(v.beauty.enhance), "sharpen": _f(v.beauty.sharpen), "edge_darken": _f(v.beauty.edge_darken),
            },
            "lens": {
                "enabled": bool(v.lens_enabled), "preset": v.lens_preset,
                "distortion": _f(v.lens_distortion), "zoom": _f(v.lens_zoom),
                "vignette": _f(v.lens_vignette), "sharpen": _f(v.lens_sharpen),
            },
            "advanced": {"ema_weight": _ema(app), "skip_interval": int(getattr(getattr(app, "_video_effects", None), "_skip_interval", 1) or 1)},
        },
        "audio": {
            "mic": a.mic_device, "speaker": a.speaker_device,
            "devices": {"inputs": [], "outputs": []},
            "noise_removal": bool(a.noise_removal), "noise_intensity": _f(a.noise_intensity),
            "noise_engine": a.noise_engine, "speaker_denoise": bool(a.speaker_denoise),
            "voice_fx": {
                "enabled": bool(a.voice_fx_enabled), "use_gpu": bool(a.voice_fx_use_gpu), "preset": a.voice_fx_preset,
                "bass_boost": _f(a.voice_fx_bass_boost), "treble": _f(a.voice_fx_treble), "warmth": _f(a.voice_fx_warmth),
                "compression": _f(a.voice_fx_compression), "gate_threshold": _f(a.voice_fx_gate_threshold), "gain": _f(a.voice_fx_gain),
            },
            "level_db": -90.0,
        },
        "recording": {"state": "idle", "has_audio": False, "last_path": "", "error": ""},
        "hotkeys": {
            "enabled": bool(h.enabled),
            "toggle_background": h.toggle_background, "toggle_auto_frame": h.toggle_auto_frame,
            "toggle_eye_contact": h.toggle_eye_contact, "toggle_mirror": h.toggle_mirror,
            "toggle_mic_noise": h.toggle_mic_noise,
            "status": {"active": False, "error": "", "display": {}},
        },
        "app": {
            "language": cfg.language, "autostart": bool(cfg.auto_start), "minimize_on_close": bool(cfg.minimize_on_close),
            "check_updates": bool(cfg.check_for_updates), "auto_idle": bool(cfg.auto_idle),
            "compute_gpu": int(cfg.compute_gpu), "compute_focus": cfg.compute_focus,
        },
    }


def _eye_status(app) -> str:
    try:
        return str(app._eye_contact.status or "")
    except Exception:
        return ""


def _ema(app) -> float:
    try:
        return float(app._video_effects._backend._ema_weight)
    except Exception:
        return 0.0
