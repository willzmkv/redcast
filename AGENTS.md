# Guide for AI coding agents (and humans in a hurry)

This file is for any agent (Claude Code, Codex, Gemini CLI, Copilot, Cursor...) working in this repository.
Read it before editing. `CLAUDE.md` only points here.

## 1. The project in one paragraph

**RedCast** brings NVIDIA-Broadcast-style camera effects to AMD GPUs. The product is a **native Rust application**:
an engine (`redcastd`) that captures the camera, runs neural networks on the GPU and composes the picture, and a Slint
window (`redcast-ui`) that talks to it over **API v1** (WebSocket on `127.0.0.1`). The Windows engine is finished enough
to use; a Linux engine and a virtual-camera driver are not written. The repository also contains the **upstream Python
app** (NV Broadcast by DocZeus, GPL-3.0) in `src/nvbroadcast/`; it is legacy scaffolding and must keep its credits.

Read next, in this order: [`docs/rust/HANDOFF.md`](docs/rust/HANDOFF.md) (where the last session stopped),
[`docs/rust/STATE.md`](docs/rust/STATE.md) (what is true now),
[`docs/rust/ROADMAP.md`](docs/rust/ROADMAP.md) (what is wanted), [`docs/rust/DECISIONS.md`](docs/rust/DECISIONS.md)
(what was decided and why, with measurements), [`docs/rust/API.md`](docs/rust/API.md) (the contract).

## 2. Map

```
rust/                         Cargo workspace (edition 2021, Rust >= 1.88, Windows is the primary target)
  crates/redcast-proto        API v1 types, EngineState, the ONE table of settable paths (paths.rs), patches, schema
  crates/redcast-server       WebSocket server (tungstenite, threads): security rules, fan-out, preview delivery
  crates/redcast-engine-core  Core<P: Platform>: API semantics (validation, atomic set.many, patches); platform-neutral
  crates/redcast-engine-windows  the Windows Platform: `redcastd` (capture, inference, GPU post, settings, models)
  crates/redcast-client       reconnecting client with typed state; examples/engine_probe.rs (CLI probe)
  crates/redcast-ui           Slint front: ui/app.slint + src/binding.rs (state <-> widgets)
  crates/redcast-mock-engine  fake engine for UI work and the contract scripts
  crates/redcast-synth        synthetic picture (never a camera frame)
  contract/*.jsonl            contract scripts any engine must pass
  spikes/                     throw-away measurements (s1-dml: RVM, s2-single: single-frame models)
docs/rust/                    all RedCast docs
src/nvbroadcast/              upstream Python app (legacy; api/ is a Python engine speaking API v1)
```

Engine internals (`rust/crates/redcast-engine-windows/src`): `platform.rs` (the `Platform` impl: cameras, models,
settings, tick), `processor.rs` (the per-frame pipeline thread), `capture.rs` (Media Foundation + `FrameSource` trait),
`shutter.rs` (exposure), `netcam.rs` (phone cameras), `matting.rs` (RVM on its own thread), `room.rs` (memory of the room that cleans the
matte), `assist.rs` (BiRefNet fills what RVM lost), `bridge.rs` (OBS), `single.rs` (IS-Net / MODNet, guided filter), `depth.rs` (depth for
the lens blur), `gpu.rs` (WGSL compute shaders + host code), `effects.rs` (`Effects` + the **CPU reference** of every
GPU pass), `models.rs`, `secrets.rs` (DPAPI), `settings.rs`, `offline.rs` (validation bench).

## 3. Commands (from `rust/`)

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings      # must be clean
cargo test --workspace                                     # GPU tests skip themselves if no adapter opens
cargo build --release --workspace                          # redcastd.exe, redcast-ui.exe
cargo build --release -p redcast-client --example engine_probe   # `--workspace` does NOT build examples
UPDATE_SCHEMA=1 cargo test -p redcast-proto                # regenerate the JSON Schema and src/nvbroadcast/api/paths.json
$env:REDCAST_PROFILE = "1"; .\target\release\redcastd.exe  # per-stage timings once a second
.\target\release\redcast-ui.exe --snapshot out.png         # render the window off-screen (synthetic picture)
```

Python side (only when you touch `src/nvbroadcast/api` or the contract): `PYTHONPATH=src python -m pytest tests/test_api_engine.py`.
The test regenerates `tests/fixtures/api_state_sample.json` when it is deleted; the Rust tests read it too.

## 4. Gates: nothing is "done" before these pass

1. `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
2. **GPU work has a CPU reference.** Every shader pass has a CPU twin in `effects.rs`; `gpu::tests` run both on the same
   input and require the same picture (largest difference 1–3 of 255). Change one, change the other, keep the test.
3. **Picture quality is judged by eye on real frames, not assumed.** See [`VALIDATION.md`](docs/rust/VALIDATION.md).
   A test that passes proves behaviour, not that the picture looks right.
4. **Say what you did not verify.** A report that lists only successes is wrong. Say "not tried with a real phone app",
   "judged on 8 frames in one pose", and so on.

## 5. Rules that came from real mistakes

**Quality and honesty**
* Never trade picture quality for speed silently. Measure the faithful version first; if it fits, use it. If it does not,
  say so **before** applying the cheaper one, with the number.
* Do not claim a model or setting is "better" without a comparison on the same frames. Do not claim you saw something
  you could not see.
* When a result contradicts the user's eyes, believe the user and find the cause (`REDCAST_SHOW_MATTE=band` shows the edge
  band; `redcastd --compare` runs every model on the same frames).

**Privacy** (see also [`SECURITY.md`](SECURITY.md))
* **Camera frames never go into the repository, logs, fixtures, docs or any online service.** UI snapshots use the
  synthetic scene. The offline bench (`redcastd --grab` / `--compare`) writes local files only; whoever runs it deletes them.
  Only capture frames with the explicit permission of the person in front of the camera.
* Network-camera addresses can contain passwords: never log or echo them. They are stored encrypted (DPAPI).
* Never commit tokens, `engine.json`, `settings.json` or model files. Check commit author e-mail (use the GitHub
  `...@users.noreply.github.com` address, not a personal one).

**Not breaking the person at the keyboard**
* The engine and window are processes the user may be using: **do not kill or restart `redcastd` / `redcast-ui` while a
  window is open** unless asked. A running `.exe` is locked on Windows, so builds fail until it stops; stop it deliberately.
* The camera opens once. If the window holds the engine, a second client (like `engine_probe`) is **read-only**; its `set`
  calls are refused and its measurements are of the user's session, not of yours.
* GPU-heavy runs (benchmarks, `--compare`, tests) compete with games and streams. Check what is using the GPU first.
* A camera in a dim room drops to ~15 fps by itself (auto exposure). That is not an engine regression: compare against
  a run with every effect off before blaming the code.

**Contract discipline**
* `docs/rust/API.md` Appendix B, `crates/redcast-proto/src/paths.rs`, the generated schema and
  `src/nvbroadcast/api/paths.json` are one thing. A test parses Appendix B and fails if they drift. Changes must be
  **additive**; an engine that cannot do something answers `unsupported` with a reason (the Python engine does this for the
  lens blur).
* The UI never reaches into an engine: it only speaks API v1 (`binding.rs`). A new control = path in `paths.rs`, field in
  `state.rs`, row in `API.md`, binding in `binding.rs`, widget in `app.slint`, then regenerate (`UPDATE_SCHEMA=1`).

**Engine pitfalls we hit**
* `wgpu` allows 8 storage buffers per stage by default; the post pass binds 10, so `GpuPost::new` requests more.
* Uniform struct layout in WGSL: keep `vec4` groups; the host builds the byte array by hand (`gpu.rs`, `process_with`).
* ONNX models with side outputs (IS-Net) are slow if you read them all: select only the final output (`OutputSelector`).
* DirectML needs `with_memory_pattern(false)` and one global ONNX Runtime environment per process (`OnceLock`).
* Windows sleeps in 15.6 ms steps unless `timeBeginPeriod(1)` is called (the engine does it).
* `rustfmt` rewraps code, which breaks scripted text edits that match exact strings: format first, then edit.
* Slint `Flickable`: use `content-height`/`content-y` (the `viewport-*` names are deprecated).

## 6. Style

* Match the surrounding code: comment density, naming, idiom. Comments say **why**, not what.
* No new dependency without checking its license (must be GPL-3.0-compatible) and saying why.
* Network and file I/O belong in the engine, never in the UI crate (the UI only calls API v1; the file dialog is the one
  exception and runs off the UI thread).
* Commit messages: imperative or descriptive, say what changed **and why**; the repository's history is part of the
  documentation (decisions and measurements live in commit bodies). Never rewrite published history without asking.

## 7. Picking up work

1. Read `docs/rust/ROADMAP.md`; each item lists the approach, the risk and how to know it is done.
2. Write the acceptance test or the validation recipe first.
3. Work in small commits; run the gates; update `STATE.md` (what is true) and, if you made a decision,
   `DECISIONS.md`.
4. In the final message: what changed, what you measured, what you did **not** verify, what is left.
