# Getting started (Windows 11)

## Requirements

| Need | Notes |
|---|---|
| Windows 11 | the engine uses Media Foundation, DXGI, DirectML, DPAPI |
| A DirectX 12 GPU | developed on an AMD RX 7700 XT; any DX12 GPU should run the DirectML path, but only AMD was tested |
| A camera | USB (UVC) through Media Foundation, or a phone running a motion-JPEG app |
| Rust, stable, **1.88 or newer** | `rustup update stable` (the code uses `slice::as_chunks`) |
| Visual Studio Build Tools | the "Desktop development with C++" workload (MSVC linker, Windows SDK) |
| Internet on first start | to download the matting models (about 120 MB; checksums verified) |

No Python, WSL, ROCm or CUDA is needed.

## Build

```powershell
git clone https://github.com/willzmkv/redcast
cd redcast\rust
cargo build --release --workspace
cargo build --release -p redcast-client --example engine_probe   # optional probe tool
```

The first build downloads the ONNX Runtime binaries (the `ort` crate) and compiles Slint and wgpu; allow several minutes.
Use `--release`: debug builds draw the preview far too slowly.

## Run

```powershell
.\target\release\redcastd.exe                  # the engine: API v1 on 127.0.0.1:43117
.\target\release\redcast-ui.exe --engine       # the window
```

* The engine writes `%LOCALAPPDATA%\RedCast\engine.json` (port and a random token); the window reads it. Nothing else can
  talk to the engine without the token, and browsers are rejected by their `Origin` header.
* The window starts the camera by itself. `--no-autostart` turns that off.
* On first start the engine downloads `rvm_mobilenetv3` and `rvm_resnet50`. The "prepare" state in the window shows
  progress. **IS-Net**, **MODNet** and the **depth model** (for the Lens blur) are fetched when you first choose them.

### Using the controls

* **Background**: Blur / Replace / Remove. Blur has two types: **Soft** (one even blur) and **Lens** (blur grows with
  distance from you, with disc-shaped bokeh). Replace opens a file picker (PNG, JPG, WebP). Remove makes a flat green
  screen (key it out in OBS with a Chroma Key filter).
* **Model**: RVM (people, with memory between frames: the default and the best we measured), MODNet, IS-Net.
* **Quality** (RVM only): Ultra, Quality, Balanced, Fast, Auto. Costs per frame at 720p: about 38, 29, 26, 20 ms.
* **Lens** tab: distortion fix, zoom (focal crop), vignette, sharpen.
* **+** next to the camera list: add a phone, see below.

### Send the picture to OBS (and from there to Zoom, Meet, Teams)

There is no camera device yet, so OBS reads a local address:

1. In the **Engine** tab, click **Copy OBS address**.
2. In OBS, add a **Browser** source, paste the address as the URL and set width and height to your capture size.
3. Press the big round button in RedCast. Until then, and after you stop, OBS gets a **black** picture; your own preview keeps
   running either way.
4. For call apps, click **Start Virtual Camera** in OBS and choose "OBS Virtual Camera" in the app.

If RedCast closes, OBS turns black and reconnects by itself when RedCast is back. If OBS was opened **before** RedCast, select the
source and click **Refresh** once.

The address stays the same after a restart, unless another program holds the port. It contains a secret: do not show it on stream.

### Phone as a camera

1. Install an app that serves motion JPEG over Wi-Fi: **DroidCam** (`http://IP:4747/video`) or **IP Webcam**
   (`http://IP:8080/video`).
2. Phone and PC on the same network. Click **+**, paste the address the app shows, **Add**.
3. Select the new camera in the list. RTSP (`rtsp://`) is refused with a message: it is not implemented yet.

Addresses are stored encrypted for your Windows user in `%APPDATA%\RedCast\network_cameras.json`.

## Where things live

| Path | What |
|---|---|
| `%APPDATA%\RedCast\settings.json` | your settings (validated against the path table on load) |
| `%APPDATA%\RedCast\network_cameras.json` | phone cameras, address encrypted with DPAPI |
| `%APPDATA%\RedCast\bridge.json` | the secret in the OBS address, encrypted with DPAPI (delete it to get a new address) |
| `%LOCALAPPDATA%\RedCast\models\` | downloaded networks (see [`MODELS.md`](MODELS.md)) |
| `%LOCALAPPDATA%\RedCast\backgrounds\` | copies of the replace-background pictures you picked |
| `%LOCALAPPDATA%\RedCast\engine.json` | port and token of the running engine |

## Command-line options and environment

`redcastd`

| Option | What |
|---|---|
| `--port N`, `--engine-json DIR` | other port, other place for `engine.json` |
| `--probe-camera` | list cameras and modes, capture 4 s, print fps and brightness (nothing stored) |
| `--grab DIR [N [MS]]` | developer bench: save N frames to DIR (**local files; read [`VALIDATION.md`](VALIDATION.md) first**) |
| `--compare DIR` | developer bench: run the same frames through every model, write contact sheets |

`redcast-ui`: `--engine [engine.json]` (real engine) or `--mock` (fake engine), `--no-autostart`,
`--snapshot out.png [--tab N] [--scroll PX] [--popup NAME] [--compare] [--dialog] [--disable-effects]` (render off-screen with the
synthetic picture, for design review), `--selftest`, `--selftest-engine [cold]`.

`engine_probe` (`cargo run --release -p redcast-client --example engine_probe -- ...`): `--start`, `--effects`,
`--mode ultra|quality|balanced|fast`, `--model rvm|modnet|isnet|birefnet|longpipe`, `--blur-kind gaussian|lens`, `--seconds N`. It prints fps and
brightness only.

Environment: `REDCAST_PROFILE=1` (stage timings each second), `REDCAST_SHOW_MATTE=1` (the window shows the raw and refined
matte as grey levels) or `=band` (the picture with the edge band tinted red). Diagnostics only; they show the camera on
your own screen and store nothing.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| fps stuck near 15–16 in a dim room | the **camera** lowers its frame rate with auto exposure. Add light, or turn off "low light / auto exposure priority" in the camera's own software. Check with every effect off: if it is still 15, it is the camera |
| `cargo build` says it cannot remove `redcastd.exe` / `redcast-ui.exe` | the program is still running (Windows locks the file). Close it |
| `redcastd`: "only one usage of each socket address" | another engine already holds port 43117. Close it or use `--port` |
| the camera is "busy" | another program holds it (the camera opens once). Close it |
| the matte flickers or the edge looks wrong | see [`VALIDATION.md`](VALIDATION.md); try `REDCAST_SHOW_MATTE=band` |
| a model failed to download | the toast says so; **Engine → prepare** retries. Files are verified by SHA-256 and moved into place only when complete |
| `engine_probe` cannot change settings | a window is connected and is the writer; the probe is read-only. Close the window |

## Develop

See [`AGENTS.md`](../../AGENTS.md) for the gates (fmt, clippy, tests), the contract rules and the pitfalls, and
[`ARCHITECTURE.md`](ARCHITECTURE.md) for the design.
