# RedCast full-Rust portability architecture

Status: **proposal, reviewed by advisor, not started.** Owner: willzmkv. Last update: 2026-12-20.

Goal: replace the Python/GTK application with a Rust workspace that runs on
Linux (CachyOS first, KDE Plasma/Wayland) and Windows 11, with the same or better
quality and speed than the Python engine, **GPU for everything** (inference and
post-processing), nothing compiled while the app is running.

Non-goals: macOS, Android/iOS apps, keeping the GTK UI.

## 0. Ground rules (carried over from the Python project)

1. GPU for inference **and** post-processing whenever a GPU exists. CPU paths exist
   only as fallbacks and are reported as such in the UI.
2. No quality loss against the Python engine. "Loss" is measured, see section 6.
3. Engines/kernels are compiled in a preparation step before the app opens
   (`redcast prepare`), cached on disk, versioned by a stamp. Never while live.
4. Camera frames are never written to disk, logs, tests, screenshots or docs.
   Test inputs are synthetic or public-domain.
5. Network camera addresses can contain passwords: never logged (`redact`/`label`).
6. License: GPL-3.0-or-later. Section 8 says what that means for the Rust code.

## 1. Strategy: strangler, not big bang

The Python engine works today (RX 7700 XT: ~30 fps at 720p fp16, lens, phone camera,
GPU post-processing). We do not stop shipping it. The Rust port replaces it
**module by module behind a stable API**, and every module has a parity gate.

| Phase | What changes | Python still does | Exit gate |
|---|---|---|---|
| P0 | Contract: API v1, schemas, golden-test corpus, design | everything | docs reviewed, mock engine serves the UI |
| P1 | **Rust front (Slint)** talks to the Python engine over a local API | engine, audio, vcam | UI parity + HiDPI + popups verified on native Linux and Windows |
| P2a | Rust engine core: config, API server, capture, JPEG/H.264 decode, network camera, virtual camera output, audio I/O | matting + GPU post-processing + face stack (called as a sidecar) | 8 h soak, no frame leak, vcam works in Chrome/Firefox/OBS/Zoom |
| P2b | Matting via `ort` (MIGraphX / DirectML / CUDA), same prepared engines | GPU post-processing, face stack | matte parity gate (section 6) |
| P2c | GPU post-processing in `wgpu` compute (refine, temporal, blur, composite, lens) | face stack | pixel parity gate + perf gate |
| P2d | Face stack (landmarks, auto-frame, eye contact, relight, beauty) via ONNX | nothing required | parity on landmark fixtures |
| P3 | Remove Python, packaging, installers | none | release |

At the end of every phase the app is shippable. A module is only switched over when
its parity gate is green; the Python implementation stays in the repo until P3.

## 2. Process model

```
 P1/P2a-c                                            P2d+ (target)
 +-------------+   ws://127.0.0.1:PORT/v1   +---------------+      +-------------------------+
 | redcast-ui  | <------------------------> | engine (py or |      | redcast (one process)   |
 |  (Slint)    |   JSON control + binary    |  Rust)        |      |  ui  <->  engine crates |
 +-------------+   preview frames           +---------------+      |  in-process channels,   |
                                                                   |  wgpu texture preview   |
                                                                   +-------------------------+
```

* The UI never links engine code in P1-P2: it is a client of API v1. This is what lets the
  front be built and tested against `redcast-mock-engine` with no GPU and no Python.
* The engine is a separate process (the daemon), also useful for headless use,
  autostart at login, and a future tray/CLI. UI crash does not stop the broadcast.
* P3 target keeps the same process split by default (daemon + UI). In-process mode is an
  optimization, not a requirement.

### API v1 (summary; the normative text is `docs/rust/API.md`, written in P0)

* Transport: WebSocket on `127.0.0.1` (random port written to a runtime file), per-session
  token in the URL; the file is `0600`. No remote access.
* Text frames: JSON-RPC-like `{id, method, params}` / `{id, result|error}` and events
  `{event, data}`. Binary frames: preview, header `[kind u8][w u32][h u32][ts_us u64]` then
  payload (`jpeg` for the Python engine over WSL, `bgra8` or shared-memory handle on native).
* State is **one document** (`EngineState`) pushed on connect and as patches
  (`state.patch` with JSON Pointer paths). Commands are `set(path, value)` plus a few
  verbs (`stream.start`, `stream.stop`, `camera.probe`, `camera.add`, `engine.prepare`).
  This keeps the surface at ~20 verbs instead of the 98 methods the GTK window calls.
* Versioned: `hello {api: 1, engine, features[]}`; unknown fields ignored, unknown methods
  return `error.unsupported`. The UI hides controls the engine does not advertise.

## 3. Workspace layout

```
rust/
  Cargo.toml                    workspace, resolver 2, edition 2024
  crates/
    redcast-proto/              serde types for API v1, JSON schema export, no I/O
    redcast-client/             WS client, reconnect, state store, preview decoder
    redcast-ui/                 Slint app (bin `redcast`): all screens, theme, i18n
    redcast-mock-engine/        fake engine for UI dev and UI tests (synthetic preview)
    redcast-core/               config (TOML), paths, logging with redaction, GPU/OS probe
    redcast-capture/            v4l2 / Media Foundation / network (MJPEG, RTSP) -> Frame
    redcast-vcam/               v4l2loopback + PipeWire (Linux), Media Foundation (Windows)
    redcast-audio/              PipeWire/cpal I/O, RNNoise, DeepFilterNet, virtual mic
    redcast-infer/              `ort` sessions, engine cache/prepare, fixed-shape RVM, fp16
    redcast-gpu/                wgpu context + WGSL kernels (refine, temporal, blur, composite, lens)
    redcast-face/               face landmarks, auto-frame, eye contact, relight, beauty
    redcast-engine/             pipeline orchestration + API server (bin `redcastd`)
    redcast-prepare/            `redcast prepare`: engines + shader pipeline cache
  xtask/                        fmt/clippy/test/parity/package automation
tools/parity/                   golden corpus + runners that compare Python vs Rust output
```

Dependency rule: `proto` depends on nothing internal; `client` and `ui` depend only on
`proto`/`client`; engine crates never depend on `ui`. CI enforces it (`cargo deny` + a
small `xtask check-deps`).

## 4. Technology decisions

### 4.1 UI: Slint

| Option | For | Against | Verdict |
|---|---|---|---|
| **Slint** | Declarative (QML-like, close to the KamLynk-style layout), popups are *believed* to be drawn **inside** the window on the winit backend (no xdg_popup, which is exactly what WSLg breaks; **unverified, the first check of S6**), winit scale factor, Windows+Linux, GPL-3.0 licence option, `@tr()` gettext i18n, Rust-native | Younger ecosystem, wgpu texture import still marked unstable | **chosen** |
| gtk4-rs | Familiar, mature | Same popup/DPI behaviour on WSLg, Linux-first | rejected |
| iced | Pure Rust, wgpu | Fewer widgets, text input/IME weaker | fallback if Slint blocks |
| egui | Fast to build | Immediate mode, non-native feel | rejected for the product |
| cxx-qt (Qt/QML) | Closest to KamLynk, KDE-native | C++ toolchain, heavier packaging on Windows | rejected for now |

Acceptance criteria that belong to the UI choice, tested in P1:

* HiDPI: crisp at 100/125/150/175/200 % on Wayland and X11, and on Windows (the target
  machine runs at 175 %). Preview is drawn at **physical** resolution.
* Every dropdown opens, is keyboard-operable and closes on Esc, on Wayland (KDE), X11 and Windows.
* 60 fps UI while the preview runs at 30 fps; UI thread never blocks on I/O.

Preview path: P1 uploads decoded RGBA with `slint::Image::from_rgba8` (3.7 MB per
720p frame: fine). P2c+: when engine and UI share a process, import the `wgpu` output
texture directly (Slint `unstable-wgpu` feature) to avoid the read-back.

### 4.2 Inference: `ort` (ONNX Runtime)

* Same ONNX models, same fixed-shape engines, same cache key `(ort, gfx, precision, WxH,
  downsample)`. `redcast prepare` builds them; the engine refuses to compile live and
  returns an empty matte (privacy: never show the real background) until ready.
* Execution providers: **MIGraphX** (AMD, Linux), **DirectML** (Windows, any GPU),
  CUDA/TensorRT (NVIDIA), CPU last. AMD's recommended path is MIGraphX (the ROCm EP is deprecated or removed in recent ONNX Runtime releases: **verify against the pinned version in S1**).
* **Spike S1 (blocking P2b):** confirm `ort` exposes MIGraphX, or load the AMD
  `onnxruntime_migraphx` library through `load-dynamic` and register the EP by name.
  Fallback: a tiny C ABI shim around the ORT C API.
* Known runtime behaviour to preserve or improve: two HSA runtime threads spin at 100 %
  each under WSL (re-measure on native Linux first: it may not exist there).

### 4.3 GPU post-processing: `wgpu` compute (WGSL)

Replaces CuPy-on-ROCm. One backend for Vulkan (AMD/NVIDIA/Intel, Linux), DX12 (Windows).

| Stage (Python today) | Rust/WGSL plan | Difficulty |
|---|---|---|
| closing 5x5, dilate (elliptic footprint), gaussian (separable) | direct kernels, footprints and sigma as uniforms (no per-slider-value recompile: shaders are specialised by workgroup size only) | low |
| LUT / sigmoid / core solidify | pointwise kernel | low |
| small-hole fill (`fill_holes` + label + area/span filters) | two-pass connected components (union-find/label propagation) on the hole mask, per-label bounds via atomics | **high**, parity-critical |
| temporal EMA with motion gate | pointwise + one reduction for the global motion mean | low |
| background blur (downscale 4x, gaussian, upscale, desaturate/dim) | mip-style downsample + separable blur + bilinear up | medium |
| fused composite | one kernel (blur + matte + despill later) | low |
| lens (remap, vignette, unsharp) | same maps as `video/lens.py`, bilinear gather | low |

A real advantage: shader pipelines are cached by the driver and by `wgpu`'s pipeline
cache; the preparation step only warms them. The 303-kernel hiprtc sweep goes away.

Remove/Replace mattes (floodFill, slit/hole preservation) stay CPU in P2c and move to GPU
as a separate work package once Blur is at parity (same split as Python today).

### 4.4 Capture, decode, virtual camera

* **Pragmatic first step (P2a): `gstreamer-rs`** driving the same elements the Python
  app uses today (`v4l2src`, `souphttpsrc ! multipartdemux`, `rtspsrc`, `decodebin`,
  `appsink`). It is cross-platform, battle-tested for RTSP/H.264, and removes risk from P2a.
  Pure-Rust capture (`v4l`, Media Foundation via `windows`, `retina` for RTSP,
  `zune-jpeg`/`openh264`) is an optional later swap behind the same `FrameSource` trait.
* Virtual camera, Linux: **v4l2loopback** (kernel module, package `v4l2loopback-dkms` on
  CachyOS) written through the `v4l` crate; **PipeWire** video node (`pipewire` crate)
  as a second sink for apps that read PipeWire cameras. Windows: Media Foundation
  virtual camera (`MFCreateVirtualCamera`, Windows 11); **Spike S2**: needs a COM
  media source, estimate before committing; fallback is documenting OBS Virtual Camera
  compatibility.
* Phone camera: pull model, identical contract to `video/network_camera.py`
  (`net:<url>`, validation, redaction, reconnect budget, geometry normalised to the
  configured size so engine shapes never change).

### 4.5 Audio

* I/O: `pipewire` on Linux, `cpal` (WASAPI) on Windows. Virtual microphone: PipeWire
  null-sink/loopback on Linux; Windows needs a virtual audio driver (**Spike S3**; out of
  scope for the first Windows release, document VB-Cable-style workaround).
* Noise suppression: `nnnoiseless` (RNNoise port, pure Rust) and the official
  DeepFilterNet Rust implementation (`libDF`/`deep_filter`). Both are Rust-native already.
* Transcription: `whisper-rs`. Summaries: call a local Ollama HTTP endpoint, drop the
  bespoke LLM runtime. Meeting features are P3.

### 4.6 Face stack

MediaPipe is a C++/Python stack. Plan: export the Face Landmarker models to ONNX once
(**Spike S4**: check conversion fidelity), run through `ort` like the matting model. Auto-frame,
eye contact (gaze redirection), relighting and beauty are then ordinary tensor/image code on
the GPU kernels from 4.3. Parity is judged on landmark fixtures, not on pixels.

### 4.7 Config and data

TOML via `serde`, **same keys as today** (`~/.config/redcast/config.toml`), with a
versioned migration. `network_cameras` entries keep their `name<TAB>url` format.
Caches: `~/.cache/redcast/{engines,gpu,models}`. Logs: `~/.local/state/redcast/` (0700) with a
redacting layer (`tracing` + custom formatter that strips URLs/userinfo).

## 5. Platform matrix

| Capability | CachyOS (Arch, KDE/Wayland) | Windows 11 |
|---|---|---|
| UI | Slint (winit: Wayland + X11) | Slint (winit) |
| Inference | `ort` + MIGraphX (ROCm from Arch repos) / CUDA | `ort` + DirectML / CUDA |
| GPU post | wgpu Vulkan | wgpu DX12 |
| Camera in | v4l2 (GStreamer / `v4l`) | Media Foundation |
| Virtual camera | v4l2loopback + PipeWire | MF virtual camera (S2) |
| Virtual mic | PipeWire | driver needed (S3) |
| Package | AUR/`PKGBUILD`, AppImage | MSI/winget |

The WSL2 development setup is **retired** after the move to CachyOS: WSLg's compositor
breaks popups and scaling, WSL has no Vulkan GPU, and the 2 spinning HSA threads were
measured there. All performance and UI acceptance numbers are re-taken on native Linux.

## 6. Parity and quality gates (the thing that makes "no quality loss" checkable)

Corpus (`tools/parity/corpus`, synthetic + public domain only, **never camera frames**):
moving silhouettes with hair-like detail, hand/finger gaps, glasses, backlight,
checkerboard and grids (for the lens), 720p and 1080p, 300-frame sequences.

| Stage | Reference | Pass criterion |
|---|---|---|
| Matting output (`pha`) | Python session on the same ONNX + same prepared engine | max abs diff <= 1/255 per frame (same EP) |
| Refine (blur mode) | `_refine_alpha_full` CPU/GPU parity tests already in repo | mean abs <= 0.003, max <= 0.02 (existing tolerance) |
| Temporal EMA | Python `_temporal_smooth` | max abs <= 1e-4 over 300 frames |
| Background blur + composite | Python fused kernel | PSNR >= 45 dB, max diff <= 2 levels |
| Lens remap | `video/lens.py` CPU reference | max diff <= 2 levels, identical maps |
| Landmarks | Python MediaPipe output | mean landmark error <= 0.5 px at 720p |
| **Performance (RX 7700 XT, 720p, Quality, fp16)** | Python baseline | >= 30 fps with a 30 fps source, p95 latency <= Python, CPU <= Python |
| **Live safety** | n/a | zero shader/engine compilations after UI shown (counter exported in `stats`); 8 h soak with no memory growth > 2 % |

A gate failing blocks the switch-over for that module, nothing else.

## 7. Risks and spikes

| ID | Risk | Spike / mitigation | Blocks |
|---|---|---|---|
| S1 | `ort` lacks MIGraphX EP | load-dynamic + register by name, or C shim | P2b |
| S1-win | **Done 2026-12-20 (Windows 11, RX 7700 XT, ort 2.0.0-rc.15 + DirectML, ONNX Runtime 1.31)**: RVM `rvm_mobilenetv3_fp32.onnx` (the public RobustVideoMatting v1.0.0 file) runs natively through `ort::ep::DirectML` with `error_on_failure` (no CPU fallback), session ready in 0.2-0.3 s (DirectML needs no ahead-of-time engines, so Windows has no prepare step). 1280x720, fp32, synthetic input, input copied every frame: **ratio 0.5 = 23 ms (43 fps), ratio 0.25 = 13 ms (78 fps)** from Rust; the same model from Python/onnxruntime-directml measured 15.7 ms and 10.8 ms (dynamic graph) and 12.1 / 8.9 ms (fixed-shape graph), so the Rust loop still has headroom (avoid the `fgr` output and the per-frame copies, IoBinding, fp16). Reference: the WSL2/ROCm path was ~24 ms. Code: `rust/spikes/s1-dml` | P2b (Windows) |
| S2 | Windows virtual camera needs a COM media source | prototype `MFCreateVirtualCamera`, else document OBS VCam | Windows P2a |
| S3 | Windows virtual microphone needs a driver | out of scope v1 | Windows audio |
| S4 | MediaPipe -> ONNX fidelity | convert + compare on fixtures | P2d |
| S5 | `fill_holes` + labelling parity on GPU | implement vs CPU reference on the corpus first | P2c |
| S6 | Slint HiDPI/popup behaviour on KDE Wayland | **Partly done (2026-12-20, Windows 11, Slint 1.19.1, winit + femtovg)**: prototype in `rust/crates/redcast-ui`; at 175 % scale the window renders at physical resolution (2240x1400) with crisp text, ticks and icons; a `PopupWindow` dropdown is drawn inside the window and appears in a whole-window snapshot (so it is not an OS popup). **Still to verify on the real desktop: hover help timing, drag on the ruler, keyboard navigation, Wayland/KDE on CachyOS** | P1 |
| S7 | wgpu compute throughput vs HIP on RDNA3 | micro-bench blur+refine at 720p | P2c |
| R1 | Quota of the AI accounts is the real schedule limit | see `WORK_PACKAGES.md` | all |

## 8. Licence and attribution (required by the GPL while upstream code runs)

* The Python code is ~89 % upstream (NV Broadcast by doczeus, GPL-3.0-or-later). While any
  of it runs, upstream copyright notices stay: `LICENSE`, file headers, the About dialog.
* New Rust code is © willzmkv, GPL-3.0-or-later. Any module that is a **port** of upstream
  logic (constants, algorithms, structure copied or translated) carries the line
  "Portions derived from NV Broadcast by doczeus (GPL-3.0)" and is listed in `NOTICE`.
  Translating a Python file line by line is a derivative work; it is not a way to drop the notice.
* Only a clean-room rewrite (behaviour specified from the outside, implemented without
  reading the upstream source) would remove upstream notices from a module. That is a
  deliberate, separate, slow track and is **not** part of this plan.
* KamLynk (GPL-3.0, Qt/QML) is a visual reference only; nothing is copied from it.
