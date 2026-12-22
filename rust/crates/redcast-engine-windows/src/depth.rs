//! Depth for the lens blur: Depth Anything V2 Small (Apache-2.0) through ONNX Runtime + DirectML, on its own thread.
//!
//! A room hardly changes, so the depth map is refreshed a few times a second, not on every frame, and the picture is
//! composed with the newest one. The map is relative ("nearer than"), so it is normalised to 0..1 per update (1 = near)
//! and smoothed over time so the blur does not breathe.
//!
//! The person is taken out of the map, and the room around fills the hole. The map is coarser and older than the picture,
//! so otherwise the person's own depth (= the focus) reaches past their outline, and the room there is left unblurred.

use crate::effects::max_filter;
use crate::models::Model;
use crate::single::SingleMatter;
use redcast_server::Frame;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Side of the (square) depth map.
pub const DEPTH_SIZE: usize = 518;
/// How far past the matte the person's depth is taken out, in map cells (12 = about 30 pixels across at 720p).
const PERSON_MARGIN: usize = 12;
/// Matte values above this belong to the person when they are taken out of the map.
const PERSON_ABOVE: f32 = 0.02;
/// At least this long between two estimates: the room does not move, and the GPU is shared with the matte.
const MIN_INTERVAL: Duration = Duration::from_millis(250);

/// A normalised depth map of the room, [`DEPTH_SIZE`] square: `near[y * DEPTH_SIZE + x]` is 0 (far) to 1 (near).
pub struct DepthMap {
    pub near: Vec<f32>,
    /// the depth of the person this map was made with; `None` when nobody was there
    pub focus: Option<f32>,
    /// grows with every new map: the GPU uploads only when it changes
    pub version: u64,
}

/// Map raw model output (larger = nearer, arbitrary scale) to 0..1 between its 2nd and 98th percentile.
/// Returns the range used so the caller can smooth it over time.
pub(crate) fn normalise(raw: &[f32]) -> (Vec<f32>, f32, f32) {
    let mut sample: Vec<f32> = raw.iter().step_by(13).copied().collect();
    sample.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let at = |p: f32| sample[((sample.len() - 1) as f32 * p) as usize];
    let (lo, hi) = (at(0.02), at(0.98));
    let span = (hi - lo).max(1e-6);
    (
        raw.iter()
            .map(|v| ((v - lo) / span).clamp(0.0, 1.0))
            .collect(),
        lo,
        hi,
    )
}

/// The depth of the person: the median of the map where the matte is solid. `None` when there is no person.
pub(crate) fn focus_depth(
    near: &[f32],
    size: usize,
    alpha: &[f32],
    w: usize,
    h: usize,
) -> Option<f32> {
    let mut v = Vec::new();
    for y in (0..size).step_by(3) {
        for x in (0..size).step_by(3) {
            let (fx, fy) = (x * w / size, y * h / size);
            if alpha[fy * w + fx] > 0.9 {
                v.push(near[y * size + x]);
            }
        }
    }
    if v.len() < 150 {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(v[v.len() / 2])
}

/// Replace the person in the map (the matte of the same frame, plus a margin) with the depth of the room around them.
pub(crate) fn remove_person(near: &mut [f32], size: usize, alpha: &[f32], w: usize, h: usize) {
    let mut mask = vec![0.0f32; size * size];
    for y in 0..size {
        let (y0, y1) = (y * h / size, ((y + 1) * h / size).max(y * h / size + 1));
        for x in 0..size {
            let (x0, x1) = (x * w / size, ((x + 1) * w / size).max(x * w / size + 1));
            if (y0..y1).any(|fy| {
                alpha[fy * w + x0..fy * w + x1]
                    .iter()
                    .any(|a| *a > PERSON_ABOVE)
            }) {
                mask[y * size + x] = 1.0;
            }
        }
    }
    let (mut tmp, mut wide) = (vec![0.0; size * size], vec![0.0; size * size]);
    max_filter(&mask, size, size, PERSON_MARGIN, &mut tmp, &mut wide);
    // the room, averaged into ever coarser levels: a cell without room takes the value of the first level that has some
    let mut levels = vec![(
        size,
        near.iter()
            .zip(&wide)
            .map(|(n, m)| if *m > 0.0 { (0.0, 0.0) } else { (*n, 1.0) })
            .collect::<Vec<(f32, f32)>>(),
    )];
    while levels[levels.len() - 1].0 > 1 {
        let (n, fine) = &levels[levels.len() - 1];
        let half = n.div_ceil(2);
        let mut coarse = vec![(0.0f32, 0.0f32); half * half];
        for y in 0..*n {
            for x in 0..*n {
                let (v, k) = fine[y * n + x];
                let c = &mut coarse[(y / 2) * half + x / 2];
                c.0 += v * k;
                c.1 += k;
            }
        }
        for c in &mut coarse {
            *c = if c.1 > 0.0 {
                (c.0 / c.1, 1.0)
            } else {
                (0.0, 0.0)
            };
        }
        levels.push((half, coarse));
    }
    if levels[levels.len() - 1].1[0].1 == 0.0 {
        return; // the person fills the whole picture: there is no room to take a depth from
    }
    for i in (0..levels.len() - 1).rev() {
        let (n, m) = (levels[i].0, levels[i + 1].0);
        let (fine, coarse) = levels.split_at_mut(i + 1);
        let (fine, coarse) = (&mut fine[i].1, &coarse[0].1);
        for y in 0..n {
            for x in 0..n {
                let c = &mut fine[y * n + x];
                if c.1 > 0.0 {
                    continue;
                }
                // bilinear, so the filled area is smooth
                let at = |p: usize| ((p as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (m - 1) as f32);
                let (u, v) = (at(x), at(y));
                let (x0, y0) = (u as usize, v as usize);
                let (x1, y1) = ((x0 + 1).min(m - 1), (y0 + 1).min(m - 1));
                let (tx, ty) = (u - x0 as f32, v - y0 as f32);
                let top = coarse[y0 * m + x0].0 * (1.0 - tx) + coarse[y0 * m + x1].0 * tx;
                let bot = coarse[y1 * m + x0].0 * (1.0 - tx) + coarse[y1 * m + x1].0 * tx;
                *c = (top * (1.0 - ty) + bot * ty, 1.0);
            }
        }
    }
    for (n, f) in near.iter_mut().zip(&levels[0].1) {
        *n = f.0;
    }
}

/// A frame and the matte made from that same frame.
type Input = (Arc<Frame>, Vec<f32>);

#[derive(Default)]
struct Shared {
    input: Mutex<Option<Input>>,
    /// the worker is ready for a frame: the matte is copied only then
    wants: AtomicBool,
    result: Mutex<Option<Arc<DepthMap>>>,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
    version: AtomicU64,
}

pub struct DepthWorker {
    shared: Arc<Shared>,
}

impl DepthWorker {
    pub fn start() -> DepthWorker {
        let shared = Arc::new(Shared::default());
        let s2 = shared.clone();
        thread::Builder::new()
            .name("redcast-depth".into())
            .spawn(move || {
                let mut net = match SingleMatter::new(Model::Depth) {
                    Ok(n) => n,
                    Err(e) => {
                        *s2.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                        return;
                    }
                };
                // smoothed normalisation range and map
                let mut range: Option<(f32, f32)> = None;
                let mut prev: Option<Vec<f32>> = None;
                let mut last = Instant::now() - MIN_INTERVAL;
                while !s2.stop.load(Ordering::SeqCst) {
                    let input = if last.elapsed() >= MIN_INTERVAL {
                        s2.wants.store(true, Ordering::SeqCst);
                        s2.input.lock().unwrap_or_else(|p| p.into_inner()).take()
                    } else {
                        None
                    };
                    let Some((frame, alpha)) = input else {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    s2.wants.store(false, Ordering::SeqCst);
                    last = Instant::now();
                    let raw =
                        match net.raw(&frame.rgba, frame.width as usize, frame.height as usize) {
                            Ok((raw, iw, ih)) if iw == DEPTH_SIZE && ih == DEPTH_SIZE => raw,
                            Ok(_) => {
                                *s2.error.lock().unwrap_or_else(|p| p.into_inner()) =
                                    Some("the depth map has an unexpected size".into());
                                return;
                            }
                            Err(e) => {
                                *s2.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                                return;
                            }
                        };
                    let (mut near, lo, hi) = normalise(&raw);
                    // the range of the raw output moves with the scene: follow it slowly, then renormalise
                    let (slo, shi) = match range {
                        Some((a, b)) => (0.7 * a + 0.3 * lo, 0.7 * b + 0.3 * hi),
                        None => (lo, hi),
                    };
                    range = Some((slo, shi));
                    let span = (shi - slo).max(1e-6);
                    for (n, r) in near.iter_mut().zip(&raw) {
                        *n = ((r - slo) / span).clamp(0.0, 1.0);
                    }
                    let (w, h) = (frame.width as usize, frame.height as usize);
                    let focus = focus_depth(&near, DEPTH_SIZE, &alpha, w, h);
                    remove_person(&mut near, DEPTH_SIZE, &alpha, w, h);
                    if let Some(p) = prev.as_ref().filter(|p| p.len() == near.len()) {
                        for (n, o) in near.iter_mut().zip(p) {
                            *n = 0.5 * *n + 0.5 * o;
                        }
                    }
                    prev = Some(near.clone());
                    let version = s2.version.fetch_add(1, Ordering::Relaxed) + 1;
                    *s2.result.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some(Arc::new(DepthMap {
                            near,
                            focus,
                            version,
                        }));
                }
            })
            .expect("spawn depth estimation");
        DepthWorker { shared }
    }

    /// Offer the newest frame and its matte; they are taken when the next estimate is due.
    pub fn submit(&self, frame: &Arc<Frame>, alpha: &[f32]) {
        if self.shared.wants.load(Ordering::SeqCst) {
            *self.shared.input.lock().unwrap_or_else(|p| p.into_inner()) =
                Some((frame.clone(), alpha.to_vec()));
        }
    }

    pub fn latest(&self) -> Option<Arc<DepthMap>> {
        self.shared
            .result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn take_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }
}

impl Drop for DepthWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_maps_the_robust_range_to_zero_one() {
        // a ramp 10..20 with two wild outliers: the outliers must not squash the ramp
        let mut raw: Vec<f32> = (0..10000).map(|i| 10.0 + i as f32 / 1000.0).collect();
        raw[5] = -500.0;
        raw[9000] = 900.0;
        let (n, _, _) = normalise(&raw);
        assert!(
            n[1000] > 0.05 && n[1000] < 0.15,
            "10% of the ramp: {}",
            n[1000]
        );
        assert!(
            n[8000] > 0.75 && n[8000] < 0.85,
            "80% of the ramp: {}",
            n[8000]
        );
        assert!(n.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn the_focus_is_the_depth_under_the_solid_matte() {
        let size = 120;
        // near (0.8) in the middle, far (0.2) around
        let near: Vec<f32> = (0..size * size)
            .map(|i| {
                if (40..80).contains(&(i % size)) && (40..80).contains(&(i / size)) {
                    0.8
                } else {
                    0.2
                }
            })
            .collect();
        // the matte covers the middle of a 600x600 frame
        let (w, h) = (600usize, 600usize);
        let alpha: Vec<f32> = (0..w * h)
            .map(|i| {
                if (200..400).contains(&(i % w)) && (200..400).contains(&(i / w)) {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        let f = focus_depth(&near, size, &alpha, w, h);
        assert!(f.is_some_and(|v| (v - 0.8).abs() < 0.01), "{f:?}");
        // nobody in front of the camera: no focus
        assert!(focus_depth(&near, size, &vec![0.0; w * h], w, h).is_none());
    }
}
