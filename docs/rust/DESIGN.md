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
| Dropdowns empty or never opening (WSL) | GTK4 popovers become Wayland popups; WSLg mishandles them | popups drawn **inside** the window (Slint `PopupWindow`), never an OS-level popup |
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
