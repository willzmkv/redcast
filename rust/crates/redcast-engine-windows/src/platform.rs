//! The Windows [`Platform`]: Media Foundation capture, ONNX Runtime + DirectML matting, DXGI for the GPU name,
//! settings on disk.

use crate::bridge::{self, Bridge};
use crate::capture::{self, CameraInfo, Capture, FrameSource};
use crate::effects::{Effects, Image};
use crate::models::{self, Model};
use crate::netcam::{self, NetCapture};
use crate::processor::Processor;
use crate::secrets::{self, NetCam};
use crate::settings;
use crate::shutter::{RateWatch, Shutter};
use redcast_engine_core::Platform;
use redcast_proto::msg::{ApiError, ErrorCode, Event, Secret};
use redcast_proto::state::{Camera, CameraMode, EngineState, PrepEngine};
use redcast_server::{Frame, HelloInfo};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
type Downloads = Arc<Mutex<[Download; Model::ALL.len()]>>;

fn lock(d: &Downloads) -> std::sync::MutexGuard<'_, [Download; Model::ALL.len()]> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct WinPlatform {
    cameras: Vec<CameraInfo>,
    capture: Option<Arc<dyn FrameSource>>,
    /// phone and network cameras the user added
    net: Vec<NetCam>,
    processor: Option<Processor>,
    /// where OBS reads the picture; `None` when it could not be opened
    bridge: Option<Bridge>,
    /// the picture goes out to other programs, not only to the preview
    publishing: bool,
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
    /// after the fast shutter was picked: when, and how bright the picture was before
    darkened: Option<(Instant, f64)>,
    /// whether the camera keeps the rate it was asked for, and its pictures at the last look
    rate: RateWatch,
    last_delivered: u64,
    last_cpu: f64,
    gpu_name: String,
    vram_mb: i64,
}

fn rtsp_unsupported() -> ApiError {
    ApiError::new(
        ErrorCode::Unsupported,
        "RTSP cameras are not supported yet: use the http:// address your phone app shows (it ends in /video or /videofeed)",
    )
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
            net: secrets::load(),
            processor: None,
            bridge: None,
            publishing: false,
            downloads: Arc::new(Mutex::new(Model::ALL.map(|_| Download::Idle))),
            selected: None,
            depth_wanted: false,
            reported_failure: false,
            image: None,
            log: VecDeque::new(),
            last_tick: Instant::now(),
            last_frames: 0,
            darkened: None,
            rate: RateWatch::new(),
            last_delivered: 0,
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

    /// Open the local address OBS can read (see `bridge.rs`).
    pub fn with_bridge(mut self, port: u16) -> Self {
        match Bridge::start(port, bridge::saved_token()) {
            Ok(b) => {
                if port != 0 && b.port() != port {
                    self.note(format!(
                        "port {port} is taken: the OBS address uses {} this time",
                        b.port()
                    ));
                }
                self.bridge = Some(b);
            }
            Err(e) => self.note(format!("the OBS bridge could not open: {e}")),
        }
        self
    }

    /// Tell the bridge what to send: the running pipeline while publishing, otherwise nothing.
    fn update_bridge(&self) {
        if let Some(b) = &self.bridge {
            let feed = self.processor.as_ref().filter(|_| self.publishing);
            b.publish(feed.map(|p| p.feed()));
        }
    }

    /// Release the camera and stop everything that depends on it.
    fn close(&mut self, state: &mut EngineState) {
        self.publishing = false;
        self.processor = None;
        self.capture = None;
        self.update_bridge();
        state.stream.capturing = false;
        state.stream.running = false;
        state.stream.vcam.live = false;
        state.stream.fps = 0.0;
        state.stream.latency_ms = 0.0;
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
            "birefnet" => Some(Model::BiRefNet),
            "longpipe" => Some(Model::Longpipe),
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
        let network: Vec<Camera> = self
            .net
            .iter()
            .map(|n| Camera {
                id: n.id.clone(),
                label: n.name.clone(),
                kind: "network".into(),
                health: "ok".into(),
                // the picture size is whatever the phone sends; one entry keeps the size menu usable
                modes: vec![CameraMode {
                    w: 1280,
                    h: 720,
                    fps: vec![30],
                }],
            })
            .collect();
        let mut all: Vec<Camera> = self
            .cameras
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
            .collect();
        all.extend(network);
        all
    }

    fn link_of(&self, id: &str) -> Option<String> {
        let i: usize = id.strip_prefix("dev")?.parse().ok()?;
        self.cameras.get(i).map(|c| c.link.clone())
    }

    /// The address of a phone or network camera, by id.
    fn net_url(&self, id: &str) -> Option<String> {
        self.net.iter().find(|n| n.id == id).map(|n| n.url.clone())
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
        let unavailable = || {
            ApiError::new(
                ErrorCode::CameraError,
                "the selected camera is not available",
            )
        };
        // release first: a camera opens once
        self.processor = None;
        self.capture = None;
        self.update_bridge();
        let capture: Arc<dyn FrameSource> = if state.video.camera.starts_with("net") {
            let url = self.net_url(&state.video.camera).ok_or_else(unavailable)?;
            Arc::new(NetCapture::start(&url))
        } else {
            let link = self.link_of(&state.video.camera).ok_or_else(unavailable)?;
            Arc::new(Capture::start(
                &link,
                state.video.width as u32,
                state.video.height as u32,
                state.video.fps as u32,
            ))
        };
        capture.set_shutter(Shutter::from_setting(&state.video.shutter));
        let fx = self.effects(state);
        self.processor = Some(Processor::start(capture.clone(), fx));
        self.capture = Some(capture);
        self.last_frames = 0;
        self.rate = RateWatch::new();
        self.last_delivered = 0;
        self.update_bridge();
        Ok(())
    }
}

impl Platform for WinPlatform {
    fn info(&self) -> HelloInfo {
        HelloInfo {
            engine: "redcast-engine-windows".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            features: [
                "preview",
                "background",
                "lens",
                "gpu_post",
                "compare",
                "capture",
            ]
            .into_iter()
            .chain(self.bridge.as_ref().map(|_| "obs_bridge"))
            .map(String::from)
            .collect(),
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
        st.engine.gpu.precision = Model::ResNet50.precision().into();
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
        st.stream.bridge.url = self.bridge.as_ref().map(Bridge::url).unwrap_or_default();
        st.cameras = self.camera_entries();
        // a camera that is asked for 30 pictures a second should give them, also in a dim room (D25)
        st.video.shutter = "steady".into();
        settings::load_into(&mut st);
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
        if let Some(c) = &self.capture {
            if changed.iter().any(|p| p == "/video/shutter") {
                self.darkened = match state.video.shutter.as_str() {
                    "fast" => c.latest().map(|f| (Instant::now(), brightness(&f.rgba))),
                    _ => None,
                };
                self.rate = RateWatch::new();
            }
            c.set_shutter(Shutter::from_setting(&state.video.shutter));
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
        if self.processor.is_none() {
            self.start_capture(state)?;
        }
        self.publishing = true;
        self.update_bridge();
        state.stream.running = true;
        // no virtual camera driver yet: be honest about it
        state.stream.vcam.live = false;
        self.note("publishing started".into());
        Ok(())
    }

    fn start_capture(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        self.open(state)?;
        state.stream.capturing = true;
        self.note(format!("camera {} opened", state.video.camera));
        Ok(())
    }

    fn stop_publishing(&mut self, state: &mut EngineState) {
        self.publishing = false;
        self.update_bridge();
        state.stream.running = false;
        state.stream.vcam.live = false;
        self.note("publishing stopped, the preview keeps running".into());
    }

    fn stop_stream(&mut self, state: &mut EngineState) {
        self.close(state);
        self.note("camera closed".into());
    }

    fn probe_camera(&mut self, url: &Secret) -> Result<(bool, String), ApiError> {
        if url.0.trim().to_ascii_lowercase().starts_with("rtsp") {
            return Err(rtsp_unsupported());
        }
        Ok(match netcam::probe(url.0.trim(), 8) {
            Ok((w, h)) => (true, format!("picture {w}x{h}")),
            Err(e) => (false, e),
        })
    }

    fn add_camera(
        &mut self,
        state: &mut EngineState,
        name: &str,
        url: &Secret,
    ) -> Result<(String, String), ApiError> {
        let url = url.0.trim();
        if url.to_ascii_lowercase().starts_with("rtsp") {
            return Err(rtsp_unsupported());
        }
        let n = self
            .net
            .iter()
            .filter_map(|c| c.id.strip_prefix("net")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("net{n}");
        let name = if name.is_empty() {
            "Phone camera"
        } else {
            name
        };
        self.net.push(NetCam {
            id: id.clone(),
            name: name.to_string(),
            url: url.to_string(),
        });
        if let Err(e) = secrets::save(&self.net) {
            self.net.pop();
            return Err(ApiError::new(
                ErrorCode::Internal,
                format!("cannot save the camera: {e}"),
            ));
        }
        state.cameras = self.camera_entries();
        self.note(format!("network camera added: {name}"));
        Ok((id, name.to_string()))
    }

    fn remove_camera(&mut self, state: &mut EngineState, id: &str) -> Result<(), ApiError> {
        self.net.retain(|c| c.id != id);
        let _ = secrets::save(&self.net);
        if state.video.camera == id {
            self.close(state);
        }
        state.cameras = self.camera_entries();
        if !state.cameras.iter().any(|c| c.id == state.video.camera) {
            if let Some(c) = state.cameras.first() {
                state.video.camera = c.id.clone();
            }
        }
        Ok(())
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
        let precision = self.selected.unwrap_or(Model::ResNet50).precision();
        if state.engine.gpu.precision != precision {
            state.engine.gpu.precision = precision.into();
        }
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

        if let (Some((since, before)), Some(c)) = (self.darkened, &self.capture) {
            if since.elapsed() > Duration::from_millis(1500) {
                self.darkened = None;
                if c.latest()
                    .is_some_and(|f| too_dark(before, brightness(&f.rgba)))
                {
                    events.push(Event::new(
                        "toast",
                        json!({"level": "warn", "key": "shutter.dark", "args": {}}),
                    ));
                }
            }
        }

        if let Some(c) = &self.capture {
            let delivered = c.frames();
            let new = delivered.saturating_sub(self.last_delivered);
            self.last_delivered = delivered;
            // said only where Steady really helps: the camera is on automatic and can be told to keep its rate
            if state.video.shutter == "auto" && c.can_hold_rate() {
                if let Some(fps) = self.rate.look(dt, new, state.video.fps as f64) {
                    let asked = state.video.fps;
                    self.note(format!("the camera gives {fps} of {asked} pictures/s"));
                    events.push(Event::new(
                        "toast",
                        json!({"level": "warn", "key": "camera.slow", "args": {"fps": fps, "of": asked}}),
                    ));
                }
            }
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
                self.close(state);
            }
        }
        if let Some(b) = &self.bridge {
            state.stream.bridge.clients = b.clients() as i64;
        }
        events
    }

    fn frame(&mut self, _state: &EngineState, _max_width: u32, _t: f32) -> Option<Frame> {
        let f = self.processor.as_ref()?.latest()?;
        Some((*f).clone())
    }

    fn raw_frame(&mut self, _state: &EngineState, _max_width: u32, _t: f32) -> Option<Frame> {
        self.processor.as_ref()?.latest_source()
    }
}

/// The mean green level (0..255) of a picture.
fn brightness(rgba: &[u8]) -> f64 {
    let (mut sum, mut n) = (0u64, 0u64);
    for px in rgba.as_chunks::<4>().0.iter().step_by(31) {
        sum += px[1] as u64;
        n += 1;
    }
    sum as f64 / n.max(1) as f64
}

/// Whether a shorter exposure took too much light: a quarter less, and not bright any more.
fn too_dark(before: f64, now: f64) -> bool {
    now < 0.75 * before && now < 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_shutter_warns_only_when_the_light_is_missing() {
        assert!(too_dark(104.0, 66.0)); // C922 against a window
        assert!(!too_dark(104.0, 95.0));
        assert!(!too_dark(200.0, 140.0)); // plenty of light left
        assert_eq!(brightness(&[0, 50, 0, 255].repeat(1000)), 50.0);
    }
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    /// A fake phone: a motion JPEG stream (a synthetic picture, no camera) on a free local port.
    fn fake_phone() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = listener.accept() {
                std::thread::spawn(move || {
                    let mut req = [0u8; 1024];
                    let _ = s.read(&mut req);
                    let _ = s.write_all(
                        b"HTTP/1.0 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\r\n",
                    );
                    for i in 0..400u32 {
                        let mut jpeg = Vec::new();
                        let img = image::RgbImage::from_fn(96, 64, |x, y| {
                            image::Rgb([((x + i) % 256) as u8, (y * 3) as u8, 90])
                        });
                        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
                            .encode_image(&img)
                            .expect("encodes");
                        let head = format!(
                            "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                            jpeg.len()
                        );
                        if s.write_all(head.as_bytes()).is_err()
                            || s.write_all(&jpeg).is_err()
                            || s.write_all(b"\r\n").is_err()
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                });
            }
        });
        format!("http://127.0.0.1:{port}/video")
    }

    #[test]
    fn a_phone_camera_is_added_listed_streamed_and_removed() {
        // the saved cameras go to a throw-away folder, not to the user's real settings
        let dir = std::env::temp_dir().join(format!("redcast-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::env::set_var("APPDATA", &dir);
        let url = fake_phone();

        let mut p = WinPlatform::new().with_bridge(0);
        let mut st = p.initial_state();
        let obs = format!("{}video.mjpg", st.stream.bridge.url);
        assert!(obs.starts_with("http://127.0.0.1:"), "{obs}");
        let (ok, message) = p.probe_camera(&Secret(url.clone())).expect("probe answers");
        assert!(ok, "the fake phone should answer: {message}");
        assert!(message.contains("96x64"), "{message}");

        let (id, label) = p
            .add_camera(&mut st, "Test phone", &Secret(url.clone()))
            .expect("adds");
        assert_eq!(label, "Test phone");
        assert!(st.cameras.iter().any(|c| c.id == id && c.kind == "network"));
        // it was saved encrypted: the address is not in the file
        let saved = std::fs::read_to_string(dir.join("RedCast").join("network_cameras.json"))
            .expect("saved");
        assert!(
            saved.contains(&id) && !saved.contains("127.0.0.1"),
            "{saved}"
        );

        st.video.camera = id.clone();
        p.start_capture(&mut st).expect("starts");
        assert!(st.stream.capturing && !st.stream.running);
        let t = std::time::Instant::now();
        let frame = loop {
            if let Some(f) = p.frame(&st, 640, 0.0) {
                break Some(f);
            }
            if t.elapsed() > Duration::from_secs(5) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let f = frame.expect("the phone's picture reaches the output");
        assert_eq!((f.width, f.height), (96, 64));
        // compare: with only the mirror on, the raw source laid over the result is the same picture
        assert!(st.video.mirror && !st.video.background.enabled);
        assert!(
            (0..20).any(|_| {
                let (a, b) = (p.frame(&st, 640, 0.0), p.raw_frame(&st, 640, 0.0));
                a.expect("result").rgba == b.expect("source").rgba
            }),
            "the source is flipped like the result"
        );
        // the preview alone reaches no other program: OBS gets the black picture (it has a standard size)
        assert_eq!(netcam::probe(&obs, 8).expect("answers"), (1280, 720));
        p.start_stream(&mut st).expect("publishes");
        assert!(st.stream.running && !st.stream.vcam.live);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(netcam::probe(&obs, 8).expect("answers"), (96, 64));
        // ending the broadcast leaves the preview running
        p.stop_publishing(&mut st);
        assert!(st.stream.capturing && !st.stream.running);
        assert!(p.frame(&st, 640, 0.0).is_some());
        p.stop_stream(&mut st);
        assert!(!st.stream.capturing && p.frame(&st, 640, 0.0).is_none());
        // the secret of the address is kept, but not in the clear
        let secret = obs.split('/').nth(3).expect("a secret").to_string();
        assert_eq!(bridge::saved_token(), secret);
        let kept = std::fs::read_to_string(dir.join("RedCast").join("bridge.json")).expect("saved");
        assert!(!kept.contains(&secret));

        p.remove_camera(&mut st, &id).expect("removes");
        assert!(!st.cameras.iter().any(|c| c.id == id));
        // RTSP is refused with a reason, not accepted and left broken
        let err = p
            .add_camera(&mut st, "x", &Secret("rtsp://10.0.0.2/live".into()))
            .expect_err("rtsp is not supported yet");
        assert_eq!(err.code, ErrorCode::Unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
