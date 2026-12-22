# Decisions and the evidence behind them

A log of the choices that shape the project, newest area first within each group. Each entry: what was decided, **why**, and the
measurement or observation it rests on. If you want to reverse one, start by reading its evidence.

## Product and process

**D1. One native engine per operating system; no dependency on the original Python code.** (2026-12-19, owner)
Windows runs Rust only (Media Foundation, DirectML, wgpu). Linux will get its own engine later. What is shared is the Slint
front, API v1 and `redcast-engine-core`. *Why:* the first Windows attempt ran the Python engine inside WSL2/ROCm; the owner wanted
"no Linux on Windows". The WSL setup also showed two spinning HSA threads and broken GTK popups.

**D2. The UI only speaks API v1.** The window never reaches into an engine, so the same window drives the mock engine, the Python
engine and the Windows engine (and later Linux). Contract tests (`rust/contract/*.jsonl`) pin the semantics.

**D3. No silent quality-for-speed trades.** (2026-12-20, owner correction) The Windows engine first ran every quality mode on
MobileNetV3 "to keep the fps", without saying so or comparing. The owner objected. Measuring the faithful ResNet50 mode showed it
cost only ~3 ms more at the time. *Rule:* measure the faithful version first; if a cheaper one is needed, say so before, with the number.

**D4. Validate on real frames, locally.** (2026-12-21, owner) Validating blind produced several wrong claims. The owner allowed
saving camera frames **locally only**; the offline bench exists for that (`VALIDATION.md`). Frames are deleted afterwards and never
leave the machine.

**D5. Never restart what the user is using.** Several measurements were taken from a user's live session by accident, and builds
failed on locked executables. See `AGENTS.md`.

## Picture pipeline

**D6. RVM is the default matting model; it is the only one with memory between frames.** On the same 12 frames, RVM was clean in
every variant; MODNet had a dark rim and cut a raised arm into blocks; IS-Net kept a fan and left junk (`MODELS.md`,
`VALIDATION.md`). Searches found no model that clearly beats RVM for live webcam use on AMD hardware (RVM's own paper reports better
handling of moving body parts than MODNet). **Open:** remove MODNet and IS-Net from the selector (roadmap §12).

**D7. BiRefNet removed.** 3.5 s per matte on DirectML (Swin transformer at 1024², fp32). Unusable live; the original app also
warns that it needs a large NVIDIA GPU.

**D8. Compose the edge with the network's foreground colour (`fgr`).** The camera pixel on a soft edge already contains the room;
composing it leaves a light fringe (visible on the owner's shoulder against a bright wall). The original app reserves the `fgr`
output but never uses it. `fgr` differs from the camera by 0.3/255 inside the person (no seam) and 14–35/255 on the edge. Cost
+5 ms (read-back 1.1, pack on 4 threads 2.5, release 1.3). Only edge pixels are converted: converting the whole image cost 4 ms more.

**D9. The blur only samples background.** The background blur is computed from pixels weighted by `(1 − alpha)²` and normalised
after interpolation, so the person's hair and skin never smear into the room. Fixed a dark halo seen in the owner's screenshot.

**D10. Blur strength is continuous.** The first version used whole-pixel box radii at ¼ resolution, so the slider moved in steps of
about 10 %, then jumped between 0 % and 1 %. Now: fractional radii, and the first 10 % fade in from the sharp room (the pipeline cannot
blur less than a few pixels). Regression tests keep it that way.

**D11. Lens blur = depth + gather bokeh.** The owner pointed out (correctly) that OBS plugins offer a depth-based focal blur and that
a flat blur does not look like a DSLR. Depth Anything V2 Small gives a relative depth map; the person's depth is the focus; a
half-resolution gather pass (96 samples on a disc rotated per pixel, matte-aware, highlights weighted up) makes the bokeh; the full-size
pixel is kept where the blur is small (the half-size result would soften what is in focus: found by a test). Cost +4–5 ms/frame.
The depth network runs on its own thread, a few times a second: a room hardly moves.

**D12. Guided filter for the single-frame models.** A 1024² network squeezed onto the frame gives a soft band around the subject; a
guided filter (He et al., half-size, window ≈ h/16) closes it. Not in the original app. A first window of h/90 did nothing: the fit
sees a flat patch unless the window reaches across the unsure band.

**D13. Remove = green screen, Replace without a picture = grey 128, Dim scale 0.6**: all as in the original app (the first
version used black and 0.8; both were deviations).

## Engine and platform

**D14. ONNX Runtime + DirectML through the `ort` crate, one global environment, `error_on_failure`.** No silent CPU fallback; the
matte is never skipped: if the network cannot run, the picture pauses and a toast says so (the effect is a promise, so the raw camera
is never shown instead).

**D15. GPU post-processing in `wgpu` (D3D12) compute shaders, with a CPU reference.** CPU post-processing was 27 ms of a 45 ms frame
(22 fps); on the GPU it is 2.7–3.5 ms. The CPU path stays as the reference for tests and as the fallback.

**D16. Single-frame models run on a worker thread when they are slow (IS-Net), in step with the camera when they are fast (MODNet).**

**D17. Phone cameras over HTTP motion JPEG first.** RTSP needs a client plus an H.264 decoder; the contract (`camera.probe/add/remove`)
already existed. Addresses are encrypted with DPAPI because they can hold passwords.

**D18. Contract changes are additive.** Added: quality mode `ultra`, model `modnet`, `/video/background/blur_kind`. The Python engine
answers `unsupported` for what it cannot do.

**D19. Capturing and publishing are two things.** (owner feedback, issue #3) `capture.start` opens the camera for the preview,
`stream.start` publishes. Additive: a client that never calls `capture.start` gets the old behaviour, where `stream.stop` closes the
camera. The window says "Preview only", "Live, nothing connected" or "Live to OBS", and names the camera device only when
`vcam.live` is true.

**D20. The OBS bridge is motion JPEG with a secret in the address.** OBS cannot send headers, so the secret is in the path; it is kept
(DPAPI) so the address saved in OBS survives a restart. While nothing is published it sends black, not the last picture: a frozen face
after "stop" would be a surprise. OBS opens a small
page that plays the stream: the raw stream as a page froze on the last face when the engine closed and never came back (seen in OBS
33.0.3). JPEG quality 92, full colour resolution, because OBS compresses again. Encoding happens on its own
thread and only while somebody is connected. Measured with a synthetic 720p30 network camera: 30.0 fps at the reader; from the
camera sending a picture to the reader having it, median 19 ms with no effects and 46 ms with blur in Quality (whose pipeline takes 27).
In OBS, with no effects, the picture is in the scene after a median of 63 ms (the raw stream as a page took about 100). With the real C922 in a dim
room the reader got every picture the camera gave: 15 fps, with and without effects.

**D21. The person is not in the depth map of the lens blur.** (owner screenshots, issue #20) The map is coarser than the picture and
a few hundred milliseconds old, and the person is the focus. Their depth therefore reached past the outline, and the room there was
drawn unblurred: thin vertical lines above a cap (the grooves of the wall) and sharp pieces behind the neck. Now the matte of the
*same* frame, plus a margin, is cut out of the map and the room around fills it; the focus is read before that. Checked with a moving
person over a striped wall in the whole engine: sharp pixels next to the person 0.9% before, 0.0% after, with the same speed (27.9
fps). Edge softness, dilation and the sigmoid were compared on the owner's screenshots and left alone: the differences were tiny.

**D22. Spikes above the head are removed by asking where the line goes.** (issue #20) RVM works on a small picture and is scaled up
along the lines of the camera picture, so the matte creeps up every groove of a panelled wall; the smaller the ratio, the longer the
spike (worst in Fast). A plain "remove thin things" filter would eat hair. `remove_spikes` takes off a thin sliver only when the same
colour runs on in a straight line to where there is no person: a groove goes on, a hair ends. On real frames (a dummy with a cap in
front of a panelled wall) the spikes were gone in every quality mode; of hairs *drawn* onto such a frame 98.9% stayed. Not judged on
real loose hair.

**D23. Two more networks, and RVM stays the default for now.** (issue #23) BiRefNet lite kept the whole subject in all five bench
pictures, RVM Ultra in two (`MODELS.md`). It is slow, so its outline trails; which one looks better on a moving person is the
owner's call on the live picture. D24 changes what the option runs.

**D24. The BiRefNet option runs two networks.** On a real recording of the owner moving, BiRefNet alone left sharp pieces of the
room beside the head and blurred the hands, because its matte is several pictures old; RVM followed the movement. Now RVM ResNet50
at 0.375 cuts every frame and BiRefNet only *adds* what RVM lost: where a whole patch is missing, the picture has not changed since
that matte, and the last two BiRefNet mattes agree (`assist.rs`). It never takes anything away. If BiRefNet is missing or fails, RVM goes on
alone. Rejected: mixing in both directions (an old matte cut into a moving arm and left specks in the room).

**D25. The shutter is a setting, and Windows starts with `steady`.** (issue #14) The torn fingers in the owner's recording could be
reproduced by smearing a cut-out the way a long exposure does: with a known true matte, the mean colour error in the edge band
was 22.7 of 255 with RVM Ultra at 15 pictures/s and a 0.06 s exposure, 16.3 with Quality, 10.1 with Quality at 30 pictures/s and 0.03 s, 8.7 at 30
and 0.01 s. So the camera matters more than the matte's edge curve (a softer curve gained about 1). C922, dim room, 720p:
auto 24 pictures/s at brightness 128, steady 30 at 116, fast 30 at 71. The camera's own settings are put back when it closes
(not after a crash). `fast` is not the default because it darkens the picture by almost half.

**D26. With RVM, a memory of the room cleans the matte around moving hands (`room.rs`), and RVM runs one picture ahead.** On 120 raw
pictures of the owner's moving fingers, sharp dark lines of the wall showed through the smeared fingers. The lens blur was not the
cause: with an empty matte the real shader blurs the whole room evenly. It was the matte. The camera stands still, so the room behind a
hand was visible a moment before: a pixel is taken as a mix of the remembered room and the person's colour nearby, and that mix is the alpha.
Thin lines take the mix of their neighbourhood. What is added must be a patch at least about 10 pixels across.
The person is taken away only where the room's *texture* shows and the room was visible less than about half a second ago. With colour
alone, a white cap swaying before the white wall lost up to 2.5% of its pixels; now up to 1.1% in the fastest case, 99.6–99.8% kept on average.
Known limit: a person of the wall's own colour can lose a band at the outline for about half a second after moving there.
Cost at 720p: 12–15 ms on 8 threads (about two cores while hands move). It runs while RVM works on the next picture, so the rate holds: 30
pictures/s in, 30 out, with the lens blur; time per picture about 53 ms. While another copy of the app shared the GPU it was 65 ms and
25 pictures/s, against 44 ms and 28 without the memory. The memory starts again when the camera is moved.

**D27. Dark rooms, plain walls and switching the quality.** From a second recording of the owner (backlit, background replaced):
* White wall stayed between the fingers, because D26 took only *textured* room away. The memory now counts the person's colours: where the
  room's colour is not among them, the colour alone is proof. A person with a white cap keeps the protection.
* A nearly black person cannot be told from a shadow: the memory no longer adds anything to them (it drew dark blots).
* RVM lost a dark arm in front of a dark desk. When the median brightness of the person is below 70 of 255, the network gets a brighter
  copy (exponent down to 0.55) and its colours are converted back; nothing changes for a well lit person.
* Changing the quality while running made RVM almost twice as slow (Ultra 50 ms instead of 29, Quality 42 instead of 23), because DirectML
  prepares a session for the first working size. The network is now opened again, about 0.5 s: Ultra after a live switch 27 pictures/s.
* `fast` shutter: the C922 is already at its highest gain there, so more light is the only help. The app says so when the picture gets a quarter darker.

**D28. RVM in half precision, and what the memory of the room may add.**
* The published fp16 files of RVM v1.0.0 replace the fp32 ones. Same 60 pictures, same machine: Ultra 35.1 → 21.4 ms, Quality 28.5 → 17.9,
  Balanced 24.2 → 16.7, Fast 18.7 → 13.3 (this includes filling the input on three threads). The mattes over two moving sequences of 100
  pictures are on average less than 0.1 of 255 apart. End to end at 720p, Ultra after live switches: 30 pictures/s. That the driver
  uses the matrix instructions of RDNA 3 for it was not checked. The window showed the *setting* (fp16) while fp32 ran; it now shows what runs.
* Pieces of furniture and wall floated beside the person. On 1200 raw pictures the network had loose pieces in 2 % of them, the memory of the
  room (D26) in 22 % with the steady shutter: the exposure jumps when a person passes the window, and then the whole room differs from what is
  remembered. Now the memory adds nothing (and takes no plain wall away) while the visible room does not fit it, what it adds has to hang
  together with the person, and a small loose piece that looks like the remembered room goes. 7 % are left.

**D29. The app says when the camera is the slow part.** (issue #14) With the shutter on `auto`, the engine counts the pictures the *camera*
  delivers (not the ones it finishes, so a busy GPU is not blamed on the light). Below 85 % of the asked rate in two stretches of 3 s in a row,
  it says so once per opening or shutter change. It stays silent for cameras without the control behind `steady`, phones included. Tried on the
  C922 in the evening: 15 of 30, one message. In that light `steady` gives 30 pictures/s but a third less brightness (94 → 63 of 255; `fast`
  30), so the message names the price and recommends light first.

## What the measurements looked like (RX 7700 XT, 720p, Logitech C922)

| Item | Measured |
|---|---|
| capture | 28–32 fps (camera), 15–16 fps in a dim room (the camera's auto exposure) |
| RVM mattes, isolated (spike S1) | MobileNet 10.6–16 ms; ResNet50 24 ms @0.375, 34.7 ms @0.5 |
| engine frame total with fp32 (matte + edge colour + compose) | Ultra 38, Quality 29, Balanced 26, Fast 20 ms |
| network + edge colour with fp16 (D28) | Ultra 21, Quality 18, Balanced 17, Fast 13 ms |
| GPU post-processing | 2.7–3.5 ms (soft blur), 7.8 ms with the lens blur |
| MODNet | 22 ms |
| IS-Net | ~50 ms per matte (async) |
| Depth Anything V2 Small | ~39 ms per map at 518² (non-square sizes were 2–3× slower) |
| BiRefNet | 3.5–3.7 s per matte |
| guided filter | 19 ms at 720p (on the worker thread) |
