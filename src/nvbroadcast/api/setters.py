# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Settable path -> engine setter (Appendix B of docs/rust/API.md, the "Setter" column).

Every function takes ``(ctx, value)`` with a value already validated against ``paths.json`` and runs on
the GLib main thread. ``ctx`` has ``app``, ``cameras`` (CameraDirectory) and ``rt`` (Runtime).
"""

from __future__ import annotations

from nvbroadcast.api.validate import ApiError, settable_paths


def _config_only(attr: str):
    def apply(ctx, value):
        from nvbroadcast.core.config import save_config

        setattr(ctx.app.config, attr, value)
        save_config(ctx.app.config)

    return apply


def _shutter(ctx, value):
    # the camera's exposure is only controlled by the Windows engine
    if value != "auto":
        raise ApiError("unsupported", "the shutter is only available in the Windows engine")


def _blur_kind(ctx, value):
    # the lens blur needs a depth model that only the Windows engine has
    if value != "gaussian":
        raise ApiError("unsupported", "the lens blur is only available in the Windows engine")


def _camera(ctx, value):
    device = ctx.cameras.device_for(value)
    if device is None:
        raise ApiError("invalid_value", "unknown camera device")
    ctx.app.switch_camera(device)


def _quality_mode(ctx, value):
    app = ctx.app
    if value == "auto":
        app.set_auto_mode_enabled(True)
        return
    app.set_auto_mode_enabled(False)
    app.apply_mode_key(f"vulkan_{value}")


def _hotkey(name: str):
    def apply(ctx, value):
        ok, message = ctx.app.set_hotkey_binding(name, value)
        if not ok:
            raise ApiError("invalid_value", f"/hotkeys/{name}: {message}")

    return apply


def _method(name: str, *fixed):
    """``app.<name>(*fixed, value)``"""

    def apply(ctx, value):
        getattr(ctx.app, name)(*fixed, value)

    return apply


def _build() -> dict:
    s = {
        "/video/camera": _camera,
        "/video/fps": _method("set_fps"),
        "/video/mirror": _method("set_mirror"),
        "/video/output_format": _method("set_output_format"),
        "/video/vcam_device": _method("set_vcam_device"),
        "/video/model": _method("set_model"),
        "/video/quality/mode": _quality_mode,
        "/video/quality/preset": _method("set_quality"),
        "/video/quality/precision": _method("set_precision"),
        "/video/background/enabled": _method("set_bg_removal"),
        "/video/background/mode": _method("set_bg_mode"),
        "/video/background/blur_intensity": _method("set_blur_intensity"),
        "/video/background/blur_dim": _method("set_blur_dim"),
        "/video/background/blur_desaturate": _method("set_blur_desaturate"),
        "/video/background/blur_kind": _blur_kind,
        "/video/shutter": _shutter,
        "/video/background/edge_refine": _method("set_edge_refine"),
        "/video/auto_frame/enabled": _method("set_autoframe"),
        "/video/auto_frame/zoom": _method("set_autoframe_zoom"),
        "/video/auto_frame/mode": _method("set_autoframe_mode"),
        "/video/eye_contact/enabled": _method("set_eye_contact"),
        "/video/eye_contact/intensity": _method("set_eye_contact_intensity"),
        "/video/eye_contact/mode": _method("set_eye_contact_mode"),
        "/video/relighting/enabled": _method("set_relighting"),
        "/video/relighting/intensity": _method("set_relighting_intensity"),
        "/video/beauty/enabled": _method("set_beautify"),
        "/video/lens/enabled": _method("set_lens"),
        "/video/advanced/ema_weight": _method("set_ema_weight"),
        "/video/advanced/skip_interval": _method("set_skip_interval"),
        "/audio/mic": _method("set_microphone"),
        "/audio/speaker": _method("set_speaker_device"),
        "/audio/noise_removal": _method("set_noise_removal"),
        "/audio/noise_intensity": _method("set_noise_intensity"),
        "/audio/noise_engine": _method("set_noise_engine"),
        "/audio/speaker_denoise": _method("set_speaker_denoise"),
        "/audio/voice_fx/enabled": _method("set_voice_fx_enabled"),
        "/audio/voice_fx/use_gpu": _method("set_voice_fx_use_gpu"),
        "/audio/voice_fx/preset": _method("set_voice_fx_preset"),
        "/hotkeys/enabled": _method("set_hotkeys_enabled"),
        "/app/compute_gpu": _method("set_compute_gpu"),
        "/app/compute_focus": _method("set_compute_focus"),
        "/app/auto_idle": _method("set_auto_idle"),
        "/app/autostart": _config_only("auto_start"),
        "/app/minimize_on_close": _config_only("minimize_on_close"),
        "/app/check_updates": _config_only("check_for_updates"),
        "/app/language": _config_only("language"),
    }
    for name in ("dilate_size", "blur_size", "sigmoid_strength", "sigmoid_midpoint"):
        s[f"/video/background/edge/{name}"] = _method("set_edge_param", name)
    for name in ("skin_smooth", "denoise", "enhance", "sharpen", "edge_darken", "preset"):
        s[f"/video/beauty/{name}"] = _method("set_beautify_param", name)
    for name in ("distortion", "zoom", "vignette", "sharpen"):
        s[f"/video/lens/{name}"] = _method("set_lens_param", name)
    for name in ("bass_boost", "treble", "warmth", "compression", "gate_threshold", "gain"):
        s[f"/audio/voice_fx/{name}"] = _method("set_voice_fx_param", name)
    for name in ("toggle_background", "toggle_auto_frame", "toggle_eye_contact", "toggle_mirror", "toggle_mic_noise"):
        s[f"/hotkeys/{name}"] = _hotkey(name)
    return s


SETTERS = _build()

# width and height are applied together by the engine through set_resolution (API 2.1 rule 8)
PAIR_PATHS = ("/video/width", "/video/height")


def missing_setters() -> list[str]:
    """Paths in the table that have no setter here (a test keeps this empty)."""
    return [p for p in settable_paths() if p not in SETTERS and p not in PAIR_PATHS]
