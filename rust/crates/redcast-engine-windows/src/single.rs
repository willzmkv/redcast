//! The single-frame matting models of the original app (IS-Net: any foreground object; BiRefNet: best edges) through
//! ONNX Runtime + DirectML. They have no recurrent state and a fixed square input, so a frame is squeezed to
//! 1024x1024, normalised with the model's own mean and deviation, and the matte is scaled back to the frame.
//!
//! They are far slower than RVM (IS-Net about 50 ms, BiRefNet about 3.7 s on an RX 7700 XT), so each one runs on its
//! own worker thread: the picture keeps going at the camera rate and is composed with the newest matte that is ready,
//! which trails the picture by the time one inference takes.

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

/// An RGBA8 frame squeezed to `size` x `size`, as planar RGB floats `(v / 255 - mean) / std`. One thread per colour.
pub(crate) fn to_input(
    rgba: &[u8],
    w: usize,
    h: usize,
    size: usize,
    mean: [f32; 3],
    std: [f32; 3],
    out: &mut [f32],
) {
    let xs: Vec<_> = (0..size).map(|x| taps(x, size, w)).collect();
    let ys: Vec<_> = (0..size).map(|y| taps(y, size, h)).collect();
    thread::scope(|sc| {
        for (c, plane) in out.chunks_mut(size * size).enumerate() {
            let (xs, ys) = (&xs, &ys);
            sc.spawn(move || {
                for (y, &(y0, y1, wy)) in ys.iter().enumerate() {
                    for (x, &(x0, x1, wx)) in xs.iter().enumerate() {
                        let p = |yy: usize, xx: usize| rgba[(yy * w + xx) * 4 + c] as f32;
                        let top = p(y0, x0) * (1.0 - wx) + p(y0, x1) * wx;
                        let bot = p(y1, x0) * (1.0 - wx) + p(y1, x1) * wx;
                        let v = top * (1.0 - wy) + bot * wy;
                        plane[y * size + x] = (v / 255.0 - mean[c]) / std[c];
                    }
                }
            });
        }
    });
}

/// A `size` x `size` matte scaled to `w` x `h` (bilinear), in four bands of rows on four threads.
pub(crate) fn to_frame_size(alpha: &[f32], size: usize, w: usize, h: usize) -> Vec<f32> {
    let xs: Vec<_> = (0..w).map(|x| taps(x, w, size)).collect();
    let mut out = vec![0.0f32; w * h];
    let rows = h.div_ceil(4).max(1);
    thread::scope(|sc| {
        for (band, chunk) in out.chunks_mut(rows * w).enumerate() {
            let xs = &xs;
            sc.spawn(move || {
                for (r, row) in chunk.chunks_mut(w).enumerate() {
                    let (y0, y1, wy) = taps(band * rows + r, h, size);
                    for (x, px) in row.iter_mut().enumerate() {
                        let (x0, x1, wx) = xs[x];
                        let top = alpha[y0 * size + x0] * (1.0 - wx) + alpha[y0 * size + x1] * wx;
                        let bot = alpha[y1 * size + x0] * (1.0 - wx) + alpha[y1 * size + x1] * wx;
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

pub struct SingleMatter {
    session: Session,
    input: String,
    output: String,
    options: RunOptions<HasSelectedOutputs>,
    model: Model,
    buf: Vec<f32>,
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
        let size = model.input_size();
        Ok(SingleMatter {
            session,
            input,
            output,
            options,
            model,
            buf: vec![0.0; 3 * size * size],
        })
    }

    /// The person (or object) matte of one RGBA frame: `w * h` values in 0..1.
    pub fn matte(&mut self, rgba: &[u8], w: usize, h: usize) -> Result<Vec<f32>, String> {
        let size = self.model.input_size();
        let (mean, std) = self.model.normalisation();
        to_input(rgba, w, h, size, mean, std, &mut self.buf);
        let mk = |e: ort::Error| format!("input: {e}");
        let inputs = ort::inputs![
            self.input.as_str() => TensorRef::from_array_view(([1usize, 3, size, size], &self.buf[..])).map_err(mk)?,
        ];
        let out = self
            .session
            .run_with_options(inputs, &self.options)
            .map_err(err("inference"))?;
        let (shape, data) = out[self.output.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(err("matte"))?;
        if data.len() != size * size {
            return Err(format!(
                "the matte has shape {shape:?}, expected {size}x{size}"
            ));
        }
        let mut alpha = data.to_vec();
        to_probability(&mut alpha);
        Ok(to_frame_size(&alpha, size, w, h))
    }
}

/// A finished matte and the frame size it belongs to.
pub struct Done {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<f32>,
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
/// first (BiRefNet takes seconds), and the GPU memory goes back after that.
pub struct SingleWorker {
    shared: Arc<Shared>,
}

impl SingleWorker {
    pub fn start(model: Model) -> SingleWorker {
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
                while !s2.stop.load(Ordering::SeqCst) {
                    let frame = s2.input.lock().unwrap_or_else(|p| p.into_inner()).take();
                    let Some(frame) = frame else {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    };
                    let t = Instant::now();
                    match matter.matte(&frame.rgba, frame.width as usize, frame.height as usize) {
                        Ok(alpha) => {
                            s2.infer_x10.store(
                                (t.elapsed().as_secs_f64() * 10_000.0) as u64,
                                Ordering::Relaxed,
                            );
                            *s2.result.lock().unwrap_or_else(|p| p.into_inner()) =
                                Some(Arc::new(Done {
                                    width: frame.width,
                                    height: frame.height,
                                    alpha,
                                }));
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
        to_input(&rgba, w, h, size, [0.5; 3], [1.0; 3], &mut out);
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
            [0.485, 0.456, 0.406],
            [0.229, 0.224, 0.225],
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
        let big = to_frame_size(&alpha, size, 32, 16);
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
}
