# RedCast Studio - front design (Slint)

Visual mockups (static HTML, synthetic preview, no camera frames):
`design/mockup.html` rendered to `design/main.png`, `design/sources.png`,
`design/prepare.png`, `design/lens.png`. Re-render with
`msedge --headless=new --window-size=1280,800 --screenshot=out.png "file:///.../mockup.html#main"`.

Reference: the layout idea (live preview on the left, one control column on the right
split into sections, action bar under the preview with one big round button) comes from
KamLynk. Visual reference only; no code or assets copied. Our identity: crimson accent,
tiles that carry state, a split "Compare" view, a preparation screen.

## 1. What was wrong with the GTK window (so the new one does not repeat it)

| Problem seen | Cause | Design answer |
|---|---|---|
| Dropdowns empty or never opening (WSL) | GTK4 popovers become Wayland popups; WSLg mishandles them | popups drawn **inside** the window, never an OS-level popup (Slint `PopupWindow` is expected to do this: **verified first in spike S6**; fallback: our own overlay layer) |
| Preview small/blurry at 175 % | window scaled by the compositor | render at physical resolution, test 100-200 % |
| "Confusing organisation" | ~40 controls in one scrolling column, collapsible cards | 4 tabs, one **Quick effects** grid that shows state at a glance, details below |
| Settings hidden in expanders | cards collapsed by default | state lives on the tile; the detail section is one click away |

## 2. Layout (default 1280x800, minimum 960x600)

```
+--------------------------------------------------------------------------------+
| logo  [camera chip] [GPU chip]                [vcam LIVE] [fps/lat] (gear)(info) |  48 px top bar
+-------------------------------------------------------+------------------------+
|                                                       | Effects Lens Audio Engine|  tabs
|                    PREVIEW (16:9, letterboxed)        | QUICK EFFECTS (2x3 tiles)|
|   [LIVE][Background blur][Lens: Webcam fix]  [Mirror] | BACKGROUND  mode+sliders |
|                                                       | QUALITY     mode         |
|                                          [res - fps]  | stats row                |
+-------------------------------------------------------+ 372 px, scrolls          |
| [Source v] [Size v] [+] [Compare]      Broadcasting (o)|                          |
+-------------------------------------------------------+------------------------+
```

* Preview keeps aspect ratio and never upscales above the source (crisp), centered on `#08090a`.
* Right column has a fixed width of 372 logical px (clamped to 30 % of the window under 1100 px).
* Everything is in **logical pixels**; the 8-point grid is 4/8/12/16/24.
* Below 1100 px width the right column becomes a slide-over opened by a "Controls" button.

## 3. Tokens (Slint `Theme` global)

| Token | Value | Use |
|---|---|---|
| `bg` | `#0e0f11` | window / preview backdrop |
| `panel` | `#16171a` | top bar, side column, bottom bar |
| `raised` / `raised2` | `#1f2024` / `#26282d` | tiles, inputs, popups |
| `border` / `border-strong` | `#2a2d33` / `#3c4047` | hairlines, input borders |
| `text` / `dim` / `faint` | `#eceef1` / `#a8afb9` / `#8d949e` | all >= 4.5:1 on `panel` and `raised` |
| `accent` | `#ff4d4f` (soft `#ff4d4f` at 16 %) | primary button, active toggle, active tab, slider fill |
| `live` | `#ff3b30` | broadcast dot, big round button, LIVE tag |
| `ok` / `warn` | `#3ecf8e` / `#ffb020` | health dots, warning banner |
| radius | 10 (controls 7, dialogs 14, pills 999) | |
| type | Inter -> Segoe UI -> Noto Sans; 13 px body, 11 px caps labels (+1.1 px tracking), 15 px titles | |
| motion | 120-160 ms ease-out for hover/toggle; none for the preview; honour reduced-motion | |

## 4. Components (each is a Slint component with a doc comment and a preview file)

`TopBar`, `Chip(status)`, `Preview(frame, overlays, compare)`, `ActionBar`,
`BigRoundButton(on)`, `Tab`, `QuickTile(title, value, subtitle, on, toggled)`,
`SectionHeader`, `Segmented(options, selected)`, `Dropdown(label, options, selected)`
(in-window popup, search box when > 8 items, arrow keys, Esc), `LabeledSlider(label, hint,
value, min, max, step, format)`, `Toggle`, `Banner(kind: info|warn|error, text, action)`,
`Dialog(title, content, footer)`, `Toast`, `StatTile`, `EngineRow(status)`, `CameraRow`.

Rules: no component knows about the network. They take properties and emit callbacks;
`redcast-ui` binds them to `redcast-client` state. A component that changes value
**optimistically** shows the new value immediately and reverts with a toast if the engine
rejects it.

## 5. Screens

1. **Main** (above). Tabs: *Effects* (quick tiles, background, quality, stats),
   *Lens* (toggle, look dropdown, distortion/zoom/vignette/sharpen, note about crop),
   *Audio* (mic, denoise strength + engine, voice FX, level meter), *Engine*
   (GPU, precision fp16/fp32, mode Quality/Balanced/Fast/Auto, prepared engines list,
   "Prepare now", compile counter, logs link).
2. **Sources dialog** (+ button): list of cameras with health pill; "Add phone or network
   camera" wizard: app preset -> phone IP + name -> test. Address field is a password-style
   field (shown on demand), never echoed into toasts or logs.
3. **Prepare screen** (first start, after a model/driver/engine-stamp change): GPU card,
   overall progress, per-engine rows, "run in background", cancel. Shown **before** the
   main window; the main window never opens with a missing engine unless the user chose
   "continue without GPU" (clearly bannered as CPU mode).
4. **Settings dialog**: General (autostart, minimize to tray, language), Performance
   (profile, precision), Hotkeys, Updates, Privacy (what is logged), About.
5. **About**: RedCast, version, GPL notice, **"Based on NV Broadcast by doczeus"** with the
   licence text link, third-party notices. (Upstream credit lives here and in `NOTICE`.)
6. **Compare view**: draggable split, "Original | RedCast" labels, double-click resets to 50 %.

## 6. States every screen must handle

| State | Behaviour |
|---|---|
| Engine not running | full-window card "Starting engine..." with log tail; auto-retry; UI never frozen |
| Engine reconnecting | top-bar chip turns amber, controls dim but keep last values |
| Engine preparing | preview shows a calm placeholder + progress, **never the raw camera** (privacy) |
| No camera / camera busy | empty state with the usual causes and a "Refresh" action |
| Phone dropped | chip amber "Reconnecting 3/30", preview holds the last matte-safe frame then black |
| GPU unavailable | `warn` banner with the reason; features that need GPU are labelled "CPU mode" |
| API version mismatch | blocking dialog naming both versions |
| Reduced motion / high contrast | respected |

## 7. Interaction details

* Space toggles broadcast, `C` compare, `M` mirror, `1`-`4` switch tabs, `Ctrl+,` settings,
  `F11` fullscreen preview. All shortcuts listed in Settings -> Hotkeys; global hotkeys stay in the engine.
* Tiles: click toggles, long-press/right-click or the chevron opens the matching detail
  section. Keyboard: Tab order follows reading order; focus ring 2 px `accent`.
* Sliders: step values shown in the label, double-click resets to default, arrow keys step,
  value field is editable. Each slider has a unit and a one-line hint.
* Camera size dropdown only offers modes the camera or the stream can really produce.
* Anything slow (probe, prepare) is cancellable and shows progress; no modal spinners.

## 8. HiDPI, fonts, i18n, accessibility

* Scale: take the winit scale factor as-is, no manual DPI maths. Images and the preview use
  physical pixels. Acceptance screenshot set at 100/125/150/175/200 % (kept in `design/hidpi/`).
* Fonts bundled (Inter, OFL) with system fallbacks; tabular numerals for fps/latency.
* i18n: `@tr()` with gettext catalogs, **en** and **pt-BR** at launch, no string built by
  concatenation, plural forms where counts appear.
* Contrast >= 4.5:1 for text, >= 3:1 for icons and focus rings. Hit targets >= 32 px.
  Screen-reader names for icon buttons (Slint accessible roles).
* Colour is never the only signal: every status dot has text or an icon.

## 9. Out of scope for the first UI release

Tray icon (engine daemon owns it), meeting transcription UI, themes other than dark,
touch gestures.

## 10. Chosen direction: Canon (2026-12-20) - supersedes the tokens in section 3 where they differ

Owner picked **Canon** from the interactive lab (`design/lab`, direction 4) and asked for two refinements, both specified here.
The lab is the visual source of truth; when this text and the lab disagree, the lab wins and this text gets fixed.

### 10.1 Professional camera-UI language (fourth revision, 2026-12-20)

History: pass 1 was too "hardware" (gradients, lamps, metal); pass 2 used large curves; pass 3 used the usual AI palette (blue-tinted graphite + coral red), a pulsing click and tiles that looked like web cards.
Owner direction: rectangles with only a **slight softening**, professional like a camera maker's UI (Sony-style restraint), not a copy
of anyone's layout. This is the spec; the lab (`design/lab`, Canon) is the visual truth.

| Element | Recipe |
|---|---|
| Radius | **4 px** panels/popups/cards, **3 px** buttons, tiles, inputs, segments, **2 px** labels, switches, status marks, pills, **5 px** dialogs. Nothing larger. Status marks are 8 px squares. No circles used as controls |
| Palette | **true neutrals, no blue tint, very dark**: ground `#050505`, panels `#0b0b0b`, raised `#131313`, hairline `#222222`, text `#ececec`, dim `#a3a3a3`, faint `#868686`. **One strong Ferrari red `#e10600`** for selection, the scale index and LIVE/record (it is the brand colour; use it sparingly so it keeps meaning). Green/amber only for health states. No coral, no orange, no blue-grey, no purple |
| Type | Barlow (engineered grotesque) for text at 13.5 px; Barlow Condensed for numerals and small caps values; tabular figures |
| Lines | hairline outlines: 1 px `white @ 22 %` on interactive cells; hover raises it to 34-40 %; focus ring 2 px accent |
| Fills | flat `#0c0d0f` ground, `#131416` panels, `#1a1b1e` raised. The only gradient is the 4 % vertical fill on buttons |
| Buttons | outlined rectangle, fill `#25272b -> #212327`, 1 px top highlight `white @ 7 %`; pressed = `#17181b` with a 1 px inner top shadow; a pressed toggle (Compare, Grid, Mirror) gets an accent outline |
| Segmented control | outlined rectangle; the selected option is the same small raised button |
| Quick effects | **icon cells**, 3 per row (86 px tall): 26 px line icon, label, value in condensed caps (`BLUR 70%`, `WEBCAM FIX`, `OFF`). Off = hairline outline, dim icon. On = red outline, red icon, 10 % red tint. **No switch, no lamp, no movement on press** (press = slightly lighter fill) |
| Readouts in the top bar | plain text separated by hairlines, **no box**; only pressable things (camera, GPU) are boxed |
| Value labels on the picture | solid white `#f3f4f6`, dark bold text, 2 px radius; LIVE is solid red |
| Preview | thin corner brackets (1.5 px, 26 px legs, 14 px inset, 3 px radius); optional thirds grid (preview only, never sent to the virtual camera) |
| Sliders | an **exposure-style scale**: index marker (accent triangle) above, major tick every 10 %, minor every 2 %, three numbers below (min, middle, max) in monospace. Hit area 46 px |
| Record key | **round**: 64 px, 2 px white ring; idle = red disc, live = red rounded stop square (3 px). The one round control, as on every camera |
| Compare divider | 2 px white line with a small rectangular grip (10 x 30, 2 px radius) |

Rules: no glows, no radial or conic gradients, no lamps, no metal, no pills, no circular buttons; one accent (red) used for state, never decoration.
Slint recipe: `Rectangle` with `border-radius`, `border-width: 1px`; the scale is a row of `Rectangle`s generated from the slider range.


**Motion rule:** state changes are instant (no transitions, no pulse, no press animation). The only motion is the live preview and the 140 ms tooltip fade.
**Implementation rule (found the hard way):** a state change must patch the control in place. Rebuilding the panel rebuilt the preview and made it flash, which is what read as a "pulse"; focus must also survive a toggle. Lab self-test: `?selftest=1`.

### 10.2 Help on hover and focus (what really changes)

* Trigger: pointer rests on a control for **650 ms**, or keyboard focus (`:focus-visible`) rests for 650 ms. After a tip has shown,
  neighbouring controls show theirs after **140 ms** for 1.6 s, then the long delay applies again.
* Dismiss: pointer leaves, press, scroll/wheel, Tab, Escape. Never shown while a popup or dialog is open. Not shown on touch.
* Content (per control): **title**, optional shortcut chip, one **body** sentence stating the actual effect on the picture or sound,
  optional **Cost** line (GPU/CPU/latency/quality trade-off), optional **Tip** line (range, double-click to reset).
  Copy must be true of the engine as it behaves today and is reviewed with every engine change; no marketing words.
* Placement: below the control, flipped above near the bottom; clamped inside the window; arrow points at the control; width <= 310 px;
  never a separate OS window (in-window overlay, same rule as dropdowns). Non-interactive (pointer-events none), `role=tooltip`,
  linked with `aria-describedby`.
* Coverage is a test: every interactive control must have a tip. The lab proves it with `?audit=1` (lists controls without help);
  the Slint build must carry the same check (a unit test walks the component tree for controls missing a `help-key`).
* Source of copy: `design/lab/tips.js` (key -> title/body/cost/shortcut). In the Rust app these become gettext keys
  (`help.tile.bg.title`, `...body`, `...cost`) so pt-BR gets real translations, not machine output.
