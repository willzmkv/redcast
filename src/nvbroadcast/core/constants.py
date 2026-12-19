# NVIDIA Broadcast for Linux
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya)
# Licensed under GPL-3.0-or-later - see LICENSE file
# Original author: doczeus | AI Powered
#
"""Application constants."""

import os
from pathlib import Path

from nvbroadcast.core.platform import running_in_flatpak

# RedCast is an independent app: its own application id, config and state, so it
# never collides with (or reads the data of) the original NV Broadcast.
APP_ID = "dev.willzmkv.RedCast"
APP_NAME = "RedCast"
APP_SUBTITLE = "by willzmkv"

DEFAULT_WIDTH = 1280
DEFAULT_HEIGHT = 720
DEFAULT_FPS = 30

import platform as _pf
VIRTUAL_CAM_LABEL = "RedCast"
MACOS_VIRTUAL_CAM_LABEL = "OBS Virtual Camera"
VIRTUAL_CAM_DEVICE = (
    "/dev/video10" if _pf.system() != "Darwin" else MACOS_VIRTUAL_CAM_LABEL
)

if _pf.system() == "Darwin":
    CONFIG_DIR = Path.home() / "Library" / "Application Support" / "redcast"
else:
    CONFIG_DIR = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "redcast"
CONFIG_FILE = CONFIG_DIR / "config.toml"
PROFILES_DIR = CONFIG_DIR / "profiles"

if _pf.system() == "Darwin":
    STATE_DIR = Path.home() / "Library" / "Logs" / "redcast"
else:
    STATE_DIR = Path(
        os.environ.get("XDG_STATE_HOME", Path.home() / ".local" / "state")
    ) / "redcast"
LOG_FILE = STATE_DIR / "redcast.log"
LOG_MAX_BYTES = 2 * 1024 * 1024

MAXINE_VFX_PATH = Path("/usr/local/VideoFX")
MAXINE_AFX_PATH = Path("/usr/local/AudioFX")
MAXINE_AR_PATH = Path("/usr/local/ARFX")

COMPUTE_GPU_INDEX = 0  # RTX 5060 (Blackwell)

# RedCast brand colors (AMD red); the NVIDIA_* names are kept for compatibility
NVIDIA_GREEN = "#ed1c24"
NVIDIA_DARK_BG = "#1a1a1a"
NVIDIA_CARD_BG = "#2a2a2a"
NVIDIA_TEXT = "#e0e0e0"
