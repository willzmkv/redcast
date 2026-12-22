//! Matte refinement and compositing, on the CPU. This is the *reference* implementation: simple, readable, and the
//! thing a GPU version (wgpu) has to match. Nothing here knows about cameras or inference.

use crate::models::Model;
use redcast_proto::state::EngineState;
use redcast_server::Frame;
use std::sync::Arc;

/// How the room is blurred in `Mode::Blur`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurKind {
    /// one soft blur for the whole room
    Gaussian,
    /// blur grows with distance from you, with disc-shaped bokeh (needs the depth model)
    Lens,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Blur,
    Replace,
    Remove,
}

/// A decoded background picture (RGBA8).
#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// widens the person mask by about this many pixels (0 = off)
    pub dilate: u32,
    /// softens the edge by about this many pixels (0 = off)
    pub blur: u32,
    /// steepness of the edge curve
    pub strength: f32,
    /// where the curve crosses 0.5 (lower keeps more of the person)
    pub midpoint: f32,
}

/// Lens correction settings: a two-term radial (Brown) model, a focal-length crop, a vignette and a light sharpen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    pub enabled: bool,
    /// -1..1, positive straightens the barrel distortion of wide lenses
    pub distortion: f32,
    /// 1..2.5, an equivalent-focal-length crop
    pub zoom: f32,
    /// -1..1, positive darkens the corners
    pub vignette: f32,
    /// 0..1
    pub sharpen: f32,
}

const K1_AT_FULL: f32 = -0.30;
const K2_AT_FULL: f32 = 0.08;
pub const VIGNETTE_AT_FULL: f32 = 0.45;

impl Lens {
    /// On and doing something.
    pub fn active(&self) -> bool {
        self.enabled
            && !(self.distortion.abs() < 1e-3
                && (self.zoom - 1.0).abs() < 1e-3
                && self.vignette.abs() < 1e-3
                && self.sharpen < 1e-3)
    }

    /// `(k1, k2, zoom)`: the radial coefficients and the zoom that also leaves no empty border.
    pub fn coefficients(&self) -> (f32, f32, f32) {
        let d = self.distortion.clamp(-1.0, 1.0);
        let (k1, k2) = (K1_AT_FULL * d, K2_AT_FULL * d);
        (k1, k2, self.zoom.max(1.0) * (1.0 + k1 + k2).max(1.0))
    }
}

#[derive(Debug, Clone)]
pub struct Effects {
    pub lens: Lens,
    pub background: bool,
    pub mode: Mode,
    /// 0..1
    pub blur: f32,
    /// 0..1, darkens the blurred background
    pub dim: f32,
    /// 0..1, removes colour from the blurred background
    pub desaturate: f32,
    pub edge: Edge,
    pub mirror: bool,
    /// which network runs
    pub model: Model,
    /// RVM `downsample_ratio`: lower is faster and coarser
    pub ratio: f32,
    /// a second network that fills what `model` loses (see `assist`)
    pub assist: Option<Model>,
    pub image: Option<Arc<Image>>,
    pub kind: BlurKind,
}

impl Effects {
    pub fn from_state(st: &EngineState, image: Option<Arc<Image>>) -> Effects {
        let bg = &st.video.background;
        // Same pairs as the original app's presets: Ultra = ResNet50 at 0.5, Quality = ResNet50 at 0.375, Balanced = MobileNetV3 at 0.5,
        // Fast = MobileNetV3 at 0.25. Auto is Balanced until it learns to adapt to the load. IS-Net is a single-frame
        // network: the quality presets do not apply to it, nor to the other single-frame networks.
        let (model, ratio) = match (st.video.model.as_str(), st.video.quality.mode.as_str()) {
            ("isnet", _) => (Model::IsNet, 1.0),
            ("modnet", _) => (Model::ModNet, 1.0),
            // RVM for the outline of every frame (at the size that keeps the shape best), BiRefNet for the shape
            ("birefnet", _) => (Model::ResNet50, 0.375),
            ("longpipe", _) => (Model::Longpipe, 1.0),
            (_, "ultra") => (Model::ResNet50, 0.5),
            (_, "quality") => (Model::ResNet50, 0.375),
            (_, "fast") => (Model::MobileNet, 0.25),
            _ => (Model::MobileNet, 0.5),
        };
        let l = &st.video.lens;
        Effects {
            lens: Lens {
                enabled: l.enabled,
                distortion: l.distortion as f32,
                zoom: l.zoom as f32,
                vignette: l.vignette as f32,
                sharpen: l.sharpen as f32,
            },
            background: bg.enabled,
            mode: match bg.mode.as_str() {
                "replace" => Mode::Replace,
                "remove" => Mode::Remove,
                _ => Mode::Blur,
            },
            blur: bg.blur_intensity as f32,
            dim: bg.blur_dim as f32,
            desaturate: bg.blur_desaturate as f32,
            edge: Edge {
                dilate: bg.edge.dilate_size.max(0) as u32,
                blur: bg.edge.blur_size.max(0) as u32,
                strength: bg.edge.sigmoid_strength as f32,
                midpoint: bg.edge.sigmoid_midpoint as f32,
            },
            mirror: st.video.mirror,
            model,
            ratio,
            assist: (st.video.model == "birefnet").then_some(Model::BiRefNet),
            image,
            kind: if bg.blur_kind == "lens" {
                BlurKind::Lens
            } else {
                BlurKind::Gaussian
            },
        }
    }

    /// Whether the picture needs the GPU even without the background effect.
    pub fn needs_lens(&self) -> bool {
        self.lens.active()
    }

    /// Whether the neural network has to run for this frame.
    pub fn needs_matte(&self) -> bool {
        self.background
    }
}

pub(crate) fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Box blur of one plane, radius `r`, edges clamped. Separable, running sums.
pub(crate) fn box_blur_plane(
    src: &[f32],
    w: usize,
    h: usize,
    r: usize,
    tmp: &mut [f32],
    dst: &mut [f32],
) {
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let n = (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        let mut sum = row[0] * r as f32;
        for i in 0..=r {
            sum += row[i.min(w - 1)];
        }
        for x in 0..w {
            out[x] = sum / n;
            sum += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)];
        }
    }
    // whole rows at a time, so that the compiler can work on many columns at once
    let line = |y: usize| y * w..(y + 1) * w;
    let mut sum: Vec<f32> = tmp[line(0)].iter().map(|v| v * r as f32).collect();
    for i in 0..=r {
        for (s, v) in sum.iter_mut().zip(&tmp[line(i.min(h - 1))]) {
            *s += v;
        }
    }
    for y in 0..h {
        for (d, s) in dst[line(y)].iter_mut().zip(&sum) {
            *d = s / n;
        }
        let (add, sub) = (
            &tmp[line((y + r + 1).min(h - 1))],
            &tmp[line(y.saturating_sub(r))],
        );
        for ((s, a), b) in sum.iter_mut().zip(add).zip(sub) {
            *s += a - b;
        }
    }
}

/// Blur radius of the background in pixels of the small (1/`f` size) picture. Fractional on purpose: with whole
/// pixels the strength slider would move in steps.
pub(crate) fn bg_blur_radius(blur: f32, f: usize) -> f32 {
    (2.0 + blur.clamp(0.0, 1.0) * 38.0) / f as f32
}

/// Box blur with a fractional radius: whole taps within `floor(r)` plus the next two at weight `r - floor(r)`, edges
/// clamped. The blur grows smoothly with `r`.
fn box_blur_frac(src: &[f32], w: usize, h: usize, r: f32, tmp: &mut [f32], dst: &mut [f32]) {
    let ri = r.floor() as i32;
    let fr = r - ri as f32;
    let norm = 1.0 / ((2 * ri + 1) as f32 + 2.0 * fr);
    let tap = |get: &dyn Fn(i32) -> f32, i: i32| -> f32 {
        let mut s = 0.0;
        for d in -ri..=ri {
            s += get(i + d);
        }
        (s + (get(i - ri - 1) + get(i + ri + 1)) * fr) * norm
    };
    for y in 0..h {
        for x in 0..w {
            let get = |i: i32| src[y * w + i.clamp(0, w as i32 - 1) as usize];
            tmp[y * w + x] = tap(&get, x as i32);
        }
    }
    for y in 0..h {
        for x in 0..w {
            let get = |i: i32| tmp[i.clamp(0, h as i32 - 1) as usize * w + x];
            dst[y * w + x] = tap(&get, y as i32);
        }
    }
}

pub(crate) fn max_filter(
    src: &[f32],
    w: usize,
    h: usize,
    r: usize,
    tmp: &mut [f32],
    dst: &mut [f32],
) {
    // one shift of the whole row at a time, so that the compiler can work on many pixels at once
    fn raise(out: &mut [f32], v: &[f32]) {
        for (o, v) in out.iter_mut().zip(v) {
            *o = if *v > *o { *v } else { *o };
        }
    }
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        out.fill(0.0);
        raise(out, row);
        for d in 1..=r.min(w - 1) {
            raise(out, &row[d..]);
            raise(&mut out[d..], row);
        }
    }
    for y in 0..h {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        let out = &mut dst[y * w..(y + 1) * w];
        out.fill(0.0);
        for yy in a..=b {
            raise(out, &tmp[yy * w..(yy + 1) * w]);
        }
    }
}

/// The person's own colour at the edge, for the networks that give only a matte. An edge pixel of the camera is a mix of
/// person and room, and composed as it is it leaves a rim of the old room. This is the blur-fusion estimate (Forte,
/// "Approximate Fast Foreground Colour Estimation", ICIP 2021): the average person and the average room around the
/// pixel, corrected by what the mix of the two does not explain. The averages are taken on a quarter-size copy.
pub fn estimate_foreground(rgba: &[u8], alpha: &[f32], w: usize, h: usize) -> Vec<u8> {
    const S: usize = 4;
    const R: usize = 5;
    let (sw, sh) = (w.div_ceil(S), h.div_ceil(S));
    let n = sw * sh;
    // sums over a cell: person colour (3), room colour (3), person weight, room weight
    let mut planes = vec![vec![0.0f32; n]; 8];
    for y in 0..h {
        for x in 0..w {
            let (i, k) = (y * w + x, (y / S) * sw + x / S);
            let a = alpha[i];
            for c in 0..3 {
                let v = rgba[i * 4 + c] as f32;
                planes[c][k] += v * a;
                planes[3 + c][k] += v * (1.0 - a);
            }
            planes[6][k] += a;
            planes[7][k] += 1.0 - a;
        }
    }
    let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
    for p in &mut planes {
        box_blur_plane(p, sw, sh, R, &mut tmp, &mut buf);
        p.copy_from_slice(&buf);
    }
    let mut out = rgba[..w * h * 4].to_vec();
    for y in 0..h {
        for x in 0..w {
            let (i, k) = (y * w + x, (y / S) * sw + x / S);
            let a = alpha[i];
            // inside the person the camera colour is right; far from them there is nothing to estimate
            if a >= 0.99 || planes[6][k] < 1e-3 {
                continue;
            }
            for c in 0..3 {
                let person = planes[c][k] / planes[6][k];
                let room = planes[3 + c][k] / planes[7][k].max(1e-3);
                let left = rgba[i * 4 + c] as f32 - a * person - (1.0 - a) * room;
                out[i * 4 + c] = (person + a * left + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Remove thin slivers of matte that run along a line of the room.
///
/// The matting network works on a small picture and is scaled up along the lines of the camera picture, so its edge
/// creeps a few pixels up every groove or cable that touches the person: small spikes above the head. A sliver is taken
/// off only when the same colour runs on in a straight line to where there is no person. A hair ends, so it stays.
pub fn remove_spikes(alpha: &mut [f32], rgba: &[u8], w: usize, h: usize) {
    let src = alpha.to_vec();
    let (wi, hi) = (w as i32, h as i32);
    let eroded = |x: i32, y: i32| {
        let mut m = 1.0f32;
        for yy in y - 2..=y + 2 {
            for xx in x - 2..=x + 2 {
                m = m.min(src[(yy.clamp(0, hi - 1) * wi + xx.clamp(0, wi - 1)) as usize]);
            }
        }
        m
    };
    let apart = |p: usize, q: usize| {
        (0..3)
            .map(|c| rgba[p * 4 + c].abs_diff(rgba[q * 4 + c]))
            .max()
            .unwrap_or(0) as i32
    };
    let runs_on = |x: i32, y: i32| {
        let me = (y * wi + x) as usize;
        for (dy, dx) in (-4i32..=4).flat_map(|dy| (-4i32..=4).map(move |dx| (dy, dx))) {
            if dx.abs().max(dy.abs()) != 4 {
                continue;
            }
            let mut outside = 0;
            for s in 1..=24 {
                let (cx, cy) = (x + ((dx * s + 2) >> 2), y + ((dy * s + 2) >> 2));
                // the closest colour of three neighbours across the line: a thin line is never exactly on the grid
                let (mut best, mut a) = (256, 1.0);
                for o in -1..=1 {
                    let (qx, qy) = if dx.abs() == 4 {
                        (cx, cy + o)
                    } else {
                        (cx + o, cy)
                    };
                    if qx < 0 || qy < 0 || qx >= wi || qy >= hi {
                        continue;
                    }
                    let q = (qy * wi + qx) as usize;
                    let d = apart(me, q);
                    if d < best {
                        (best, a) = (d, src[q]);
                    }
                }
                if best >= 24 {
                    break;
                }
                outside = if a < 0.02 { outside + 1 } else { 0 };
                if outside == 4 {
                    return true;
                }
            }
        }
        false
    };
    for y in 0..hi {
        for x in 0..wi {
            let i = (y * wi + x) as usize;
            if src[i] <= 0.1 || src[i] - eroded(x, y) <= 0.1 {
                continue;
            }
            let mut opened = 0.0f32;
            for yy in (y - 2).max(0)..=(y + 2).min(hi - 1) {
                for xx in (x - 2).max(0)..=(x + 2).min(wi - 1) {
                    opened = opened.max(eroded(xx, yy));
                }
            }
            if src[i] - opened > 0.1 && runs_on(x, y) {
                alpha[i] = opened;
            }
        }
    }
}

/// For the tests: a head against a light wall with a dark groove every 24 pixels. The matte creeps 12 pixels up the
/// grooves at 48 and 96; a dark hair that ends after 14 pixels stands at 72, between two grooves.
#[cfg(test)]
pub(crate) fn spike_scene() -> (Vec<u8>, Vec<f32>, usize, usize) {
    let (w, h) = (160usize, 120usize);
    let (mut rgba, mut alpha) = (vec![255u8; w * h * 4], vec![0.0f32; w * h]);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let head = y >= 60 && (30..130).contains(&x);
            let groove = x % 24 < 2 && x / 24 != 3;
            let hair = (72..74).contains(&x) && (46..60).contains(&y);
            let v = if head || hair {
                30
            } else if groove {
                50
            } else {
                190
            };
            rgba[i * 4..i * 4 + 3].fill(v);
            let creep = groove && (x / 24 == 2 || x / 24 == 4) && (48..60).contains(&y);
            alpha[i] = if head {
                1.0
            } else if creep || hair {
                0.8
            } else {
                0.0
            };
        }
    }
    (rgba, alpha, w, h)
}

/// Sharpen the matte edge with a sigmoid, then widen and soften it (the `edge` settings).
pub fn refine_alpha(alpha: &mut [f32], w: usize, h: usize, e: &Edge) {
    let (k, mid) = (e.strength, e.midpoint);
    let (s0, s1) = (sigmoid(k * (0.0 - mid)), sigmoid(k * (1.0 - mid)));
    let scale = 1.0 / (s1 - s0).max(1e-6);
    for a in alpha.iter_mut() {
        *a = ((sigmoid(k * (*a - mid)) - s0) * scale).clamp(0.0, 1.0);
    }
    let mut tmp = vec![0.0; w * h];
    let mut out = vec![0.0; w * h];
    if e.dilate > 0 {
        max_filter(
            alpha,
            w,
            h,
            (e.dilate / 2).max(1) as usize,
            &mut tmp,
            &mut out,
        );
        alpha.copy_from_slice(&out);
    }
    if e.blur > 0 {
        box_blur_plane(
            alpha,
            w,
            h,
            (e.blur / 2).max(1) as usize,
            &mut tmp,
            &mut out,
        );
        alpha.copy_from_slice(&out);
    }
}

/// How much a pixel counts as background when the background is blurred. Partly covered pixels carry the person's
/// colour, so they count for much less than their transparency suggests.
pub(crate) fn bg_weight(alpha: f32) -> f32 {
    let t = 1.0 - alpha;
    t * t
}

/// The blurred background at 1/`f` size, as premultiplied sums: (r*w, g*w, b*w, w) per cell, where `w` is how much
/// of the cell is background. The person is left out of the blur entirely (a matte-aware, "normalised" blur): without
/// this the person's hair and skin smear into the background around them and leave a dark halo.
fn blurred_background(
    frame: &Frame,
    alpha: &[f32],
    f: usize,
    fx: &Effects,
) -> (Vec<f32>, usize, usize) {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (sw, sh) = ((w / f).max(1), (h / f).max(1));
    let mut planes = vec![vec![0.0f32; sw * sh]; 4];
    for sy in 0..sh {
        let (y0, y1) = (sy * h / sh, ((sy + 1) * h / sh).max(sy * h / sh + 1).min(h));
        for sx in 0..sw {
            let (x0, x1) = (sx * w / sw, ((sx + 1) * w / sw).max(sx * w / sw + 1).min(w));
            let mut acc = [0.0f32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let wt = bg_weight(alpha[i]);
                    acc[0] += frame.rgba[i * 4] as f32 * wt;
                    acc[1] += frame.rgba[i * 4 + 1] as f32 * wt;
                    acc[2] += frame.rgba[i * 4 + 2] as f32 * wt;
                    acc[3] += wt;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            for c in 0..4 {
                planes[c][sy * sw + sx] = acc[c] / n;
            }
        }
    }
    // radius in full-size pixels grows with the setting; three box passes approximate a gaussian
    let radius = bg_blur_radius(fx.blur, f);
    let (mut tmp, mut dst) = (vec![0.0; sw * sh], vec![0.0; sw * sh]);
    for p in &mut planes {
        for _ in 0..3 {
            box_blur_frac(p, sw, sh, radius, &mut tmp, &mut dst);
            p.copy_from_slice(&dst);
        }
    }
    let mut out = vec![0.0f32; sw * sh * 4];
    for i in 0..sw * sh {
        for c in 0..4 {
            out[i * 4 + c] = planes[c][i];
        }
    }
    (out, sw, sh)
}

/// Largest circle of confusion of the lens blur, in pixels of a 720p picture, at blur strength 100%.
pub(crate) const LENS_MAX_RADIUS: f32 = 44.0;

/// How much brighter than their neighbours the highlights count in the lens blur (they bloom into discs).
pub(crate) const LENS_HIGHLIGHT_GAIN: f32 = 2.0;

/// How dark the strongest Dim makes the blurred background (the original app darkens by `dim * 0.6`).
pub(crate) const DIM_SCALE: f32 = 0.6;

/// The colour of the Remove mode: a flat green screen, to be keyed out in the next program (OBS and the like).
pub(crate) const GREEN_SCREEN: [f32; 3] = [0.0, 255.0, 0.0];

/// The flat grey shown by Replace while no picture is chosen.
pub(crate) const NO_PICTURE_GREY: f32 = 128.0;

/// Blur strength at which the blurred background is fully in: below it the sharp room fades into the blur.
pub(crate) const SOFT_START: f32 = 0.10;

/// How much of the blurred background shows at this strength (0 = the sharp room, 1 = all blur).
pub(crate) fn soft_start(blur: f32) -> f32 {
    (blur / SOFT_START).clamp(0.0, 1.0)
}

/// Dim and desaturate a background colour (the `dim` and `desaturate` settings).
fn grade(c: [f32; 3], fx: &Effects) -> [f32; 3] {
    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let keep = 1.0 - fx.dim * DIM_SCALE;
    c.map(|v| (v + (luma - v) * fx.desaturate) * keep)
}

/// Cover-fit `img` to `w`x`h` (no distortion, centred crop), nearest neighbour.
pub(crate) fn cover(img: &Image, w: usize, h: usize) -> Vec<u8> {
    let (iw, ih) = (img.width as usize, img.height as usize);
    let scale = (w as f32 / iw as f32).max(h as f32 / ih as f32);
    let (ox, oy) = (
        (iw as f32 * scale - w as f32) / 2.0,
        (ih as f32 * scale - h as f32) / 2.0,
    );
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let sy = (((y as f32 + oy) / scale) as usize).min(ih - 1);
        for x in 0..w {
            let sx = (((x as f32 + ox) / scale) as usize).min(iw - 1);
            let (s, d) = ((sy * iw + sx) * 4, (y * w + x) * 4);
            out[d..d + 3].copy_from_slice(&img.rgba[s..s + 3]);
        }
    }
    out
}

/// Put the person (`alpha`, 0..1 per pixel, already refined) over the chosen background.
#[cfg(test)]
pub fn compose(frame: &Frame, alpha: &[f32], fx: &Effects) -> Frame {
    compose_with(frame, &frame.rgba, alpha, fx)
}

/// Like [`compose`], but the person's colour where the matte is not solid comes from `fg` (RGBA8, the network's
/// foreground estimate) instead of the camera pixel, which at the edge is mixed with the room behind it.
pub fn compose_with(frame: &Frame, fg: &[u8], alpha: &[f32], fx: &Effects) -> Frame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut out = frame.rgba.clone();
    let f = 4usize;
    enum Bg {
        Blur(Vec<f32>, usize, usize),
        Image(Vec<u8>),
        /// blur strength 0: the room as it is (still dimmed and desaturated if asked)
        Sharp,
        /// Remove: the green screen
        Green,
        /// Replace with no picture chosen yet
        Grey,
    }
    let bg = match (fx.mode, &fx.image) {
        (Mode::Blur, _) if fx.blur <= 0.0 => Bg::Sharp,
        (Mode::Blur, _) => {
            let (b, sw, sh) = blurred_background(frame, alpha, f, fx);
            Bg::Blur(b, sw, sh)
        }
        (Mode::Replace, Some(img)) => Bg::Image(cover(img, w, h)),
        (Mode::Replace, None) => Bg::Grey,
        _ => Bg::Green,
    };
    // bilinear column indices for the small blurred background
    let cols: Vec<(usize, usize, f32)> = match &bg {
        Bg::Blur(_, sw, _) => (0..w)
            .map(|x| {
                let fx_ = ((x as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (*sw - 1) as f32);
                let x0 = fx_.floor() as usize;
                (x0, (x0 + 1).min(*sw - 1), fx_ - x0 as f32)
            })
            .collect(),
        _ => vec![],
    };
    for y in 0..h {
        let (y0, y1, wy) = match &bg {
            Bg::Blur(_, _, sh) => {
                let fy = ((y as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (*sh - 1) as f32);
                let y0 = fy.floor() as usize;
                (y0, (y0 + 1).min(*sh - 1), fy - y0 as f32)
            }
            _ => (0, 0, 0.0),
        };
        for x in 0..w {
            let a = alpha[y * w + x];
            if a >= 0.999 {
                continue;
            }
            let o = (y * w + x) * 4;
            let bgc: [f32; 3] = match &bg {
                Bg::Blur(b, sw, _) => {
                    let (x0, x1, wx) = cols[x];
                    let mut v = [0.0f32; 4];
                    for (k, out_v) in v.iter_mut().enumerate() {
                        let top =
                            b[(y0 * sw + x0) * 4 + k] * (1.0 - wx) + b[(y0 * sw + x1) * 4 + k] * wx;
                        let bot =
                            b[(y1 * sw + x0) * 4 + k] * (1.0 - wx) + b[(y1 * sw + x1) * 4 + k] * wx;
                        *out_v = top * (1.0 - wy) + bot * wy;
                    }
                    if v[3] < 1e-3 {
                        // no background anywhere near: nothing to blur from, keep the picture
                        [
                            frame.rgba[o] as f32,
                            frame.rgba[o + 1] as f32,
                            frame.rgba[o + 2] as f32,
                        ]
                    } else {
                        // normalise (only background counted), then dim and desaturate
                        let blurred = grade([v[0] / v[3], v[1] / v[3], v[2] / v[3]], fx);
                        // the first few percent fade in from the sharp room: the blur pipeline cannot be softer
                        // than a few pixels, so without this the slider would jump at the first step
                        let t = soft_start(fx.blur);
                        let sharp = grade(
                            [
                                frame.rgba[o] as f32,
                                frame.rgba[o + 1] as f32,
                                frame.rgba[o + 2] as f32,
                            ],
                            fx,
                        );
                        [0, 1, 2].map(|k| sharp[k] + (blurred[k] - sharp[k]) * t)
                    }
                }
                Bg::Image(img) => [img[o] as f32, img[o + 1] as f32, img[o + 2] as f32],
                Bg::Sharp => grade(
                    [
                        frame.rgba[o] as f32,
                        frame.rgba[o + 1] as f32,
                        frame.rgba[o + 2] as f32,
                    ],
                    fx,
                ),
                Bg::Green => GREEN_SCREEN,
                Bg::Grey => [NO_PICTURE_GREY; 3],
            };
            for (k, b) in bgc.iter().enumerate() {
                out[o + k] = (fg[o + k] as f32 * a + b * (1.0 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    Frame {
        width: frame.width,
        height: frame.height,
        rgba: out,
    }
}

/// The lens correction on the CPU: the reference the GPU pass has to match. Bilinear remap with clamped edges,
/// vignette gain, then a 3x3 unsharp mask; every step rounds to 8 bits like the GPU does.
pub fn lens(frame: &Frame, l: &Lens) -> Frame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (k1, k2, z) = l.coefficients();
    let half_diag = ((w * w + h * h) as f32).sqrt() / 2.0;
    let px = |x: usize, y: usize, c: usize| frame.rgba[(y * w + x) * 4 + c] as f32;
    let mut remapped = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 + 0.5 - w as f32 / 2.0) / half_diag;
            let dy = (y as f32 + 0.5 - h as f32 / 2.0) / half_diag;
            let r2 = dx * dx + dy * dy;
            let scale = (1.0 + k1 * r2 + k2 * r2 * r2) / z;
            let mx = (dx * scale * half_diag + w as f32 / 2.0 - 0.5).clamp(0.0, w as f32 - 1.0);
            let my = (dy * scale * half_diag + h as f32 / 2.0 - 0.5).clamp(0.0, h as f32 - 1.0);
            let (x0, y0) = (mx as usize, my as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (mx - x0 as f32, my - y0 as f32);
            let gain = (1.0 - VIGNETTE_AT_FULL * l.vignette * r2).clamp(0.0, 2.0);
            for c in 0..3 {
                let top = px(x0, y0, c) * (1.0 - tx) + px(x1, y0, c) * tx;
                let bot = px(x0, y1, c) * (1.0 - tx) + px(x1, y1, c) * tx;
                let v = (top * (1.0 - ty) + bot * ty) * gain;
                remapped[(y * w + x) * 4 + c] = (v + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let mut out = vec![255u8; w * h * 4];
    let src = |x: i32, y: i32, c: usize| {
        remapped
            [(y.clamp(0, h as i32 - 1) as usize * w + x.clamp(0, w as i32 - 1) as usize) * 4 + c]
            as f32
    };
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            for c in 0..3 {
                let center = src(x, y, c);
                let blur = (src(x - 1, y - 1, c)
                    + 2.0 * src(x, y - 1, c)
                    + src(x + 1, y - 1, c)
                    + 2.0 * src(x - 1, y, c)
                    + 4.0 * center
                    + 2.0 * src(x + 1, y, c)
                    + src(x - 1, y + 1, c)
                    + 2.0 * src(x, y + 1, c)
                    + src(x + 1, y + 1, c))
                    / 16.0;
                let v = center + l.sharpen * (center - blur);
                out[(y as usize * w + x as usize) * 4 + c] =
                    (v + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Frame {
        width: frame.width,
        height: frame.height,
        rgba: out,
    }
}

pub fn mirror(frame: &mut Frame) {
    let w = frame.width as usize;
    for row in frame.rgba.chunks_exact_mut(w * 4) {
        for x in 0..w / 2 {
            for c in 0..4 {
                row.swap(x * 4 + c, (w - 1 - x) * 4 + c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Frame {
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let c = f(x, y);
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 3].copy_from_slice(&c);
            }
        }
        Frame {
            width: w,
            height: h,
            rgba,
        }
    }

    fn fx(mode: Mode) -> Effects {
        let st = EngineState::config_defaults();
        let mut e = Effects::from_state(&st, None);
        e.background = true;
        e.mode = mode;
        e
    }

    #[test]
    fn the_edge_gets_the_colour_of_the_person_not_of_the_room() {
        // a red person on the left, a white room on the right, 8 mixed columns between them
        let (w, h) = (96usize, 48usize);
        let (red, white) = ([180.0f32, 30.0, 30.0], [240.0f32, 240.0, 240.0]);
        let alpha: Vec<f32> = (0..w * h)
            .map(|i| (1.0 - ((i % w) as f32 - 44.0) / 9.0).clamp(0.0, 1.0))
            .collect();
        let rgba: Vec<u8> = alpha
            .iter()
            .flat_map(|a| {
                let mix = |c: usize| (red[c] * a + white[c] * (1.0 - a)) as u8;
                [mix(0), mix(1), mix(2), 255]
            })
            .collect();
        let fg = estimate_foreground(&rgba, &alpha, w, h);
        let row = 24 * w;
        for x in 45..53 {
            let (g, cam) = (fg[(row + x) * 4 + 1], rgba[(row + x) * 4 + 1]);
            let (off, was) = (g.abs_diff(30), cam.abs_diff(30));
            assert!(
                off < 45 && off <= was,
                "column {x}: green {g}, the camera had {cam}"
            );
        }
        assert_eq!(fg[(row + 10) * 4..][..3], rgba[(row + 10) * 4..][..3]);
    }

    #[test]
    fn spikes_along_a_line_of_the_room_go_and_a_hair_stays() {
        let (rgba, mut alpha, w, h) = spike_scene();
        let before = alpha.clone();
        remove_spikes(&mut alpha, &rgba, w, h);
        for y in 48..56 {
            assert_eq!(alpha[y * w + 48], 0.0, "spike left at row {y}");
            assert_eq!(alpha[y * w + 97], 0.0, "spike left at row {y}");
        }
        for y in 46..60 {
            assert_eq!(alpha[y * w + 72], 0.8, "the hair was cut at row {y}");
        }
        assert_eq!(alpha[62 * w..], before[62 * w..], "the head changed");
    }

    #[test]
    fn fully_opaque_alpha_keeps_the_frame_exactly() {
        let f = frame(32, 16, |x, y| [x as u8 * 7, y as u8 * 9, 40]);
        let out = compose(&f, &vec![1.0; 32 * 16], &fx(Mode::Blur));
        assert_eq!(out.rgba, f.rgba);
    }

    #[test]
    fn remove_makes_the_background_a_green_screen_and_keeps_the_person() {
        let f = frame(16, 16, |_, _| [200, 100, 50]);
        let alpha: Vec<f32> = (0..256)
            .map(|i| if i % 16 < 8 { 1.0 } else { 0.0 })
            .collect();
        let out = compose(&f, &alpha, &fx(Mode::Remove));
        assert_eq!(&out.rgba[0..3], &[200, 100, 50]);
        assert_eq!(&out.rgba[(15 * 4)..(15 * 4 + 3)], &[0, 255, 0]);
    }

    #[test]
    fn replace_uses_the_picture_cover_fitted() {
        let f = frame(16, 8, |_, _| [200, 200, 200]);
        let img = Arc::new(Image {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
            ],
        });
        let mut e = fx(Mode::Replace);
        e.image = Some(img);
        let out = compose(&f, &vec![0.0; 16 * 8], &e);
        assert_eq!(&out.rgba[0..3], &[255, 0, 0]);
    }

    #[test]
    fn blur_of_a_flat_background_stays_flat_and_a_checker_gets_smoother() {
        let flat = frame(64, 32, |_, _| [90, 90, 90]);
        let out = compose(&flat, &vec![0.0; 64 * 32], &fx(Mode::Blur));
        assert!(out.rgba.chunks(4).all(|p| (p[0] as i32 - 90).abs() <= 1));
        let checker = frame(64, 32, |x, y| {
            if (x / 2 + y / 2) % 2 == 0 {
                [255, 255, 255]
            } else {
                [0, 0, 0]
            }
        });
        let out = compose(&checker, &vec![0.0; 64 * 32], &fx(Mode::Blur));
        let spread = |f: &Frame| {
            let v: Vec<f32> = f.rgba.chunks(4).map(|p| p[0] as f32).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len() as f32
        };
        assert!(spread(&out) < spread(&checker) / 4.0);
    }

    #[test]
    fn refine_keeps_the_ends_and_softens_a_hard_edge() {
        let (w, h) = (32, 8);
        let mut a: Vec<f32> = (0..w * h)
            .map(|i| if i % w < w / 2 { 1.0 } else { 0.0 })
            .collect();
        let e = Edge {
            dilate: 0,
            blur: 4,
            strength: 14.0,
            midpoint: 0.45,
        };
        refine_alpha(&mut a, w, h, &e);
        assert!(a[0] > 0.99 && a[w - 1] < 0.01);
        let mid = a[w / 2 - 1];
        assert!(
            mid > 0.0 && mid < 1.0 || a[w / 2] > 0.0 && a[w / 2] < 1.0,
            "the edge is soft"
        );
    }

    #[test]
    fn mirror_swaps_left_and_right() {
        let mut f = frame(4, 1, |x, _| [x as u8 * 10, 0, 0]);
        mirror(&mut f);
        assert_eq!(
            [f.rgba[0], f.rgba[4], f.rgba[8], f.rgba[12]],
            [30, 20, 10, 0]
        );
    }

    #[test]
    fn the_blur_never_picks_up_the_colour_of_the_person() {
        // a bright red person on a flat blue room: just outside the person the blurred room must stay blue
        let (w, h) = (128u32, 72u32);
        let inside =
            |x: u32, y: u32| ((x as f32 - 64.0).powi(2) + (y as f32 - 36.0).powi(2)).sqrt() < 20.0;
        let f = frame(w, h, |x, y| {
            if inside(x, y) {
                [220, 0, 0]
            } else {
                [0, 0, 200]
            }
        });
        let alpha: Vec<f32> = (0..w * h)
            .map(|i| if inside(i % w, i / w) { 1.0 } else { 0.0 })
            .collect();
        let out = compose(&f, &alpha, &fx(Mode::Blur));
        // 3 pixels outside the edge, on the left of the person
        let o = ((36 * w + (64 - 20 - 3)) * 4) as usize;
        assert!(
            out.rgba[o] < 6,
            "red leaked into the background: {:?}",
            &out.rgba[o..o + 3]
        );
        assert!(
            out.rgba[o + 2] > 190,
            "the background lost its colour: {:?}",
            &out.rgba[o..o + 3]
        );
    }

    #[test]
    fn an_edge_pixel_takes_the_person_colour_and_not_the_mixed_camera_colour() {
        // a half-transparent pixel: the camera sees person (red) mixed with a bright blue room, the network knows
        // the person is red
        let (w, h) = (4u32, 4u32);
        let f = frame(w, h, |_, _| [130, 0, 120]);
        let mut fg = f.rgba.clone();
        for px in fg.chunks_mut(4) {
            px[0] = 220;
            px[2] = 0;
        }
        let alpha = vec![0.5; (w * h) as usize];
        let out = compose_with(&f, &fg, &alpha, &fx(Mode::Remove));
        // Remove: 0.5 * person + 0.5 * green screen; with the person's own colour, no blue is left
        assert_eq!(&out.rgba[..3], &[110, 128, 0]);
        // with the mixed camera colour the blue would still show
        let mixed = compose(&f, &alpha, &fx(Mode::Remove));
        assert_eq!(&mixed.rgba[..3], &[65, 128, 60]);
    }

    #[test]
    fn blur_strength_zero_leaves_the_background_untouched() {
        let f = frame(64, 32, |x, y| {
            [(x * 4) as u8, (y * 8) as u8, ((x + y) * 3) as u8]
        });
        let mut e = fx(Mode::Blur);
        e.blur = 0.0;
        e.dim = 0.0;
        e.desaturate = 0.0;
        let out = compose(&f, &vec![0.0; 64 * 32], &e);
        assert_eq!(out.rgba, f.rgba);
    }

    #[test]
    fn every_step_of_the_blur_strength_changes_the_picture() {
        // a stripe pattern; the blur is measured as the energy of the horizontal gradient that is left (the plain sum
        // of gradients would not change: a softer edge has the same total step)
        let (w, h) = (256u32, 144u32);
        let f = frame(w, h, |x, _| {
            if (x / 32) % 2 == 0 {
                [230, 230, 230]
            } else {
                [20, 20, 20]
            }
        });
        let alpha = vec![0.0; (w * h) as usize];
        let gradient = |blur: f32| {
            let mut e = fx(Mode::Blur);
            e.blur = blur;
            e.dim = 0.0;
            e.desaturate = 0.0;
            let out = compose(&f, &alpha, &e);
            let mut sum = 0.0f64;
            for y in 0..h as usize {
                for x in 1..w as usize {
                    let i = (y * w as usize + x) * 4;
                    let d = out.rgba[i] as f64 - out.rgba[i - 4] as f64;
                    sum += d * d;
                }
            }
            sum / (w * h) as f64
        };
        // 1% steps: each one must soften the picture a little more (no plateaus, no steps)
        let g: Vec<f64> = (1..=40).map(|k| gradient(k as f32 / 100.0)).collect();
        let strictly_less = g.windows(2).filter(|p| p[1] < p[0] * 0.999).count();
        assert!(
            g.windows(2).all(|p| p[1] <= p[0] * 1.001),
            "the blur got sharper: {g:?}"
        );
        assert!(
            strictly_less >= 36,
            "the slider moves in steps: only {strictly_less} of 39 moves changed anything: {g:?}"
        );
    }

    #[test]
    fn the_first_percent_of_blur_is_a_small_step() {
        let (w, h) = (256u32, 144u32);
        let f = frame(w, h, |x, y| {
            [
                ((x * 7 + y * 3) % 256) as u8,
                ((x / 3 * 11) % 256) as u8,
                ((y * 5) % 256) as u8,
            ]
        });
        let alpha = vec![0.0; (w * h) as usize];
        let at = |blur: f32| {
            let mut e = fx(Mode::Blur);
            e.blur = blur;
            e.dim = 0.0;
            e.desaturate = 0.0;
            compose(&f, &alpha, &e)
        };
        let mean_diff = |a: &Frame, b: &Frame| {
            a.rgba
                .iter()
                .zip(&b.rgba)
                .map(|(x, y)| x.abs_diff(*y) as f64)
                .sum::<f64>()
                / a.rgba.len() as f64
        };
        let (s0, s1, s2, s10) = (at(0.0), at(0.01), at(0.02), at(0.10));
        let first = mean_diff(&s0, &s1);
        let later = mean_diff(&s1, &s2);
        // the step 0 -> 1% must be about as big as the next ones, not a jump to the whole minimum blur
        assert!(
            first < 2.0 * later + 0.5,
            "0 -> 1% jumps: {first:.2} vs 1 -> 2%: {later:.2}"
        );
        assert!(
            mean_diff(&s0, &s10) > 10.0 * first.max(0.01) * 0.5,
            "the fade never reaches the blur"
        );
    }
}
