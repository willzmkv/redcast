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
    monkeypatch.setattr(amd_ep, "_model_usable", lambda *a: True)
    chain = amd_ep.migraphx_providers("/m/isnet-general-use.onnx")
    assert chain[0][0] == "MIGraphXExecutionProvider"
    assert chain[0][1]["migraphx_fp16_enable"] == 0
    assert chain[-1] == "CPUExecutionProvider"


def test_providers_none_when_model_probe_fails(monkeypatch, tmp_path):
    monkeypatch.setattr(amd_ep, "migraphx_usable", lambda: (True, "ok"))
    monkeypatch.setattr(amd_ep, "detect_gfx", lambda: "gfx90c")
    monkeypatch.setattr(amd_ep, "_cache_dir", lambda: tmp_path)
    monkeypatch.setattr(amd_ep, "_model_usable", lambda *a: False)
    assert amd_ep.migraphx_providers("/m/isnet.onnx") is None
