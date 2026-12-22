//! Two networks for one matte: RVM cuts every frame, BiRefNet fills what RVM lost.
//!
//! RVM follows movement but can lose a part of the person that looks like the room (a white cap on a white wall).
//! BiRefNet gets the whole shape right, but its matte is several pictures old when it is ready. So the older matte is
//! used only to ADD to RVM's, and only where all of this holds: RVM misses a whole patch and not just an edge, the
//! picture has not changed there since the matte was made, and the last two BiRefNet mattes agree.
//!
//! The decision is made on a quarter-size grid; the matte itself is mixed at full size.

use crate::effects::{box_blur_plane, max_filter};
use crate::single::{to_frame_size, Done};

/// Side of one grid cell in pixels.
const CELL: usize = 4;

/// The mean of every cell of a `w` x `h` plane read through `at`: (values, grid width, grid height).
fn shrink(w: usize, h: usize, at: impl Fn(usize) -> f32) -> (Vec<f32>, usize, usize) {
    let (gw, gh) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut out = Vec::with_capacity(gw * gh);
    for gy in 0..gh {
        for gx in 0..gw {
            let (mut sum, mut n) = (0.0, 0.0);
            // every second pixel is enough for a mean, and four times cheaper
            for y in (gy * CELL..((gy + 1) * CELL).min(h)).step_by(2) {
                for x in (gx * CELL..((gx + 1) * CELL).min(w)).step_by(2) {
                    sum += at(y * w + x);
                    n += 1.0;
                }
            }
            out.push(sum / n);
        }
    }
    (out, gw, gh)
}

/// What a finished shape matte is compared with later, made on the worker's thread.
pub struct Grid {
    /// the picture the matte was made from, one plane per colour
    colour: [Vec<f32>; 3],
    alpha: Vec<f32>,
    /// 1 where the matte before this one said the same, 0 where it did not (or there was none)
    agree: Vec<f32>,
}

fn colours(rgba: &[u8], w: usize, h: usize) -> [Vec<f32>; 3] {
    std::array::from_fn(|c| shrink(w, h, |i| rgba[i * 4 + c] as f32).0)
}

/// 0 below `a`, 1 above `b`, smooth in between.
fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Grid {
    pub fn new(rgba: &[u8], alpha: &[f32], w: usize, h: usize, before: Option<&Grid>) -> Grid {
        let (small, gw, gh) = shrink(w, h, |i| alpha[i]);
        let agree = match before.filter(|b| b.alpha.len() == small.len()) {
            None => vec![0.0; small.len()],
            Some(b) => {
                let diff: Vec<f32> = small
                    .iter()
                    .zip(&b.alpha)
                    .map(|(a, b)| (a - b).abs())
                    .collect();
                let (mut tmp, mut wide) = (diff.clone(), diff.clone());
                max_filter(&diff, gw, gh, 1, &mut tmp, &mut wide);
                wide.iter().map(|d| 1.0 - step(0.1, 0.35, *d)).collect()
            }
        };
        Grid {
            colour: colours(rgba, w, h),
            alpha: small,
            agree,
        }
    }
}

/// Keeps how much was filled last time, so a filled patch comes in over a few pictures and goes at once.
#[derive(Default)]
pub struct Assist {
    weight: Vec<f32>,
}

impl Assist {
    /// Add to `alpha` (RVM's, for the picture `rgba`) what `shape` has and RVM lost. The filled pixels take the camera
    /// colour in `fgr`: the network has no useful colour where it saw nobody.
    pub fn fill(
        &mut self,
        rgba: &[u8],
        alpha: &mut [f32],
        fgr: &mut [u8],
        w: usize,
        h: usize,
        shape: &Done,
    ) {
        let Some(grid) = shape.grid.as_ref() else {
            return;
        };
        let now = colours(rgba, w, h);
        let (own, gw, gh) = shrink(w, h, |i| alpha[i]);
        let n = gw * gh;
        if shape.alpha.len() != w * h || grid.alpha.len() != n {
            return;
        }
        let (mut tmp, mut wide) = (vec![0.0f32; n], vec![0.0f32; n]);
        // how much the picture changed since the shape was made; the camera's own exposure steps are taken out
        let mut change = vec![0.0f32; n];
        for c in 0..3 {
            let mut diff: Vec<f32> = now[c]
                .iter()
                .zip(&grid.colour[c])
                .map(|(a, b)| a - b)
                .collect();
            let mut order = diff.clone();
            let (_, middle, _) = order.select_nth_unstable_by(n / 2, f32::total_cmp);
            let middle = *middle;
            for (m, d) in change.iter_mut().zip(diff.iter_mut()) {
                *m = m.max((*d - middle).abs());
            }
        }
        max_filter(&change, gw, gh, 2, &mut tmp, &mut wide);
        // where a whole patch is missing: an edge that is a little different averages out
        let gap: Vec<f32> = grid
            .alpha
            .iter()
            .zip(&own)
            .map(|(b, r)| (b - r).max(0.0))
            .collect();
        let mut missing = vec![0.0f32; n];
        box_blur_plane(&gap, gw, gh, 3, &mut tmp, &mut missing);
        let raw: Vec<f32> = (0..n)
            .map(|i| {
                step(0.15, 0.35, missing[i]) * (1.0 - step(8.0, 20.0, wide[i])) * grid.agree[i]
            })
            .collect();
        let mut weight = vec![0.0f32; n];
        box_blur_plane(&raw, gw, gh, 1, &mut tmp, &mut weight);
        if self.weight.len() == n {
            for (w, p) in weight.iter_mut().zip(&self.weight) {
                if *w > *p {
                    *w = (*w + *p) * 0.5;
                }
            }
        }
        let any = weight.iter().any(|w| *w > 0.01);
        self.weight = weight;
        if !any {
            return;
        }
        let full = to_frame_size(&self.weight, gw, gh, w, h);
        for i in 0..w * h {
            let add = full[i] * (shape.alpha[i] - alpha[i]);
            if add <= 0.002 {
                continue;
            }
            alpha[i] += add;
            let t = add / alpha[i];
            for c in 0..3 {
                let (f, cam) = (fgr[i * 4 + c] as f32, rgba[i * 4 + c] as f32);
                fgr[i * 4 + c] = (f + (cam - f) * t + 0.5) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 160;
    const H: usize = 96;

    /// A grey room with a brighter block (the person) from `x0` to `x0 + 64`, and the block's matte.
    fn scene(x0: usize, light: u8) -> (Vec<u8>, Vec<f32>) {
        let mut rgba = vec![255u8; W * H * 4];
        let mut alpha = vec![0.0f32; W * H];
        for y in 0..H {
            for x in 0..W {
                let i = y * W + x;
                let inside = (x0..x0 + 64).contains(&x) && y >= 24;
                alpha[i] = inside as u8 as f32;
                rgba[i * 4..i * 4 + 3].fill(if inside { 180 } else { 60 } + light);
            }
        }
        (rgba, alpha)
    }

    fn done(rgba: &[u8], alpha: &[f32], before: Option<&Grid>) -> Done {
        Done {
            width: W as u32,
            height: H as u32,
            alpha: alpha.to_vec(),
            grid: Some(Grid::new(rgba, alpha, W, H, before)),
        }
    }

    /// Two agreeing shape mattes of the scene at `x0`.
    fn steady_shape(x0: usize) -> Done {
        let (rgba, alpha) = scene(x0, 0);
        let first = Grid::new(&rgba, &alpha, W, H, None);
        done(&rgba, &alpha, Some(&first))
    }

    /// RVM's matte with a 32 x 32 patch of the person missing.
    fn with_hole(alpha: &[f32], x0: usize) -> Vec<f32> {
        let mut a = alpha.to_vec();
        for y in 40..72 {
            a[y * W + x0 + 16..y * W + x0 + 48].fill(0.0);
        }
        a
    }

    fn run(times: usize, rgba: &[u8], alpha: &[f32], shape: &Done) -> (Vec<f32>, Vec<u8>) {
        let mut assist = Assist::default();
        let mut out = (vec![], vec![]);
        for _ in 0..times {
            out = (alpha.to_vec(), vec![0u8; W * H * 4]);
            assist.fill(rgba, &mut out.0, &mut out.1, W, H, shape);
        }
        out
    }

    #[test]
    fn a_lost_patch_comes_back_with_the_camera_colour() {
        let (rgba, alpha) = scene(48, 0);
        let (a, fgr) = run(8, &rgba, &with_hole(&alpha, 48), &steady_shape(48));
        let i = 56 * W + 80;
        assert!(a[i] > 0.95, "{}", a[i]);
        assert!(fgr[i * 4].abs_diff(180) <= 8, "{}", fgr[i * 4]);
        // nothing is added to the room
        assert!(a.iter().zip(&alpha).all(|(a, t)| *t > 0.0 || *a < 0.01));
    }

    #[test]
    fn a_step_of_the_camera_exposure_does_not_switch_it_off() {
        let (rgba, alpha) = scene(48, 30);
        let (a, _) = run(8, &rgba, &with_hole(&alpha, 48), &steady_shape(48));
        assert!(a[56 * W + 80] > 0.95);
    }

    #[test]
    fn an_old_shape_leaves_no_ghost_and_takes_nothing_away_when_the_person_moves() {
        let (rgba, alpha) = scene(80, 0);
        let (a, _) = run(8, &rgba, &alpha, &steady_shape(16));
        for (a, own) in a.iter().zip(&alpha) {
            assert!((a - own).abs() < 0.01, "{a} instead of {own}");
        }
    }

    #[test]
    fn a_single_matte_is_not_trusted_until_the_next_one_agrees() {
        let (rgba, alpha) = scene(48, 0);
        let hole = with_hole(&alpha, 48);
        let (a, _) = run(8, &rgba, &hole, &done(&rgba, &alpha, None));
        assert_eq!(a, hole);
        // the matte before this one saw nobody there
        let nobody = Grid::new(&rgba, &vec![0.0; W * H], W, H, None);
        let (a, _) = run(8, &rgba, &hole, &done(&rgba, &alpha, Some(&nobody)));
        assert_eq!(a, hole);
    }

    // a timing: only meaningful in a release build
    #[cfg(not(debug_assertions))]
    #[test]
    fn filling_is_cheap_enough_for_every_frame_at_720p() {
        let (w, h) = (1280usize, 720usize);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
        let full = vec![1.0f32; w * h];
        let first = Grid::new(&rgba, &full, w, h, None);
        let shape = Done {
            width: w as u32,
            height: h as u32,
            grid: Some(Grid::new(&rgba, &full, w, h, Some(&first))),
            alpha: full,
        };
        let mut assist = Assist::default();
        let mut fgr = rgba.clone();
        let t = std::time::Instant::now();
        for _ in 0..10 {
            assist.fill(&rgba, &mut vec![0.0; w * h], &mut fgr, w, h, &shape);
        }
        let ms = t.elapsed().as_secs_f64() * 100.0;
        println!("fill at 1280x720, everything missing: {ms:.1} ms");
        assert!(ms < 30.0, "too slow for every frame: {ms:.1} ms");
    }
}
