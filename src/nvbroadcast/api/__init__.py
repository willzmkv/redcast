# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""Engine API v1 (docs/rust/API.md): the local WebSocket contract between the engine and the Rust UI.

Importing this package goes through ``nvbroadcast/__init__`` first, which sets ``CUPY_CACHE_DIR``
before anything can import cupy; keep every import of cupy-using code below this package.
"""

API_VERSION = 1
SUBPROTOCOL_PREFIX = "redcast.v1."
