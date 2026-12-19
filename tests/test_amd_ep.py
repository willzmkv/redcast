import pytest

from nvbroadcast.video import amd_ep


def test_hsa_override_for_vega_igpu(monkeypatch):
    monkeypatch.delenv("HSA_OVERRIDE_GFX_VERSION", raising=False)
    assert amd_ep.child_env("gfx90c")["HSA_OVERRIDE_GFX_VERSION"] == "9.0.0"
    assert "HSA_OVERRIDE_GFX_VERSION" not in amd_ep.child_env("gfx1101")


def test_user_hsa_override_wins(monkeypatch):
    monkeypatch.setenv("HSA_OVERRIDE_GFX_VERSION", "11.0.0")
    assert amd_ep.child_env("gfx90c")["HSA_OVERRIDE_GFX_VERSION"] == "11.0.0"


def test_providers_none_when_probe_fails(monkeypatch):
    monkeypatch.setattr(amd_ep, "migraphx_usable", lambda: (False, "x"))
    assert amd_ep.migraphx_providers("isnet.onnx") is None


def test_providers_chain_when_probe_ok(monkeypatch, tmp_path):
    monkeypatch.setattr(amd_ep, "migraphx_usable", lambda: (True, "ok"))
    monkeypatch.setattr(amd_ep, "detect_gfx", lambda: "gfx1101")
    monkeypatch.setattr(amd_ep, "_cache_dir", lambda: tmp_path)
    monkeypatch.setattr(amd_ep, "single_frame_ready", lambda *a, **k: True)
    chain = amd_ep.migraphx_providers("/m/isnet-general-use.onnx")
    assert chain[0][0] == "MIGraphXExecutionProvider"
    assert chain[0][1]["migraphx_fp16_enable"] == 0
    assert chain[-1] == "CPUExecutionProvider"


def test_providers_none_when_model_probe_fails(monkeypatch, tmp_path):
    monkeypatch.setattr(amd_ep, "migraphx_usable", lambda: (True, "ok"))
    monkeypatch.setattr(amd_ep, "detect_gfx", lambda: "gfx90c")
    monkeypatch.setattr(amd_ep, "_cache_dir", lambda: tmp_path)
    monkeypatch.setattr(amd_ep, "single_frame_ready", lambda *a, **k: False)
    assert amd_ep.migraphx_providers("/m/isnet.onnx") is None


def test_precision_defaults_to_fp32_and_rejects_unknown():
    amd_ep.set_precision("fp16")
    assert amd_ep.get_precision() == "fp16"
    amd_ep.set_precision("bogus")
    assert amd_ep.get_precision() == "fp32"


def test_fp16_flag_reaches_provider_options(monkeypatch, tmp_path):
    monkeypatch.setattr(amd_ep, "migraphx_usable", lambda: (True, "ok"))
    monkeypatch.setattr(amd_ep, "detect_gfx", lambda: "gfx1101")
    monkeypatch.setattr(amd_ep, "_cache_dir", lambda: tmp_path)
    monkeypatch.setattr(amd_ep, "single_frame_ready", lambda *a, **k: True)
    f16 = amd_ep.migraphx_providers("/m/isnet.onnx", "fp16")[0][1]
    f32 = amd_ep.migraphx_providers("/m/isnet.onnx", "fp32")[0][1]
    assert f16["migraphx_fp16_enable"] == 1 and f32["migraphx_fp16_enable"] == 0
    assert f16["migraphx_model_cache_dir"] != f32["migraphx_model_cache_dir"]


def test_inference_policy_follows_mode_not_compositor(monkeypatch):
    pytest.importorskip("cv2")
    from nvbroadcast.video import effects

    monkeypatch.setattr(amd_ep, "gpu_inference_available", lambda: True)
    assert effects._resolve_cpu_inference("cpu") is True       # CPU modes stay CPU
    assert effects._resolve_cpu_inference("vulkan") is False   # AMD GPU modes: GPU
    monkeypatch.setattr(amd_ep, "gpu_inference_available", lambda: False)
    assert effects._resolve_cpu_inference("vulkan") is True    # no ROCm: CPU + Vulkan blend
    assert effects._resolve_cpu_inference("cupy") is False


def test_negative_verdict_expires_but_positive_does_not(tmp_path):
    import json
    import time

    path = tmp_path / "v.json"
    amd_ep._write_verdict(path, "k", False)
    assert amd_ep._read_verdict(path, "k") is False
    path.write_text(json.dumps({"key": "k", "ok": False, "ts": time.time() - 7200}))
    assert amd_ep._read_verdict(path, "k") is None             # retried after TTL
    path.write_text(json.dumps({"key": "k", "ok": True, "ts": 0}))
    assert amd_ep._read_verdict(path, "k") is True
    assert amd_ep._read_verdict(path, "other-key") is None


def test_availability_probe_is_single_flight(monkeypatch):
    import threading

    monkeypatch.setattr(amd_ep, "_availability", None)
    calls = []
    gate = threading.Event()

    def slow_probe():
        calls.append(1)
        gate.wait(1)
        return True, "ok"

    monkeypatch.setattr(amd_ep, "migraphx_usable", slow_probe)
    results = []
    threads = [threading.Thread(target=lambda: results.append(amd_ep.gpu_inference_available()))
               for _ in range(4)]
    for th in threads:
        th.start()
    gate.set()
    for th in threads:
        th.join()
    assert results == [True] * 4 and len(calls) == 1
    assert amd_ep.gpu_inference_known() is True
    monkeypatch.setattr(amd_ep, "_availability", None)
