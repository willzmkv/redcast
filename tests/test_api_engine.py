"""Engine API v1: validation, setters, null window and the semantics of docs/rust/API.md 2.1."""

import json
import re
from pathlib import Path
from types import SimpleNamespace

import pytest

from nvbroadcast.api import null_window, patch, setters, validate
from nvbroadcast.api.cameras import CameraDirectory
from nvbroadcast.api.dispatcher import ApiEngine
from nvbroadcast.api.state import Runtime, read_state
from nvbroadcast.api.validate import ApiError
from nvbroadcast.core.config import AppConfig

SRC = Path(__file__).resolve().parents[1] / "src" / "nvbroadcast"
FIXTURE = Path(__file__).parent / "fixtures" / "api_state_sample.json"

DEVICES = [
    {"device": "/dev/video0", "name": "Logitech C922"},
    {"device": "net:rtsp://user:hunter2@192.168.1.50:554/live", "name": "Desk phone (network)"},
]
MODES = {"width": 1280, "height": 720, "fps": [15, 24, 30]}


def usb_modes(_device):
    return [MODES, {"width": 640, "height": 480, "fps": [30]}, {"width": 1920, "height": 1080, "fps": [30]}]


class FakeApp:
    """Just enough of NVBroadcastApp: setters change the config the way the real ones do."""

    def __init__(self):
        self.config = AppConfig()
        self.config.video.camera_device = "/dev/video0"
        self._streaming = False
        self._video_pipeline = None
        self._perf_monitor = SimpleNamespace(gpu_util=41, vram_total_mb=12288, fps=29.7)
        self._vcam_available = False
        self.calls = []

    def _log(self, name, *args):
        self.calls.append((name, *args))

    def set_mirror(self, v):
        self._log("set_mirror", v); self.config.video.mirror = v

    def set_fps(self, v):
        self._log("set_fps", v); self.config.video.fps = v

    def set_resolution(self, w, h):
        self._log("set_resolution", w, h); self.config.video.width, self.config.video.height = w, h

    def set_bg_removal(self, v):
        self._log("set_bg_removal", v); self.config.video.background_removal = v

    def set_bg_mode(self, v):
        self._log("set_bg_mode", v); self.config.video.background_mode = v

    def set_blur_intensity(self, v):
        self._log("set_blur_intensity", v); self.config.video.blur_intensity = v

    def set_lens(self, v):
        self._log("set_lens", v); self.config.video.lens_enabled = v

    def set_lens_param(self, name, v):
        self._log("set_lens_param", name, v)
        setattr(self.config.video, f"lens_{name}", v)
        self.config.video.lens_preset = "custom"

    def set_lens_preset(self, name):
        self._log("set_lens_preset", name)
        values = {"webcam": (0.45, 1.0, -0.2, 0.25), "phone": (0.85, 1.05, -0.3, 0.30), "portrait": (0.5, 1.45, 0.2, 0.30)}[name]
        v = self.config.video
        v.lens_preset, v.lens_enabled = name, True
        v.lens_distortion, v.lens_zoom, v.lens_vignette, v.lens_sharpen = values

    def switch_camera(self, device):
        self._log("switch_camera", device); self.config.video.camera_device = device

    def start_pipeline(self, device, fmt):
        self._log("start_pipeline", device, fmt); self._streaming = True; self._video_pipeline = object(); return True

    def stop_pipeline(self, *a, **k):
        self._log("stop_pipeline"); self._streaming = False; self._video_pipeline = None


class Hooks:
    prepared = []

    @staticmethod
    def prepare(only):
        Hooks.prepared.append(only); return True

    @staticmethod
    def cancel_prepare():
        pass

    @staticmethod
    def shutdown():
        Hooks.prepared.append("shutdown")


def make_engine(ready=True):
    app = FakeApp()
    rt = Runtime(version="test", ready=ready)
    cams = CameraDirectory(lister=lambda: DEVICES, usb_modes=usb_modes, bridge_device="bridge:stdin")
    eng = ApiEngine(app, rt, cams, Hooks)
    eng.prime()
    return app, eng


# ---- validation: the same cases as redcast-proto/src/paths.rs ----------------------------------

def test_ranges_are_inclusive_and_never_clamp():
    assert validate.validate("/video/lens/zoom", 1) == 1.0
    assert validate.validate("/video/lens/zoom", 2.5) == 2.5
    for bad in (0.99, 2.51, "2", None, True):
        with pytest.raises(ApiError) as e:
            validate.validate("/video/lens/zoom", bad)
        assert e.value.code == "invalid_value", bad


def test_integers_accept_whole_floats_only():
    assert validate.validate("/video/fps", 30) == 30
    assert validate.validate("/video/fps", 30.0) == 30 and isinstance(validate.validate("/video/fps", 30.0), int)
    for bad in (30.5, 4, 61, "30", True):
        with pytest.raises(ApiError):
            validate.validate("/video/fps", bad)


def test_enums_strings_and_unknown_paths():
    assert validate.validate("/video/background/mode", "blur") == "blur"
    with pytest.raises(ApiError):
        validate.validate("/video/background/mode", "Blur")
    with pytest.raises(ApiError):
        validate.validate("/audio/mic", "x" * 5000)
    with pytest.raises(ApiError) as e:
        validate.validate("/video/nope", 1)
    assert e.value.code == "invalid_params"


def test_every_settable_path_has_a_setter():
    assert setters.missing_setters() == []
    extra = set(setters.SETTERS) - set(validate.settable_paths())
    assert not extra, f"setters for paths that are not in the table: {extra}"


# ---- null window -----------------------------------------------------------------------------------

def test_null_window_covers_every_window_member_app_py_uses():
    names = set(re.findall(r"self\._window\.([A-Za-z_]+)", (SRC / "app.py").read_text(encoding="utf-8")))
    window = null_window.NullWindow()
    missing = []
    for name in sorted(names):
        try:
            getattr(window, name)
        except AttributeError:
            missing.append(name)
    assert not missing, f"app.py uses window members NullWindow lacks: {missing}"


def test_null_window_is_not_a_catch_all():
    w = null_window.NullWindow()
    with pytest.raises(AttributeError):
        w.some_new_member
    assert w._mode_availability_ready is True and w._streaming is False
    assert w.get_visible() is False
    w.preview_wanted = True
    assert w.get_visible() is True


# ---- state --------------------------------------------------------------------------------------------

def test_state_never_contains_the_camera_address():
    app, eng = make_engine()
    app.config.video.camera_device = DEVICES[1]["device"]
    dump = json.dumps(eng.snapshot())
    assert "hunter2" not in dump and "192.168" not in dump and "rtsp" not in dump
    state = json.loads(dump)
    assert state["video"]["camera"] == "net0"
    assert [c["id"] for c in state["cameras"]] == ["dev0", "net0"]
    assert all("device" not in c for c in state["cameras"])


def test_state_matches_the_committed_sample_and_the_rust_types():
    app, eng = make_engine()
    sample = eng.snapshot()
    if not FIXTURE.exists():
        FIXTURE.parent.mkdir(parents=True, exist_ok=True)
        FIXTURE.write_text(json.dumps(sample, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    assert json.loads(FIXTURE.read_text(encoding="utf-8")) == sample, (
        "api_state_sample.json is stale; delete it and rerun this test to regenerate, then run the Rust tests"
    )


# ---- semantics (docs/rust/API.md 2.1) --------------------------------------------------------------------

def test_set_returns_applied_then_the_patch_and_no_change_is_no_patch():
    app, eng = make_engine()
    result, ops = eng.handle("set", {"path": "/video/mirror", "value": False})
    assert result == {"ok": True, "applied": False}
    assert ops == [{"op": "replace", "path": "/video/mirror", "value": False}]
    result, ops = eng.handle("set", {"path": "/video/mirror", "value": False})
    assert result["applied"] is False and ops == []
    assert [c for c in app.calls if c[0] == "set_mirror"] == [("set_mirror", False)], "an unchanged value must not call the setter"


@pytest.mark.parametrize("path,value,code", [
    ("/video/lens/zoom", 3, "invalid_value"),
    ("/video/lens/zoom", "2", "invalid_value"),
    ("/video/nope", 1, "invalid_params"),
    ("/stream/fps", 1, "invalid_params"),
    ("/video/width", 1280, "invalid_params"),
    ("/video/background/mode", "Blur", "invalid_value"),
    ("/video/camera", "ghost", "invalid_value"),
])
def test_rejections_leave_the_engine_untouched(path, value, code):
    app, eng = make_engine()
    before = eng.snapshot()
    with pytest.raises(ApiError) as e:
        eng.handle("set", {"path": path, "value": value})
    assert e.value.code == code
    assert eng.snapshot() == before and app.calls == []


def test_set_with_missing_value_or_params_is_invalid_params():
    _, eng = make_engine()
    for params in ({"path": "/video/mirror"}, {"value": 1}, {"path": 3, "value": 1}):
        with pytest.raises(ApiError) as e:
            eng.handle("set", params)
        assert e.value.code == "invalid_params"


def test_integer_coercion_in_applied():
    _, eng = make_engine()
    result, ops = eng.handle("set", {"path": "/video/fps", "value": 24.0})
    assert result == {"ok": True, "applied": 24}
    assert ops == [{"op": "replace", "path": "/video/fps", "value": 24}]


def test_set_many_is_all_or_nothing_and_reports_the_index():
    app, eng = make_engine()
    before = eng.snapshot()
    items = [{"path": "/video/mirror", "value": False}, {"path": "/video/lens/zoom", "value": 99}]
    with pytest.raises(ApiError) as e:
        eng.handle("set.many", {"items": items})
    assert (e.value.code, e.value.data) == ("invalid_value", {"index": 1})
    assert eng.snapshot() == before and app.calls == []


def test_a_good_batch_is_one_patch():
    _, eng = make_engine()
    result, ops = eng.handle("set.many", {"items": [{"path": "/video/mirror", "value": False}, {"path": "/video/background/blur_intensity", "value": 0.2}]})
    assert result == {"ok": True, "applied": [False, 0.2]}
    assert {o["path"] for o in ops} == {"/video/mirror", "/video/background/blur_intensity"}


def test_width_and_height_only_together_and_as_a_camera_mode():
    app, eng = make_engine()
    with pytest.raises(ApiError) as e:
        eng.handle("set.many", {"items": [{"path": "/video/width", "value": 640}]})
    assert (e.value.code, e.value.data) == ("invalid_params", {"index": 0})
    with pytest.raises(ApiError) as e:
        eng.handle("set.many", {"items": [{"path": "/video/width", "value": 641}, {"path": "/video/height", "value": 480}]})
    assert e.value.code == "invalid_value"
    result, ops = eng.handle("set.many", {"items": [{"path": "/video/width", "value": 640}, {"path": "/video/height", "value": 480}]})
    assert result["applied"] == [640, 480]
    assert ("set_resolution", 640, 480) in app.calls
    assert {"/video/width", "/video/height", "/stream/width", "/stream/height"} == {o["path"] for o in ops}


def test_lens_rules():
    app, eng = make_engine()
    eng.handle("lens.preset", {"name": "webcam"})
    state = eng.snapshot()["video"]["lens"]
    assert state["preset"] == "webcam" and state["enabled"] is False, "a preset sets values but does not switch the lens on"
    assert state["distortion"] == 0.45
    _, ops = eng.handle("set", {"path": "/video/lens/sharpen", "value": 0.9})
    assert {o["path"] for o in ops} == {"/video/lens/sharpen", "/video/lens/preset"}
    eng.handle("lens.preset", {"name": "off"})
    lens = eng.snapshot()["video"]["lens"]
    assert lens["preset"] == "off" and lens["enabled"] is False and lens["sharpen"] == 0.9
    with pytest.raises(ApiError) as e:
        eng.handle("lens.preset", {"name": "fisheye"})
    assert e.value.code == "invalid_value"


def test_camera_select_uses_ids_never_devices():
    app, eng = make_engine()
    result, ops = eng.handle("camera.select", {"device": "net0"})
    assert result == {"ok": True}
    assert ("switch_camera", DEVICES[1]["device"]) in app.calls
    assert ops == [{"op": "replace", "path": "/video/camera", "value": "net0"}]
    assert "hunter2" not in json.dumps(ops)
    with pytest.raises(ApiError):
        eng.handle("camera.select", {"device": DEVICES[1]["device"]})


def test_stream_start_needs_a_ready_engine():
    app, eng = make_engine(ready=False)
    with pytest.raises(ApiError) as e:
        eng.handle("stream.start", {})
    assert e.value.code == "not_ready"
    app2, eng2 = make_engine(ready=True)
    _, ops = eng2.handle("stream.start", {})
    assert app2._streaming and any(o["path"] == "/stream/running" and o["value"] is True for o in ops)
    _, ops = eng2.handle("stream.stop", {})
    assert not app2._streaming


def test_unknown_method_is_unsupported():
    _, eng = make_engine()
    for name in ("no.such", "__init__", "_set"):
        with pytest.raises(ApiError) as e:
            eng.handle(name, {})
        assert e.value.code == "unsupported"


def test_setter_failures_do_not_leak_exception_text():
    app, eng = make_engine()

    def boom(_v):
        raise RuntimeError("could not open rtsp://user:hunter2@10.0.0.9/live")

    app.set_mirror = boom
    with pytest.raises(ApiError) as e:
        eng.handle("set", {"path": "/video/mirror", "value": False})
    assert e.value.code == "internal" and "hunter2" not in e.value.message


# ---- patch / diff ------------------------------------------------------------------------------------------

def test_diff_matches_the_rust_rules():
    assert patch.diff({"a": 1}, {"a": 1}) == []
    assert patch.diff({"a": 1, "b": {"c": [1]}}, {"a": 2, "b": {"c": [1, 2]}}) == [
        {"op": "replace", "path": "/a", "value": 2},
        {"op": "replace", "path": "/b/c", "value": [1, 2]},
    ]
    assert patch.diff({"a/b": 1}, {"a/b": 2}) == [{"op": "replace", "path": "/a~1b", "value": 2}]
    # 1 and 1.0 are different JSON numbers for the Rust side
    assert patch.diff({"x": 1}, {"x": 1.0}) == [{"op": "replace", "path": "/x", "value": 1.0}]
    assert patch.diff({"x": True}, {"x": 1}) != []
