# RedCast - AMD/Vulkan fork of NV Broadcast
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya) - original NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
"""Vulkan compositing must match the upstream CPU blend (within rounding)."""

import numpy as np
import pytest

from nvbroadcast.video.effects import VideoEffects
from nvbroadcast.video.vulkan_blend import vulkan_available

pytestmark = pytest.mark.skipif(
    not vulkan_available()[0], reason="no Vulkan GPU available")


def _frames(h, w, seed=0):
    rng = np.random.default_rng(seed)
    fg = rng.integers(0, 256, (h, w, 4), dtype=np.uint8)
    bg = rng.integers(0, 256, (h, w, 4), dtype=np.uint8)
    fg[..., 3] = bg[..., 3] = 255
    alpha = rng.random((h, w)).astype(np.float32)
    return fg, bg, alpha


@pytest.mark.parametrize("h,w", [(72, 128), (361, 641), (720, 1280)])
def test_vulkan_matches_cpu_within_rounding(h, w):
    from nvbroadcast.video.vulkan_blend import VulkanBlender
    fg, bg, alpha = _frames(h, w)
    got = VulkanBlender().blend(fg, bg, alpha).astype(np.int16)
    want = VideoEffects._blend_cpu(fg, bg, alpha).astype(np.int16)
    assert got.shape == want.shape
    assert np.abs(got - want).max() <= 2  # per-channel rounding of the two partial products


def test_extremes_are_exact():
    from nvbroadcast.video.vulkan_blend import VulkanBlender
    fg, bg, _ = _frames(64, 96, seed=3)
    b = VulkanBlender()
    assert np.array_equal(b.blend(fg, bg, np.ones((64, 96), np.float32)), fg)
    assert np.array_equal(b.blend(fg, bg, np.zeros((64, 96), np.float32)), bg)


def test_resize_between_calls():
    from nvbroadcast.video.vulkan_blend import VulkanBlender
    b = VulkanBlender()
    for h, w in [(48, 64), (90, 160), (48, 64)]:
        fg, bg, a = _frames(h, w, seed=h)
        assert b.blend(fg, bg, a).shape == (h, w, 4)


def test_mode_keys_are_registered():
    from nvbroadcast.app import _AUTO_MODE_ORDER, _MODE_LABELS
    from nvbroadcast.ui.window import NVBroadcastWindow
    for key in ("vulkan_quality", "vulkan_balanced", "vulkan_fast"):
        assert key in _AUTO_MODE_ORDER and key in _MODE_LABELS
        assert NVBroadcastWindow._MODE_MAP[key][1] == "vulkan"
    assert NVBroadcastWindow._profile_and_comp_to_mode("balanced", "vulkan") == "vulkan_balanced"
