# RedCast: project state (2026-12-22)

The single page that says what is true **now**. Plans are in [`ROADMAP.md`](ROADMAP.md), reasons in
[`DECISIONS.md`](DECISIONS.md), models in [`MODELS.md`](MODELS.md).

## What RedCast is

Camera effects for AMD GPUs, in the spirit of NVIDIA Broadcast. A fork of
[NV Broadcast](https://github.com/Hkshoonya/nvidia-broadcast-linux) (DocZeus, GPL-3.0-or-later) that grew a **native Rust**
application: an engine and a Slint window, talking API v1 over a local WebSocket. Owner: willzmkv. Branch of record:
`redcast/amd-backends`. The upstream Python app is still in the repository (`src/nvbroadcast/`) and its credits stay.

## Workspace (`rust/`), all gates green at the last commit

`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (about 100 unit and integration tests, plus the UI self-tests `--selftest`).

| Crate | What it is |
|---|---|
| `redcast-proto` | API v1 types, typed `EngineState`, the one table of settable paths, RFC 6902 patches, preview header, JSON Schema (a test parses `API.md` Appendix B and fails on drift) |
| `redcast-server` | WebSocket server: token, Origin check, one UI + read-only clients, fan-out, preview delivery |
| `redcast-engine-core` | `Core<P: Platform>`: validation, atomic `set.many`, patches, lens rules; platform-neutral |
| `redcast-engine-windows` | **the Windows engine** (`redcastd`), see below |
| `redcast-client` | reconnecting client, typed state, preview decoding; `engine_probe` example |
| `redcast-ui` | the Slint window (`redcast-ui`), bound to an engine with `--engine` or to the mock with `--mock` |
| `redcast-mock-engine`, `redcast-synth` | fake engine and synthetic picture (never a camera frame) for UI work and contract scripts |
| `spikes/s1-dml`, `spikes/s2-single` | throw-away benchmarks (RVM; single-frame models and depth) |

## The Windows engine today

| Feature | State |
|---|---|
| USB camera (Media Foundation), mirror, preview to the window (~25 fps) | works |
| Phone / network camera over `http://` motion JPEG, address encrypted (DPAPI) | works against a fake phone; **not tried with a real app**; RTSP refused with a reason |
| Background **blur**: Soft or **Lens** (depth + disc bokeh), strength, dim, desaturate, edge softness | works |
| Background **replace** (picture picker) and **remove** (green screen) | works in tests; not exercised in the live window |
| Matting: RVM (Ultra / Quality / Balanced / Fast / Auto), MODNet, IS-Net, BiRefNet lite with RVM, Longpipe XL | works; RVM is the recommended one (`DECISIONS.md` D6, D23, D24) |
| Memory of the room that cleans RVM's matte around moving hands (fixed camera) | works, with known defects ([`HANDOFF.md`](HANDOFF.md)) |
| Shutter: Auto, Steady (default), Fast; warnings when Fast is too dark and when Auto makes the camera slow | works on a Logitech C922 |
| Edge colour from the network's foreground estimate | works |
| Lens correction (distortion, focal crop, vignette, sharpen) | works, GPU |
| Preview separate from publishing: the camera opens for the preview, the big button publishes | works |
| **OBS bridge**: motion JPEG on `127.0.0.1:43118` with a secret in the path, black unless publishing | works in OBS 33.0.3 (Browser source, isolated copy): 30 fps, black when stopped or closed, reconnects. If OBS opens first, the source needs one Refresh |
| Compare (original / processed) | works in the self-test; not exercised in the live window |
| Models: download on first use, SHA-256 checked | works |
| `/video/*` settings persisted in `%APPDATA%\RedCast\settings.json` | works |
| **Virtual camera**, Auto-frame, Eye contact, Relight, Beauty, Audio, recording | **not built** (SOON in the window); `vcam.live` is always false |

Typical cost per frame at 720p on an RX 7700 XT: Ultra 21 ms, Quality 18, Balanced 17, Fast 13 (network and edge colour, fp16); lens blur +4–5 ms. The camera
(not the engine) was the limit in most runs: 15–16 fps in a dim room.

## Known problems and limits

* **No camera device** (no virtual camera): other programs get the picture only through the OBS bridge.
* Compare lays the original over the result; with lens correction on, the two do not line up (the original is not corrected).
* The camera stays open when the window closes while the engine keeps running.
* The Audio tab is a placeholder; the Engine tab only has the OBS address.
* Auto quality mode = Balanced (does not adapt yet).
* MODNet cuts an arm held away from the body; IS-Net keeps objects behind you; both are weaker than RVM on the frames we judged.
* Single-frame models have weaker temporal stability than RVM.
* The Python engine (`python -m nvbroadcast.api`) speaks the same contract but lacks several features and runs under WSL2/ROCm;
  it is legacy.
* Moving hands were validated on recordings of one person, one room and one camera (`DECISIONS.md` D26–D28).

## Open owner decisions

See `ROADMAP.md` §12: remove MODNet/IS-Net?, keep Ultra?, virtual-camera route, publishing binaries, RVM-weights license.

## History pointers

The commit messages (the older ones in Brazilian Portuguese) carry the measurements. Useful ones: the quality modes and ResNet50 (`Qualidade:`), the matte-aware blur,
the edge colour from `fgr`, the continuous blur, MODNet and the removal of BiRefNet, the lens blur, phone cameras.
