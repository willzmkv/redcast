# RedCast engine API v1 (normative draft)

The contract between `redcast-ui` and the engine (`engine/` Python today, `redcastd`
Rust later). Anything not written here is not part of the contract. Types are mirrored in
`redcast-proto` (Rust, serde) and validated by a JSON Schema exported from it; the Python
server validates every incoming message against that schema.

## 1. Transport and security

* WebSocket, `ws://127.0.0.1:<port>/v1?token=<token>`. Loopback only. `Origin` header must be absent or `null`.
* On start the engine writes `$XDG_RUNTIME_DIR/redcast/engine.json` (`%LOCALAPPDATA%\RedCast\engine.json` on
  Windows) with `{pid, port, token, api: 1}`, mode `0600`. The UI reads it; there is no discovery on the network.
* Text frames carry JSON. Binary frames carry preview (section 5). One UI client at a time
  (a second connection gets `error.busy`), plus any number of read-only `?readonly=1` clients for tooling.
* Ping every 5 s; 15 s without traffic closes the socket. The engine keeps broadcasting when the UI disconnects.
* WSL note: Windows-side UI reaching a WSL engine uses the localhost forwarding; the port file is mirrored
  by the launcher. This path is for development only.

## 2. Messages

```jsonc
// client -> engine
{ "id": 7, "method": "set", "params": { "path": "/video/lens/zoom", "value": 1.2 } }
// engine -> client
{ "id": 7, "result": { "ok": true, "applied": 1.2 } }
{ "id": 7, "error": { "code": "invalid_value", "message": "zoom must be 1.0-2.5" } }
// engine -> client, unsolicited
{ "event": "state.patch", "data": [ { "op": "replace", "path": "/stream/fps", "value": 29.7 } ] }
{ "event": "toast", "data": { "level": "warn", "key": "camera.reconnecting", "args": { "n": 3, "of": 30 } } }
```

Rules: ids are client-chosen integers; every request gets exactly one response; events have no id.
Unknown fields are ignored. Unknown methods return `unsupported`. `state.patch` is RFC 6902
(only `add`, `replace`, `remove`). Coalescing: high-rate values (`/stream/*`, `/stats/*`) are
sent at most 4 times per second.

Error codes: `invalid_params`, `invalid_value`, `unsupported`, `busy`, `unavailable`,
`not_ready` (engine still preparing), `camera_error`, `internal`.

## 3. Methods

| Method | Params | Effect |
|---|---|---|
| `hello` | `{client, api}` | first message; reply `{api, engine, version, features[], platform}` |
| `state.get` | - | full `EngineState` |
| `set` | `{path, value}` | change one settable path (table 4); validated, persisted, applied |
| `set.many` | `{items: [{path, value}]}` | atomic group (a preset); all or nothing |
| `lens.preset` | `{name}` | `off`, `webcam`, `phone`, `portrait` |
| `stream.start` / `stream.stop` | - | start/stop capture + virtual camera output |
| `camera.refresh` | - | rescan cameras; result also arrives as a patch of `/cameras` |
| `camera.select` | `{device}` | switch source (hot) |
| `camera.probe` | `{url}` | test a network camera; result `{ok, message}`; never echoes the url |
| `camera.add` / `camera.remove` | `{name, url}` / `{id}` | network cameras; ids are opaque, urls are never returned (only `label`) |
| `engine.prepare` | `{only?: [id]}` | start preparing engines; progress arrives under `/prepare` |
| `engine.cancel_prepare` | - | |
| `background.image` | `{path}` | set the replace image (path validated, copied into the cache) |
| `logs.tail` | `{lines}` | redacted log lines for the "Engine" tab |
| `shutdown` | - | stop the daemon |

## 4. `EngineState` (what the UI renders)

Paths are JSON Pointers. `rw` = settable with `set`; everything else is read-only and
changes via patches. Names follow `config.toml` so migration is mechanical.

```jsonc
{
  "api": 1,
  "engine": { "name": "redcast-engine-py", "version": "1.5.5", "platform": "linux",
              "gpu": { "name": "AMD Radeon RX 7700 XT", "backend": "migraphx", "precision": "fp16", "vram_mb": 3100 },
              "ready": true, "features": ["lens", "network_camera", "gpu_post", "compare"] },
  "stream": { "running": true, "fps": 29.7, "latency_ms": 38, "vcam": { "name": "RedCast Camera", "live": true },
              "width": 1280, "height": 720, "cpu_mode": false, "engine_provider": "MIGraphXExecutionProvider" },
  "stats": { "gpu_pct": 41, "cpu_pct": 96, "compiles_live": 0 },
  "cameras": [ { "id": "dev0", "label": "Logitech C922", "kind": "usb|network|bridge", "health": "ok|busy|error",
                 "modes": [ { "w": 1280, "h": 720, "fps": [15,24,30] } ] } ],
  "prepare": { "needed": false, "progress": 1.0, "engines": [ { "id": "rvm-quality-1280x720-fp16", "label": "...", "state": "done|running|waiting|failed" } ] },
  "video": {
    "camera": "dev0",                                  // rw (camera.select)
    "width": 1280, "height": 720, "fps": 30,           // rw
    "mirror": true,                                    // rw
    "quality": { "mode": "quality|balanced|fast|auto", // rw
                 "precision": "fp16|fp32" },           // rw
    "background": { "enabled": true,                   // rw
                    "mode": "blur|replace|remove",     // rw
                    "image": "",                       // background.image
                    "blur_intensity": 0.7, "blur_dim": 0.0, "blur_desaturate": 0.0,   // rw 0..1
                    "edge": { "dilate_size": 3, "blur_size": 5, "sigmoid_strength": 12.0, "sigmoid_midpoint": 0.5 } },
    "auto_frame": { "enabled": false, "zoom": 1.5, "mode": "center|stable" },
    "eye_contact": { "enabled": false, "intensity": 0.35, "mode": "natural|gaze_lock" },
    "relighting": { "enabled": false, "intensity": 0.6 },
    "beauty": { "enabled": false, "preset": "natural", "skin_smooth": 0.0, "denoise": 0.0, "enhance": 0.0, "sharpen": 0.0, "edge_darken": 0.0 },
    "lens": { "enabled": true, "preset": "webcam|phone|portrait|custom|off",
              "distortion": 0.45, "zoom": 1.0, "vignette": -0.2, "sharpen": 0.25 }   // -1..1, 1..2.5, -1..1, 0..1
  },
  "audio": { "mic": "", "speaker": "", "noise_removal": false, "noise_intensity": 1.0,
             "noise_engine": "auto|rnnoise|deepfilter", "speaker_denoise": false,
             "voice_fx": { "enabled": false, "preset": "Studio" }, "level_db": -42.0 },
  "app": { "language": "en", "autostart": true, "minimize_on_close": true, "check_updates": true }
}
```

Ranges and enums live in `redcast-proto` as the single source (also exported to the UI so
sliders and dropdowns are generated from the same limits the engine enforces).

## 5. Preview frames (binary)

```
offset size  field
0      1     kind        1 = jpeg, 2 = bgra8, 3 = i420, 4 = shared-memory handle (native only)
1      3     reserved
4      4     width   (u32 LE)
8      4     height  (u32 LE)
12     8     timestamp_us (u64 LE, engine clock)
20     4     seq     (u32 LE)
24     ...   payload
```

* The UI asks for `{"method":"preview.configure","params":{"max_fps":30,"max_width":1280,"format":"jpeg"}}`; the engine
  clamps and replies with what it will send. Preview is the **processed** frame (what the
  virtual camera outputs). `compare` mode additionally sends `kind` frames of the raw
  source on a second stream id (`stream` byte in the reserved field = 1).
* The engine drops frames for a slow client instead of queueing (latest-wins, depth 1).
* While engines are not ready the engine sends **no** frames (never the raw camera). The UI shows its placeholder.
* Preview frames are never persisted by either side.

## 6. Compatibility

* `api` is an integer; additive changes (new optional fields, new methods, new events) do not bump it.
  A change in meaning or removal bumps it and the engine can serve `api-1` for one release.
* The UI sends `hello` first and uses `features[]` to hide controls; it never assumes a method exists.
