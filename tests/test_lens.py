"""RedCast: lens correction (distortion, zoom, vignette, sharpen)."""

import unittest
from unittest import mock

import numpy as np

from nvbroadcast.video import lens


class MapTests(unittest.TestCase):
    W, H = 160, 90

    def test_identity_settings_map_every_pixel_to_itself(self):
        map_x, map_y, gain = lens.build_maps(self.W, self.H, 0.0, 1.0, 0.0)

        xs, ys = np.meshgrid(np.arange(self.W), np.arange(self.H))
        self.assertLess(float(np.abs(map_x - xs).max()), 1e-3)
        self.assertLess(float(np.abs(map_y - ys).max()), 1e-3)
        self.assertIsNone(gain)

    def test_centre_stays_put_for_any_setting(self):
        for distortion in (-1.0, 0.0, 0.7, 1.0):
            for zoom in (1.0, 1.5, 2.5):
                with self.subTest(distortion=distortion, zoom=zoom):
                    map_x, map_y, _ = lens.build_maps(
                        self.W, self.H, distortion, zoom, 0.0)
                    self.assertAlmostEqual(
                        float((map_x[44, 79] + map_x[45, 80]) / 2), 79.5, delta=0.6)
                    self.assertAlmostEqual(
                        float((map_y[44, 79] + map_y[45, 80]) / 2), 44.5, delta=0.6)

    def test_no_setting_samples_outside_the_source_image(self):
        for distortion in (-1.0, -0.4, 0.5, 1.0):
            for zoom in (1.0, 1.3):
                with self.subTest(distortion=distortion, zoom=zoom):
                    map_x, map_y, _ = lens.build_maps(
                        self.W, self.H, distortion, zoom, 0.0)
                    self.assertGreaterEqual(float(map_x.min()), -0.6)
                    self.assertLessEqual(float(map_x.max()), self.W - 0.4)
                    self.assertGreaterEqual(float(map_y.min()), -0.6)
                    self.assertLessEqual(float(map_y.max()), self.H - 0.4)

    def test_barrel_correction_pulls_edges_in_from_the_centre(self):
        flat_x, _, _ = lens.build_maps(self.W, self.H, 0.0, 1.0, 0.0)
        fixed_x, _, _ = lens.build_maps(self.W, self.H, 1.0, 1.0, 0.0)

        # Row through the centre: the right-hand edge samples closer to the
        # centre than a straight map does (barrel compresses the periphery).
        self.assertLess(float(fixed_x[45, -1]), float(flat_x[45, -1]))

    def test_the_radial_mapping_never_folds_over(self):
        r = np.linspace(0, 1, 200)
        for distortion in (-1.0, 0.0, 1.0):
            k1, k2 = lens.brown_coefficients(distortion)
            slope = 1.0 + 3 * k1 * r ** 2 + 5 * k2 * r ** 4
            with self.subTest(distortion=distortion):
                self.assertGreater(float(slope.min()), 0.0)

    def test_zoom_crops_the_centre(self):
        map_x, _, _ = lens.build_maps(self.W, self.H, 0.0, 2.0, 0.0)

        self.assertAlmostEqual(float(map_x[45, 0]), self.W / 4 - 0.25, delta=0.5)

    def test_vignette_darkens_corners_and_lifts_with_negative_values(self):
        _, _, dark = lens.build_maps(self.W, self.H, 0.0, 1.0, 0.8)
        _, _, lift = lens.build_maps(self.W, self.H, 0.0, 1.0, -0.8)

        self.assertLess(float(dark[0, 0]), 0.75)
        self.assertGreater(float(lift[0, 0]), 1.15)
        self.assertAlmostEqual(float(dark[45, 80]), 1.0, delta=0.01)


class CorrectorTests(unittest.TestCase):
    W, H = 128, 72

    def _frame(self, seed=3):
        rng = np.random.default_rng(seed)
        frame = rng.integers(0, 256, (self.H, self.W, 4), dtype=np.uint8)
        frame[:, :, 3] = 255
        return frame

    def _corrector(self, **kwargs):
        corrector = lens.LensCorrector()
        corrector._gpu_tried = True              # CPU path unless a test opts in
        corrector.configure(enabled=True, **kwargs)
        return corrector

    def test_disabled_or_identity_returns_the_same_frame_object(self):
        frame = self._frame()
        off = lens.LensCorrector()
        self.assertIs(off.process_frame_array(frame, self.W, self.H), frame)

        identity = self._corrector()
        self.assertIs(identity.process_frame_array(frame, self.W, self.H), frame)

    def test_output_keeps_size_dtype_and_opaque_alpha(self):
        frame = self._frame()
        corrector = self._corrector(distortion=0.8, zoom=1.2, vignette=0.3, sharpen=0.5)

        out = corrector.process_frame_array(frame, self.W, self.H)

        self.assertEqual(out.shape, frame.shape)
        self.assertEqual(out.dtype, np.uint8)
        self.assertTrue((out[:, :, 3] == 255).all())

    def test_input_frame_is_never_modified(self):
        frame = self._frame()
        before = frame.copy()
        self._corrector(distortion=1.0, vignette=0.5, sharpen=1.0).process_frame_array(
            frame, self.W, self.H)

        self.assertTrue((frame == before).all())

    def test_sharpen_increases_local_contrast(self):
        frame = np.full((self.H, self.W, 4), 255, np.uint8)
        frame[:, self.W // 2:, :3] = 100
        corrector = self._corrector(sharpen=1.0)

        out = corrector.process_frame_array(frame, self.W, self.H)

        # Overshoot on both sides of the edge, flat areas untouched.
        self.assertGreater(int(out[36, self.W // 2 - 1, 0]), 250 - 1)
        self.assertLess(int(out[36, self.W // 2, 0]), 100)
        self.assertEqual(int(out[36, 5, 0]), 255)

    def test_settings_are_clamped(self):
        corrector = lens.LensCorrector()
        corrector.configure(distortion=9, zoom=0.1, vignette=-9, sharpen=7)

        self.assertEqual((corrector.distortion, corrector.zoom,
                          corrector.vignette, corrector.sharpen), (1.0, 1.0, -1.0, 1.0))

    def test_presets_stay_inside_the_slider_ranges(self):
        for name, values in lens.PRESETS.items():
            with self.subTest(preset=name):
                corrector = lens.LensCorrector()
                corrector.configure(**values)
                self.assertEqual(corrector.distortion, values["distortion"])
                self.assertEqual(corrector.zoom, values["zoom"])
                self.assertEqual(corrector.vignette, values["vignette"])
                self.assertEqual(corrector.sharpen, values["sharpen"])
                self.assertIn(name, lens.PRESET_LABELS)

    def test_gpu_failure_falls_back_to_cpu_once(self):
        frame = self._frame()
        corrector = lens.LensCorrector()
        corrector.configure(enabled=True, distortion=0.5)
        corrector._gpu_tried = True
        corrector._cupy = object()
        with mock.patch.object(corrector, "_apply_gpu", side_effect=RuntimeError("hip")):
            first = corrector.process_frame_array(frame, self.W, self.H)
            second = corrector.process_frame_array(frame, self.W, self.H)

        self.assertTrue(corrector._gpu_failed)
        self.assertTrue((first == second).all())


class GpuParityTests(unittest.TestCase):
    """GPU kernels against the CPU reference; skipped without a CuPy GPU."""

    W, H = 160, 90

    def setUp(self):
        try:
            import cupy as cp
            if cp.cuda.runtime.getDeviceCount() < 1:
                self.skipTest("GPU device not available")
        except Exception as exc:
            self.skipTest(f"CuPy unavailable: {exc}")
        self.cp = cp

    def _pair(self, **settings):
        rng = np.random.default_rng(5)
        frame = rng.integers(0, 256, (self.H, self.W, 4), dtype=np.uint8)
        frame[:, :, 3] = 255
        cpu = lens.LensCorrector()
        cpu._gpu_tried = True
        cpu.configure(enabled=True, **settings)
        gpu = lens.LensCorrector()
        gpu._gpu_tried, gpu._cupy = True, self.cp
        gpu.configure(enabled=True, **settings)
        return (cpu.process_frame_array(frame, self.W, self.H),
                gpu.process_frame_array(frame, self.W, self.H), gpu)

    def test_remap_matches_cv2_with_the_same_maps(self):
        cpu, gpu, corrector = self._pair(distortion=0.9, zoom=1.2)

        self.assertFalse(corrector._gpu_failed)
        difference = np.abs(cpu.astype(np.int16) - gpu.astype(np.int16))
        self.assertLessEqual(int(difference.max()), 2)

    def test_vignette_and_sharpen_match_the_cpu_reference(self):
        cpu, gpu, corrector = self._pair(distortion=0.3, vignette=0.6, sharpen=0.7)

        self.assertFalse(corrector._gpu_failed)
        difference = np.abs(cpu.astype(np.int16) - gpu.astype(np.int16))
        # cv2 uses a 3x3 gaussian with the same weights and rounds slightly
        # differently at the borders; interior must agree within rounding.
        self.assertLessEqual(int(difference[2:-2, 2:-2].max()), 3)


if __name__ == "__main__":
    unittest.main()
