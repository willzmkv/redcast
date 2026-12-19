"""RedCast: WSLg popups need XWayland (the Wayland compositor mishandles them)."""

import os
import unittest
from unittest import mock

from nvbroadcast.__main__ import _prefer_x11_on_wslg


class WslgBackendTests(unittest.TestCase):
    def _run(self, env):
        with mock.patch.dict(os.environ, env, clear=True):
            _prefer_x11_on_wslg()
            return os.environ.get("GDK_BACKEND")

    def test_wslg_with_an_x_display_uses_x11(self):
        self.assertEqual(self._run({"WSL_DISTRO_NAME": "Ubuntu", "DISPLAY": ":0"}), "x11")

    def test_an_explicit_choice_is_never_overridden(self):
        env = {"WSL_DISTRO_NAME": "Ubuntu", "DISPLAY": ":0", "GDK_BACKEND": "wayland"}
        self.assertEqual(self._run(env), "wayland")

    def test_native_linux_is_left_alone(self):
        self.assertIsNone(self._run({"DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0"}))

    def test_wsl_without_an_x_display_is_left_alone(self):
        self.assertIsNone(self._run({"WSL_DISTRO_NAME": "Ubuntu"}))


if __name__ == "__main__":
    unittest.main()
