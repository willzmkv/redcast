//! The Windows [`Platform`]: Media Foundation capture, DXGI for the GPU name, settings on disk.

use crate::capture::{self, CameraInfo, Capture};
use crate::settings;
use redcast_engine_core::Platform;
use redcast_proto::msg::{ApiError, ErrorCode, Event};
use redcast_proto::state::{Camera, CameraMode, EngineState};
use redcast_server::{Frame, HelloInfo};
use serde_json::json;
use std::collections::VecDeque;
use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Modes offered when a camera could not be opened to ask (for example, another program holds it).
const FALLBACK_MODES: [(u32, u32); 3] = [(1920, 1080), (1280, 720), (640, 480)];

pub struct WinPlatform {
    cameras: Vec<CameraInfo>,
    capture: Option<Capture>,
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

impl WinPlatform {
    pub fn new() -> Self {
        let (gpu_name, vram_mb) = adapter();
        let mut p = Self {
            cameras: capture::list_cameras(),
            capture: None,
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
        p
    }

    fn note(&mut self, line: String) {
        if self.log.len() >= 200 {
            self.log.pop_front();
        }
        self.log.push_back(line);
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

    fn open(&mut self, state: &EngineState) -> Result<(), ApiError> {
        let link = self.link_of(&state.video.camera).ok_or_else(|| {
            ApiError::new(
                ErrorCode::CameraError,
                "the selected camera is not available",
            )
        })?;
        self.capture = None; // release first: a camera opens once
        self.capture = Some(Capture::start(
            &link,
            state.video.width as u32,
            state.video.height as u32,
            state.video.fps as u32,
        ));
        self.last_frames = 0;
        Ok(())
    }
}

impl Platform for WinPlatform {
    fn info(&self) -> HelloInfo {
        HelloInfo {
            engine: "redcast-engine-windows".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            features: vec!["preview".into()],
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
        // DirectML needs no ahead-of-time engines: nothing to prepare
        st.engine.ready = true;
        st.engine.features = self.info().features;
        st.engine.modes = ["quality", "balanced", "fast", "auto"]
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
        let restart = changed.iter().any(|p| {
            matches!(
                p.as_str(),
                "/video/camera" | "/video/width" | "/video/height" | "/video/fps"
            )
        });
        if restart && self.capture.is_some() {
            self.open(state)?;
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
        if let Some(cap) = &self.capture {
            let frames = cap.frames();
            state.stream.fps = (((frames - self.last_frames) as f64 / dt) * 10.0).round() / 10.0;
            self.last_frames = frames;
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
                self.capture = None;
                state.stream.running = false;
                state.stream.fps = 0.0;
            }
        }
        events
    }

    fn frame(&mut self, state: &EngineState, max_width: u32, _t: f32) -> Option<Frame> {
        let _ = max_width;
        let cap = self.capture.as_ref()?;
        let f = cap.latest()?;
        let mut rgba = f.rgba.clone();
        if state.video.mirror {
            let w = f.width as usize;
            for row in rgba.chunks_exact_mut(w * 4) {
                for x in 0..w / 2 {
                    for c in 0..4 {
                        row.swap(x * 4 + c, (w - 1 - x) * 4 + c);
                    }
                }
            }
        }
        Some(Frame {
            width: f.width,
            height: f.height,
            rgba,
        })
    }
}
