import os, sys, time
import numpy as np
from nvbroadcast.video.effects import VideoEffects

fx = VideoEffects(compositing="cpu")
fx.set_compositing("vulkan")
assert fx._gpu_post, "gpu_post off"
cp = fx._cupy
fx._bg_mode = "blur"
W, H = 1280, 720
rng = np.random.default_rng(1)
alpha_np = np.zeros((H, W), np.float32)
alpha_np[100:700, 350:900] = 1.0
alpha_np[300, 500:505] = 0.1
alpha_np += rng.random((H, W), dtype=np.float32) * 0.02
alpha_np = np.clip(alpha_np, 0, 1)
frame_np = rng.integers(0, 255, (H, W, 4), dtype=np.uint8)


def t(label, fn, n=20):
    fn(); cp.cuda.Stream.null.synchronize()
    t0 = time.time()
    for _ in range(n):
        fn()
    cp.cuda.Stream.null.synchronize()
    print(f"{label:34s} {(time.time()-t0)/n*1000:8.2f} ms", flush=True)


with cp.cuda.Device(0):
    a = cp.asarray(alpha_np)
    f = cp.asarray(frame_np)
    t("upload alpha", lambda: cp.asarray(alpha_np))
    t("upload frame", lambda: cp.asarray(frame_np))
    t("refine_full_gpu", lambda: fx._refine_alpha_full_gpu(a))
    t("  fill_holes_gpu only", lambda: fx._fill_small_internal_holes_gpu(
        cp.clip(a * 255, 0, 255).astype(cp.uint8), 30, 100, 220, 0.0007, 0.07))
    fx._prev_alpha_gpu = None
    fx._temporal_smooth_gpu(a)
    t("temporal_gpu", lambda: fx._temporal_smooth_gpu(a))
    t("blur_bgra", lambda: fx._gpu_blur_bgra(f, fx._blur_sigma))
    t("composite_fused_gpu", lambda: fx._composite_fused_gpu(f, a, W, H))
    t("download output", lambda: cp.asnumpy(f))
    fx._bg_mode = "blur"
    fx._compositing = "vulkan"
    t("composite_fused (np in/out)", lambda: fx._composite_fused(frame_np, a, W, H))
    t("_final_matte", lambda: fx._final_matte(frame_np, a))
print("sigma", fx._blur_sigma)
os._exit(0)
