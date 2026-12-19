import pytest

pytest.importorskip("onnxruntime")
from nvbroadcast.video import engine_prep  # noqa: E402


def test_infer_sizes_cover_720p_and_lighter_profiles():
    assert engine_prep.infer_sizes(1280, 720) == [(1280, 720), (640, 360)]
    sizes = engine_prep.infer_sizes(1920, 1080)
    assert (1280, 720) in sizes and (640, 360) in sizes and (960, 540) in sizes
    assert all(w % 2 == 0 and h % 2 == 0 for w, h in sizes)


def _engine(label, ready, log):
    return engine_prep.Engine(label, lambda: ready, lambda: log.append(label))


def test_missing_only_returns_unprepared_engines():
    log = []
    engines = [_engine("a", True, log), _engine("b", False, log)]
    assert [e.label for e in engine_prep.missing(engines)] == ["b"]


def test_prepare_builds_in_order_and_reports_progress():
    log, progress = [], []
    engines = [_engine("a", False, log), _engine("b", False, log)]
    failed = engine_prep.prepare(engines, on_progress=lambda i, n, l: progress.append((i, n, l)))
    assert failed == [] and log == ["a", "b"]
    assert progress[0] == (0, 2, "a") and progress[-1] == (2, 2, "")


def test_prepare_collects_failures_and_continues():
    log = []

    def boom():
        raise RuntimeError("no")

    engines = [engine_prep.Engine("bad", lambda: False, boom), _engine("ok", False, log)]
    assert engine_prep.prepare(engines) == ["bad"] and log == ["ok"]


def test_prepare_honours_cancel():
    log = []
    engines = [_engine("a", False, log), _engine("b", False, log)]
    engine_prep.prepare(engines, cancel=lambda: bool(log))
    assert log == ["a"]
