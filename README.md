<p align="center">
  <img src="data/icons/dev.willzmkv.RedCast.svg" width="110" alt="RedCast">
</p>

<h1 align="center">RedCast</h1>

<p align="center">
  Camera effects for <strong>AMD GPUs</strong> (and any DirectX 12 GPU): background blur, replace and remove,
  a lens-style depth blur, lens correction, phone cameras. Native, local, no cloud.
</p>

<p align="center">
  <a href="README.pt-BR.md">Português</a> ·
  <a href="docs/rust/GETTING_STARTED.md">Getting started</a> ·
  <a href="docs/rust/STATE.md">Project state</a> ·
  <a href="docs/rust/ROADMAP.md">Roadmap</a> ·
  <a href="AGENTS.md">Guide for AI agents</a>
</p>

> [!IMPORTANT]
> **RedCast is a derivative of [NV Broadcast](https://github.com/Hkshoonya/nvidia-broadcast-linux)**, created by
> **DocZeus** ([@Hkshoonya](https://github.com/Hkshoonya)) and released under GPL-3.0-or-later. This repository began as a
> fork of it and still contains its Python application (`src/nvbroadcast/`). The canonical upstream is
> <https://github.com/Hkshoonya/nvidia-broadcast-linux>; official NV Broadcast releases are published there.
> The original `LICENSE` (including its attribution requirement), `NOTICE` and `CONTRIBUTORS.md` are kept unchanged.
> The upstream README is preserved in [`docs/upstream/NV_BROADCAST_README.md`](docs/upstream/NV_BROADCAST_README.md).
> RedCast is **not** affiliated with or endorsed by NVIDIA; NVIDIA, NVIDIA Broadcast, CUDA, TensorRT and Maxine are
> trademarks of NVIDIA Corporation.

## What it is

NVIDIA Broadcast is great, but it needs an NVIDIA RTX card. RedCast aims at the same result on **AMD** hardware, and on
Windows it is a **fully native Rust application**: no Python, no WSL, no ROCm, no CUDA.

```
 camera (USB or phone) ──► capture ──► matting network (ONNX Runtime + DirectML) ──► GPU post-processing (wgpu / D3D12)
                                                                                         │
 Slint window  ◄── preview ◄── API v1 over a local WebSocket (127.0.0.1) ◄───────────────┘
```

Everything runs on your PC. No camera frame is ever uploaded, and the engine listens only on `127.0.0.1`.

## What works today (Windows 11, measured on an RX 7700 XT + Logitech C922)

| Area | Status |
|---|---|
| USB camera capture (Media Foundation) | works, 28–32 fps at 1280×720 when the camera delivers it |
| **Phone / network cameras** | works for `http://` motion-JPEG apps (DroidCam, IP Webcam); the address is stored encrypted (DPAPI). RTSP is not supported yet. *Not yet tried with a real phone app* |
| **Background: blur** | RVM matting (MobileNetV3 or ResNet50) on the GPU; **Soft** (uniform) or **Lens** (depth-aware blur with disc bokeh); strength, dim, desaturate, edge controls |
| **Background: replace / remove** | replace with your picture; remove = flat green screen for chroma keying |
| Matting models | RVM (5 quality modes: Ultra, Quality, Balanced, Fast, Auto), MODNet, IS-Net. See [`MODELS.md`](docs/rust/MODELS.md) |
| Edge quality | the person's edge pixels use the network's foreground colour, not the camera colour mixed with the room |
| **Lens correction** | distortion, focal crop, vignette, sharpen; GPU pass |
| **Output to OBS** | a local address for an OBS Browser source; OBS's own virtual camera takes it to Zoom, Meet or Teams. Tried with OBS 33 |
| Mirror, grid, live preview, compare with the original | works |
| Engine API v1 | documented, versioned, with contract tests and a schema ([`API.md`](docs/rust/API.md)) |

Not done yet (shown as **SOON** in the app): **virtual camera driver** (so that apps see "RedCast Camera" without OBS),
**Auto-frame**, **Eye contact**, **Relight**, **Beauty**, **Audio** tab, recording, a Linux engine. Details and the plan
for each are in the [**roadmap**](docs/rust/ROADMAP.md).

## Quick start (Windows 11)

Requirements: Windows 11, a DirectX 12 GPU, a camera, [Rust](https://rustup.rs) (stable, 1.88 or newer) and the
Visual Studio Build Tools (C++ workload).

```powershell
git clone https://github.com/willzmkv/redcast
cd redcast\rust
cargo build --release --workspace
cargo build --release -p redcast-client --example engine_probe   # optional: command-line probe

.\target\release\redcastd.exe                  # the engine, on 127.0.0.1:43117
.\target\release\redcast-ui.exe --engine       # the window
```

The first start downloads the matting models (about 120 MB) into `%LOCALAPPDATA%\RedCast\models`, checking each file's
SHA-256. Other models are fetched the first time you choose them. Full instructions, flags, files and troubleshooting:
[`docs/rust/GETTING_STARTED.md`](docs/rust/GETTING_STARTED.md).

## Repository map

| Path | What |
|---|---|
| `rust/` | **the RedCast Rust workspace** (engine, API, UI). Start here |
| `rust/crates/redcast-engine-windows` | the native Windows engine (`redcastd`) |
| `rust/crates/redcast-ui` | the Slint front (`redcast-ui`) |
| `rust/crates/redcast-proto`, `-server`, `-engine-core`, `-client` | API v1 types and rules, WebSocket server, engine semantics, client |
| `rust/crates/redcast-mock-engine`, `-synth` | fake engine and synthetic picture for UI work and contract tests |
| `rust/contract/`, `rust/spikes/`, `rust/snapshots/` | contract scripts (JSON lines), measurement spikes, UI snapshots (synthetic picture only) |
| `docs/rust/` | **RedCast documentation**: [index](docs/rust/README.md) |
| `src/nvbroadcast/` | upstream Python application (the old engine; kept while its code still runs) |
| `AGENTS.md`, `CLAUDE.md` | guide for AI coding agents working in this repository |

## Documentation

* [Getting started](docs/rust/GETTING_STARTED.md): build, run, flags, files, troubleshooting
* [Project state](docs/rust/STATE.md): what is done, what was measured, known problems
* [Roadmap](docs/rust/ROADMAP.md): everything wanted and not built yet, with technical notes
* [Models](docs/rust/MODELS.md): every network used, license, checksum, measured cost
* [Decisions](docs/rust/DECISIONS.md): why things are the way they are, with the evidence
* [Validation](docs/rust/VALIDATION.md): how to judge picture quality honestly, and the offline bench
* [Architecture](docs/rust/ARCHITECTURE.md), [API v1](docs/rust/API.md), [Design](docs/rust/DESIGN.md)
* [Privacy and security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Agent guide](AGENTS.md)

## License

GPL-3.0-or-later (see [`LICENSE`](LICENSE)). The Rust code is © willzmkv; the Python application is © DocZeus and
contributors under the same license. Neural-network weights are **not** part of this repository: they are downloaded
from their publishers and keep their own licenses ([`MODELS.md`](docs/rust/MODELS.md)).
