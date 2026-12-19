# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""A window that is not there.

``NVBroadcastApp`` reports status and mirrors state into ``self._window``. The daemon has no window, so
this object answers those calls. It is deliberately *not* a catch-all: several of the names are read
as state (``_streaming``, ``_mode_availability_ready`` ...) and an object that answers everything
with a truthy callable makes the app quietly take the wrong branch. Every name the app uses is listed
with a real default, and an unknown name raises, so a new use in ``app.py`` fails loudly in a test.
"""

from __future__ import annotations


class _Widget:
    """A button or selector: accepts any call, holds nothing."""

    def __getattr__(self, name):
        return lambda *a, **k: None

    def __bool__(self):
        return True


class NullWindow:
    # state the app reads back (names found by grepping ``self._window.<name>`` in app.py)
    _STATE = {
        "_streaming": False,
        "_mode_availability_ready": True,
        "_mode_availability_snapshot": None,
        "_mode_availability_gpu": 0,
        "_pending_mode_key": None,
        "_mode_retry_request": None,
        "_mode_retry_in_flight": False,
        "_mode_retry_generation": 0,
    }
    # widgets the app pokes
    _WIDGETS = (
        "_stream_btn", "_gpu_selector", "_speaker_selector",
        "_edge_strength", "_edge_midpoint", "_edge_dilate", "_edge_blur",
    )
    # calls the app makes; each does nothing and returns None
    _CALLS = (
        "set_status", "sync_hotkey_settings", "rebuild_mode_selector", "show_advisory",
        "_resume_mode_runtime_retry", "load_meeting_sessions", "show_meeting_session",
        "sync_video_input_controls", "_sync_mode_selector", "_sync_quality_selector",
        "_sync_compute_focus_selector", "_cancel_mode_runtime_retry", "update_preview",
        "update_live_meeting_summary", "stop_camera_refresh", "set_visible",
        "set_update_available", "revert_model_selection", "restore_settings",
        "reset_live_meeting_view", "present", "on_recording_finalized", "on_recording_error",
        "bind_dependency_installer", "_update_gpu_info", "_complete_pending_mode_after_refresh",
        "connect",
    )

    def __init__(self):
        self.preview_wanted = False
        self.status = ""
        for name, value in self._STATE.items():
            setattr(self, name, value)
        for name in self._WIDGETS:
            setattr(self, name, _Widget())

    def get_visible(self) -> bool:
        """Preview is only worth building while a UI client asked for it."""
        return self.preview_wanted

    def set_status(self, text, *args, **kwargs):
        self.status = str(text)

    def __getattr__(self, name):
        if name in self._CALLS:
            return lambda *a, **k: None
        raise AttributeError(
            f"NullWindow has no {name!r}: app.py started using a new window member; add it to NullWindow"
        )
