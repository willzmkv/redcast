# RedCast engine API v1 (normative draft)

The contract between `redcast-ui` and the engine (`engine/` Python today, `redcastd`
Rust later). Anything not written here is not part of the contract. Types are mirrored in
`redcast-proto` (Rust, serde) and validated by a JSON Schema exported from it; the Python
server validates every incoming message against that schema.

## 1. Transport and security

* WebSocket, `ws://127.0.0.1:<port>/v1`. Loopback only. The token is **never in the URL** (access logs): the client sends it in the first message (`hello.token`) or as the `Sec-WebSocket-Protocol` value `redcast.v1.<token>`. A request with an `Origin` header (browser, `file://` pages, sandboxed iframes send `Origin: null`) is rejected with 403; native clients send none.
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

Error codes: `unauthorized` (missing or wrong token, connection is closed afterwards), `invalid_params`,
`invalid_value`, `unsupported`, `busy`, `unavailable`, `not_ready` (engine still preparing),
`camera_error`, `internal`. An error may carry `data` (for example `{"index": 2}` for `set.many`).

### 2.1 Semantics (normative; the contract scripts in `rust/contract/` assert every line)

1. **Handshake.** The first message must be `hello` with the token (or the token came in the subprotocol). Any other first message, or a wrong token, gets `unauthorized` and the socket closes. After `hello` replied, a second `hello` is `invalid_params`.
2. **Validation, never clamping.** A value outside the range or enum of Appendix B is rejected with `invalid_value`; the engine never silently clamps. A JSON type that does not match (a string for a float) is `invalid_value`. An unknown path, or a path that is not settable (read-only), is `invalid_params`.
3. **Integers.** Int paths accept a JSON number with no fractional part (`3` and `3.0`); `applied` echoes the integer. `3.5` is `invalid_value`.
4. **`applied`.** The value that is now in the state, after coercion. Floats are numbers (`1` and `1.0` are the same value).
5. **Order and fan-out.** For a `set` the engine sends the **response first, then one `state.patch` event** to every connected client, the sender included. The patch is the source of truth; the response only says yes or no. A `set` that does not change the value answers `ok` and sends **no** patch.
6. **Optimistic UI.** A client may show the new value at once. It reverts when the response is an error, or when a later patch for the same path carries a different value. It never needs to revert on `ok`.
7. **`set.many`.** Every item is validated first, then all are applied. If any item fails the whole call fails with that item's error (`data.index` = position) and the state is unchanged. On success: result `{ok:true, applied:[...]}` and **one** patch event with all operations.
8. **Width and height.** `/video/width` and `/video/height` are only accepted together inside one `set.many`, and the pair must be a mode of the selected camera. A lone `set` of either is `invalid_params`.
9. **Lens.** A `set` of `/video/lens/{distortion,zoom,vignette,sharpen}` also sets `/video/lens/preset` to `custom` (same patch). `lens.preset {name}` sets the four values from the table below, `enabled` is untouched, and `preset` becomes `name`. `off` only sets `enabled=false` and `preset="off"` and keeps the values. Unknown name: `invalid_value`.
   `webcam` = distortion 0.45, zoom 1.0, vignette -0.2, sharpen 0.25; `phone` = 0.85, 1.05, -0.3, 0.30; `portrait` = 0.5, 1.45, 0.2, 0.30 (from `video/lens.py`).
10. **Camera.** `set /video/camera` and `camera.select` are the same operation. An unknown device is `invalid_value`; a device whose `health` is `error` is `camera_error`.
11. **Not ready.** While `engine.ready` is false every `set` still works (config is persisted); `stream.start` answers `not_ready`.
12. **Network cameras.** `camera.add` returns `{id, label}`, `camera.probe` returns `{ok, message}`; **neither the url nor a credential is ever returned, logged or placed in state or in an error message.**
13. **Clients.** A second non-read-only connection gets `busy` and is closed. A read-only client (`?readonly=1`) may call only `hello`, `state.get`, `logs.tail`; anything else is `unsupported`.

## 3. Methods

| Method | Params | Effect |
|---|---|---|
| `hello` | `{client, api}` | first message; reply `{api, engine, version, features[], platform}` |
| `state.get` | - | full `EngineState` |
| `set` | `{path, value}` | change one settable path (table 4); validated, persisted, applied |
| `set.many` | `{items: [{path, value}]}` | atomic group (a preset); all or nothing |
| `lens.preset` | `{name}` | `off`, `webcam`, `phone`, `portrait` |
| `stream.start` / `stream.stop` | - | start/stop **publishing** to other programs (OBS bridge, virtual camera); `start` opens the camera if it is closed. `stop` also closes the camera, unless a client asked for the preview itself with `capture.start` |
| `capture.start` / `capture.stop` | - | open the camera for the preview only (feature `capture`; same `not_ready` and `camera_error` rules as `stream.start`) / close the camera, which ends publishing too |
| `camera.refresh` | - | rescan cameras; result also arrives as a patch of `/cameras` |
| `camera.select` | `{device}` | switch source (hot) |
| `camera.probe` | `{url}` | test a network camera; result `{ok, message}`; never echoes the url |
| `camera.add` / `camera.remove` | `{name, url}` / `{id}` | network cameras; ids are opaque, urls are never returned (only `label`) |
| `preview.configure` | `{max_fps, max_width, format, compare?}` | `format` is `jpeg` or `bgra8`; `compare` (default false) also sends the raw source with `stream = 1`; the engine clamps (`max_fps` 1-60, `max_width` 160-3840) and replies with what it will send |
| `engine.prepare` | `{only?: [id]}` | start preparing engines; progress arrives under `/prepare` |
| `engine.cancel_prepare` | - | |
| `background.image` | `{path}` | set the replace image (path validated, copied into the cache) |
| `logs.tail` | `{lines}` | redacted log lines for the "Engine" tab |
| `recording.start` / `recording.stop` | - | start/stop recording to the recordings folder; progress in `/recording` |
| `config.reload` | - | reload config from disk (profile switch) |
| `shutdown` | - | stop the daemon |

## 4. `EngineState` (what the UI renders)

Paths are JSON Pointers. `rw` = settable with `set`; everything else is read-only and
changes via patches. Names follow `config.toml` so migration is mechanical.

```jsonc
{
  "api": 1,
  "engine": { "name": "redcast-engine-py", "version": "1.5.5", "platform": "linux",
              "gpu": { "name": "AMD Radeon RX 7700 XT", "backend": "migraphx", "precision": "fp16", "vram_mb": 3100 },
              "ready": true, "features": ["lens", "network_camera", "gpu_post", "compare", "background", "auto_frame", "eye_contact", "relighting", "beauty"],
              "modes": [ { "key": "quality", "available": true, "reason": "" } ] },       // read-only, one per /video/quality/mode value
  "stream": { "capturing": true,                      // the camera is open and the preview runs
              "running": true,                        // the picture is being published
              "fps": 29.7, "latency_ms": 38, "vcam": { "name": "RedCast Camera", "live": true },
              "bridge": { "url": "http://127.0.0.1:43118/<secret>/", "clients": 1 },   // a page for OBS that plays <url>video.mjpg (feature `obs_bridge`); empty without one. Never log it
              "width": 1280, "height": 720, "cpu_mode": false, "engine_provider": "MIGraphXExecutionProvider" },
  "stats": { "gpu_pct": 41, "cpu_pct": 96, "compiles_live": 0 },
  "cameras": [ { "id": "dev0", "label": "Logitech C922", "kind": "usb|network|bridge", "health": "ok|busy|error",
                 "modes": [ { "w": 1280, "h": 720, "fps": [15,24,30] } ] } ],
  "prepare": { "needed": false, "progress": 1.0, "engines": [ { "id": "rvm-quality-1280x720-fp16", "label": "...", "state": "done|running|waiting|failed" } ] },
  "video": {
    "camera": "dev0",                                  // rw (camera.select)
    "width": 1280, "height": 720, "fps": 30,           // rw (width/height only via set.many)
    "mirror": true,                                    // rw
    "shutter": "auto|steady|fast",                     // rw; how the camera exposes: steady = never longer than one picture, fast = about 1/60 s (engines may refuse all but auto with `unsupported`)
    "output_format": "YUY2", "vcam_device": "", "model": "rvm",   // rw
    "quality": { "mode": "ultra|quality|balanced|fast|auto", // rw
                 "preset": "quality",                  // rw
                 "precision": "fp16|fp32" },           // rw
    "background": { "enabled": true,                   // rw
                    "mode": "blur|replace|remove",     // rw
                    "image": "",                       // background.image
                    "blur_intensity": 0.7, "blur_dim": 0.0, "blur_desaturate": 0.0,   // rw 0..1
                    "blur_kind": "gaussian|lens",      // rw; lens = blur grows with distance (needs a depth model; engines may refuse it with `unsupported`)
                    "edge": { "dilate_size": 3, "blur_size": 5, "sigmoid_strength": 14.0, "sigmoid_midpoint": 0.45 },
                    "edge_refine": true },                                              // rw
    "auto_frame": { "enabled": false, "zoom": 1.5, "mode": "center|stable" },
    "eye_contact": { "enabled": false, "intensity": 0.35, "mode": "natural|gaze_lock", "status": "" },   // status: read-only
    "relighting": { "enabled": false, "intensity": 0.6 },
    "beauty": { "enabled": false, "preset": "natural", "skin_smooth": 0.5, "denoise": 0.3, "enhance": 0.4, "sharpen": 0.3, "edge_darken": 0.2 },
    "lens": { "enabled": false, "preset": "webcam|phone|portrait|custom|off",   // preset: read-only, changed by lens.preset or by editing a value
              "distortion": 0.45, "zoom": 1.0, "vignette": -0.2, "sharpen": 0.25 }   // -1..1, 1..2.5, -1..1, 0..1
  },
  "audio": { "mic": "", "speaker": "", "devices": { "inputs": [ { "id": "", "label": "" } ], "outputs": [ { "id": "", "label": "" } ] },   // devices: read-only
             "noise_removal": false, "noise_intensity": 1.0,
             "noise_engine": "auto|rnnoise|deepfilter", "speaker_denoise": false,
             "voice_fx": { "enabled": false, "preset": "Studio" }, "level_db": -42.0 },
  "recording": { "state": "idle|recording|finalizing", "has_audio": false, "last_path": "", "error": "" },
  "hotkeys": { "enabled": false, "toggle_background": "", "toggle_auto_frame": "", "toggle_eye_contact": "", "toggle_mirror": "", "toggle_mic_noise": "",
               "status": { "active": false, "error": "", "display": { "toggle_background": "" } } },   // status: read-only
  "app": { "language": "en", "autostart": true, "minimize_on_close": true, "check_updates": true, "auto_idle": true, "compute_gpu": 0, "compute_focus": "auto" }
}
```

Defaults are those of `core/config.py` (for example `lens.enabled=false`, `lens.preset="custom"`, `background.enabled=false`,
`quality.preset="quality"`), not the illustrative values above. Ranges and enums live in `redcast-proto` as the single source (also exported to the UI so
sliders and dropdowns are generated from the same limits the engine enforces).

## 5. Preview frames (binary)

```
offset size  field
0      1     kind        1 = jpeg, 2 = bgra8, 3 = i420, 4 = shared-memory handle (native only)
1      1     stream      0 = processed (virtual camera output), 1 = raw source (compare)
2      2     reserved (0)
4      4     width   (u32 LE)
8      4     height  (u32 LE)
12     8     timestamp_us (u64 LE, engine clock)
20     4     seq     (u32 LE)
24     ...   payload
```

* The UI asks for `{"method":"preview.configure","params":{"max_fps":30,"max_width":1280,"format":"jpeg"}}`; the engine
  clamps and replies `{max_fps, max_width, format, compare}` with what it will send. Until the first `preview.configure` no preview is sent. Preview is the **processed** frame (what the
  virtual camera outputs). `compare` mode additionally sends frames of the raw
  source with `stream = 1` (byte at offset 1). Like the main preview, **raw frames are only sent while `engine.ready` is true** (they show the real camera).
* The engine drops frames for a slow client instead of queueing (latest-wins, depth 1).
* While engines are not ready the engine sends **no** frames (never the raw camera). The UI shows its placeholder.
* Preview frames are never persisted by either side.

## 6. Compatibility

* `api` is an integer; additive changes (new optional fields, new methods, new events) do not bump it.
  A change in meaning or removal bumps it and the engine can serve `api-1` for one release.
* The UI sends `hello` first and uses `features[]` to hide controls; it never assumes a method exists.
* Effects are features too (`background`, `lens`, `auto_frame`, `eye_contact`, `relighting`, `beauty`): the UI shows an effect that is not listed as unavailable ("SOON") instead of offering a switch that does nothing.

## Appendix A. What the GTK window used, and where each thing goes in API v1

Source: every `self._app.<name>` in `src/nvbroadcast/ui/window.py` (98 distinct names, 243 uses; counted 2026-12-20).
"v1" = part of this contract. "dropped" = not in the first Rust UI (the capability stays in the Python engine). "internal" = the window
reached into engine internals; the API replaces it with state or a verb, so the UI never needs it.

### A.1 Video and effects (all become `set` on a path, table B)
| GTK call | v1 |
|---|---|
| `set_bg_removal`, `set_bg_mode`, `set_bg_image`, `set_blur_intensity`, `set_blur_dim`, `set_blur_desaturate` | `/video/background/{enabled,mode,blur_intensity,blur_dim,blur_desaturate}`; `background.image` verb |
| `set_edge_param(param, value)`, `set_edge_refine` | `/video/background/edge/{dilate_size,blur_size,sigmoid_strength,sigmoid_midpoint}`, `/video/background/edge_refine` |
| `set_ema_weight`, `set_skip_interval` | `/video/advanced/{ema_weight,skip_interval}` (runtime only, not persisted, advertised only when `features` has `advanced`) |
| `set_autoframe`, `set_autoframe_zoom`, `set_autoframe_mode` | `/video/auto_frame/{enabled,zoom,mode}` |
| `set_eye_contact`, `set_eye_contact_intensity`, `set_eye_contact_mode`, `eye_contact_status` | `/video/eye_contact/{enabled,intensity,mode}`; read-only `/video/eye_contact/status` |
| `set_relighting`, `set_relighting_intensity` | `/video/relighting/{enabled,intensity}` |
| `set_beautify`, `set_beautify_param(param, value)` | `/video/beauty/{enabled,preset,skin_smooth,denoise,enhance,sharpen,edge_darken}` |
| `set_lens`, `set_lens_param`, `set_lens_preset` | `/video/lens/{enabled,distortion,zoom,vignette,sharpen}`, `lens.preset` verb |
| `set_mirror` (and the private `_mirror`) | `/video/mirror` |
| `set_model`, `set_quality`, `set_precision` | `/video/model`, `/video/quality/preset`, `/video/quality/precision` |
| `set_resolution(w, h)`, `set_fps`, `set_output_format`, `set_vcam_device` | `/video/{width,height}` (one `set.many`), `/video/fps`, `/video/output_format`, `/video/vcam_device` |
| `switch_camera`, `start_pipeline`, `stop_pipeline`, `_streaming`, `_video_pipeline` | `camera.select`, `stream.start`, `stream.stop`, read-only `/stream/running` |
| `_video_effects`, `_autoframe`, `_beautifier`, `_eye_contact`, `_relighter`, `_update_pipeline_mode` (profile restore poked these directly) | internal: a profile is a `set.many` |

### A.2 Modes, compute and engine
| GTK call | v1 |
|---|---|
| `apply_mode_key`, `set_auto_mode_enabled`, `set_compute_focus`, `set_compute_gpu`, `_mode_compute_focus`, `_pending_compute_focus`, `_pending_auto_mode_gpu` | `/video/quality/mode` (`ultra`, `quality`, `balanced`, `fast`, `auto`; `ultra` is new in this contract: a larger working size of the biggest engine, which an engine may report as unavailable) and `/app/{compute_focus,compute_gpu}`; pending values are not exposed (the engine applies and reports the result) |
| `_mode_availability_snapshot`, `_mode_capabilities_snapshot`, `_mode_availability_workers`, `_mode_availability_closed`, `_refresh_mode_availability_async`, `_resume_mode_availability`, `_amd_gpu_inference` | internal: replaced by read-only `/engine/modes` (`[{key, available, reason}]`) and `/engine/gpu` |
| `perf_monitor`, `_audio_pipeline` (level meter) | `/stats/*` and `/audio/level_db` |
| `dependency_installer` (12 uses), `_on_setup_closed`, setup wizard | **dropped**: the Python runtime installer is not part of the new app. First start is `engine.prepare` (models, engines, kernels); packaging installs dependencies |
| `restore_current_config` | `config.reload` verb; profile apply = `set.many` |
| `quit` | `shutdown` |
| `config` (83 reads) | replaced by `state.get`; the UI never reads engine config objects |

### A.3 Audio
| GTK call | v1 |
|---|---|
| `list_microphones`, `set_microphone`, `set_speaker_device` | read-only `/audio/devices` (`inputs[]`, `outputs[]`), `/audio/{mic,speaker}` |
| `set_noise_removal`, `set_noise_intensity`, `set_noise_engine`, `set_speaker_denoise` | `/audio/{noise_removal,noise_intensity,noise_engine,speaker_denoise}` |
| `set_voice_fx_enabled`, `set_voice_fx_use_gpu`, `set_voice_fx_preset`, `set_voice_fx_param` | `/audio/voice_fx/{enabled,use_gpu,preset,bass_boost,treble,warmth,compression,gate_threshold,gain}` |
| `set_auto_idle` | `/app/auto_idle` |

### A.4 Recording, hotkeys, meetings
| GTK call | v1 |
|---|---|
| `start_recording`, `stop_recording`, `is_recording`, `recording_finalizing`, `recording_has_audio`, `recording_start_error`, `last_recording_path` | verbs `recording.start`, `recording.stop`; state `/recording` = `{state: idle|recording|finalizing, has_audio, last_path, error}` |
| `set_hotkeys_enabled`, `set_hotkey_binding`, `configure_global_hotkeys`, `_hotkey_active`, `_hotkey_display`, `_hotkey_manager`, `_hotkey_status` | `/hotkeys/{enabled,toggle_background,toggle_auto_frame,toggle_eye_contact,toggle_mirror,toggle_mic_noise}` plus read-only `/hotkeys/status` (`active`, per-binding `display`, `error`); the engine owns global hotkeys |
| `start_meeting`, `stop_meeting_async`, `meeting_active`, `meeting_finalizing`, `meeting_audio_capture_present`, `meeting_audio_route_warning`, `load_meeting_file` | **dropped in the first Rust UI** (meetings/transcription are P3); `features` omits `meetings` so the UI hides them |
| `_window` | internal |

Coverage check (part of WP-0.1 acceptance): `xtask check-api-map` greps `self._app.<name>` in the GTK window and fails if a name is neither in this appendix nor marked dropped.

## Appendix B. Settable paths: API path -> `config.toml` key -> engine setter

`set` validates against the range/enum in `redcast-proto`, calls the setter, and the engine persists the config key (when one is listed).
`-` = runtime only. Types: b bool, i int, f float, s string, e enum.

| Path | Type / range | config.toml key | Setter |
|---|---|---|---|
| `/video/camera` | s (device id) | `video.camera_device` | `switch_camera` |
| `/video/width` | i 160-7680 (only in `set.many` with height) | `video.width` | `set_resolution` |
| `/video/height` | i 120-4320 (only in `set.many` with width) | `video.height` | `set_resolution` |
| `/video/fps` | i 5-60 | `video.fps` | `set_fps` |
| `/video/mirror` | b | `video.mirror` | `set_mirror` |
| `/video/shutter` | e auto, steady, fast | `video.shutter` | `set_shutter` |
| `/video/output_format` | e YUY2, I420, NV12 | `video.output_format` | `set_output_format` |
| `/video/vcam_device` | s | `video.vcam_device` | `set_vcam_device` |
| `/video/model` | e rvm, isnet, birefnet, modnet, longpipe | `video.model` | `set_model` |
| `/video/quality/mode` | e ultra, quality, balanced, fast, auto | `mode_key` (= `vulkan_<mode>`), `auto_mode` | `apply_mode_key`, `set_auto_mode_enabled` |
| `/video/quality/preset` | s | `video.quality_preset` | `set_quality` |
| `/video/quality/precision` | e fp16, fp32 | `video.ai_precision` | `set_precision` |
| `/video/background/enabled` | b | `video.background_removal` | `set_bg_removal` |
| `/video/background/mode` | e blur, replace, remove | `video.background_mode` | `set_bg_mode` |
| `/video/background/blur_intensity` | f 0-1 | `video.blur_intensity` | `set_blur_intensity` |
| `/video/background/blur_dim` | f 0-1 | `video.blur_dim` | `set_blur_dim` |
| `/video/background/blur_desaturate` | f 0-1 | `video.blur_desaturate` | `set_blur_desaturate` |
| `/video/background/blur_kind` | e gaussian, lens | `video.blur_kind` | `set_blur_kind` |
| `/video/background/edge/dilate_size` | i 0-15 | `video.edge.dilate_size` | `set_edge_param("dilate_size")` |
| `/video/background/edge/blur_size` | i 1-25 | `video.edge.blur_size` | `set_edge_param("blur_size")` |
| `/video/background/edge/sigmoid_strength` | f 1-40 | `video.edge.sigmoid_strength` | `set_edge_param(...)` |
| `/video/background/edge/sigmoid_midpoint` | f 0-1 | `video.edge.sigmoid_midpoint` | `set_edge_param(...)` |
| `/video/background/edge_refine` | b | `premium_edge_refine` | `set_edge_refine` |
| `/video/auto_frame/enabled` | b | `video.auto_frame` | `set_autoframe` |
| `/video/auto_frame/zoom` | f 1-3 | `video.auto_frame_zoom` | `set_autoframe_zoom` |
| `/video/auto_frame/mode` | e center, stable | `video.auto_frame_mode` | `set_autoframe_mode` |
| `/video/eye_contact/enabled` | b | `video.eye_contact` | `set_eye_contact` |
| `/video/eye_contact/intensity` | f 0-1 | `video.eye_contact_intensity` | `set_eye_contact_intensity` |
| `/video/eye_contact/mode` | e natural, gaze_lock | `video.eye_contact_mode` | `set_eye_contact_mode` |
| `/video/relighting/enabled` | b | `video.relighting` | `set_relighting` |
| `/video/relighting/intensity` | f 0-1 | `video.relighting_intensity` | `set_relighting_intensity` |
| `/video/beauty/enabled` | b | `video.beauty.enabled` | `set_beautify` |
| `/video/beauty/{skin_smooth,denoise,enhance,sharpen,edge_darken}` | f 0-1 | `video.beauty.<name>` | `set_beautify_param(name)` |
| `/video/beauty/preset` | e natural, broadcast, glamour, custom | `video.beauty.preset` | `set_beautify_param("preset")` via preset table |
| `/video/lens/enabled` | b | `video.lens_enabled` | `set_lens` |
| `/video/lens/distortion` | f -1..1 | `video.lens_distortion` | `set_lens_param("distortion")` |
| `/video/lens/zoom` | f 1-2.5 | `video.lens_zoom` | `set_lens_param("zoom")` |
| `/video/lens/vignette` | f -1..1 | `video.lens_vignette` | `set_lens_param("vignette")` |
| `/video/lens/sharpen` | f 0-1 | `video.lens_sharpen` | `set_lens_param("sharpen")` |
| `/video/advanced/ema_weight` | f 0-0.5 | - | `set_ema_weight` |
| `/video/advanced/skip_interval` | i 1-10 | - | `set_skip_interval` |
| `/audio/mic`, `/audio/speaker` | s | `audio.mic_device`, `audio.speaker_device` | `set_microphone`, `set_speaker_device` |
| `/audio/noise_removal` | b | `audio.noise_removal` | `set_noise_removal` |
| `/audio/noise_intensity` | f 0-1 | `audio.noise_intensity` | `set_noise_intensity` |
| `/audio/noise_engine` | e auto, rnnoise, deepfilter | `audio.noise_engine` | `set_noise_engine` |
| `/audio/speaker_denoise` | b | `audio.speaker_denoise` | `set_speaker_denoise` |
| `/audio/voice_fx/enabled` | b | `audio.voice_fx_enabled` | `set_voice_fx_enabled` |
| `/audio/voice_fx/use_gpu` | b | `audio.voice_fx_use_gpu` | `set_voice_fx_use_gpu` |
| `/audio/voice_fx/preset` | s | `audio.voice_fx_preset` | `set_voice_fx_preset` |
| `/audio/voice_fx/{bass_boost,treble,gain}` | f -1..1 | `audio.voice_fx_<name>` | `set_voice_fx_param(name)` |
| `/audio/voice_fx/{warmth,compression,gate_threshold}` | f 0-1 | `audio.voice_fx_<name>` | `set_voice_fx_param(name)` |
| `/hotkeys/enabled` | b | `hotkeys.enabled` | `set_hotkeys_enabled` |
| `/hotkeys/{toggle_background,toggle_auto_frame,toggle_eye_contact,toggle_mirror,toggle_mic_noise}` | s (accelerator) | `hotkeys.<name>` | `set_hotkey_binding(name)` |
| `/app/compute_gpu` | i 0-15 | `compute_gpu` | `set_compute_gpu` |
| `/app/compute_focus` | e auto, gpu, cpu | `compute_focus` | `set_compute_focus` |
| `/app/auto_idle` | b | `auto_idle` | `set_auto_idle` |
| `/app/autostart` | b | `auto_start` | config only |
| `/app/minimize_on_close` | b | `minimize_on_close` | config only |
| `/app/check_updates` | b | `check_for_updates` | config only |
| `/app/language` | e en, pt-BR | `language` (new key, default from locale) | config only |

Notes: the example in section 4 is illustrative; **this table is normative** for names and ranges. `redcast-proto` is generated from it,
and a test replays every row against the Python engine to prove the setter exists and the key is persisted. Defaults come from
`core/config.py` (for example `edge.sigmoid_strength` 14.0, `edge.sigmoid_midpoint` 0.45, `beauty.skin_smooth` 0.5), not from the example.
