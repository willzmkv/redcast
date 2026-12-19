"""Synthetic check: distort a straight grid like a wide-angle lens, then correct it."""
import numpy as np
import cv2
from nvbroadcast.video import lens

W, H = 960, 540
grid = np.full((H, W, 4), 255, np.uint8)
for x in range(0, W, 60):
    cv2.line(grid, (x, 0), (x, H - 1), (0, 0, 0, 255), 2)
for y in range(0, H, 60):
    cv2.line(grid, (0, y), (W - 1, y), (0, 0, 0, 255), 2)
cv2.circle(grid, (W // 2, H // 2), 120, (0, 0, 220, 255), 3)

# "Camera": barrel distortion r_d = r_u (1 + k1 r_u^2 + k2 r_u^4), solved per pixel
k1, k2 = lens.brown_coefficients(0.667)
half = float(np.hypot(W, H)) / 2
xs = (np.arange(W, dtype=np.float32) + 0.5 - W / 2) / half
ys = (np.arange(H, dtype=np.float32) + 0.5 - H / 2) / half
dx, dy = np.meshgrid(xs, ys)
rd = np.hypot(dx, dy)
ru = rd.copy()
for _ in range(30):                                   # Newton: find r_u for each r_d
    f = ru * (1 + k1 * ru ** 2 + k2 * ru ** 4) - rd
    df = 1 + 3 * k1 * ru ** 2 + 5 * k2 * ru ** 4
    ru = ru - f / df
scale = np.where(rd > 1e-9, ru / np.maximum(rd, 1e-9), 1.0)
mx = (dx * scale * half + W / 2 - 0.5).astype(np.float32)
my = (dy * scale * half + H / 2 - 0.5).astype(np.float32)
distorted = cv2.remap(grid, mx, my, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)

corrector = lens.LensCorrector()
corrector._gpu_tried = True
corrector.configure(enabled=True, distortion=0.667)
fixed = corrector.process_frame_array(distorted, W, H)

err = np.abs(fixed[:, :, :3].astype(np.int16) - grid[:, :, :3].astype(np.int16)).mean()
print("mean abs diff corrected vs ideal grid:", round(float(err), 3),
      "| distorted vs ideal:", round(float(np.abs(distorted[:, :, :3].astype(np.int16) - grid[:, :, :3].astype(np.int16)).mean()), 3))
montage = np.hstack([grid[:, :, :3], distorted[:, :, :3], fixed[:, :, :3]])
montage = cv2.resize(montage, (montage.shape[1] // 2, montage.shape[0] // 2), interpolation=cv2.INTER_AREA)
cv2.imwrite("lens_grid_check.png", montage)
print("wrote lens_grid_check.png", montage.shape)
