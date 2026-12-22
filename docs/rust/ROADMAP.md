# Roadmap: what is wanted and not built yet

Written 2026-12-21. Items are ordered by value to the owner's real use (streaming and calls from a home setup with a
USB webcam, with OBS and video-call apps). Each one says **what it is, how to approach it, the risk, and how to know it is done**.
`STATE.md` says what exists; this file is what does not.

Legend: effort S (days) / M (a week or two) / L (weeks) / XL (research project). Risk is about the unknowns, not the typing.

## 1. A real virtual camera ("RedCast Camera")  ·  effort XL  ·  risk high  ·  highest value

**No camera device exists**: `stream.vcam.live` is always `false`. OBS can read the picture through the bridge (item 2), and other
apps only through OBS's own virtual camera.

*Approach.* Windows 11 has a user-mode virtual camera API: `MFCreateVirtualCamera` (Media Foundation). It needs a **media
source** COM object (`IMFMediaSource` + `IMFMediaStream`, plus `IMFMediaSourceEx`, `IKsControl`, sample allocator control; see
Microsoft's *Windows-Camera / VirtualCamera* sample) registered under a CLSID, loaded by the Frame Server service, not by our
process. So frames must travel **engine → media source** across processes: a named shared-memory section (ring of 2–3 frames) plus
an event, with a security descriptor that lets the Frame Server's identity read it.

*Order of work.*
1. **Spike (S–M):** a minimal cdylib media source that shows a moving test pattern; register it (`HKCU`), create the virtual camera
   in session lifetime, confirm it appears in the Windows Camera app, **OBS (Video Capture Device)**, Chrome (`getUserMedia`),
   Teams/Zoom/Discord. Record which apps accept it. This answers "does it work" before any design.
2. Frame transport and format (NV12 or YUY2 from the GPU output; avoid an extra CPU copy), start/stop with the stream, a
   `vcam.live` that is only true while a consumer is reading.
3. Packaging: COM registration without admin if possible; an uninstaller that removes it.

*Fallback if the spike fails:* a DirectShow virtual-camera filter (older, still the most compatible with legacy apps), or a bridge
through OBS (item 2).

*Done when:* "RedCast Camera" is selectable in OBS **and** in a browser call, 30 fps at 720p, with effects on, and removing the
camera leaves no registry or file residue.

## 2. OBS bridge (stopgap)  ·  built and tried in OBS

Built in `bridge.rs` (`DECISIONS.md` D19, D20). The original plan:

Serve the final picture as motion JPEG on `http://127.0.0.1:<port>/video.mjpg` (token-protected or loopback-only) so OBS can add it as
a *Media Source* and use **OBS's own virtual camera** for other apps. Not a device, but works in a day and unblocks real use while
item 1 is built. JPEG-encode on its own thread only while a client is connected; show the URL and a copy button in the Engine tab.

*Done when:* OBS shows the effects picture at ≥ 25 fps with < 150 ms added latency, and the engine's fps is unchanged with no client.

## 3. Phone connection, made easy  ·  M  ·  medium risk

Done: add by pasting an `http://` motion-JPEG address (DroidCam, IP Webcam). Missing:
* **QR pairing**: the PC shows a QR code; the phone opens a page served by the engine that streams its camera back. Browsers allow
  `getUserMedia` only on HTTPS or localhost, so the page needs TLS: a per-install self-signed certificate (the phone shows a
  one-time warning) or a local CA the user installs. Prefer WebRTC for low latency; MJPEG over WebSocket is the simple version.
* **RTSP** (`rtsp://`): needs an RTSP client and an H.264/H.265 decoder (Media Foundation has a decoder; the RTP depacketising is the work).
* Discovery on the LAN (mDNS) instead of typing an address; show phone battery/orientation; auto-reconnect UI state.
* Portrait phones: rotate, and let the preview use the real size (today the size menu shows a fake 1280×720 entry).

*Done when:* from a fresh phone, in under a minute and without typing an IP, the phone's picture shows in the preview.

## 4. Auto-frame  ·  M  ·  medium risk  ·  shown as SOON

Keep the person centred by panning and zooming a crop. *Approach:* a light face/person detector on its own thread
(**YuNet** (OpenCV Zoo, Apache-2.0, 5 landmarks), or MediaPipe BlazeFace), ~5–10 detections a second, the target box smoothed with a
critically-damped spring (no jitter, no hunting), headroom rule, zoom limits, a dead zone so small moves do not move the picture;
apply the crop in the existing lens pass on the GPU (it already remaps the image). Modes in the contract: `center`, `follow`.
*Risk:* looking "robotic" if the smoothing is wrong: validate with real footage of walking, leaning, turning (see `VALIDATION.md`).
*Done when:* walking across the frame keeps you framed with no visible stutter, and standing still produces zero motion.

## 5. Relight and Beauty  ·  M each  ·  medium risk  ·  SOON

Both need a face region; share the detector of item 4 (and landmarks for a face mask).
* **Relight:** a soft key light on the face: a smooth gradient/specular lift weighted by a face-and-person mask, strength control,
  never touching the background. Risk: looks fake if applied to the whole frame or without a falloff.
* **Beauty:** skin smoothing (edge-preserving, e.g. guided/bilateral on the skin mask), denoise, enhance. Risk: plastic look, so
  keep it subtle by default and always compare with the original (the Compare button exists in the UI).

## 6. Eye contact  ·  XL  ·  risk high  ·  SOON

Redirect the gaze to the lens. NVIDIA's version is proprietary. No open, ready model for AMD/DirectML was found. Options: a
landmark-driven warp of the eye region (the upstream Python app has one, `video/eye_contact.py`, using face landmarks) or a learned
gaze-redirection network (research). Do after 4 and 5; expect uncanny results without careful limits (blink handling, strength cap).

## 7. Audio tab  ·  M  ·  low risk

Noise suppression (RNNoise, BSD-3), voice effects, mic meter, a virtual microphone. The state and paths exist in the contract
(`/audio/...`); the Windows engine implements none. A **virtual audio device** on Windows has the same driver problem as item 1
(consider VB-Cable as a documented dependency for the first version).

## 8. Camera controls and the "15 fps in a dark room" problem  ·  S  ·  low risk

The test webcam (Logitech C922) halves its frame rate with auto exposure in a dim room, and the preview then looks like an engine bug.
Expose the camera's own controls through Media Foundation / `IAMCameraControl` (exposure, "auto exposure priority"/dynamic frame rate,
gain, white balance, focus), a "keep 30 fps" switch, and a hint in the UI when the camera, not the engine, limits the rate.
**Built:** the Shutter setting (Auto, Steady, Fast; D25). Still open: gain, white balance, focus, and the hint.

## 9. Quality and performance work on what exists

* **Auto quality mode** currently equals Balanced. Make it adapt to GPU load and camera rate so the camera never drops frames.
* **Pipelining:** capture, inference and post-processing run in one thread per frame; overlapping the post-processing readback with the
  next inference would hide ~4 ms. Matting + edge colour + compose is 29 ms in Quality: 30 fps is tight, Ultra (38 ms) cannot reach it.
* **Lens blur tuning:** circle-of-confusion curve, a foreground-blur option, bokeh shape (disc vs polygon aperture blades), highlight
  bloom amount, sample count vs noise; validate on varied rooms. Today's constants live in `effects.rs` (`LENS_*`) and `gpu.rs`.
* **Single-frame models (MODNet, IS-Net):** temporal stability is weaker than RVM's. Either improve it (optical-flow warp of the previous
  matte) or **remove them from the selector**: on our frames RVM was better in every pose tested (`DECISIONS.md`). Owner decision pending.
* **Edge settings** from the original (dilate, sigmoid strength/midpoint, temporal EMA, skip interval) are in the contract; only
  softness is in the UI.
* **Learned edge refiners** of the original app (replace/remove variants) are not ported.
* Evaluate **MatAnyone 2** (community ONNX) on a consumer GPU: quality candidate, speed unknown (see `MODELS.md`).
* Higher resolutions (1080p, 4K), more than one camera, recording to file, hotkeys.

### Post-processing worth porting (survey of 2026-12-22; nothing here is built except the first line)

| Effect | Where it is known from | What it would fix here | Source and licence |
|---|---|---|---|
| Edge colour decontamination | After Effects "decontaminate edge colors" | rim of the old room; **built** for the single-frame networks | own code from the formula; the Photoroom repository has no licence, so nothing was copied |
| Shape + outline from two networks | - | BiRefNet's trailing outline; **built** (D24) | own work |
| Temporal denoise, motion compensated | Premiere / Neat-style denoisers | grain of the C922 in a dim room | ideas in `divergentnn/flowdenoise` (GPL-3.0, CUDA/Metal); Longpipe ships an optical-flow network (MIT) |
| Light wrap | keying plug-ins | cut-out look with Replace | `Halsu/halsu-plugins-for-streaming` (GPL-2.0: check "or later" before copying) |
| Skin smoothing | beauty filters | Beauty tile | `pixpark/gpupixel` (Apache-2.0) |
| Exposure, contrast, temperature, 3D LUT | Lumetri, OBS LUT filter | backlit, dark face | small own shader |

## 10. Linux engine (CachyOS first)  ·  XL

One engine per operating system, each native, sharing only the Slint front, the API v1 contract and `redcast-engine-core`.
Linux needs: V4L2 capture (`v4l` crate), a **v4l2loopback / PipeWire** virtual camera (much easier than Windows), inference through
ONNX Runtime with ROCm/MIGraphX or a Vulkan path, GPU post through `wgpu` (Vulkan: the WGSL shaders are reusable). The Python engine
(`src/nvbroadcast/api`) speaks the same contract today and is the reference until then.

## 11. Product and project hygiene

* Installer (MSIX/MSI/winget), code signing, an update channel, crash reports (opt-in, no frames).
* CI on GitHub Actions (format, clippy, tests; GPU tests run on a software adapter or skip) and release builds.
* i18n: the UI strings are English; a catalogue with pt-BR (toast texts are in `binding.rs`).
* Accessibility (keyboard navigation, screen-reader names in Slint), HiDPI audit beyond 100/175/200 %.
* Remove the Python scaffolding when nothing needs it (and keep the upstream credits as long as any of it runs).
* **Licensing decisions:** the RVM weights (GPL-3.0); MODNet's exact license; the app's own model download list.
* The Engine tab in the window is a placeholder ("built after the design is signed off"): GPU load, logs, model status, prepare.

## 12. Decisions the owner has not made yet

1. Keep or remove **MODNet** and **IS-Net** from the model selector (evidence says remove).
2. Keep **Ultra** (+9 ms for a barely visible gain on still frames)?
3. First target for the virtual camera: spike on Media Foundation, or ship the OBS bridge first?
4. Whether to publish releases (binaries) or source only.
