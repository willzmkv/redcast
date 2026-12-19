"""RedCast: matte post-processing on the AMD GPU (CuPy on ROCm)."""

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import numpy as np

from nvbroadcast.video import amd_ep, gpu_post_prep
from nvbroadcast.video.effects import VideoEffects


def _device_or_skip(test):
    try:
        import cupy as cp

        if cp.cuda.runtime.getDeviceCount() < 1:
            test.skipTest("GPU device not available")
        return cp
    except Exception as exc:
        test.skipTest(f"CuPy unavailable: {exc}")


class GpuPostGatingTests(unittest.TestCase):
    def setUp(self):
        self.effects = VideoEffects(compositing="cpu")

    def test_cpu_modes_never_use_the_gpu_path(self):
        self.effects._cupy = object()
        self.effects._gpu_post = True
        self.effects._compositing = "cpu"

        self.assertFalse(self.effects._gpu_fused_active())

    def test_amd_modes_use_the_gpu_path_once_cupy_is_proven(self):
        self.effects._cupy = object()
        self.effects._compositing = "vulkan"
        self.effects._bg_mode = "blur"

        self.effects._gpu_post = False
        self.assertFalse(self.effects._gpu_fused_active())
        self.assertFalse(self.effects._gpu_matte_eligible())

        self.effects._gpu_post = True
        self.assertTrue(self.effects._gpu_fused_active())
        self.assertTrue(self.effects._gpu_matte_eligible())

    def test_only_blur_keeps_the_matte_on_the_device(self):
        self.effects._cupy = object()
        self.effects._compositing = "vulkan"
        self.effects._gpu_post = True

        for mode, expected in (("blur", True), ("remove", False), ("replace", False)):
            with self.subTest(mode=mode):
                self.effects._bg_mode = mode
                self.assertEqual(self.effects._gpu_matte_eligible(), expected)

    def test_no_cupy_means_no_gpu_path(self):
        self.effects._cupy = None
        self.effects._compositing = "vulkan"
        self.effects._gpu_post = True

        self.assertFalse(self.effects._gpu_fused_active())

    def test_failure_drops_to_the_cpu_path_without_changing_the_compositor(self):
        self.effects._cupy = object()
        self.effects._compositing = "vulkan"
        self.effects._gpu_post = True

        self.effects._drop_gpu_post("test")

        self.assertFalse(self.effects._gpu_fused_active())
        self.assertEqual(self.effects._compositing, "vulkan")

    def test_environment_switch_disables_gpu_post(self):
        with mock.patch.object(amd_ep, "_post_available", None), \
                mock.patch.dict(os.environ, {"REDCAST_GPU_POST": "0"}):
            self.assertFalse(amd_ep.gpu_post_available())


class GpuPostPreparationTests(unittest.TestCase):
    def test_stamp_is_stable_and_tracks_the_kernel_source(self):
        first = gpu_post_prep.stamp()

        self.assertEqual(first, gpu_post_prep.stamp())
        with mock.patch("nvbroadcast.video.effects._FUSED_COMPOSITE_KERNEL", "// changed"):
            self.assertNotEqual(first, gpu_post_prep.stamp())

    def test_ready_follows_the_marker_file(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(amd_ep, "gpu_post_available", return_value=True), \
                mock.patch.object(amd_ep, "cupy_cache_dir", return_value=Path(tmp)):
            self.assertFalse(gpu_post_prep.ready())

            (Path(tmp) / "prepared.json").write_text(json.dumps({"stamp": "old"}))
            self.assertFalse(gpu_post_prep.ready())

            (Path(tmp) / "prepared.json").write_text(
                json.dumps({"stamp": gpu_post_prep.stamp()}))
            self.assertTrue(gpu_post_prep.ready())

    def test_nothing_to_prepare_when_the_gpu_path_is_unavailable(self):
        with mock.patch.object(amd_ep, "gpu_post_available", return_value=False):
            self.assertTrue(gpu_post_prep.ready())


class GpuPostParityTests(unittest.TestCase):
    """CPU reference vs the device path; skipped without a CuPy GPU."""

    def setUp(self):
        self.cp = _device_or_skip(self)
        self.effects = VideoEffects(compositing="cpu")
        self.effects._cupy = self.cp
        self.effects._bg_mode = "blur"

    def test_temporal_smoothing_matches_cpu(self):
        cp = self.cp
        rng = np.random.default_rng(7)
        previous = np.clip(rng.random((72, 96), dtype=np.float32), 0, 1)
        current = np.clip(previous + rng.normal(0, 0.05, previous.shape), 0, 1).astype(np.float32)

        self.effects._prev_alpha = previous.copy()
        cpu = self.effects._temporal_smooth(current.copy())
        self.effects._prev_alpha_gpu = cp.asarray(previous)
        gpu = cp.asnumpy(self.effects._temporal_smooth_gpu(cp.asarray(current)))

        self.assertLessEqual(float(np.abs(cpu - gpu).max()), 1e-4)

    def test_fused_blur_composite_matches_cpu_within_rounding(self):
        cp = self.cp
        rng = np.random.default_rng(11)
        frame = rng.integers(0, 256, (64, 80, 4), dtype=np.uint8)
        frame[:, :, 3] = 255
        alpha = np.zeros((64, 80), dtype=np.float32)
        alpha[16:48, 20:60] = 1.0
        alpha = (alpha * 0.9 + 0.05).astype(np.float32)
        self.effects._compositing = "vulkan"
        self.effects._gpu_post = True
        self.effects.intensity = 0.8
        self.effects.blur_dim = 0.3
        self.effects.blur_desaturate = 0.4

        cpu = self.effects._apply_blur(frame, alpha)
        gpu = self.effects._composite_fused(frame, cp.asarray(alpha), 80, 64)

        self.assertIsNotNone(gpu)
        difference = np.abs(cpu.astype(np.int16) - gpu.astype(np.int16))
        self.assertLessEqual(int(difference.max()), 2)

    def test_gpu_blend_matches_cpu_within_rounding(self):
        rng = np.random.default_rng(13)
        fg = rng.integers(0, 256, (48, 64, 4), dtype=np.uint8)
        bg = rng.integers(0, 256, (48, 64, 4), dtype=np.uint8)
        alpha = rng.random((48, 64), dtype=np.float32)
        self.effects._compositing = "vulkan"
        self.effects._gpu_post = True

        cpu = self.effects._blend_cpu(fg, bg, alpha)
        gpu = self.effects._blend(fg, bg, alpha)

        difference = np.abs(cpu.astype(np.int16) - gpu.astype(np.int16))
        self.assertLessEqual(int(difference.max()), 2)


if __name__ == "__main__":
    unittest.main()
