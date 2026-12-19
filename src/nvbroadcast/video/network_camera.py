# RedCast - AMD fork of NV Broadcast
# Copyright (c) 2026 doczeus (https://github.com/Hkshoonya) - original NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
# Original author: doczeus | AI Powered
#
"""Smartphones and IP cameras as a RedCast video source.

Pull model: the phone runs an app that serves its camera (MJPEG over HTTP or
RTSP) and RedCast connects to it. Nothing listens on this machine, so no port
is opened, no certificate is needed and it works from WSL2 and behind NAT.

A network camera is identified by the device string ``net:<url>``. Whatever the
phone sends is decoded, cropped to the configured aspect ratio and scaled to
the configured size and frame rate, so the matting engines (compiled for fixed
shapes) never see a different geometry.

URLs may carry credentials, so they are never printed: use :func:`redact`.
"""

from __future__ import annotations

from urllib.parse import urlsplit

PREFIX = "net:"
SCHEMES = ("http", "https", "rtsp", "rtsps")
MAX_URL_LENGTH = 512

# Characters that would break out of a quoted gst-launch property value or that
# no phone app emits unescaped. Percent-encode them in the URL instead.
_FORBIDDEN = frozenset(" \t\r\n\"'\\!;`<>{}|^")

# Address templates of the common phone apps. The app's own screen shows the
# exact address; these only pre-fill the usual one.
PRESETS: tuple[tuple[str, str], ...] = (
    ("IP Webcam (Android)", "http://{host}:8080/video"),
    ("DroidCam (Android / iOS)", "http://{host}:4747/video"),
    ("RTSP camera", "rtsp://{host}:8554/live"),
)

# Modes offered for a network camera. The stream is rescaled to the one the
# user picks, so any of them works with any phone resolution.
MODES: tuple[tuple[int, int], ...] = ((1920, 1080), (1280, 720), (854, 480), (640, 480))
FPS_CHOICES: tuple[int, ...] = (15, 24, 30)


def is_network_device(device: str | None) -> bool:
    return bool(device) and str(device).startswith(PREFIX)


def normalize_url(raw: str) -> str:
    """Validate a camera URL and return it; raises ``ValueError`` otherwise."""
    url = (raw or "").strip()
    if not url:
        raise ValueError("Enter the camera address.")
    if len(url) > MAX_URL_LENGTH:
        raise ValueError("The address is too long.")
    if any(ch in _FORBIDDEN or ord(ch) < 32 or ord(ch) == 127 for ch in url):
        raise ValueError(
            "The address has characters that must be percent-encoded "
            "(spaces, quotes, ! ; and similar).")
    try:
        parts = urlsplit(url)
        port = parts.port
    except ValueError:
        raise ValueError("The address is not valid.") from None
    if parts.scheme.lower() not in SCHEMES:
        raise ValueError("Use an http://, https:// or rtsp:// address.")
    if not parts.hostname:
        raise ValueError("The address has no host.")
    if port is not None and not 0 < port < 65536:
        raise ValueError("The port is not valid.")
    return url


def device_for(url: str) -> str:
    return PREFIX + normalize_url(url)


def label(device: str) -> str:
    """The camera as it may be shown or logged (no credentials)."""
    return redact(device) if is_network_device(device) else str(device)


def url_from_device(device: str) -> str:
    """Return the URL behind a ``net:`` device, validated again."""
    if not is_network_device(device):
        raise ValueError("Not a network camera.")
    return normalize_url(device[len(PREFIX):])


def redact(url: str) -> str:
    """Host and port only: what is safe to show in logs and labels."""
    try:
        parts = urlsplit(url[len(PREFIX):] if url.startswith(PREFIX) else url)
        host = parts.hostname or "?"
        if ":" in host:
            host = f"[{host}]"
        port = f":{parts.port}" if parts.port else ""
        return f"{parts.scheme}://{host}{port}"
    except ValueError:
        return "network camera"


def fill_preset(template: str, host: str) -> str:
    """Build a URL from a preset template and the phone's IP or host name."""
    host = (host or "").strip()
    if not host or any(ch in _FORBIDDEN for ch in host) or "/" in host:
        raise ValueError("Enter the phone's IP address.")
    return template.format(host=host)


def gst_source(device: str, width: int, height: int, fps: int) -> str:
    """GStreamer source + decode + geometry for a network camera.

    Ends in ``video/x-raw`` with the configured size and frame rate. The
    element named ``camera_source`` is what the pipeline watches for errors.
    """
    url = url_from_device(device)
    scheme = urlsplit(url).scheme.lower()
    if scheme in ("http", "https"):
        # Phone apps serve MJPEG as multipart/x-mixed-replace; decodebin does
        # not auto-plug multipartdemux, so it is explicit.
        head = (
            f'souphttpsrc name=camera_source location="{url}" is-live=true '
            "do-timestamp=true timeout=8 retries=0 ssl-strict=false "
            'user-agent="RedCast" ! multipartdemux'
        )
    else:
        head = (
            f'rtspsrc name=camera_source location="{url}" latency=120 '
            "protocols=tcp do-rtcp=false tcp-timeout=8000000"
        )
    return (
        f"{head} ! decodebin ! videoconvert ! "
        f"aspectratiocrop aspect-ratio={int(width)}/{int(height)} ! videoscale ! "
        f"videorate ! video/x-raw,width={int(width)},height={int(height)},"
        f"framerate={int(fps)}/1"
    )


def format_modes() -> list[dict]:
    """Capture modes advertised for network cameras (raw: decoded by GStreamer)."""
    return [
        {"format": "RAW", "width": w, "height": h, "fps": list(FPS_CHOICES)}
        for w, h in MODES
    ]


def encode_saved(name: str, url: str) -> str:
    """One config entry: ``name`` and ``url`` joined by a tab."""
    clean = " ".join((name or "").split())[:60] or redact(url)
    return f"{clean}\t{normalize_url(url)}"


def decode_saved(entry: str) -> tuple[str, str] | None:
    """Parse a config entry; ``None`` if it is not a valid camera."""
    name, sep, url = str(entry).partition("\t")
    if not sep:
        return None
    try:
        return (name.strip() or redact(url), normalize_url(url))
    except ValueError:
        return None


def probe(url: str, timeout: float = 10.0) -> tuple[bool, str]:
    """Open the camera once and wait for a frame. Returns (ok, message).

    Blocking: call it from a worker thread. The frame is discarded, never
    stored. Messages never include the address.
    """
    try:
        device = device_for(url)
    except ValueError as exc:
        return False, str(exc)
    try:
        import gi
        gi.require_version("Gst", "1.0")
        gi.require_version("GstApp", "1.0")
        from gi.repository import Gst, GstApp  # noqa: F401  (GstApp: appsink methods)
        Gst.init([])
        pipeline = Gst.parse_launch(
            f"{gst_source(device, 640, 360, 15)} ! "
            "appsink name=probe sync=false max-buffers=1 drop=true"
        )
    except Exception:
        return False, "GStreamer could not build the camera pipeline."
    sink = pipeline.get_by_name("probe")
    try:
        pipeline.set_state(Gst.State.PLAYING)
        sample = sink.try_pull_sample(int(timeout * Gst.SECOND))
        if sample is not None:
            return True, "Connected: the camera is sending video."
        bus = pipeline.get_bus()
        message = bus.pop_filtered(Gst.MessageType.ERROR) if bus else None
        if message is not None:
            err, _debug = message.parse_error()
            return False, "Could not connect: " + redact_text(err.message, url)
        return False, "No video arrived. Check the address and that the app is streaming."
    finally:
        pipeline.set_state(Gst.State.NULL)


def redact_text(text: str, url: str) -> str:
    """Replace the camera address inside a library message."""
    return str(text).replace(url, redact(url))
