import numpy as np
import pytest

from nvbroadcast.video import amd_ep, amd_rvm


class _FakeSession:
    def __init__(self, tag):
        self.tag = tag
        self.last_feeds = None

    def run(self, names, feeds):
        self.last_feeds = feeds
        return [self.tag]

    def get_inputs(self):
        return []

    def get_outputs(self):
        return []


@pytest.fixture(autouse=True)
def _clean_state():
    for store in (amd_rvm._registry, amd_rvm._failed):
        store.clear()
    amd_rvm._building.clear()
    yield
    for store in (amd_rvm._registry, amd_rvm._failed):
        store.clear()
    amd_rvm._building.clear()


def _inputs(h=360, w=640, ratio=0.25):
    z = np.zeros((1, 1, 1, 1), np.float32)
    return {"src": np.zeros((1, 3, h, w), np.float32), "r1i": z, "r2i": z,
            "r3i": z, "r4i": z, "downsample_ratio": np.array([ratio], np.float32)}


def _wrapper(monkeypatch):
    monkeypatch.setattr(amd_ep, "detect_gfx", lambda: "gfx1101")
    cpu = _FakeSession("cpu")
    wrapper = amd_rvm.MigraphxRvmSession("rvm.onnx", cpu, "fp32")
    started = []
    monkeypatch.setattr(wrapper, "_build", lambda key: started.append(key))
    return wrapper, cpu, started


def _ready(wrapper, session, shapes, key=(360, 640, 0.25)):
    amd_rvm._registry[wrapper._engine_key(key)] = (session, shapes)


def test_unknown_size_starts_one_build_without_cpu_inference(monkeypatch):
    wrapper, cpu, started = _wrapper(monkeypatch)
    cpu.run = lambda names, feeds: pytest.fail("CPU must stay idle while the engine opens")
    assert not wrapper.run(["pha"], _inputs())[0].any()
    assert wrapper.get_providers()[0] == "MIGraphXExecutionProvider"   # opening is not a fallback
    wrapper.run(["pha"], _inputs())
    assert started == [(360, 640, 0.25)]


def test_ready_size_runs_on_gpu_with_state_shapes_fixed(monkeypatch):
    wrapper, cpu, _ = _wrapper(monkeypatch)
    gpu = _FakeSession("gpu")
    shapes = [[1, 16, 90, 160], [1, 20, 45, 80], [1, 40, 23, 40], [1, 64, 12, 20]]
    _ready(wrapper, gpu, shapes)
    assert wrapper.run(["pha"], _inputs()) == ["gpu"]
    assert wrapper.get_providers()[0] == "MIGraphXExecutionProvider"
    assert list(gpu.last_feeds["r1i"].shape) == shapes[0]
    assert "downsample_ratio" not in gpu.last_feeds


def test_new_wrapper_reuses_ready_engine(monkeypatch):
    """Changing quality builds a new backend; it must not lose ready engines."""
    first, _, _ = _wrapper(monkeypatch)
    _ready(first, _FakeSession("gpu"), [[1, 1, 1, 1]] * 4)
    second, _, started = _wrapper(monkeypatch)
    assert second.gpu_ready() is False          # nothing run yet
    assert second.run(["pha"], _inputs()) == ["gpu"]
    assert second.gpu_ready() is True and started == []


def test_gpu_failure_falls_back_to_full_rate_cpu(monkeypatch):
    wrapper, cpu, _ = _wrapper(monkeypatch)

    class _Boom(_FakeSession):
        def run(self, names, feeds):
            raise RuntimeError("boom")

    _ready(wrapper, _Boom("gpu"), [[1, 1, 1, 1]] * 4)
    assert wrapper.run(["pha"], _inputs()) == ["cpu"]
    calls = []
    real = cpu.run
    cpu.run = lambda names, feeds: (calls.append(1), real(names, feeds))[1]
    for _ in range(5):
        wrapper.run(["pha"], _inputs())
    assert len(calls) == 5                      # failed engine: no throttling


def test_cpu_stays_idle_while_engine_opens(monkeypatch):
    wrapper, cpu, _ = _wrapper(monkeypatch)
    amd_rvm._building.add(wrapper._engine_key((360, 640, 0.25)))
    calls = []
    cpu.run = lambda names, feeds: calls.append(1)
    outs = wrapper.run(["pha", "r1o"], _inputs())
    assert calls == []                          # no CPU inference while loading
    assert outs[0].shape == (1, 1, 360, 640) and not outs[0].any()
    assert outs[1].shape == (1, 1, 1, 1)         # recurrent state passes through


def test_wait_gpu_ready_reports_ready_failed_and_cancel(monkeypatch):
    wrapper, _, _ = _wrapper(monkeypatch)
    wrapper.run(["pha"], _inputs())
    assert wrapper.wait_gpu_ready(cancel=lambda: True, timeout=1) is False
    amd_rvm._failed[wrapper._engine_key((360, 640, 0.25))] = "x"
    assert wrapper.wait_gpu_ready(timeout=1) is False
    amd_rvm._failed.clear()
    _ready(wrapper, _FakeSession("gpu"), [[1, 1, 1, 1]] * 4)
    assert wrapper.wait_gpu_ready(timeout=1) is True


def test_closed_wrapper_does_not_start_builds(monkeypatch):
    wrapper, _, started = _wrapper(monkeypatch)
    wrapper.close()
    wrapper.run(["pha"], _inputs())
    assert started == []


def test_cache_path_includes_model_runtime_and_gpu(monkeypatch, tmp_path):
    monkeypatch.setattr(amd_ep, "_cache_dir", lambda: tmp_path)
    a = amd_rvm.cache_path("/m/rvm_mobilenetv3_fp32.onnx", 360, 640, 0.5, "fp16", "gfx1101")
    b = amd_rvm.cache_path("/m/rvm_resnet50_fp32.onnx", 360, 640, 0.5, "fp16", "gfx1101")
    c = amd_rvm.cache_path("/m/rvm_resnet50_fp32.onnx", 360, 640, 0.5, "fp16", "gfx1030")
    assert len({a, b, c}) == 3
    assert "gfx1101" in str(a) and "fp16" in str(a)


def test_reapplying_a_mode_keeps_the_gpu_wrapper(monkeypatch):
    """set_tensorrt_requested(False) must not swap the engine wrapper for CPU."""
    pytest.importorskip("cv2")
    from nvbroadcast.video import effects

    backend = effects._RVMBackend(0)
    wrapper = amd_rvm.MigraphxRvmSession.__new__(amd_rvm.MigraphxRvmSession)
    backend.session = wrapper
    backend._base_model_path = "rvm.onnx"
    backend._cpu_only = False
    monkeypatch.setattr(effects, "_create_session",
                        lambda *a, **k: pytest.fail("session must be kept"))
    backend.set_tensorrt_requested(False)
    assert backend.session is wrapper
