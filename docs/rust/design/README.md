# Design material for the Rust front

* `lab/` - **interactive design lab**: four directions over one shell (Safelight, Prime, Signal Line, Canon).
  Run `python -m http.server 4173 --directory docs/rust/design/lab` and open <http://127.0.0.1:4173>.
  Top bar: switch direction, simulate engine states (preparing, reconnecting, phone dropped, CPU mode, no camera),
  "About this direction" for thesis, signature move, palette and honest risk. Keys: Space live, C compare, M mirror, 1-4 tabs, Esc.
  URL params for review: `?skin=prime&tab=lens&popup=lens&compare=1`, `?state=phone`, `?dialog=phone`.
  The preview is a synthetic scene that applies the same lens maths as `src/nvbroadcast/video/lens.py`. No camera frames.
* `mockup.html` + `main/sources/prepare/lens.png` - first static mockup (superseded by `lab/`).
* Fonts in `lab/fonts/` are self-hosted OFL families (Bricolage Grotesque, Geist, Geist Mono, Hanken Grotesk, Barlow, Barlow Condensed).
* Layout reference: KamLynk (GPL-3.0, Qt/QML). Visual reference only; nothing copied.
