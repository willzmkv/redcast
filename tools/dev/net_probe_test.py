"""Headless check of the network camera source against the fake phone server."""
import subprocess, sys, time, os

from nvbroadcast.video import network_camera as nc

SERVER = os.environ["SERVER_PY"]
proc = subprocess.Popen([sys.executable, SERVER, "8090", "1920", "1080", "15"],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    time.sleep(1.5)
    t = time.time()
    ok, msg = nc.probe("http://127.0.0.1:8090/video", timeout=10)
    print("probe good :", ok, "|", msg, f"| {time.time()-t:.1f}s")
    ok, msg = nc.probe("http://127.0.0.1:8099/video", timeout=6)      # nothing listening
    print("probe dead :", ok, "|", msg)
    ok, msg = nc.probe("http://127.0.0.1:8090/nope", timeout=6)       # 404
    print("probe 404  :", ok, "|", msg)
    ok, msg = nc.probe("ftp://127.0.0.1/x")
    print("probe bad  :", ok, "|", msg)

    # Real pipeline: decoded + cropped + scaled to the engine size, count frames
    import gi
    gi.require_version("Gst", "1.0")
    gi.require_version("GstApp", "1.0")
    from gi.repository import Gst, GstApp
    Gst.init([])
    for (w, h, fps) in ((1280, 720, 30), (854, 480, 15)):
        pipe = Gst.parse_launch(
            nc.gst_source("net:http://127.0.0.1:8090/video", w, h, fps)
            + " ! appsink name=s sync=false max-buffers=2 drop=true")
        sink = pipe.get_by_name("s")
        pipe.set_state(Gst.State.PLAYING)
        n, size, t0 = 0, None, time.time()
        while time.time() - t0 < 6:
            sample = sink.try_pull_sample(int(0.5 * Gst.SECOND))
            if sample is None:
                continue
            st = sample.get_caps().get_structure(0)
            size = (st.get_value("width"), st.get_value("height"), st.get_value("format"))
            n += 1
        pipe.set_state(Gst.State.NULL)
        print(f"pipeline {w}x{h}@{fps}: {n} frames in 6s, out size/format {size}")
finally:
    proc.kill()
os._exit(0)
