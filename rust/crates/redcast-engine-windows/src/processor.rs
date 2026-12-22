//! The picture pipeline: newest camera frame -> (matte -> refine -> compose) -> mirror -> newest output frame.
//! It runs on its own thread, always on the newest frame (frames that arrive while it is busy are skipped, never
//! queued), and keeps nothing on disk.

use crate::assist::Assist;
use crate::bridge::Feed;
use crate::capture::FrameSource;
use crate::depth::{DepthMap, DepthWorker};
use crate::effects::{self, BlurKind, Effects, Mode};
use crate::gpu::GpuPost;
use crate::matting::{Ahead, Cut};
use crate::models::{self, Model};
use crate::room::Room;
use crate::single::{SingleMatter, SingleWorker};
use redcast_server::Frame;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One finished picture and the camera frame it was made from.
struct Output {
    picture: Arc<Frame>,
    source: Arc<Frame>,
    /// the picture was flipped left to right
    mirrored: bool,
}

#[derive(Default)]
struct Shared {
    effects: RwLock<Option<Effects>>,
    output: Mutex<Option<Output>>,
    frames: AtomicU64,
    /// milliseconds x 10 of the last frame's processing
    latency_x10: AtomicU64,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
}

impl Feed for Shared {
    fn count(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    fn latest(&self) -> Option<Arc<Frame>> {
        self.output
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|o| o.picture.clone())
    }
}

pub struct Processor {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Processor {
    pub fn start(capture: Arc<dyn FrameSource>, effects: Effects) -> Processor {
        let shared = Arc::new(Shared::default());
        *shared.effects.write().unwrap_or_else(|p| p.into_inner()) = Some(effects);
        let s2 = shared.clone();
        let thread = thread::Builder::new()
            .name("redcast-processor".into())
            .spawn(move || run(capture, s2))
            .expect("spawn processor");
        Processor {
            shared,
            thread: Some(thread),
        }
    }

    pub fn set_effects(&self, effects: Effects) {
        *self
            .shared
            .effects
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some(effects);
    }

    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.shared.latest()
    }

    /// The pictures, for the OBS bridge.
    pub fn feed(&self) -> Arc<dyn Feed> {
        self.shared.clone()
    }

    /// The camera frame behind [`Processor::latest`], flipped like it so that both can be laid over each other.
    pub fn latest_source(&self) -> Option<Frame> {
        let (source, mirrored) = {
            let g = self.shared.output.lock().unwrap_or_else(|p| p.into_inner());
            let o = g.as_ref()?;
            (o.source.clone(), o.mirrored)
        };
        let mut f = (*source).clone();
        if mirrored {
            effects::mirror(&mut f);
        }
        Some(f)
    }

    pub fn frames(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    pub fn latency_ms(&self) -> f64 {
        self.shared.latency_x10.load(Ordering::Relaxed) as f64 / 10.0
    }

    /// A problem the pipeline hit (for example DirectML failing to open); taken once.
    pub fn take_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }
}

impl Drop for Processor {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Diagnostic picture for `REDCAST_SHOW_MATTE=1` (`=band`: the real picture with the edge band tinted red): the raw matte of the network on the left half and the refined one
/// (what the compositing really uses) on the right half, as grey levels. Shown on screen only, never stored.
fn matte_picture(frame: &Frame, raw: &[f32], edge: &effects::Edge, band: bool) -> Frame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut refined = raw.to_vec();
    effects::remove_spikes(&mut refined, &frame.rgba, w, h);
    effects::refine_alpha(&mut refined, w, h, edge);
    if band {
        // the real picture with the edge band tinted: red where the person is partly transparent (0.02..0.98),
        // everything else untouched
        let mut rgba = frame.rgba.clone();
        for i in 0..w * h {
            let r = refined[i];
            let tint = if r > 0.02 && r < 0.98 {
                Some([255.0, 0.0, 0.0])
            } else {
                None
            };
            if let Some(t) = tint {
                for c in 0..3 {
                    rgba[i * 4 + c] = (rgba[i * 4 + c] as f32 * 0.35 + t[c] * 0.65) as u8;
                }
            }
        }
        return Frame {
            width: frame.width,
            height: frame.height,
            rgba,
        };
    }
    let mut rgba = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (src, sx) = if x < w / 2 {
                (raw, x * 2)
            } else {
                (&refined[..], (x - w / 2) * 2)
            };
            let v = (src[y * w + sx.min(w - 1)].clamp(0.0, 1.0) * 255.0) as u8;
            let o = (y * w + x) * 4;
            rgba[o] = v;
            rgba[o + 1] = v;
            rgba[o + 2] = v;
        }
    }
    Frame {
        width: frame.width,
        height: frame.height,
        rgba,
    }
}

/// Open the GPU post-processing on first use; if it cannot open, remember that and use the CPU.
fn ensure_gpu(gpu: &mut Option<GpuPost>, failed: &mut bool) {
    if gpu.is_none() && !*failed {
        match GpuPost::new() {
            Ok(g) => {
                eprintln!("[redcastd] post-processing on the GPU ({})", g.adapter);
                *gpu = Some(g);
            }
            Err(e) => {
                *failed = true;
                eprintln!("[redcastd] GPU post-processing unavailable, using the CPU: {e}");
            }
        }
    }
}

/// Run the GPU pass; on failure drop the GPU for good and report it.
fn on_gpu(
    gpu: &mut Option<GpuPost>,
    failed: &mut bool,
    frame: &Frame,
    alpha: Option<&[f32]>,
    fg: Option<&[u8]>,
    fx: &Effects,
    depth: Option<(&DepthMap, f32)>,
) -> Option<Frame> {
    match gpu
        .as_mut()
        .map(|g| g.process_with(frame, alpha, fg, fx, depth))
    {
        Some(Ok(o)) => Some(o), // refined, composed, mirrored and lens-corrected
        Some(Err(e)) => {
            *gpu = None;
            *failed = true;
            eprintln!("[redcastd] GPU post-processing failed, using the CPU: {e}");
            None
        }
        None => None,
    }
}

fn run(capture: Arc<dyn FrameSource>, sh: Arc<Shared>) {
    // RVM, one picture ahead of this thread
    let mut ahead: Option<Ahead> = None;
    // a model that failed is not retried until the stream restarts; another model is unaffected
    let mut failed: std::collections::HashSet<Model> = std::collections::HashSet::new();
    // the single-frame model that is running on its own thread, alone or as the help of RVM
    let mut single: Option<(Model, SingleWorker)> = None;
    // what the network of the shape filled in last time
    let mut assist = Assist::default();
    // what the room looks like behind the person's hands
    let (mut room, mut room_time) = (Room::default(), Instant::now());
    // the single-frame model that runs in step with the camera
    let mut fast_single: Option<(Model, SingleMatter)> = None;
    // distance of everything in the room, for the lens blur, and the distance of the person (the focus)
    let mut depth_worker: Option<DepthWorker> = None;
    let mut focus: Option<f32> = None;
    let mut gpu: Option<GpuPost> = None;
    let mut gpu_failed = false;
    let mut seen = 0u64;
    // REDCAST_PROFILE=1 prints the average time of each stage once a second
    let profile = std::env::var_os("REDCAST_PROFILE").is_some();
    let show_matte = std::env::var_os("REDCAST_SHOW_MATTE").is_some();
    let show_band = std::env::var("REDCAST_SHOW_MATTE").is_ok_and(|v| v == "band");
    let (mut acc, mut n_acc, mut since) = ([0.0f64; 3], 0u32, Instant::now());
    while !sh.stop.load(Ordering::SeqCst) {
        let fx = sh.effects.read().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(fx) = fx else {
            thread::sleep(Duration::from_millis(1));
            continue;
        };
        let video_matting = fx.needs_matte()
            && !fx.model.on_worker()
            && !fx.model.single_frame()
            && !failed.contains(&fx.model)
            && models::exists(fx.model);
        let mut cut: Option<Cut> = None;
        if video_matting {
            let worker = ahead.get_or_insert_with(|| Ahead::start(capture.clone()));
            match worker.next(fx.model, fx.ratio) {
                Some(Ok(c)) => cut = Some(c),
                Some(Err(e)) => {
                    failed.insert(fx.model);
                    *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                    continue;
                }
                None => continue,
            }
        } else if let Some(worker) = &ahead {
            worker.pause();
        }
        let n = capture.frames();
        let (frame, t0) = match &cut {
            Some(c) => (c.frame.clone(), c.started),
            None => {
                let Some(frame) = (n != seen).then(|| capture.latest()).flatten() else {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                };
                (frame, Instant::now())
            }
        };
        seen = n;
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut matte_ms = 0.0;
        let (mut out, mut finished_on_gpu) = if fx.needs_matte() {
            // The background effect is a promise: when the network cannot run, show nothing rather than the raw camera.
            if failed.contains(&fx.model) || !models::exists(fx.model) {
                // failed, or the model is still being fetched
                *sh.output.lock().unwrap_or_else(|p| p.into_inner()) = None;
                continue;
            }
            let (mut alpha, fgr): (Vec<f32>, Option<Vec<u8>>) = if fx.model.on_worker() {
                fast_single = None;
                if single.as_ref().is_none_or(|(m, _)| *m != fx.model) {
                    single = Some((fx.model, SingleWorker::start(fx.model)));
                }
                let (_, worker) = single.as_ref().expect("just set");
                worker.submit(frame.clone());
                if let Some(e) = worker.take_error() {
                    failed.insert(fx.model);
                    single = None;
                    *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                    continue;
                }
                match worker.latest(frame.width, frame.height) {
                    // composed with the newest matte that is ready: it trails the picture by one inference
                    Some(done) => {
                        matte_ms = worker.infer_ms();
                        let alpha = done.alpha.clone();
                        let fgr = effects::estimate_foreground(&frame.rgba, &alpha, w, h);
                        (alpha, Some(fgr))
                    }
                    None => {
                        // the first matte is not ready yet (the model is loading)
                        *sh.output.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        continue;
                    }
                }
            } else if fx.model.single_frame() {
                // a single-frame model fast enough to run in step with the camera (MODNet): no lag
                single = None;
                if fast_single.as_ref().is_none_or(|(m, _)| *m != fx.model) {
                    match SingleMatter::new(fx.model) {
                        Ok(m) => fast_single = Some((fx.model, m)),
                        Err(e) => {
                            failed.insert(fx.model);
                            *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                            continue;
                        }
                    }
                }
                let t_m = Instant::now();
                let (_, matter) = fast_single.as_mut().expect("just set");
                let matte = matter.matte(&frame.rgba, w, h);
                matte_ms = t_m.elapsed().as_secs_f64() * 1000.0;
                match matte {
                    Ok(alpha) => {
                        let fgr = effects::estimate_foreground(&frame.rgba, &alpha, w, h);
                        (alpha, Some(fgr))
                    }
                    Err(e) => {
                        failed.insert(fx.model);
                        fast_single = None;
                        *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                        continue;
                    }
                }
            } else {
                fast_single = None;
                let Some(Cut {
                    matte: mut m, ms, ..
                }) = cut
                else {
                    continue;
                };
                matte_ms = ms;
                // The second network is a help, not a condition: while it loads, or if it fails, the picture
                // goes on with the first one alone.
                match fx
                    .assist
                    .filter(|a| !failed.contains(a) && models::exists(*a))
                {
                    Some(helper) => {
                        if single.as_ref().is_none_or(|(s, _)| *s != helper) {
                            single = Some((helper, SingleWorker::assisting(helper)));
                            assist = Assist::default();
                        }
                        let (_, worker) = single.as_ref().expect("just set");
                        worker.submit(frame.clone());
                        if let Some(shape) = worker.latest(frame.width, frame.height) {
                            assist.fill(&frame.rgba, &mut m.pha, &mut m.fgr, w, h, &shape);
                        }
                        if let Some(e) = worker.take_error() {
                            failed.insert(helper);
                            single = None;
                            *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                        }
                    }
                    None => single = None,
                }
                let dt = room_time.elapsed().as_secs_f32();
                room_time = Instant::now();
                room.clean(&frame.rgba, &mut m.pha, &mut m.fgr, (w, h), &fx.edge, dt);
                (m.pha, Some(m.fgr))
            };
            if let (true, Some(fgr)) = (profile && n.is_multiple_of(30), fgr.as_ref()) {
                // how far the network's foreground colour is from the camera colour: inside the person and on the edge
                let (mut inner, mut ni, mut edge, mut ne) = (0u64, 0u64, 0u64, 0u64);
                for i in (0..w * h).step_by(7) {
                    let d: u64 = (0..3)
                        .map(|c| {
                            (fgr[i * 4 + c] as i32 - frame.rgba[i * 4 + c] as i32).unsigned_abs()
                                as u64
                        })
                        .sum();
                    if alpha[i] > 0.99 {
                        inner += d;
                        ni += 1;
                    } else if alpha[i] > 0.05 {
                        edge += d;
                        ne += 1;
                    }
                }
                eprintln!(
                    "[profile] foreground vs camera (mean |diff| per channel, 0..255): inside {:.2} ({} px), edge {:.2} ({} px)",
                    inner as f64 / (3 * ni.max(1)) as f64,
                    ni,
                    edge as f64 / (3 * ne.max(1)) as f64,
                    ne
                );
            }
            if show_matte {
                let out = matte_picture(&frame, &alpha, &fx.edge, show_band);
                sh.latency_x10.store(
                    (t0.elapsed().as_secs_f64() * 10_000.0) as u64,
                    Ordering::Relaxed,
                );
                *sh.output.lock().unwrap_or_else(|p| p.into_inner()) = Some(Output {
                    picture: Arc::new(out),
                    source: frame,
                    mirrored: false,
                });
                sh.frames.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            // the lens blur: the distance of everything in the room, refreshed a few times a second on its own thread
            let mut depth_arg: Option<(Arc<DepthMap>, f32)> = None;
            if fx.mode == Mode::Blur
                && fx.kind == BlurKind::Lens
                && models::exists(Model::Depth)
                && !failed.contains(&Model::Depth)
            {
                let worker = depth_worker.get_or_insert_with(DepthWorker::start);
                worker.submit(&frame, &alpha);
                if let Some(e) = worker.take_error() {
                    failed.insert(Model::Depth);
                    depth_worker = None;
                    *sh.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                } else if let Some(map) = worker.latest() {
                    if let Some(f) = map.focus {
                        focus = Some(focus.map_or(f, |p| 0.9 * p + 0.1 * f));
                    }
                    depth_arg = focus.map(|f| (map, f));
                }
            } else {
                depth_worker = None;
                focus = None;
            }
            ensure_gpu(&mut gpu, &mut gpu_failed);
            match on_gpu(
                &mut gpu,
                &mut gpu_failed,
                &frame,
                Some(&alpha),
                fgr.as_deref(),
                &fx,
                depth_arg.as_ref().map(|(m, f)| (&**m, *f)),
            ) {
                Some(o) => (o, true),
                None => {
                    effects::remove_spikes(&mut alpha, &frame.rgba, w, h);
                    effects::refine_alpha(&mut alpha, w, h, &fx.edge);
                    (
                        effects::compose_with(
                            &frame,
                            fgr.as_deref().unwrap_or(&frame.rgba),
                            &alpha,
                            &fx,
                        ),
                        false,
                    )
                }
            }
        } else if fx.needs_lens() {
            ensure_gpu(&mut gpu, &mut gpu_failed);
            match on_gpu(&mut gpu, &mut gpu_failed, &frame, None, None, &fx, None) {
                Some(o) => (o, true),
                None => (effects::lens(&frame, &fx.lens), false),
            }
        } else {
            ((*frame).clone(), false)
        };
        if !finished_on_gpu {
            // CPU path: the mirror and the lens after the background are not part of the reference compose
            if fx.mirror {
                effects::mirror(&mut out);
            }
            if fx.needs_matte() && fx.needs_lens() {
                out = effects::lens(&out, &fx.lens);
            }
            finished_on_gpu = true;
        }
        let _ = finished_on_gpu;
        let total = t0.elapsed().as_secs_f64() * 1000.0;
        if profile {
            acc[0] += matte_ms;
            acc[1] += total - matte_ms;
            acc[2] += total;
            n_acc += 1;
            if since.elapsed().as_secs() >= 1 {
                let n = n_acc.max(1) as f64;
                eprintln!("[profile] matte {:.1} ms | post-processing {:.1} ms | frame total {:.1} ms | {} frames/s", acc[0] / n, acc[1] / n, acc[2] / n, n_acc);
                (acc, n_acc, since) = ([0.0; 3], 0, Instant::now());
            }
        }
        sh.latency_x10
            .store((total * 10.0) as u64, Ordering::Relaxed);
        *sh.output.lock().unwrap_or_else(|p| p.into_inner()) = Some(Output {
            picture: Arc::new(out),
            source: frame,
            mirrored: fx.mirror,
        });
        sh.frames.fetch_add(1, Ordering::Relaxed);
    }
}
