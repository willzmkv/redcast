import numpy as np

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


def test_unknown_size_runs_on_cpu_and_starts_one_build(monkeypatch):
    wrapper, cpu, started = _wrapper(monkeypatch)
    assert wrapper.run(["pha"], _inputs()) == ["cpu"]
    assert wrapper.get_providers()[0] == "CPUExecutionProvider"
    wrapper.run(["pha"], _inputs())
    assert len({tuple(k) for k in started}) <= 1


def test_ready_size_runs_on_gpu_with_state_shapes_fixed(monkeypatch):
    wrapper, cpu, _ = _wrapper(monkeypatch)
    gpu = _FakeSession("gpu")
    shapes = [[1, 16, 90, 160], [1, 20, 45, 80], [1, 40, 23, 40], [1, 64, 12, 20]]
    wrapper._ready[(360, 640, 0.25)] = (gpu, shapes)
    assert wrapper.run(["pha"], _inputs()) == ["gpu"]
    assert wrapper.get_providers()[0] == "MIGraphXExecutionProvider"
    assert list(gpu.last_feeds["r1i"].shape) == shapes[0]
    assert "downsample_ratio" not in gpu.last_feeds


def test_gpu_failure_falls_back_to_cpu(monkeypatch):
    wrapper, cpu, _ = _wrapper(monkeypatch)

    class _Boom(_FakeSession):
        def run(self, names, feeds):
            raise RuntimeError("boom")

    wrapper._ready[(360, 640, 0.25)] = (_Boom("gpu"), [[1, 1, 1, 1]] * 4)
    assert wrapper.run(["pha"], _inputs()) == ["cpu"]
    assert (360, 640, 0.25) in wrapper._failed
