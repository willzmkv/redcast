//! RobustVideoMatting through ONNX Runtime + DirectML. One `Matter` keeps the recurrent state of the network, so it
//! belongs to one picture stream; a change of size or ratio resets it.

use ort::ep;
use ort::session::{OutputSelector, RunOptions, Session};
use ort::value::TensorRef;
use std::path::Path;
use std::sync::OnceLock;

/// ONNX Runtime allows one environment per process, and a stream can be started many times: create it once.
static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

pub(crate) fn environment() -> Result<ort::environment::Environment, String> {
    ENV.get_or_init(|| {
        ort::init()
            .build()
            .map_err(|e| format!("onnx runtime: {e}"))
    })
    .clone()
}

/// Matte values below this are edge or background pixels: they get the network's foreground colour.
const EDGE_BELOW: f32 = 0.99;

/// What one frame gives back: the person matte and the foreground colour the network estimated for it.
pub struct Matte {
    /// `w * h` values in 0..1
    pub pha: Vec<f32>,
    /// the foreground colour as RGBA8, same layout as a camera frame (the camera colour where the matte is solid)
    pub fgr: Vec<u8>,
}

pub struct Matter {
    session: Session,
    options: RunOptions<ort::session::HasSelectedOutputs>,
    state: Vec<Vec<f32>>,
    shapes: Vec<Vec<usize>>,
    size: (usize, usize),
    ratio: f32,
    input: Vec<f32>,
}

pub(crate) fn err<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Write the foreground colour (planar floats `fgr`, 0..1) into `packed` (RGBA8) for the pixels whose matte is below
/// [`EDGE_BELOW`]. Split over a few threads: on one it costs several milliseconds a frame.
fn pack_edge(packed: &mut [u8], pha: &[f32], fgr: &[f32], wh: usize) {
    const PARTS: usize = 4;
    let per = wh.div_ceil(PARTS);
    let to8 = |v: f32| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    std::thread::scope(|sc| {
        for (part, chunk) in packed.chunks_mut(per * 4).enumerate() {
            let start = part * per;
            sc.spawn(move || {
                for (k, px) in chunk.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let i = start + k;
                    if pha[i] < EDGE_BELOW {
                        px[0] = to8(fgr[i]);
                        px[1] = to8(fgr[wh + i]);
                        px[2] = to8(fgr[2 * wh + i]);
                        px[3] = 255;
                    }
                }
            });
        }
    });
}

impl Matter {
    /// Open the model on the GPU. `error_on_failure` makes a DirectML problem an error instead of a silent CPU run.
    pub fn new(model: &Path, device_id: i32) -> Result<Matter, String> {
        let env = environment()?;
        let session = Session::builder(&env)
            .map_err(err("session"))?
            .with_execution_providers([ep::DirectML::default()
                .with_device_id(device_id)
                .build()
                .error_on_failure()])
            .map_err(err("directml"))?
            .with_memory_pattern(false) // DirectML requirement
            .map_err(err("session options"))?
            .commit_from_file(model)
            .map_err(err("load model"))?;
        // the matte, the foreground colour (edge pixels are composed with it, not with the mixed camera colour)
        // and the recurrent state
        let options = RunOptions::new().map_err(err("run options"))?.with_outputs(
            OutputSelector::no_default()
                .with("pha")
                .with("fgr")
                .with("r1o")
                .with("r2o")
                .with("r3o")
                .with("r4o"),
        );
        Ok(Matter {
            session,
            options,
            state: vec![vec![0.0]; 4],
            shapes: vec![vec![1, 1, 1, 1]; 4],
            size: (0, 0),
            ratio: 0.0,
            input: Vec::new(),
        })
    }

    fn reset(&mut self) {
        self.state = vec![vec![0.0]; 4];
        self.shapes = vec![vec![1, 1, 1, 1]; 4];
    }

    /// The person matte and foreground colour for one RGBA frame.
    pub fn matte(&mut self, rgba: &[u8], w: usize, h: usize, ratio: f32) -> Result<Matte, String> {
        if self.size != (w, h) || (self.ratio - ratio).abs() > f32::EPSILON {
            self.reset();
            self.size = (w, h);
            self.ratio = ratio;
        }
        let wh = w * h;
        self.input.resize(3 * wh, 0.0);
        let (r, rest) = self.input.split_at_mut(wh);
        let (g, b) = rest.split_at_mut(wh);
        for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate().take(wh) {
            r[i] = px[0] as f32 * (1.0 / 255.0);
            g[i] = px[1] as f32 * (1.0 / 255.0);
            b[i] = px[2] as f32 * (1.0 / 255.0);
        }
        let ds = [ratio];
        let mk = |e: ort::Error| format!("input: {e}");
        let inputs = ort::inputs![
            "src" => TensorRef::from_array_view(([1usize, 3, h, w], &self.input[..])).map_err(mk)?,
            "downsample_ratio" => TensorRef::from_array_view(([1usize], &ds[..])).map_err(mk)?,
            "r1i" => TensorRef::from_array_view((self.shapes[0].clone(), &self.state[0][..])).map_err(mk)?,
            "r2i" => TensorRef::from_array_view((self.shapes[1].clone(), &self.state[1][..])).map_err(mk)?,
            "r3i" => TensorRef::from_array_view((self.shapes[2].clone(), &self.state[2][..])).map_err(mk)?,
            "r4i" => TensorRef::from_array_view((self.shapes[3].clone(), &self.state[3][..])).map_err(mk)?,
        ];
        let out = self
            .session
            .run_with_options(inputs, &self.options)
            .map_err(err("inference"))?;
        for k in 0..4 {
            let (shape, data) = out[format!("r{}o", k + 1).as_str()]
                .try_extract_tensor::<f32>()
                .map_err(err("state"))?;
            self.shapes[k] = shape.iter().map(|d| *d as usize).collect();
            self.state[k].clear();
            self.state[k].extend_from_slice(data);
        }
        let (shape, pha) = out["pha"]
            .try_extract_tensor::<f32>()
            .map_err(err("matte"))?;
        // a matte of another size would be drawn skewed over the picture: refuse it
        if pha.len() != wh {
            return Err(format!(
                "the matte has shape {shape:?} but the frame is {w}x{h}"
            ));
        }
        let pha = pha.to_vec();
        let (fshape, fgr) = out["fgr"]
            .try_extract_tensor::<f32>()
            .map_err(err("foreground"))?;
        if fgr.len() != 3 * wh {
            return Err(format!(
                "the foreground has shape {fshape:?} but the frame is {w}x{h}"
            ));
        }
        // Inside the person the foreground colour is the camera colour (measured: 0.3/255 apart), so only the edge
        // pixels are converted from the planar floats; everywhere else the camera pixel stays.
        let mut packed = rgba[..4 * wh].to_vec();
        pack_edge(&mut packed, &pha, fgr, wh);
        Ok(Matte { pha, fgr: packed })
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;
    use crate::models::{self, Model};
    use crate::single::SingleMatter;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// The networks share one GPU from several threads. Needs a GPU and the model files, so it only runs on request:
    /// `cargo test --release -p redcast-engine-windows -- --ignored --nocapture networks_run_side_by_side`
    #[test]
    #[ignore = "needs a GPU and the downloaded models"]
    fn networks_run_side_by_side() {
        let (w, h) = (1280usize, 720usize);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, (i % 239) as u8, 255])
            .collect();
        for others in [
            &[][..],
            &[Model::Depth][..],
            &[Model::BiRefNet][..],
            &[Model::BiRefNet, Model::Depth][..],
        ] {
            let stop = AtomicBool::new(false);
            std::thread::scope(|sc| {
                for m in others {
                    let (stop, rgba) = (&stop, &rgba);
                    sc.spawn(move || {
                        let mut net = SingleMatter::new(*m).unwrap();
                        let (t, mut n) = (Instant::now(), 0);
                        while !stop.load(Ordering::SeqCst) {
                            net.raw(rgba, w, h).unwrap();
                            n += 1;
                            if *m == Model::Depth {
                                std::thread::sleep(Duration::from_millis(250));
                            }
                        }
                        println!("   {m:?}: {n} runs in {:.1} s", t.elapsed().as_secs_f64());
                    });
                }
                let mut rvm = Matter::new(&models::path(Model::ResNet50), 0).unwrap();
                let (begin, mut ms) = (Instant::now(), Vec::new());
                while begin.elapsed() < Duration::from_secs(10) {
                    let t = Instant::now();
                    rvm.matte(&rgba, w, h, 0.375).unwrap();
                    ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    std::thread::sleep(Duration::from_millis(33).saturating_sub(t.elapsed()));
                }
                stop.store(true, Ordering::SeqCst);
                // the first seconds are loading and shader compilation
                let mut ms = ms.split_off(ms.len() / 3);
                ms.sort_by(f64::total_cmp);
                let at = |p: f64| ms[((ms.len() - 1) as f64 * p) as usize];
                println!(
                    "RVM with {others:?}: median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
                    at(0.5),
                    at(0.95),
                    at(1.0)
                );
            });
        }
    }
}
