//! Single-frame matting models (IS-Net: any foreground object; MODNet: a light person network) through ONNX Runtime +
//! DirectML. They have no recurrent state: a frame is scaled to the model's input size, normalised with the model's
//! own mean and deviation, and the matte is scaled back to the frame.
//!
//! IS-Net is slower than RVM (about 50 ms on an RX 7700 XT), so it runs on its
//! own worker thread: the picture keeps going at the camera rate and is composed with the newest matte that is ready,
//! which trails the picture by the time one inference takes.

use crate::assist::Grid;
use crate::matting::{environment, err};
use crate::models::{self, Model};
use ort::ep;
use ort::session::{HasSelectedOutputs, OutputSelector, RunOptions, Session};
use ort::value::TensorRef;
use redcast_server::Frame;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Bilinear sample positions along one axis, with the pixel-centre convention of OpenCV's `INTER_LINEAR`:
/// (first source index, second source index, weight of the second).
fn taps(dst: usize, dst_len: usize, src_len: usize) -> (usize, usize, f32) {
    let f = ((dst as f32 + 0.5) * src_len as f32 / dst_len as f32 - 0.5)
        .clamp(0.0, (src_len - 1) as f32);
    let i0 = f.floor() as usize;
    (i0, (i0 + 1).min(src_len - 1), f - i0 as f32)
}

/// An RGBA8 frame scaled to `iw` x `ih`, as planar RGB floats `(v / 255 - mean) / std`. One thread per colour.
pub(crate) fn to_input(
    rgba: &[u8],
    w: usize,
    h: usize,
    iw: usize,
    ih: usize,
    (mean, std): ([f32; 3], [f32; 3]),
    out: &mut [f32],
) {
    let xs: Vec<_> = (0..iw).map(|x| taps(x, iw, w)).collect();
    let ys: Vec<_> = (0..ih).map(|y| taps(y, ih, h)).collect();
    thread::scope(|sc| {
        for (c, plane) in out.chunks_mut(iw * ih).enumerate() {
            let (xs, ys) = (&xs, &ys);
            sc.spawn(move || {
                for (y, &(y0, y1, wy)) in ys.iter().enumerate() {
                    for (x, &(x0, x1, wx)) in xs.iter().enumerate() {
                        let p = |yy: usize, xx: usize| rgba[(yy * w + xx) * 4 + c] as f32;
                        let top = p(y0, x0) * (1.0 - wx) + p(y0, x1) * wx;
                        let bot = p(y1, x0) * (1.0 - wx) + p(y1, x1) * wx;
                        let v = top * (1.0 - wy) + bot * wy;
                        plane[y * iw + x] = (v / 255.0 - mean[c]) / std[c];
                    }
                }
            });
        }
    });
}

/// An `iw` x `ih` matte scaled to `w` x `h` (bilinear), in four bands of rows on four threads.
pub(crate) fn to_frame_size(alpha: &[f32], iw: usize, ih: usize, w: usize, h: usize) -> Vec<f32> {
    let xs: Vec<_> = (0..w).map(|x| taps(x, w, iw)).collect();
    let mut out = vec![0.0f32; w * h];
    let rows = h.div_ceil(4).max(1);
    thread::scope(|sc| {
        for (band, chunk) in out.chunks_mut(rows * w).enumerate() {
            let xs = &xs;
            sc.spawn(move || {
                for (r, row) in chunk.chunks_mut(w).enumerate() {
                    let (y0, y1, wy) = taps(band * rows + r, h, ih);
                    for (x, px) in row.iter_mut().enumerate() {
                        let (x0, x1, wx) = xs[x];
                        let top = alpha[y0 * iw + x0] * (1.0 - wx) + alpha[y0 * iw + x1] * wx;
                        let bot = alpha[y1 * iw + x0] * (1.0 - wx) + alpha[y1 * iw + x1] * wx;
                        *px = top * (1.0 - wy) + bot * wy;
                    }
                }
            });
        }
    });
    out
}

/// A model that outputs logits (values outside 0..1) is passed through a sigmoid; the result is clamped to 0..1.
pub(crate) fn to_probability(alpha: &mut [f32]) {
    let (mn, mx) = alpha
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    if mn < -0.1 || mx > 1.1 {
        for v in alpha.iter_mut() {
            *v = 1.0 / (1.0 + (-*v).exp());
        }
    }
    for v in alpha.iter_mut() {
        *v = v.clamp(0.0, 1.0);
    }
}

/// A matte of 1024x1024 squeezed onto the frame is soft and blobby: its edge sits somewhere in a band around the real
/// outline. The guided filter (He et al.) fits, in every neighbourhood, a line from the picture's brightness to the
/// matte, so the matte follows the picture's own edges and the band closes around them. Computed on a half-size copy
/// (the "fast" variant) and applied at full size. Not part of the original app.
pub(crate) fn guided_filter(rgba: &[u8], alpha: &mut [f32], w: usize, h: usize) {
    const S: usize = 2;
    const EPS: f32 = 1e-3;
    let (sw, sh) = (w.div_ceil(S), h.div_ceil(S));
    let luma = |i: usize| {
        (0.299 * rgba[i * 4] as f32
            + 0.587 * rgba[i * 4 + 1] as f32
            + 0.114 * rgba[i * 4 + 2] as f32)
            / 255.0
    };
    // half-size guide and matte: the mean of each block
    let (mut gi, mut gp) = (vec![0.0f32; sw * sh], vec![0.0f32; sw * sh]);
    for y in 0..sh {
        for x in 0..sw {
            let (mut si, mut sp, mut n) = (0.0, 0.0, 0.0);
            for yy in (y * S)..((y + 1) * S).min(h) {
                for xx in (x * S)..((x + 1) * S).min(w) {
                    let i = yy * w + xx;
                    si += luma(i);
                    sp += alpha[i];
                    n += 1.0;
                }
            }
            gi[y * sw + x] = si / n;
            gp[y * sw + x] = sp / n;
        }
    }
    // the window has to reach across the band the matte is unsure about, or the fit sees a flat patch and keeps it
    let r = ((h / 16).max(8) / S).max(1);
    let n = sw * sh;
    let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut blur = |src: &[f32]| -> Vec<f32> {
        crate::effects::box_blur_plane(src, sw, sh, r, &mut tmp, &mut buf);
        buf.clone()
    };
    let mean_i = blur(&gi);
    let mean_p = blur(&gp);
    let ii: Vec<f32> = gi.iter().map(|v| v * v).collect();
    let ip: Vec<f32> = gi.iter().zip(&gp).map(|(i, p)| i * p).collect();
    let corr_i = blur(&ii);
    let corr_ip = blur(&ip);
    let (mut ca, mut cb) = (vec![0.0f32; n], vec![0.0f32; n]);
    for k in 0..n {
        let var = corr_i[k] - mean_i[k] * mean_i[k];
        let cov = corr_ip[k] - mean_i[k] * mean_p[k];
        ca[k] = cov / (var + EPS);
        cb[k] = mean_p[k] - ca[k] * mean_i[k];
    }
    let ma = blur(&ca);
    let mb = blur(&cb);
    // apply at full size: bilinear a and b, the full-size guide
    let xs: Vec<_> = (0..w).map(|x| taps(x, w, sw)).collect();
    for y in 0..h {
        let (y0, y1, wy) = taps(y, h, sh);
        for (x, &(x0, x1, wx)) in xs.iter().enumerate() {
            let at = |m: &[f32]| {
                let top = m[y0 * sw + x0] * (1.0 - wx) + m[y0 * sw + x1] * wx;
                let bot = m[y1 * sw + x0] * (1.0 - wx) + m[y1 * sw + x1] * wx;
                top * (1.0 - wy) + bot * wy
            };
            let i = y * w + x;
            alpha[i] = (at(&ma) * luma(i) + at(&mb)).clamp(0.0, 1.0);
        }
    }
}

/// The light temporal smoothing the original applies to the matte of a single-frame model: a falling alpha follows
/// almost at once (2% of the old value), a rising one is smoothed by up to 12% when the scene is still and not at all
/// when it moves. Enough to calm the model's noise, not enough to leave a trail.
pub(crate) fn smooth_with_previous(alpha: &mut [f32], prev: &[f32]) {
    let diff = alpha
        .iter()
        .zip(prev)
        .map(|(a, p)| (a - p).abs())
        .sum::<f32>()
        / alpha.len().max(1) as f32;
    let motion_scale = (1.0 - diff * 8.0).max(0.0);
    for (a, p) in alpha.iter_mut().zip(prev) {
        let weight = if *a < *p { 0.02 } else { 0.12 * motion_scale };
        *a = weight * p + (1.0 - weight) * *a;
    }
}

pub struct SingleMatter {
    session: Session,
    input: String,
    output: String,
    options: RunOptions<HasSelectedOutputs>,
    model: Model,
    buf: Vec<f32>,
    prev: Option<Vec<f32>>,
}

impl SingleMatter {
    pub fn new(model: Model) -> Result<SingleMatter, String> {
        let env = environment()?;
        let session = Session::builder(&env)
            .map_err(err("session"))?
            .with_execution_providers([ep::DirectML::default()
                .with_device_id(0)
                .build()
                .error_on_failure()])
            .map_err(err("directml"))?
            .with_memory_pattern(false)
            .map_err(err("session options"))?
            .commit_from_file(models::path(model))
            .map_err(err("load model"))?;
        let input = session.inputs()[0].name().to_string();
        // the model also exports side outputs and feature maps: only the final matte is read back
        let output = session.outputs()[0].name().to_string();
        let options = RunOptions::new()
            .map_err(err("run options"))?
            .with_outputs(OutputSelector::no_default().with(output.as_str()));
        Ok(SingleMatter {
            session,
            input,
            output,
            options,
            model,
            buf: Vec::new(),
            prev: None,
        })
    }

    /// The raw output of the network for one RGBA frame, at the network's own size: (values, width, height).
    pub fn raw(
        &mut self,
        rgba: &[u8],
        w: usize,
        h: usize,
    ) -> Result<(Vec<f32>, usize, usize), String> {
        let (iw, ih) = self.model.input_size(w, h);
        self.buf.resize(3 * iw * ih, 0.0);
        to_input(
            rgba,
            w,
            h,
            iw,
            ih,
            self.model.normalisation(),
            &mut self.buf,
        );
        let mk = |e: ort::Error| format!("input: {e}");
        let inputs = ort::inputs![
            self.input.as_str() => TensorRef::from_array_view(([1usize, 3, ih, iw], &self.buf[..])).map_err(mk)?,
        ];
        let out = self
            .session
            .run_with_options(inputs, &self.options)
            .map_err(err("inference"))?;
        let (shape, data) = out[self.output.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(err("matte"))?;
        if data.len() != iw * ih {
            return Err(format!("the matte has shape {shape:?}, expected {iw}x{ih}"));
        }
        Ok((data.to_vec(), iw, ih))
    }

    /// The person (or object) matte of one RGBA frame: `w * h` values in 0..1.
    pub fn matte(&mut self, rgba: &[u8], w: usize, h: usize) -> Result<Vec<f32>, String> {
        let (mut alpha, iw, ih) = self.raw(rgba, w, h)?;
        to_probability(&mut alpha);
        let mut alpha = to_frame_size(&alpha, iw, ih, w, h);
        if let Some(prev) = self.prev.as_ref().filter(|p| p.len() == alpha.len()) {
            smooth_with_previous(&mut alpha, prev);
        }
        self.prev = Some(alpha.clone());
        Ok(alpha)
    }
}

/// A finished matte and the frame size it belongs to.
pub struct Done {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<f32>,
    /// what `assist` compares later pictures with; only for a worker started with [`SingleWorker::assisting`]
    pub grid: Option<Grid>,
}

#[derive(Default)]
struct Shared {
    input: Mutex<Option<Arc<Frame>>>,
    result: Mutex<Option<Arc<Done>>>,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
    /// milliseconds x 10 of the last inference
    infer_x10: AtomicU64,
}

/// One single-frame model on its own thread. Dropping it asks the thread to stop; an inference in flight finishes
/// first, and the GPU memory goes back after that.
pub struct SingleWorker {
    shared: Arc<Shared>,
}

impl SingleWorker {
    /// The model whose matte is shown.
    pub fn start(model: Model) -> SingleWorker {
        SingleWorker::spawn(model, None)
    }

    /// The model that only helps another one: it rests between two mattes, because the GPU is shared.
    pub fn assisting(model: Model) -> SingleWorker {
        SingleWorker::spawn(model, Some(Duration::from_millis(100)))
    }

    fn spawn(model: Model, rest: Option<Duration>) -> SingleWorker {
        let shared = Arc::new(Shared::default());
        let s2 = shared.clone();
        thread::Builder::new()
            .name("redcast-single".into())
            .spawn(move || {
                let mut matter = match SingleMatter::new(model) {
                    Ok(m) => m,
                    Err(e) => {
                        *s2.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                        return;
                    }
                };
                let mut last: Option<Arc<Done>> = None;
                while !s2.stop.load(Ordering::SeqCst) {
                    let frame = s2.input.lock().unwrap_or_else(|p| p.into_inner()).take();
                    let Some(frame) = frame else {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    };
                    let t = Instant::now();
                    match matter.matte(&frame.rgba, frame.width as usize, frame.height as usize) {
                        Ok(mut alpha) => {
                            if model.needs_guided_filter() {
                                guided_filter(
                                    &frame.rgba,
                                    &mut alpha,
                                    frame.width as usize,
                                    frame.height as usize,
                                );
                            }
                            s2.infer_x10.store(
                                (t.elapsed().as_secs_f64() * 10_000.0) as u64,
                                Ordering::Relaxed,
                            );
                            let grid = rest.map(|_| {
                                Grid::new(
                                    &frame.rgba,
                                    &alpha,
                                    frame.width as usize,
                                    frame.height as usize,
                                    last.as_ref().and_then(|d| d.grid.as_ref()),
                                )
                            });
                            let done = Arc::new(Done {
                                width: frame.width,
                                height: frame.height,
                                alpha,
                                grid,
                            });
                            last = Some(done.clone());
                            *s2.result.lock().unwrap_or_else(|p| p.into_inner()) = Some(done);
                            if let Some(rest) = rest {
                                thread::sleep(rest);
                            }
                        }
                        Err(e) => {
                            *s2.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                            return;
                        }
                    }
                }
            })
            .expect("spawn single-frame matting");
        SingleWorker { shared }
    }

    /// Offer the newest frame; an older one that was not picked up yet is replaced.
    pub fn submit(&self, frame: Arc<Frame>) {
        *self.shared.input.lock().unwrap_or_else(|p| p.into_inner()) = Some(frame);
    }

    /// The newest finished matte, if it belongs to a frame of this size.
    pub fn latest(&self, width: u32, height: u32) -> Option<Arc<Done>> {
        self.shared
            .result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .filter(|d| d.width == width && d.height == height)
    }

    pub fn take_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    pub fn infer_ms(&self) -> f64 {
        self.shared.infer_x10.load(Ordering::Relaxed) as f64 / 10.0
    }
}

impl Drop for SingleWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_picture_stays_flat_and_is_normalised() {
        let (w, h, size) = (40usize, 24usize, 16usize);
        let rgba: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 127, 255]).collect();
        let mut out = vec![0.0f32; 3 * size * size];
        to_input(&rgba, w, h, size, size, ([0.5; 3], [1.0; 3]), &mut out);
        let plane = size * size;
        assert!(
            out[..plane].iter().all(|v| (v - 0.5).abs() < 1e-5),
            "red 255 -> 0.5"
        );
        assert!(
            out[plane..2 * plane].iter().all(|v| (v + 0.5).abs() < 1e-5),
            "green 0 -> -0.5"
        );
        let g = 127.0 / 255.0 - 0.5;
        assert!(
            out[2 * plane..].iter().all(|v| (v - g).abs() < 1e-5),
            "blue 127"
        );
        // ImageNet normalisation
        to_input(
            &rgba,
            w,
            h,
            size,
            size,
            ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]),
            &mut out,
        );
        assert!((out[0] - (1.0 - 0.485) / 0.229).abs() < 1e-4);
    }

    #[test]
    fn the_matte_comes_back_at_the_frame_size_with_its_shape() {
        // a bright left half in a 8x8 matte, scaled to 32x16: left stays near 1, right near 0, nothing outside 0..1
        let size = 8;
        let alpha: Vec<f32> = (0..size * size)
            .map(|i| if i % size < 4 { 1.0 } else { 0.0 })
            .collect();
        let big = to_frame_size(&alpha, size, size, 32, 16);
        assert_eq!(big.len(), 32 * 16);
        assert!(big[2] > 0.99 && big[29] < 0.01);
        assert!(big.iter().all(|v| (0.0..=1.0).contains(v)));
        // the edge sits in the middle, not shifted
        let row = &big[8 * 32..9 * 32];
        let crossing = row.iter().position(|v| *v < 0.5).unwrap();
        assert!((15..=17).contains(&crossing), "edge at {crossing}");
    }

    #[test]
    fn logits_get_a_sigmoid_and_probabilities_do_not() {
        let mut logits = vec![-15.0, 0.0, 15.0];
        to_probability(&mut logits);
        assert!(logits[0] < 1e-5 && (logits[1] - 0.5).abs() < 1e-6 && logits[2] > 0.99999);
        let mut p = vec![0.0, 0.3, 1.0];
        to_probability(&mut p);
        assert_eq!(p, vec![0.0, 0.3, 1.0]);
    }

    #[test]
    fn the_guided_filter_pulls_a_wide_soft_matte_onto_the_real_edge() {
        // a bright person (a disc) on a dark room; the "network" matte is the same disc with a soft edge about 7% of
        // the picture height wide, the kind a 1024x1024 squeezed single-frame model gives
        let (w, h) = (320usize, 180usize);
        let (cx, cy, rad) = (160.0f32, 90.0f32, 50.0f32);
        let dist = |x: usize, y: usize| ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
        let mut rgba = vec![255u8; w * h * 4];
        let mut alpha = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let d = dist(x, y);
                let v = if d < rad { 200u8 } else { 40u8 };
                let o = (y * w + x) * 4;
                rgba[o] = v;
                rgba[o + 1] = v;
                rgba[o + 2] = v;
                alpha[y * w + x] = (0.5 - (d - rad) / 14.0).clamp(0.0, 1.0);
            }
        }
        // what the engine does next with every matte: the edge curve (sigmoid, as in the Edge settings)
        let steepen = |a: &[f32]| {
            let mut a = a.to_vec();
            let e = crate::effects::Edge {
                dilate: 0,
                blur: 0,
                strength: 14.0,
                midpoint: 0.45,
            };
            crate::effects::refine_alpha(&mut a, w, h, &e);
            a
        };
        // width of the partly transparent band along the row through the centre, both edges together
        let band = |a: &[f32]| {
            (0..w)
                .filter(|x| (0.1..0.9).contains(&a[90 * w + x]))
                .count()
        };
        let before = band(&steepen(&alpha));
        guided_filter(&rgba, &mut alpha, w, h);
        let after = steepen(&alpha);
        assert!(
            before >= 8,
            "the test matte should start with a visible band: {before}"
        );
        assert!(
            band(&after) * 2 <= before,
            "the band did not close: {before} -> {} px",
            band(&after)
        );
        // and it sits on the real edge: well inside the disc is solid, well outside is empty
        assert!(after[90 * w + (160 + 30)] > 0.95, "inside");
        assert!(after[90 * w + (160 + 70)] < 0.05, "outside");
        let right = (160..w).find(|x| after[90 * w + x] < 0.5).unwrap();
        assert!(
            (right as f32 - (cx + rad)).abs() <= 3.0,
            "edge at {right}, true {}",
            cx + rad
        );
    }

    // a timing: only meaningful in a release build
    #[cfg(not(debug_assertions))]
    #[test]
    fn the_guided_filter_is_cheap_enough_for_the_worker_at_720p() {
        let (w, h) = (1280usize, 720usize);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, (i % 239) as u8, 255])
            .collect();
        let mut alpha: Vec<f32> = (0..w * h).map(|i| (i % w) as f32 / w as f32).collect();
        let t = std::time::Instant::now();
        for _ in 0..5 {
            guided_filter(&rgba, &mut alpha, w, h);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 5.0;
        println!("guided filter at 1280x720: {ms:.1} ms");
        assert!(ms < 150.0, "too slow for the worker: {ms:.1} ms");
    }

    #[test]
    fn modnet_keeps_the_shape_of_the_frame_in_multiples_of_32() {
        assert_eq!(Model::ModNet.input_size(1280, 720), (896, 512));
        assert_eq!(Model::ModNet.input_size(640, 480), (672, 512));
        assert_eq!(Model::ModNet.input_size(720, 1280), (512, 896));
        assert_eq!(Model::IsNet.input_size(1280, 720), (1024, 1024));
    }

    #[test]
    fn smoothing_calms_a_still_scene_and_lets_motion_and_drops_through() {
        // still: the new value is pulled a little toward the old one
        let prev = vec![0.5f32; 100];
        let mut still = vec![0.52f32; 100];
        smooth_with_previous(&mut still, &prev);
        assert!(still[0] < 0.52 && still[0] > 0.5);
        // a falling alpha follows at once (98% new)
        let mut falling = vec![0.1f32; 100];
        smooth_with_previous(&mut falling, &prev);
        assert!((falling[0] - (0.02 * 0.5 + 0.98 * 0.1)).abs() < 1e-6);
        // big motion: no smoothing of a rising alpha
        let mut moving = vec![1.0f32; 100];
        smooth_with_previous(&mut moving, &vec![0.0f32; 100]);
        assert!((moving[0] - 1.0).abs() < 1e-6);
    }
}
