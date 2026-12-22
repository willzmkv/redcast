//! RobustVideoMatting through ONNX Runtime + DirectML. One `Matter` keeps the recurrent state of the network, so it
//! belongs to one picture stream; a change of size or ratio resets it. The network runs in half precision (fp16): the
//! same matte in less than two thirds of the time on a Radeon RX 7700 XT (D28).

use crate::capture::FrameSource;
use crate::models::{self, Model};
use half::f16;
use half::slice::HalfFloatSliceExt;
use ort::ep;
use ort::session::{OutputSelector, RunOptions, Session};
use ort::value::TensorRef;
use redcast_server::Frame;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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
    state: Vec<Vec<f16>>,
    shapes: Vec<Vec<usize>>,
    size: (usize, usize),
    ratio: f32,
    input: Vec<f16>,
    /// the exponent the picture is brightened with for the network (1 = as it is)
    lift: f32,
}

pub(crate) fn err<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Write the foreground colour (planar half floats `fgr`, 0..1) into `packed` (RGBA8) for the pixels whose matte is below
/// [`EDGE_BELOW`]. Split over a few threads: on one it costs several milliseconds a frame.
fn pack_edge(packed: &mut [u8], pha: &[f32], fgr: &[f16], wh: usize, power: f32) {
    const PARTS: usize = 4;
    let per = wh.div_ceil(PARTS);
    // from the brightness the network saw to that of the camera
    // (one entry per half float from 0 to 1: their bit patterns are in order)
    let table: Vec<u8> = (0..=f16::ONE.to_bits())
        .map(|b| (f16::from_bits(b).to_f32().powf(power) * 255.0 + 0.5) as u8)
        .collect();
    let table = &table;
    let to8 = move |v: f16| match v.to_bits() {
        b if b & 0x8000 != 0 => 0, // below zero
        b => table[(b as usize).min(table.len() - 1)],
    };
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

/// The median brightness (0..255) of the person, `None` when there is hardly anybody.
fn person_light(rgba: &[u8], pha: &[f32]) -> Option<f32> {
    let mut counts = [0u32; 256];
    let mut n = 0;
    for (px, a) in rgba.as_chunks::<4>().0.iter().zip(pha).step_by(37) {
        if *a > 0.9 {
            let luma = (px[0] as u32 * 54 + px[1] as u32 * 183 + px[2] as u32 * 19) >> 8;
            counts[luma as usize] += 1;
            n += 1;
        }
    }
    if n < 300 {
        return None;
    }
    let mut below = 0;
    counts
        .iter()
        .position(|c| {
            below += c;
            below * 2 >= n
        })
        .map(|v| v as f32)
}

/// How much a person of this brightness is brightened for the network: not at all from 70 on, most at 15 and darker.
fn lift_for(light: f32) -> f32 {
    0.55 + 0.45 * ((light - 15.0) / 55.0).clamp(0.0, 1.0)
}

/// What [`Ahead`] made of one camera picture.
pub struct Cut {
    pub frame: Arc<Frame>,
    pub matte: Matte,
    /// when the network got the picture, and how long it took
    pub started: Instant,
    pub ms: f64,
}

/// The model and the working size it is to run at; `None` = pause.
type Wish = Option<(Model, f32)>;

#[derive(Default)]
struct AheadShared {
    wish: Mutex<Wish>,
    done: Mutex<Option<(Model, Result<Cut, String>)>>,
    ready: Condvar,
    stop: AtomicBool,
}

/// RVM on its own thread, always on the newest camera picture: it is already busy with the next one while this one is
/// cleaned and composed. A matte always comes with its own picture, so nothing trails.
pub struct Ahead {
    shared: Arc<AheadShared>,
    thread: Option<JoinHandle<()>>,
}

impl Ahead {
    pub fn start(capture: Arc<dyn FrameSource>) -> Ahead {
        let shared = Arc::new(AheadShared::default());
        let s = shared.clone();
        let thread = thread::Builder::new()
            .name("redcast-matte".into())
            .spawn(move || {
                // DirectML prepares a network for the first size it sees: at another working size the same session is
                // almost twice as slow (Ultra 50 ms instead of 29), so a change opens the network again
                let mut net: Option<((Model, u32, usize, usize), Matter)> = None;
                let mut seen = 0u64;
                while !s.stop.load(Ordering::SeqCst) {
                    let wish = *lock(&s.wish);
                    let n = capture.frames();
                    let (Some((model, ratio)), true) = (wish, n != seen) else {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    let Some(frame) = capture.latest() else {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    seen = n;
                    let (w, h) = (frame.width as usize, frame.height as usize);
                    let kind = (model, ratio.to_bits(), w, h);
                    if net.as_ref().is_none_or(|(k, _)| *k != kind) {
                        net = None; // free the memory of the old one first
                        match Matter::new(&models::path(model), 0) {
                            Ok(m) => net = Some((kind, m)),
                            Err(e) => {
                                *lock(&s.wish) = None;
                                *lock(&s.done) = Some((model, Err(e)));
                                s.ready.notify_one();
                                continue;
                            }
                        }
                    }
                    let (_, matter) = net.as_mut().expect("just set");
                    let started = Instant::now();
                    let result = matter.matte(&frame.rgba, w, h, ratio).map(|matte| Cut {
                        frame,
                        matte,
                        started,
                        ms: started.elapsed().as_secs_f64() * 1000.0,
                    });
                    if result.is_err() {
                        *lock(&s.wish) = None; // not again until it is asked for again
                    }
                    *lock(&s.done) = Some((model, result));
                    s.ready.notify_one();
                }
            })
            .expect("spawn matting");
        Ahead {
            shared,
            thread: Some(thread),
        }
    }

    /// The next finished picture of this model, waiting a moment for it.
    pub fn next(&self, model: Model, ratio: f32) -> Option<Result<Cut, String>> {
        *lock(&self.shared.wish) = Some((model, ratio));
        let mut done = lock(&self.shared.done);
        if done.is_none() {
            done = self
                .shared
                .ready
                .wait_timeout(done, Duration::from_millis(20))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        // thrown away: one made with another model, or left over from before a pause
        let fresh = |r: &Result<Cut, String>| {
            r.as_ref()
                .map_or(true, |c| c.started.elapsed() < Duration::from_secs(1))
        };
        done.take()
            .filter(|(m, r)| *m == model && fresh(r))
            .map(|(_, r)| r)
    }

    pub fn pause(&self) {
        *lock(&self.shared.wish) = None;
        *lock(&self.shared.done) = None;
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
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
            state: vec![vec![f16::ZERO]; 4],
            shapes: vec![vec![1, 1, 1, 1]; 4],
            size: (0, 0),
            ratio: 0.0,
            input: Vec::new(),
            lift: 1.0,
        })
    }

    fn reset(&mut self) {
        self.state = vec![vec![f16::ZERO]; 4];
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
        self.input.resize(3 * wh, f16::ZERO);
        // a dark person against the light gets a brighter copy: the network loses a black arm in front of a black desk
        let lift = self.lift;
        let light: [f16; 256] =
            std::array::from_fn(|v| f16::from_f32((v as f32 / 255.0).powf(lift)));
        let (r, rest) = self.input.split_at_mut(wh);
        let (g, b) = rest.split_at_mut(wh);
        let px = &rgba.as_chunks::<4>().0[..wh];
        // one thread per colour: on one thread this costs milliseconds of every frame
        thread::scope(|sc| {
            for (c, plane) in [r, g, b].into_iter().enumerate() {
                let light = &light;
                sc.spawn(move || {
                    for (v, p) in plane.iter_mut().zip(px) {
                        *v = light[p[c] as usize];
                    }
                });
            }
        });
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
                .try_extract_tensor::<f16>()
                .map_err(err("state"))?;
            self.shapes[k] = shape.iter().map(|d| *d as usize).collect();
            self.state[k].clear();
            self.state[k].extend_from_slice(data);
        }
        let (shape, pha) = out["pha"]
            .try_extract_tensor::<f16>()
            .map_err(err("matte"))?;
        // a matte of another size would be drawn skewed over the picture: refuse it
        if pha.len() != wh {
            return Err(format!(
                "the matte has shape {shape:?} but the frame is {w}x{h}"
            ));
        }
        let pha = pha.to_f32_vec();
        let (fshape, fgr) = out["fgr"]
            .try_extract_tensor::<f16>()
            .map_err(err("foreground"))?;
        if fgr.len() != 3 * wh {
            return Err(format!(
                "the foreground has shape {fshape:?} but the frame is {w}x{h}"
            ));
        }
        // Inside the person the foreground colour is the camera colour (measured: 0.3/255 apart), so only the edge
        // pixels are converted from the planar half floats; everywhere else the camera pixel stays.
        let mut packed = rgba[..4 * wh].to_vec();
        pack_edge(&mut packed, &pha, fgr, wh, 1.0 / lift);
        // follow the light slowly, so that the matte does not jump
        self.lift = match person_light(rgba, &pha) {
            Some(light) => {
                let next = lift + 0.15 * (lift_for(light) - lift);
                if next > 0.995 {
                    1.0
                } else {
                    next
                }
            }
            None => lift,
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_colour_survives_half_floats() {
        let v = [0.0f32, 0.5, 1.0, -0.2, 1.7, 100.0 / 255.0];
        let fgr: Vec<f16> = v.iter().map(|x| f16::from_f32(*x)).collect();
        let mut packed = vec![9u8; 8];
        pack_edge(&mut packed, &[0.5, 0.5], &fgr, 2, 1.0);
        assert_eq!(packed, [0, 255, 255, 255, 128, 0, 100, 255]);
        // solid person: the camera colour stays
        let mut packed = vec![9u8; 8];
        pack_edge(&mut packed, &[1.0, 1.0], &fgr, 2, 1.0);
        assert_eq!(packed, [9u8; 8]);
    }

    #[test]
    fn only_a_dark_person_is_brightened_for_the_network() {
        assert_eq!(lift_for(120.0), 1.0);
        assert_eq!(lift_for(70.0), 1.0);
        assert!((lift_for(5.0) - 0.55).abs() < 1e-6);
        // a white room does not hide that the person is dark
        let n = 640 * 360;
        let (mut rgba, mut pha) = (vec![250u8; n * 4], vec![0.0f32; n]);
        for i in 0..n / 4 {
            rgba[i * 4..i * 4 + 3].fill(20);
            pha[i] = 1.0;
        }
        let light = person_light(&rgba, &pha).expect("a person");
        assert!((light - 20.0).abs() < 1.5, "{light}");
        assert!(person_light(&rgba, &vec![0.0; n]).is_none());
    }
}
