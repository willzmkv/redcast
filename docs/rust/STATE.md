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
