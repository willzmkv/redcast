"""RedCast: smartphone / IP cameras as a video source."""

import unittest
from unittest import mock

from nvbroadcast.core import platform
from nvbroadcast.core.config import AppConfig, _config_from_toml, _config_to_toml
from nvbroadcast.video import network_camera as nc
from nvbroadcast.video import virtual_camera

try:                                    # tomllib is 3.11+; the app already needs it
    import tomllib
except ImportError:                     # pragma: no cover
    import tomli as tomllib


class UrlValidationTests(unittest.TestCase):
    def test_accepts_the_usual_phone_app_addresses(self):
        for url in ("http://192.168.1.50:8080/video",
                    "https://phone.local:4747/video",
                    "rtsp://192.168.0.7:8554/live",
                    "rtsp://user:p%40ss@10.0.0.3/stream"):
            with self.subTest(url=url):
                self.assertEqual(nc.normalize_url(f"  {url} "), url)

    def test_rejects_other_schemes_and_empty_input(self):
        for url in ("", "   ", "ftp://host/x", "file:///etc/passwd",
                    "192.168.1.50:8080", "http://", "http://host:99999/x"):
            with self.subTest(url=url):
                with self.assertRaises(ValueError):
                    nc.normalize_url(url)

    def test_rejects_characters_that_could_break_the_gst_launch_string(self):
        for url in ('http://h/x" ! filesrc location=/etc/passwd',
                    "http://h/x y", "http://h/x'y", "http://h/x\\y",
                    "http://h/a!b", "http://h/a;b", "http://h/a\nb", "http://h/`x`"):
            with self.subTest(url=url):
                with self.assertRaises(ValueError):
                    nc.normalize_url(url)

    def test_rejects_overlong_addresses(self):
        with self.assertRaises(ValueError):
            nc.normalize_url("http://host/" + "a" * nc.MAX_URL_LENGTH)

    def test_presets_fill_in_the_phone_address(self):
        template = dict(nc.PRESETS)["IP Webcam (Android)"]
        self.assertEqual(nc.fill_preset(template, " 192.168.1.50 "),
                         "http://192.168.1.50:8080/video")
        for bad in ("", "a/b", "a b"):
            with self.subTest(host=bad):
                with self.assertRaises(ValueError):
                    nc.fill_preset(template, bad)


class DeviceStringTests(unittest.TestCase):
    URL = "rtsp://admin:secret@192.168.1.9:554/live?token=abc"

    def test_round_trip(self):
        device = nc.device_for(self.URL)

        self.assertTrue(nc.is_network_device(device))
        self.assertEqual(nc.url_from_device(device), self.URL)
        self.assertFalse(nc.is_network_device("/dev/video0"))
        self.assertFalse(nc.is_network_device(None))

    def test_redaction_never_keeps_credentials_path_or_query(self):
        for text in (nc.redact(self.URL), nc.redact(nc.device_for(self.URL)),
                     nc.label(nc.device_for(self.URL))):
            with self.subTest(text=text):
                self.assertEqual(text, "rtsp://192.168.1.9:554")
                self.assertNotIn("secret", text)
                self.assertNotIn("token", text)

    def test_label_leaves_local_cameras_untouched(self):
        self.assertEqual(nc.label("/dev/video2"), "/dev/video2")

    def test_probe_message_does_not_leak_the_address(self):
        self.assertEqual(nc.redact_text(f"failed to open {self.URL}", self.URL),
                         "failed to open rtsp://192.168.1.9:554")


class GstSourceTests(unittest.TestCase):
    def test_http_source_decodes_and_rescales_to_the_configured_mode(self):
        source = nc.gst_source("net:http://192.168.1.50:8080/video", 1280, 720, 30)

        self.assertTrue(source.startswith("souphttpsrc name=camera_source"))
        self.assertIn('location="http://192.168.1.50:8080/video"', source)
        self.assertIn("! multipartdemux ! decodebin", source)
        self.assertIn("aspectratiocrop aspect-ratio=1280/720", source)
        self.assertTrue(source.endswith(
            "video/x-raw,width=1280,height=720,framerate=30/1"))

    def test_rtsp_source_uses_tcp_and_a_small_jitter_buffer(self):
        source = nc.gst_source("net:rtsp://10.0.0.3:8554/live", 1920, 1080, 24)

        self.assertTrue(source.startswith("rtspsrc name=camera_source"))
        self.assertIn("protocols=tcp", source)
        self.assertIn("latency=120", source)
        self.assertTrue(source.endswith(
            "video/x-raw,width=1920,height=1080,framerate=24/1"))

    def test_platform_routes_network_devices_to_this_source(self):
        with mock.patch.object(platform, "IS_MACOS", False):
            caps = platform.get_gst_camera_caps(
                "net:http://192.168.1.50:8080/video", 1280, 720, 30, "mjpeg")

        self.assertIn("souphttpsrc", caps)
        self.assertNotIn("v4l2src", caps)

    def test_local_cameras_keep_their_v4l2_source(self):
        with mock.patch.object(platform, "IS_MACOS", False):
            caps = platform.get_gst_camera_caps("/dev/video0", 1280, 720, 30, "mjpeg")

        self.assertIn("v4l2src", caps)


class CameraListingTests(unittest.TestCase):
    def test_network_cameras_advertise_raw_modes_for_every_size(self):
        modes = virtual_camera.list_camera_format_modes("net:http://h:8080/video")

        self.assertEqual({(m["width"], m["height"]) for m in modes},
                         set(nc.MODES))
        self.assertTrue(all(m["format"] == "RAW" for m in modes))

    def test_capture_candidates_use_the_raw_path(self):
        candidates = virtual_camera.camera_capture_candidates(
            "net:http://h:8080/video", 1280, 720, 30)

        self.assertEqual([c["format"] for c in candidates], ["raw"])

    def test_usability_follows_url_validity(self):
        self.assertTrue(virtual_camera.is_usable_camera_device("net:http://h:8080/video"))
        self.assertFalse(virtual_camera.is_usable_camera_device("net:ftp://h/video"))

    def test_saved_cameras_are_listed_and_garbage_is_skipped(self):
        config = AppConfig()
        config.video.network_cameras = [
            nc.encode_saved("My phone", "http://192.168.1.50:8080/video"),
            "garbage without a tab",
            "bad\tftp://x/y",
        ]
        with mock.patch("nvbroadcast.core.config.load_config", return_value=config):
            cameras = virtual_camera.saved_network_cameras()

        self.assertEqual(cameras, [{
            "name": "My phone (network)",
            "device": "net:http://192.168.1.50:8080/video",
        }])


class ConfigPersistenceTests(unittest.TestCase):
    def test_saved_cameras_survive_a_config_round_trip(self):
        config = AppConfig()
        config.video.network_cameras = [
            nc.encode_saved("Phone", "http://192.168.1.50:8080/video"),
            nc.encode_saved("Cam é", "rtsp://u:p%40@10.0.0.2/live"),
        ]

        restored = _config_from_toml(tomllib.loads(_config_to_toml(config)))

        self.assertEqual(restored.video.network_cameras, config.video.network_cameras)

    def test_hand_edited_garbage_cannot_break_loading(self):
        data = tomllib.loads(_config_to_toml(AppConfig()))
        data["video"]["network_cameras"] = "not a list"
        self.assertEqual(_config_from_toml(data).video.network_cameras, [])

        data["video"]["network_cameras"] = ["ok\thttp://h/x", 5, None]
        self.assertEqual(_config_from_toml(data).video.network_cameras, ["ok\thttp://h/x"])


class PipelineReconnectTests(unittest.TestCase):
    """A dropped phone stream reconnects; credentials never reach the log."""

    def setUp(self):
        try:
            from nvbroadcast.video import pipeline
        except Exception as exc:        # no GStreamer bindings on this host
            self.skipTest(f"GStreamer unavailable: {exc}")
        self.module = pipeline
        self.pipe = pipeline.VideoPipeline.__new__(pipeline.VideoPipeline)
        self.pipe._source_device = nc.device_for("rtsp://u:secret@10.0.0.3/live")
        self.pipe._running = True
        self.pipe._capture_retry_pending = False
        self.pipe._capture_generation = 7
        self.pipe._net_retry_count = 0

    def test_first_drops_schedule_a_reconnect_with_growing_delay(self):
        with mock.patch.object(self.module.GLib, "timeout_add_seconds") as add:
            results = [self.pipe._retry_network_source() for _ in range(3)]

        self.assertEqual(results, [True, True, True])
        self.assertEqual([c.args[0] for c in add.call_args_list], [2, 4, 6])
        self.assertEqual(add.call_args.args[2], 7)

    def test_gives_up_after_the_retry_budget(self):
        self.pipe._net_retry_count = self.pipe._NET_MAX_RETRIES
        with mock.patch.object(self.module.GLib, "timeout_add_seconds") as add:
            self.assertFalse(self.pipe._retry_network_source())

        add.assert_not_called()

    def test_local_cameras_are_not_retried(self):
        self.pipe._source_device = "/dev/video0"

        self.assertFalse(self.pipe._retry_network_source())

    def test_stopped_pipeline_does_not_reconnect(self):
        self.pipe._running = False

        self.assertFalse(self.pipe._retry_network_source())

    def test_tick_only_rebuilds_the_current_generation(self):
        with mock.patch.object(self.pipe, "_queue_rebuild") as rebuild:
            self.pipe._network_retry_tick(6)
            rebuild.assert_not_called()
            self.pipe._network_retry_tick(7)
            rebuild.assert_called_once()

    def test_errors_shown_to_the_user_hide_the_address(self):
        text = self.pipe._redact_source(
            "Could not open rtsp://u:secret@10.0.0.3/live: refused")

        self.assertNotIn("secret", text)
        self.assertIn("rtsp://10.0.0.3", text)


if __name__ == "__main__":
    unittest.main()
