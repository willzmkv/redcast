import os
import numpy as np
from nvbroadcast.video import gpu_post_prep as g
from nvbroadcast.video.effects import VideoEffects
from cupyx.scipy import ndimage as cndi

fx = VideoEffects(compositing="cpu"); fx.set_compositing("vulkan")
cp = fx._cupy
for (w, h) in ((1280, 720), (128, 128)):
    a = cp.asarray(g._speckled_alpha(np, w, h, 0) if w > 200 else g._alpha_with_holes(np, 128))
    a8 = cp.clip(a * 255, 0, 255).astype(cp.uint8)
    a8 = cndi.grey_closing(a8, footprint=fx._gpu_footprint(5))
    binary = a8 > 30
    holes = cndi.binary_fill_holes(binary) & ~binary
    labels, num = cndi.label(holes)
    print((w, h), "holes px", int(holes.sum()), "labels", int(num))
    out = fx._fill_small_internal_holes_gpu(a8, 30, 100, 220, 0.0007, 0.07)
    print("   changed px", int((out != a8).sum()))
os._exit(0)
