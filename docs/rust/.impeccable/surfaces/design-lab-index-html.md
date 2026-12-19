---
version: 1
slug: "design-lab-index-html"
primary_target: "design/lab/index.html"
related_targets: []
---

## Direction contract

THESIS: A webcam-effects tool built like hardware. Graphite panels, keys you press, readouts set into glass, one red accent. It refuses the flat "SaaS dashboard" arrangement (pill chips, tinted cards, toggle switches everywhere) and the costume of a themed world: the world here is only physical control feel.

OWN-WORLD: Graphite #0e0f11 to #2a2d32, red #e5484d, live red #f0382c. Light comes from the top: every raised element has a 1px light top edge and a dark under-edge, every channel and readout is recessed. Type: Geist, Geist Mono for numbers. Radius 9/6. No coloured glows.

STORY: The user opens it, sees themselves with the effects on, checks the result with Compare, goes live with one press, and can hover any control for a moment to learn what it really changes and what it costs.

FIRST VIEWPORT: Top bar (status readouts recessed, source and GPU as raised keys). Preview centered in a monitor bezel at the left. Under it the action bar: Source and Size keys, add-phone key, Compare and Mirror keys, and the shutter-style broadcast button at the far right. Right column 372 px: tabs, six quick-effect keys with lamps, background mode channel, sliders with metal knobs, quality channel, four recessed readouts.

FORM: Chosen from the decision hand as the category standard (canon, kind: canon), position 4 of 4 presented in the lab. seed: f85525d5d4b6e5e9.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance.

### Signature behaviours
* Keys: raised at rest, recessed when pressed or on, lamp lights when on.
* Help: after about 0.65 s of hover or keyboard focus a panel states what changes, the cost, and the shortcut; neighbouring controls answer after 0.14 s once one has shown. Escape, press or scroll dismiss it.

### Open decisions
* Light-mode variant: none planned.
* Final bezel strength in Slint (gradients are cheap; confirm on the 175 % display).
