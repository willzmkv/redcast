"""RedCast: lens correction wiring in the app and its persistence."""

import unittest
from unittest import mock

try:
    import tomllib
except ImportError:                     # pragma: no cover
    import tomli as tomllib

from nvbroadcast.app import NVBroadcastApp
from nvbroadcast.core.config import AppConfig, _config_from_toml, _config_to_toml
from nvbroadcast.video import lens


def _app():
    app = NVBroadcastApp.__new__(NVBroadcastApp)
    app.config = AppConfig()
    app._lens = lens.LensCorrector()
    app._restoring = False
    app._update_pipeline_mode = mock.Mock()
    app._refresh_inference_policy = mock.Mock()
    return app


class LensAppTests(unittest.TestCase):
    @mock.patch("nvbroadcast.app.save_config")
    def test_preset_sets_every_slider_and_turns_the_correction_on(self, save):
        app = _app()

        app.set_lens_preset("portrait")

        video = app.config.video
        self.assertTrue(app._lens.enabled and video.lens_enabled)
        self.assertEqual(video.lens_preset, "portrait")
        expected = lens.PRESETS["portrait"]
        self.assertEqual(
            (video.lens_distortion, video.lens_zoom, video.lens_vignette, video.lens_sharpen),
            (expected["distortion"], expected["zoom"], expected["vignette"], expected["sharpen"]))
        app._refresh_inference_policy.assert_called_once()
        app._update_pipeline_mode.assert_called_once()
        save.assert_called_once()

    @mock.patch("nvbroadcast.app.save_config")
    def test_off_preset_disables_it(self, save):
        app = _app()
        app.set_lens_preset("webcam")

        app.set_lens_preset("off")

        self.assertFalse(app._lens.enabled)
        self.assertFalse(app.config.video.lens_enabled)

    @mock.patch("nvbroadcast.app.save_config")
    def test_moving_a_slider_makes_the_preset_custom_and_clamps(self, save):
        app = _app()
        app.set_lens_preset("webcam")

        app.set_lens_param("zoom", 9.0)

        self.assertEqual(app.config.video.lens_zoom, 2.5)
        self.assertEqual(app.config.video.lens_preset, "custom")

    @mock.patch("nvbroadcast.app.save_config")
    def test_unknown_names_are_ignored(self, save):
        app = _app()

        app.set_lens_param("shear", 1.0)
        app.set_lens_preset("bogus")

        save.assert_not_called()

    @mock.patch("nvbroadcast.app.save_config")
    def test_enabling_the_lens_forces_inline_matting(self, save):
        app = _app()
        app.config.performance_profile = "performance"
        app._video_effects = mock.Mock(enabled=False, mode="blur")

        self.assertFalse(app._compute_inline_inference())
        app._lens.configure(enabled=True)
        self.assertTrue(app._compute_inline_inference())

    def test_settings_survive_a_config_round_trip(self):
        config = AppConfig()
        video = config.video
        video.lens_enabled, video.lens_preset = True, "phone"
        video.lens_distortion, video.lens_zoom = 0.85, 1.05
        video.lens_vignette, video.lens_sharpen = -0.3, 0.3

        restored = _config_from_toml(tomllib.loads(_config_to_toml(config))).video

        self.assertEqual(
            (restored.lens_enabled, restored.lens_preset, restored.lens_distortion,
             restored.lens_zoom, restored.lens_vignette, restored.lens_sharpen),
            (True, "phone", 0.85, 1.05, -0.3, 0.3))


if __name__ == "__main__":
    unittest.main()
