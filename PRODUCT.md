# Product

<!-- impeccable:product-schema 1 -->

Inferred from the owner's own statements in the working sessions and the repository, not from an interview: the
owner's standing instruction is to proceed without asking. Facts marked (inferred) should be confirmed.

## Platform

adaptive

## Stack

Rust desktop application, UI toolkit **Slint** (decided in `docs/rust/ARCHITECTURE.md`); Windows 11 and Linux
(CachyOS, KDE Plasma first). Design mockups are static/interactive HTML only to choose a direction; the shipped front is
not web.

## Users

* Primary: creators and remote workers with an **AMD GPU** (Vega iGPU up to RX 7000) who stream, record or take calls
  and want the effects NVIDIA Broadcast gives NVIDIA owners: background blur/replace/remove, eye contact, relighting,
  noise removal, virtual camera and microphone.
* The owner (willzmkv, a video editor and streamer) is the first user and the decision maker. Situation: dim home
  room, one monitor shared with games or an editor, the app open beside OBS/Zoom/Meet/Discord, glanced at
  while live. (inferred)
* Job: pick the camera, switch effects on, check how they look, go live, adjust one thing without leaving the call.

## Product Purpose

RedCast is an AI virtual camera and microphone for AMD GPUs and Linux/Windows: it takes a webcam, a phone, or a
network camera, cleans and styles the picture on the GPU, and publishes it as "RedCast Camera". Success: the
user opens it, sees themselves with the effect on in seconds, goes live, and never has to think about it again;
nothing stutters, nothing compiles while live.

## Positioning

The NVIDIA Broadcast experience for people who bought AMD: GPU-resident matting and post-processing (no CPU fallback
when a GPU exists), engines prepared before the app opens, lens correction that makes a webcam or phone look closer to a
prime lens on a camera body, and a phone as camera over the local network with nothing opened on the PC.

## Operating Context

* Runs next to a full-screen game or editor; GPU headroom is precious; the app must be cheap to look at.
* Used on a 175 % scaled Windows display today and a Wayland/X11 KDE desktop soon: HiDPI crispness is part of
  correctness. Popups must never depend on OS-level popup windows (WSLg broke them).
* Webcams (C922-class) in low light run at 16 fps; phones stream 1080p over Wi-Fi; effects can drop fps and the UI
  must say why.
* The preview shows a person's face: no frame is ever saved, logged or used in docs.

## Capabilities and Constraints

* Camera source: USB webcam, phone/IP camera (MJPEG over HTTP, RTSP), bridge camera; resolution and fps; mirror.
* Effects: background blur / replace / remove, auto-frame, eye contact, relighting, beauty, **lens correction**
  (distortion, focal crop, vignette, sharpen), quality modes (Quality/Balanced/Fast/Auto), precision fp16/fp32.
* Audio: microphone, noise removal (RNNoise / DeepFilterNet), voice effects.
* Engine states the UI must express: preparing engines (first start, minutes), ready, reconnecting, CPU fallback,
  phone dropped, GPU missing.
* UI talks to the engine over a local API (`docs/rust/API.md`); it never touches camera frames except for preview.
* Languages: English and Brazilian Portuguese at launch.
* Upstream credit ("Based on NV Broadcast by doczeus", GPL-3.0) lives in the About dialog and licence files.

## Brand Commitments

* Name: **RedCast**; footer credit style "RedCast by willzmkv". Virtual camera name "RedCast Camera".
* Layout reference the owner named: **KamLynk** (live preview left, control column right, big round action button).
  Visual reference only; nothing copied. Owner wants a "perfect" front with real taste, several interactive options to
  compare in a browser on localhost.
* No NVIDIA branding or green anywhere in the product.

## Evidence on Hand

* `docs/rust/DESIGN.md`, `docs/rust/design/mockup.html` (first static mockup), `docs/rust/API.md`, the existing GTK
  window (`src/nvbroadcast/ui/window.py`) as the functional inventory.
* No real user testimonials, usage numbers or logos; none may be invented. Preview imagery must be synthetic.

## Product Principles

1. **State on the surface.** What is on, what it costs, and what is wrong is visible without opening anything.
2. **The preview is the product.** Controls serve it and never cover it; it stays crisp at any DPI.
3. **Nothing happens live that was not prepared.** Slow work belongs to explicit, calm, cancellable steps.
4. **Honest about trade-offs.** Crop is not optics, CPU mode is labelled, fps and latency are shown.
5. **Built to be glanced at mid-call:** one gesture per change, undo-able, no modal for a routine task.

## Accessibility & Inclusion

Text contrast >= 4.5:1, icons and focus >= 3:1, keyboard-operable everywhere, reduced-motion respected, never colour
alone for status, targets >= 32 px, bilingual (en, pt-BR) with room for longer pt-BR strings.

