# Validating picture quality

Passing tests proves the code does what we wrote. It does **not** prove the picture looks right. Several defects in this project
(a dark halo, a light fringe on the shoulder, a blur that jumped between 0 % and 1 %, models that cut an arm) were invisible to
tests and obvious to a person looking at real frames. This page is how to look.

## Rules

1. **Judge on real frames of the real camera, the same frames for every variant.** Never judge from a thumbnail or from a
   synthetic image alone.
2. **Several poses and distances**: still and facing the camera, leaning in and out, a hand raised, an arm held away from the body,
   turning the head, an object held in front. A still pose hides most failures.
3. **Defects first.** List what is wrong (halo, fringe, holes, flicker, bleed, blocks) before saying what is good.
4. **Zoom to 100 %** on edges (hair line, shoulder, fingers). Contact sheets at half size are for finding, not for deciding.
5. **Say what was and was not covered** ("8 frames, one pose, no motion").
6. **Camera frames stay local.** Frames and sheets go in a throw-away folder outside the repository, are never committed or
   uploaded, and are deleted when the session ends. Only capture frames with the consent of the person in front of the camera.

## The offline bench

`redcastd` has two developer flags (module `offline.rs`):

```powershell
# 1. capture 8 frames, 2 s apart, after you have time to pose (close the window first: the camera opens once)
.\target\release\redcastd.exe --grab $env:TEMP\redcast-bench 8 2000

# 2. run the SAME frames through every configuration
.\target\release\redcastd.exe --compare $env:TEMP\redcast-bench
```

`--compare` writes, for each `frame_NN.png`, contact sheets next to it:

| Sheet | Contents |
|---|---|
| `_sheet_remove.png` | original, RVM Ultra, RVM Quality, RVM Fast, MODNet, IS-Net, each on a **green screen** (the matte is easiest to judge this way) |
| `_sheet_blur.png` | the same six with the normal background blur |
| `_sheet_detail.png` | two **full-size** windows (hair line and a shoulder) of every result |
| `_sheet_lensblur.png` | original, soft blur, **lens blur** at 40 / 70 / 100 %, and the depth map (needs the depth model) |

The sheets show the mirror-less picture. Delete the folder afterwards (`Remove-Item -Recurse`).

## Diagnostics in the live app

* `REDCAST_SHOW_MATTE=1`: the window shows the raw matte (left half) and the refined one (right half) as grey levels.
* `REDCAST_SHOW_MATTE=band`: the real picture with the *partly transparent* edge band tinted red. A thin tight band is what you want;
  a wide band means a soft matte; a band outside the body means the matte is too large.
* `REDCAST_PROFILE=1`: per-stage timings once a second (matte, post-processing, total). Compare against a run with every effect off to
  separate the camera's frame rate from the engine's.

## Objective checks that exist

* GPU vs CPU reference on the same input for blur (with and without mirror), remove, replace, dim/desaturate, soft-blur fade, foreground
  colour, lens correction, weakest blur strengths (`gpu::tests`): largest difference 1–3 of 255.
* Behavioural tests: the blur never picks up the person's colour; the first 1 % of blur is a small step; every 1 % of blur changes the
  picture; the lens blur keeps the focus plane sharp (67.8 of 68 stripe contrast) and blurs what is far (4); the guided filter closes a
  soft matte band to at least half and puts the edge within 3 px.

## What has been judged by eye, and what has not (2026-12-21)

| Judged | How | Result |
|---|---|---|
| RVM Ultra / Quality / Fast, MODNet, IS-Net, same 12 frames, green screen + blur + 100 % windows | the bench | RVM clean in every variant; MODNet dark rim and fails with a raised arm (also seen live); IS-Net keeps a fan and leaves junk. Ultra ≈ Quality ≈ Fast at this scale |
| Lens blur, 8 frames in one pose | the bench | smooth, progressive, disc bokeh on the fan, focus plane sharp; one pattern defect found and fixed |
| Edge colour (`fgr`) | live, by the owner | the light fringe on the shoulder improved |

| **Not** judged | Why it matters |
|---|---|
| fast motion, a raised arm or hand on RVM, hair in strong backlight | the cases where mattes break |
| the lens blur with several depths of real objects, in a bright room | only a dim room with one pose was tested |
| the Replace picker and the Remove green screen in the live window | tested in code, not exercised in the UI |
| a real phone app as a camera | tested against a fake phone |
