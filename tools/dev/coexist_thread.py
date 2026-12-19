"""Isolated HSA spin probe: open a prepared RVM engine, idle, then infer at 30 Hz."""
import os, sys, time, glob
import numpy as np

from nvbroadcast.video import amd_ep, amd_rvm, effects

amd_ep.apply_hsa_override(amd_ep.detect_gfx())
preset = effects.QUALITY_PRESETS["quality"]
base = str(effects._download_model(preset["model"], preset["url"], preset["sha256"]))
gfx = amd_ep.detect_gfx()
cache = amd_rvm.cache_path(base, 720, 1280, round(float(preset["downsample"]), 4), "fp32", gfx)
print("cache", cache, (cache / "meta.json").exists(), flush=True)
t0 = time.time()
session, shapes = amd_rvm._open_engine(cache, "fp32", gfx)
print(f"open {time.time()-t0:.1f}s shapes={shapes}", flush=True)


def snap():
    out = {}
    for d in glob.glob(f"/proc/{os.getpid()}/task/*"):
        try:
            f = open(d + "/stat").read().rsplit(")", 1)[1].split()
            out[int(os.path.basename(d))] = int(f[11]) + int(f[12])
        except OSError:
            pass
    return out


def window(label, seconds, fn=None):
    a = snap(); t = time.time()
    end = t + seconds
    while time.time() < end:
        if fn:
            fn()
        else:
            time.sleep(0.05)
    b = snap(); dt = time.time() - t
    hz = os.sysconf("SC_CLK_TCK")
    busy = sorted(((b[k] - a.get(k, 0)) / hz / dt * 100, k) for k in b)[::-1][:4]
    total = sum(b[k] - a.get(k, 0) for k in b) / hz / dt * 100
    print(f"{label}: total {total:.0f}% top {[(round(p), k) for p, k in busy]}", flush=True)


def tame():
    a = snap(); time.sleep(2); b = snap()
    hot = [k for k in b if (b[k] - a.get(k, 0)) / os.sysconf("SC_CLK_TCK") / 2 > 0.6]
    mode = os.environ.get("TAME", "")
    for tid in hot:
        if "idle" in mode:
            os.sched_setscheduler(tid, os.SCHED_IDLE, os.sched_param(0))
        if "pin" in mode:
            os.sched_setaffinity(tid, {os.cpu_count() - 1})
    print("tamed", hot, mode, flush=True)


if os.environ.get("TAME"):
    tame()

import threading
os.environ.setdefault("X", "1")
import faulthandler; faulthandler.dump_traceback_later(150, exit=True)
from nvbroadcast.video.effects import VideoEffects
fx = VideoEffects(compositing="cpu")
fx.set_compositing("vulkan")
assert fx._gpu_post
cp = fx._cupy
fx._bg_mode = "blur"
W, H = 1280, 720
rng = np.random.default_rng(1)
alpha_np = np.zeros((H, W), np.float32); alpha_np[100:700, 350:900] = 1.0; alpha_np[300, 500:505] = 0.1
frame_np = rng.integers(0, 255, (H, W, 4), dtype=np.uint8)
feeds = {"src": np.zeros((1, 3, 720, 1280), np.float32)}
for i, sh in enumerate(shapes, 1):
    feeds[f"r{i}i"] = np.zeros(sh, np.float32)
names = ["pha", "r1o", "r2o", "r3o", "r4o"]
session.run(names, feeds)
MODE = os.environ.get("STREAM", "null")
stop = False
run_lat, post_lat = [], []

def post_loop():
    stream = cp.cuda.Stream(non_blocking=True) if MODE == "nb" else None
    with cp.cuda.Device(0):
        while not stop:
            t = time.time()
            if stream is not None:
                with stream:
                    a = cp.asarray(alpha_np)
                    r = fx._refine_alpha_full_gpu(a)
                    r = fx._temporal_smooth_gpu(r)
                    out = fx._composite_fused(frame_np, r, W, H)
                stream.synchronize()
            else:
                a = cp.asarray(alpha_np)
                r = fx._refine_alpha_full_gpu(a)
                r = fx._temporal_smooth_gpu(r)
                out = fx._composite_fused(frame_np, r, W, H)
            post_lat.append((time.time() - t) * 1000)
            time.sleep(0.01)

th = threading.Thread(target=post_loop, daemon=True); th.start()
end = time.time() + 15
while time.time() < end:
    t = time.time(); session.run(names, feeds); run_lat.append((time.time() - t) * 1000)
stop = True; th.join(5)
def s(x): return "n=%d avg %.1f p95 %.1f" % (len(x), sum(x)/max(1,len(x)), sorted(x)[int(len(x)*.95)] if x else 0)
print(MODE, "| run", s(run_lat), "| post", s(post_lat), flush=True)
os._exit(0)
