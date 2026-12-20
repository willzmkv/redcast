# RedCast - project state and handoff (2026-12-20)

Written so the work survives the move from Windows 11 + WSL2 to **CachyOS** (native Linux,
KDE Plasma). Everything needed to continue is in this repository; nothing depends on the old machine.

## What RedCast is

Fork of `Hkshoonya/nvidia-broadcast-linux` (NV Broadcast, by doczeus, GPL-3.0-or-later) made to behave like
NVIDIA Broadcast on **AMD GPUs** (Vega iGPU up to RX 7000), then Qt/KDE/Windows. Owner: willzmkv.
Repo: `willzmkv/redcast` (private). Branch of record: `redcast/amd-backends`.
Standing rules from the owner: GPU for everything (inference **and** post-processing), no quality loss, nothing
compiled while the app is live (prepare first), never save camera frames, upstream credit lives in the About
dialog and the licence files, write pt-BR to the owner.

## What works today (Python engine, measured on RX 7700 XT under WSL2)

* Matting (RVM, ONNX Runtime MIGraphX, fixed-shape engines prepared by `python -m nvbroadcast.video.engine_prep`):
  ~30 fps at 720p with fp16 (default), Quality/Balanced/Fast presets, no CPU inference while an engine opens.
* GPU post-processing in blur mode via CuPy-ROCm (`gpu_post_available()` probe, kernels prewarmed by
  `video/gpu_post_prep.py`, cache `~/.cache/redcast/cupy`): refine, temporal EMA, background blur, composite.
  Remove/Replace mattes still on CPU. +20 % fps, **CPU per frame not lower** under WSL (HSA threads spin).
* Phone/IP camera: `video/network_camera.py`, device `net:<url>` (MJPEG HTTP, RTSP), reconnect, redaction.
* Lens correction: `video/lens.py` (distortion, focal crop, vignette, sharpen; GPU kernels + CPU fallback).
* Tests: ~1900 pass; the ~13 failing ones are environmental (integration with real hardware, macOS, packaging, CUDA runtime).

## Known problems

* WSLg breaks GTK4 popups (dropdowns) and scaling; `_prefer_x11_on_wslg` is a workaround. Gone on native Linux.
* Two `libhsa-runtime64` threads at ~100 % each, even idle, under WSL2. **Re-measure on CachyOS first.**
* First-run wizard skipped => config stays in CPU mode (product bug, not fixed).
* Python UI (GTK) judged confusing by the owner => rewrite in Rust (`docs/rust/`).

## Decisions made

* Rust port: **front first (Slint)** over a local API, then module-by-module full Rust (see `ARCHITECTURE.md`).
* Do not remove upstream credit: GPL requires it while upstream code runs (89 % of lines today).
* Agents are **not** dispatched until design and contracts are reviewed (owner, 2026-12-20).
* Gemini work goes through the Antigravity CLI `agy`; 4 accounts (1 per Windows user), quota-limited. See `WORK_PACKAGES.md`.

## Rust port: where it stands (2026-12-20)

Workspace `rust/` (all gates green: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`):

| Crate | What it is | Verified by |
|---|---|---|
| `redcast-proto` | API v1 types, typed `EngineState` (defaults from `core/config.py`), the one table of settable paths, RFC 6902 patch + diff, preview header, JSON Schema export | 25 tests, including a test that parses Appendix B out of `API.md` and fails on any drift, and a committed-schema drift test |
| `redcast-synth` | the synthetic scene (never a camera frame), shared by UI and mock | 2 tests |
| `redcast-mock-engine` | fake engine speaking API v1 (sync `tungstenite`, threads), scripted failures | 8 unit tests + 9 contract scripts (`rust/contract/*.jsonl`) |
| `redcast-client` | reconnecting WebSocket client, typed state with patches, preview decoding | 8 tests against the mock engine |
| `redcast-ui` | Slint front (Canon design), bound to an engine with `--engine` or `--mock` | `--selftest` (51 checks at 100 / 175 / 200 %), `--selftest-engine` (23) and `--selftest-engine cold` (5) |

The contract scripts are data, not Rust: the Python engine must pass the same files (WP-1.4b). Semantics they pin down are in `API.md` 2.1.
Running the mock for UI work: `cargo run --release -p redcast-mock-engine -- --print-token` (debug builds draw the preview slowly).

### Windows engine, native (`redcast-engine-windows`, binary `redcastd`)

One engine per operating system, each native, none depending on Linux or on the original Python code. The wire side
(`redcast-server`) and the contract semantics (`redcast-engine-core`) are shared; the engine is only a `Platform`:
Media Foundation capture, DXGI for the GPU name, settings in `%APPDATA%\RedCast\settings.json` (validated against the
path table), ONNX Runtime + DirectML for inference (spike S1-win: 43-78 fps, no prepare step).

```
rust	argeteleaseedcastd.exe                 # engine on 127.0.0.1:43117, writes %LOCALAPPDATA%\RedCast\engine.json
rust	argeteleaseedcast-ui.exe --engine      # the window (starts the preview by itself; --no-autostart to opt out)
rust	argeteleaseedcastd.exe --probe-camera  # lists cameras and modes, captures 4 s, prints fps and brightness only
```

Done and measured on the C922 and the RX 7700 XT (2026-12-20):

| Stage | Result |
|---|---|
| capture, Media Foundation, 1280x720 | 28-32 fps |
| preview to the UI (JPEG 640 px) | about 22 fps |
| matting, `ort` + DirectML, no CPU fallback | 16 ms per frame (RVM MobileNetV3, ratio 0.5, including input copy) |
| matte refinement (sigmoid, dilate, soften), **CPU reference** | 13 ms |
| compositing (blurred / replaced / removed background), **CPU reference** | 14 ms |
| **quality modes** (same pairs as the original app's presets): Quality = ResNet50 at ratio 0.375, Balanced = MobileNetV3 at 0.5, Fast = MobileNetV3 at 0.25; Auto = Balanced for now | matte 19 / 15 / 11 ms, frame 22 / 18 / 13 ms: all three hold 28-32 fps. **Edge quality of the three has not been compared on real footage**: judge it by eye in the window (Balanced vs Quality on hair), nothing was assumed |
| **edge colour**: the person's edge pixels are composed with the network's foreground estimate (`fgr`), not with the camera colour mixed with the room (beyond the original app, which reserves the output but never uses it). Measured: `fgr` is 0.3/255 from the camera inside the person, 14-35/255 on the edge | cost in Quality: +5 ms per frame (read 1.1, pack on 4 threads 2.5, release 1.3); inference unchanged. 30 fps holds at 1280x720, may not at 1600x896. Not yet judged by eye |
| **model selector** (`/video/model`: rvm, isnet, birefnet): RVM per frame as before; IS-Net (any object) and BiRefNet (best edges) are single-frame 1024x1024 networks, each on its own worker thread, the picture is composed with the newest matte that is ready (it trails by one inference). Input squeezed to 1024x1024 and normalised, output sigmoid if logits, bilinear back, like the original. Fetched when first chosen (179 MB, 224 MB, SHA-256 checked) | IS-Net ~30 ms per matte in the engine (50 ms in the isolated spike), the picture keeps the camera rate; BiRefNet 3.7 s per matte (isolated spike), only usable for stills. Edge quality of the two **not yet judged by eye**. The original's light temporal smoothing of single-frame mattes is not implemented |
| **MODNet** as a third model (`/video/model` = modnet; Apache-2.0 per its Hugging Face card, ONNX from Xenova/modnet, 26 MB, SHA-256 checked): shortest side 512, both sides rounded down to 32 (896x512 at 720p), mean/std 0.5, the original's light temporal smoothing. Runs in step with the camera, no worker thread, no lag | 21.5 ms matte, 24.5 ms frame total at 720p in the engine (RVM Quality: 29 ms). Edge quality vs RVM **not yet judged by eye**: it has no memory between frames, so it may flicker more |
| quality modes measured in the real engine at 720p (matte + edge colour + compose): Ultra 38 ms, Quality 29, Balanced 26, Fast 20 | camera was the limit in all runs (16 fps in a dark room); Ultra cannot reach 30 fps (about 26) |
| BiRefNet removed from the Windows engine: 3.5 s per matte on DirectML (a `birefnet` saved earlier falls back to rvm; asking for it is refused) | |
| **lens blur** (`/video/background/blur_kind` = lens; contract additive, the Python engine refuses it with `unsupported`): Depth Anything V2 Small (Apache-2.0 per its Hugging Face card; ONNX 99 MB, SHA-256 checked, fetched when first chosen) on its own thread, one map every 250 ms or more, normalised and smoothed; the person's depth is the focus; a GPU gather pass at half size (96 samples on a disc rotated per pixel, matte-aware so you never lend colour to the blur, samples only reach pixels their own circle covers, highlights weighted up for bokeh); the full-size pixel is kept where the blur is small | +4 to 5 ms per frame at 720p in the real engine (post 4.5 -> 7.8 ms), depth model ~39 ms per map on its thread. Judged by eye on 8 captured frames, all in the same head-down pose; not on fast motion or raised arms |
| **phone / network cameras** (`camera.probe`, `camera.add`, `camera.remove` of the contract): an `http://` address that serves motion JPEG (multipart stream or repeated snapshot; DroidCam `http://IP:4747/video`, IP Webcam `http://IP:8080/video`), read on its own thread, same newest-frame view as a USB camera; the address is stored encrypted with the Windows user key (DPAPI) in `%APPDATA%\RedCast
etwork_cameras.json` and never logged or echoed. RTSP is refused with a reason (it needs an RTSP client and an H.264 decoder). The add dialog is wired | tested end to end against a fake phone (probe, add, encrypted file, stream, remove). **Not yet tried with a real phone app** |
| whole pipeline with Background on, CPU post-processing | about 45 ms = 22 fps: the CPU post-processing was the bottleneck |
| post-processing in `wgpu` (D3D12) compute shaders: refine, blur, composite, mirror | **2.7 ms**; whole frame 19 ms, **28-32 fps with Background on (camera-limited)**, CPU about 75% of one core |

Lens correction (radial model, focal crop, vignette, sharpen) is the last GPU pass, so it also works without the background effect; with
background blur and lens both on: post-processing 3.5 ms, frame 19 ms, 28-32 fps on the C922.

The GPU shaders are checked against the CPU reference on the same input (`gpu::tests`): largest difference 1 colour level out of 255, mean 0.000, for blur (with and without mirror), remove and replace.

`REDCAST_PROFILE=1 redcastd` prints these stage times every second. The model (15 MB, SHA-256 checked) is downloaded on
first start and is the whole "prepare" step on Windows (`engine.ready` / `/prepare` describe it).
With the background effect on, the engine never emits a frame that has not been through the network: if inference
fails, the picture pauses and a toast says so.

Preview to the UI now reaches 25-26 fps with the engine at 28-32 (two caps found and fixed: Windows sleeps in 15.6 ms steps unless
the engine asks for 1 ms timer resolution, and the per-connection loop waited up to 40 ms for a message before sending the
next frame).

Next on Windows, in this order: auto-frame, then the virtual camera spike. The CPU post-processing stays as the reference and as the fallback
when no GPU adapter opens.
Not done yet on Windows: lens, auto-frame,
eye contact, relighting, beauty, audio, recording, the virtual camera driver (the hard part: needs its own
DirectShow/Media Foundation virtual camera), the capture/publish split (`/stream/capturing` vs `/stream/running`),
GPU load reading. `vcam.live` is always false and the engine says so.

### Real engine (Python daemon) and the Rust UI

`python -m nvbroadcast.api` runs the app with no window (`api/null_window.py`), the GLib loop on the main thread, and a
`websockets` server on `127.0.0.1:43117`; it writes `engine.json` (port, token) for the UI. Preview frames come from
`VideoPipeline.set_frame_tap` (BGRA), are scaled and JPEG-encoded on their own thread, latest frame wins.
Settable ranges and enums are read from `src/nvbroadcast/api/paths.json`, generated from the Rust table
(`UPDATE_SCHEMA=1 cargo test -p redcast-proto schema` rewrites it; a test fails when it drifts).

Run with the real webcam on this Windows + WSL2 machine (no game on the GPU first):

```
tools\devun_real_win.cmd                         # webcam -> ffmpeg -> camera_bridge -> engine daemon (WSL2, ROCm)
rust	argeteleaseedcast-ui.exe --engine       # the UI, reads %LOCALAPPDATA%\RedCast\engine.json
```

Only what the Python engine implements is offered (`features`: lens, gpu_post, preview). Not implemented yet:
`camera.add/probe/remove` (the "+" dialog says so), recording, `config.reload`, audio device lists, hotkey status,
the raw-source stream for Compare (the button is hidden). The state's `/audio/level_db` is a constant.
Verification of a real-camera run is by engine state (fps, running, errors) only: no camera frame is ever saved or screenshot.

Not done yet, on purpose:

* A first run against the real webcam and GPU: see the section above for how; results get written here once measured.
* `xtask check-api-map` (grep `self._app.<name>` in the GTK window against Appendix A): WP-0.1 acceptance, still open.
* `engine.json` is written with mode 0600 on unix only; that branch is untested on Windows and must be tried on CachyOS.
* The mock uses blocking `tungstenite` and threads. The real Rust engine may choose another stack; the contract scripts are the only coupling.
* Slider limits in the UI are still hard-coded; they should come from `redcast_proto::paths::table_json()`.
* The UI uses 0-100 style units on its sliders; conversion to API units (0-1, +-1, 1-2.5) belongs in the binding layer, not in proto.

## Setting up CachyOS (untested checklist)

```
sudo pacman -S --needed base-devel git rustup python python-pip gstreamer gst-plugins-base gst-plugins-good \
  gst-plugins-bad gst-libav gst-python v4l-utils v4l2loopback-dkms pipewire wireplumber \
  rocm-hip-sdk rocminfo migraphx miopen-hip gtk4 libadwaita python-gobject
rustup default stable
git clone https://github.com/willzmkv/redcast && cd redcast && git checkout redcast/amd-backends
python -m venv --system-site-packages .venv && . .venv/bin/activate
pip install -e '.[amd]' onnxruntime-migraphx   # AMD wheel / AUR package; verify the version matches ROCm
sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="RedCast Camera" exclusive_caps=1
PYTHONPATH=src python -m nvbroadcast.video.engine_prep   # prepare engines + GPU kernels, once
PYTHONPATH=src python -m nvbroadcast
```

Package names are best effort for Arch/CachyOS: check `pacman -Ss` and the AUR. After first boot: `agy login`
for each Gemini account (`--no-browser` prints a URL + code), `gh auth login`.

## Tools

`tools/dev/` (see its README): fake phone server, GPU stage benchmark, ROCm probes, kernel-compile logger.
Design mockups: `docs/rust/design/` (open `mockup.html`, or the interactive options served locally, see `design/README.md`).
