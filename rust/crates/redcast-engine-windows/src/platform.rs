//! The Windows [`Platform`]: Media Foundation capture, ONNX Runtime + DirectML matting, DXGI for the GPU name,
//! settings on disk.

use crate::capture::{self, CameraInfo, Capture};
use crate::effects::{Effects, Image};
use crate::models::{self, Model};
use crate::processor::Processor;
use crate::settings;
use redcast_engine_core::Platform;
use redcast_proto::msg::{ApiError, ErrorCode, Event};
use redcast_proto::state::{Camera, CameraMode, EngineState, PrepEngine};
use redcast_server::{Frame, HelloInfo};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Modes offered when a camera could not be opened to ask (for example, another program holds it).
const FALLBACK_MODES: [(u32, u32); 3] = [(1920, 1080), (1280, 720), (640, 480)];

#[derive(Debug, Clone, PartialEq)]
enum Download {
    Idle,
    Running(f32),
    Done,
    Failed(String),
}

/// One entry per model of `Model::ALL`.
type Downloads = Arc<Mutex<[Download; 5]>>;

fn lock(d: &Downloads) -> std::sync::MutexGuard<'_, [Download; 5]> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct WinPlatform {
    cameras: Vec<CameraInfo>,
    capture: Option<Arc<Capture>>,
    processor: Option<Processor>,
    downloads: Downloads,
    /// the single-frame model chosen in /video/model (IS-Net, MODNet), fetched when first chosen
    selected: Option<Model>,
    /// the lens blur is chosen: the depth model is needed too
    depth_wanted: bool,
    reported_failure: bool,
    image: Option<(String, Arc<Image>)>,
    log: VecDeque<String>,
    last_tick: Instant,
    last_frames: u64,
    last_cpu: f64,
    gpu_name: String,
    vram_mb: i64,
}

fn adapter() -> (String, i64) {
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return (String::new(), 0);
        };
        let mut i = 0;
        while let Ok(a) = factory.EnumAdapters1(i) {
            i += 1;
            if let Ok(d) = a.GetDesc1() {
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let end = d
                    .Description
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(d.Description.len());
                return (
                    String::from_utf16_lossy(&d.Description[..end]),
                    (d.DedicatedVideoMemory / (1024 * 1024)) as i64,
                );
            }
        }
    }
    (String::new(), 0)
}

fn process_cpu_seconds() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0.0;
        }
        let t =
            |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
        t(k) + t(u)
    }
}

fn backgrounds_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("RedCast")
        .join("backgrounds")
}

fn load_image(path: &str) -> Result<Arc<Image>, String> {
    let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
    Ok(Arc::new(Image {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }))
}

impl WinPlatform {
    pub fn new() -> Self {
        let (gpu_name, vram_mb) = adapter();
        let mut p = Self {
            cameras: capture::list_cameras(),
            capture: None,
            processor: None,
            downloads: Arc::new(Mutex::new([
                Download::Idle,
                Download::Idle,
                Download::Idle,
                Download::Idle,
                Download::Idle,
            ])),
            selected: None,
            depth_wanted: false,
            reported_failure: false,
            image: None,
            log: VecDeque::new(),
            last_tick: Instant::now(),
            last_frames: 0,
            last_cpu: process_cpu_seconds(),
            gpu_name,
            vram_mb,
        };
        p.note(format!(
            "engine started, {} camera(s), gpu {}",
            p.cameras.len(),
            p.gpu_name
        ));
        // the RVM models are needed always; the others only once chosen
        for (i, m) in Model::ALL.iter().enumerate().take(2) {
            if models::ok(*m) {
                lock(&p.downloads)[i] = Download::Done;
            }
        }
        p.start_download();
        p
    }

    fn note(&mut self, line: String) {
        eprintln!("[redcastd] {line}");
        if self.log.len() >= 200 {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    /// Indexes (into `Model::ALL`) of the models that have to be on disk now: both RVM models, and the single-frame
    /// model when one is chosen.
    fn wanted(&self) -> Vec<usize> {
        let mut w = vec![0, 1];
        if let Some(m) = self.selected {
            w.extend(Model::ALL.iter().position(|x| *x == m));
        }
        if self.depth_wanted {
            w.extend(Model::ALL.iter().position(|x| *x == Model::Depth));
        }
        w
    }

    fn all_models_ready(&self) -> bool {
        let d = lock(&self.downloads);
        self.wanted().iter().all(|i| d[*i] == Download::Done)
    }

    /// `/video/background/blur_kind` changed (or was loaded): the lens blur needs the depth model.
    fn want_depth(&mut self, kind: &str) {
        self.depth_wanted = kind == "lens";
        self.start_download();
    }

    /// `/video/model` changed (or was loaded): remember it and fetch its file if it is missing.
    fn want(&mut self, model_id: &str) {
        self.selected = match model_id {
            "isnet" => Some(Model::IsNet),
            "modnet" => Some(Model::ModNet),
            _ => None,
        };
        self.start_download();
    }

    /// Fetch every wanted model that is missing (one thread, one after the other).
    fn start_download(&mut self) {
        let wanted = self.wanted();
        let todo: Vec<usize> = {
            let mut d = lock(&self.downloads);
            let todo: Vec<usize> = wanted
                .into_iter()
                .filter(|i| matches!(d[*i], Download::Idle | Download::Failed(_)))
                .collect();
            for i in &todo {
                d[*i] = Download::Running(0.0);
            }
            todo
        };
        if todo.is_empty() {
            return;
        }
        self.reported_failure = false;
        self.note("preparing the matting models".into());
        let shared = self.downloads.clone();
        std::thread::Builder::new()
            .name("redcast-model".into())
            .spawn(move || {
                for i in todo {
                    let set = |d: Download| lock(&shared)[i] = d;
                    // already on disk (fetched before): just check it
                    if models::ok(Model::ALL[i]) {
                        set(Download::Done);
                        continue;
                    }
                    match models::download(Model::ALL[i], |p| set(Download::Running(p))) {
                        Ok(()) => set(Download::Done),
                        Err(e) => set(Download::Failed(e)),
                    }
                }
            })
            .expect("spawn model download");
    }

    fn camera_entries(&self) -> Vec<Camera> {
        self.cameras
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (modes, health) = if c.modes.is_empty() {
                    (
                        FALLBACK_MODES
                            .iter()
                            .map(|(w, h)| CameraMode {
                                w: *w as i64,
                                h: *h as i64,
                                fps: vec![30],
                            })
                            .collect(),
                        "busy",
                    )
                } else {
                    (
                        c.modes
                            .iter()
                            .map(|m| CameraMode {
                                w: m.width as i64,
                                h: m.height as i64,
                                fps: m.fps.iter().map(|f| *f as i64).collect(),
                            })
                            .collect(),
                        "ok",
                    )
                };
                Camera {
                    id: format!("dev{i}"),
                    label: c.label.clone(),
                    kind: "usb".into(),
                    health: health.into(),
                    modes,
                }
            })
            .collect()
    }

    fn link_of(&self, id: &str) -> Option<String> {
        let i: usize = id.strip_prefix("dev")?.parse().ok()?;
        self.cameras.get(i).map(|c| c.link.clone())
    }

    fn effects(&mut self, state: &EngineState) -> Effects {
        let path = state.video.background.image.clone();
        let wants_image = state.video.background.mode == "replace" && !path.is_empty();
        if wants_image && self.image.as_ref().map(|(p, _)| p != &path).unwrap_or(true) {
            match load_image(&path) {
                Ok(img) => self.image = Some((path, img)),
                Err(e) => self.note(format!("background image: {e}")),
            }
        }
        Effects::from_state(state, self.image.as_ref().map(|(_, i)| i.clone()))
    }

    fn open(&mut self, state: &EngineState) -> Result<(), ApiError> {
        let link = self.link_of(&state.video.camera).ok_or_else(|| {
            ApiError::new(
                ErrorCode::CameraError,
                "the selected camera is not available",
            )
        })?;
        // release first: a camera opens once
        self.processor = None;
        self.capture = None;
        let capture = Arc::new(Capture::start(
            &link,
            state.video.width as u32,
            state.video.height as u32,
            state.video.fps as u32,
        ));
        let fx = self.effects(state);
        self.processor = Some(Processor::start(capture.clone(), fx));
        self.capture = Some(capture);
        self.last_frames = 0;
        Ok(())
    }
}

impl Platform for WinPlatform {
    fn info(&self) -> HelloInfo {
        HelloInfo {
            engine: "redcast-engine-windows".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            features: ["preview", "background", "lens", "gpu_post"]
                .map(String::from)
                .to_vec(),
            platform: "windows".into(),
        }
    }

    fn initial_state(&mut self) -> EngineState {
        let mut st = EngineState::config_defaults();
        st.engine.name = "redcast-engine-windows".into();
        st.engine.version = env!("CARGO_PKG_VERSION").into();
        st.engine.platform = "windows".into();
        st.engine.gpu.name = self.gpu_name.clone();
        st.engine.gpu.backend = "directml".into();
        st.engine.gpu.precision = "fp32".into();
        st.engine.gpu.vram_mb = self.vram_mb;
        st.engine.features = self.info().features;
        st.engine.modes = ["ultra", "quality", "balanced", "fast", "auto"]
            .iter()
            .map(|k| redcast_proto::state::ModeInfo {
                key: (*k).into(),
                available: true,
                reason: String::new(),
            })
            .collect();
        st.stream.engine_provider = "DmlExecutionProvider".into();
        st.stream.vcam.live = false;
        st.cameras = self.camera_entries();
        settings::load_into(&mut st);
        if st.video.model == "birefnet" {
            // saved by an earlier build: this engine no longer offers it
            st.video.model = "rvm".into();
        }
        self.want(&st.video.model.clone());
        self.want_depth(&st.video.background.blur_kind.clone());
        // DirectML compiles nothing ahead of time; the only thing to prepare is the model files
        let done = self.all_models_ready();
        st.engine.ready = done;
        st.prepare.needed = !done;
        st.prepare.progress = if done { 1.0 } else { 0.0 };
        if !done {
            let d = lock(&self.downloads).clone();
            st.prepare.engines = self
                .wanted()
                .into_iter()
                .map(|i| PrepEngine {
                    id: Model::ALL[i].id().into(),
                    label: Model::ALL[i].label().into(),
                    state: if d[i] == Download::Done {
                        "done"
                    } else {
                        "waiting"
                    }
                    .into(),
                })
                .collect();
        }
        // the camera and its mode come from the hardware found now
        if let Some(c) = st.cameras.first() {
            st.video.camera = c.id.clone();
            let best = c
                .modes
                .iter()
                .find(|m| m.w == 1280 && m.h == 720)
                .or(c.modes.first());
            if let Some(m) = best {
                st.video.width = m.w;
                st.video.height = m.h;
                st.stream.width = m.w;
                st.stream.height = m.h;
                st.video.fps = if m.fps.contains(&30) {
                    30
                } else {
                    *m.fps.last().unwrap_or(&30)
                };
            }
        }
        st
    }

    fn apply(&mut self, state: &EngineState, changed: &[String]) -> Result<(), ApiError> {
        if state.video.model == "birefnet" {
            return Err(ApiError::invalid_value(
                "BiRefNet is not offered by this engine: it takes about 3.5 s per matte on this GPU",
            ));
        }
        settings::save(state);
        if changed.iter().any(|p| p == "/video/model") {
            self.want(&state.video.model);
        }
        if changed.iter().any(|p| p == "/video/background/blur_kind") {
            self.want_depth(&state.video.background.blur_kind);
        }
        let restart = changed.iter().any(|p| {
            matches!(
                p.as_str(),
                "/video/camera" | "/video/width" | "/video/height" | "/video/fps"
            )
        });
        if restart && self.capture.is_some() {
            return self.open(state);
        }
        if self.processor.is_some() {
            let fx = self.effects(state);
            if let Some(p) = &self.processor {
                p.set_effects(fx);
            }
        }
        Ok(())
    }

    fn start_stream(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        self.open(state)?;
        state.stream.running = true;
        // no virtual camera driver yet: be honest about it
        state.stream.vcam.live = false;
        self.note(format!("stream started on {}", state.video.camera));
        Ok(())
    }

    fn stop_stream(&mut self, state: &mut EngineState) {
        self.processor = None;
        self.capture = None;
        state.stream.running = false;
        state.stream.vcam.live = false;
        state.stream.fps = 0.0;
        state.stream.latency_ms = 0.0;
        self.note("stream stopped".into());
    }

    fn refresh_cameras(&mut self, state: &mut EngineState) {
        self.cameras = capture::list_cameras();
        state.cameras = self.camera_entries();
        if !state.cameras.iter().any(|c| c.id == state.video.camera) {
            if let Some(c) = state.cameras.first() {
                state.video.camera = c.id.clone();
            }
        }
    }

    fn prepare(
        &mut self,
        state: &mut EngineState,
        _only: Option<&[String]>,
    ) -> Result<bool, ApiError> {
        let was_running = lock(&self.downloads)
            .iter()
            .any(|d| matches!(d, Download::Running(_)));
        self.start_download();
        for e in state
            .prepare
            .engines
            .iter_mut()
            .filter(|e| e.state == "failed")
        {
            e.state = "running".into();
        }
        Ok(!was_running)
    }

    fn cache_background(&mut self, path: &str) -> Result<String, ApiError> {
        let src = PathBuf::from(path);
        if !src.is_file() {
            return Err(ApiError::invalid_value(
                "the background image file was not found",
            ));
        }
        load_image(path)
            .map_err(|_| ApiError::invalid_value("the background image could not be read"))?;
        let dir = backgrounds_dir();
        std::fs::create_dir_all(&dir).map_err(|_| {
            ApiError::new(ErrorCode::Internal, "cannot create the backgrounds folder")
        })?;
        let dest = dir.join(src.file_name().unwrap_or_default());
        if src != dest {
            std::fs::copy(&src, &dest).map_err(|_| {
                ApiError::new(ErrorCode::Internal, "cannot copy the background image")
            })?;
        }
        Ok(dest.to_string_lossy().into_owned())
    }

    fn logs(&self, lines: usize) -> Vec<String> {
        let skip = self.log.len().saturating_sub(lines);
        self.log.iter().skip(skip).cloned().collect()
    }

    fn tick(&mut self, state: &mut EngineState) -> Vec<Event> {
        let mut events = Vec::new();
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64().max(1e-3);
        self.last_tick = now;
        let cpu = process_cpu_seconds();
        state.stats.cpu_pct = (((cpu - self.last_cpu) / dt) * 1000.0).round() / 10.0;
        self.last_cpu = cpu;

        // model downloads -> prepare / ready
        let wanted = self.wanted();
        let dl: Vec<Download> = {
            let d = lock(&self.downloads);
            wanted.iter().map(|i| d[*i].clone()).collect()
        };
        if dl.iter().any(|d| *d != Download::Done) {
            state.prepare.needed = true;
            state.engine.ready = false;
            let ids: Vec<&str> = wanted.iter().map(|i| Model::ALL[*i].id()).collect();
            if state
                .prepare
                .engines
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>()
                != ids
            {
                state.prepare.engines = wanted
                    .iter()
                    .map(|i| PrepEngine {
                        id: Model::ALL[*i].id().into(),
                        label: Model::ALL[*i].label().into(),
                        state: "waiting".into(),
                    })
                    .collect();
            }
            let mut sum = 0.0;
            for (e, d) in state.prepare.engines.iter_mut().zip(&dl) {
                let (s, p) = match d {
                    Download::Idle => ("waiting", 0.0),
                    Download::Running(p) => ("running", *p),
                    Download::Done => ("done", 1.0),
                    Download::Failed(_) => ("failed", 0.0),
                };
                e.state = s.into();
                sum += p;
            }
            state.prepare.progress = (((sum / dl.len() as f32) * 100.0).round() / 100.0) as f64;
            if let (Some(Download::Failed(msg)), false) = (
                dl.iter().find(|d| matches!(d, Download::Failed(_))),
                self.reported_failure,
            ) {
                self.reported_failure = true;
                self.note(format!("model download failed: {msg}"));
                events.push(Event::new(
                    "toast",
                    json!({"level": "error", "key": "model.download_failed", "args": {}}),
                ));
            }
        } else if !state.engine.ready {
            state.prepare.needed = false;
            state.prepare.progress = 1.0;
            for e in &mut state.prepare.engines {
                e.state = "done".into();
            }
            state.engine.ready = true;
            self.note("matting models ready".into());
        }

        if let Some(proc) = &self.processor {
            let frames = proc.frames();
            state.stream.fps =
                (((frames.saturating_sub(self.last_frames)) as f64 / dt) * 10.0).round() / 10.0;
            self.last_frames = frames;
            state.stream.latency_ms = (proc.latency_ms() * 10.0).round() / 10.0;
            if let Some(e) = proc.take_error() {
                self.note(format!("processing error: {e}"));
                events.push(Event::new(
                    "toast",
                    json!({"level": "error", "key": "matting.failed", "args": {}}),
                ));
            }
        }
        if let Some(cap) = &self.capture {
            if let Some(err) = cap.error() {
                // the camera stopped: report it and fall back to idle
                self.note(format!("capture ended: {err}"));
                events.push(Event::new(
                    "toast",
                    json!({"level": "error", "key": "camera.failed", "args": {}}),
                ));
                if let Some(c) = state
                    .cameras
                    .iter_mut()
                    .find(|c| c.id == state.video.camera)
                {
                    c.health = "error".into();
                }
                self.processor = None;
                self.capture = None;
                state.stream.running = false;
                state.stream.fps = 0.0;
            }
        }
        events
    }

    fn frame(&mut self, _state: &EngineState, _max_width: u32, _t: f32) -> Option<Frame> {
        let f = self.processor.as_ref()?.latest()?;
        Some((*f).clone())
    }
}
