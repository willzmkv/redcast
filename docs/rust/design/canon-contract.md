## Direction contract

THESIS: A webcam-effects tool with the restraint of a professional camera maker's UI: hairline-outlined rectangles with 2-4 px softening, status as plain text, solid white value labels, exposure-style scales, viewfinder brackets. It refuses curves (pills, circles, round knobs), effects for their own sake (glows, gradients, lamps, metal) and the costume of a themed world.

OWN-WORLD: True neutral blacks #0a0a0a to #252525, one muted orange #ee7623 for selection and the scale index, red #e5322d only for LIVE and record. Only buttons carry a whisper of depth (1px top highlight). Everything else is flat and hairline-outlined. Type: Barlow, Barlow Condensed for numerals. Radius 4/3/2. No glows, no radial or conic gradients, no pills.

STORY: The user opens it, sees themselves with the effects on, checks the result with Compare, goes live with one press, and can hover any control for a moment to learn what it really changes and what it costs.

FIRST VIEWPORT: Top bar (status readouts recessed, source and GPU as raised keys). Preview at the left with viewfinder corner brackets and white value labels. Under it the action bar: Source and Size keys, add-phone key, Compare and Mirror keys, Grid and Mirror keys, and the round record button at the far right. Right column 372 px: tabs, six quick-effect icon cells (no switches), background mode segments, scale sliders with an accent index marker and numbers, quality segments, four readouts.

FORM: Chosen from the decision hand as the category standard (canon, kind: canon), position 4 of 4 presented in the lab. seed: f85525d5d4b6e5e9.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance.

### Signature behaviours
* Buttons: lightly raised at rest, pressed in when held or toggled. Sliders are rulers.
* Help: after about 0.65 s of hover or keyboard focus a panel states what changes, the cost, and the shortcut; neighbouring controls answer after 0.14 s once one has shown. Escape, press or scroll dismiss it.

### Open decisions
* Light-mode variant: none planned.
* Final bezel strength in Slint (gradients are cheap; confirm on the 175 % display).
