//! The mock engine: a [`Platform`] with a fake camera, fake preparation and a synthetic picture. The semantics of
//! API section 2.1 live in `redcast-engine-core`; the contract scripts in `rust/contract/` assert them.

use redcast_engine_core::{Core, Platform};
use redcast_proto::msg::{ApiError, Event, Secret};
use redcast_proto::state::{Camera, CameraMode, EngineState};
use redcast_server::{Frame, HelloInfo};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default)]
pub struct EngineOpts {
    /// start with engines not prepared (`engine.ready = false`, `prepare.needed = true`)
    pub cold: bool,
    /// unplug the first camera after this many ticks (scripted failure)
    pub unplug_after_ticks: Option<u64>,
}

pub type Engine = Core<MockPlatform>;

/// A mock engine ready to be served.
pub fn new_engine(opts: EngineOpts) -> Engine {
    Core::new(MockPlatform::new(opts))
}

pub struct MockPlatform {
    opts: EngineOpts,
    ticks: u64,
    rng: u64,
    next_net: u32,
    preparing: bool,
    finalizing: bool,
}

impl MockPlatform {
    pub fn new(opts: EngineOpts) -> Self {
        Self {
            opts,
            ticks: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            next_net: 1,
            preparing: false,
            finalizing: false,
        }
    }

    fn rnd(&mut self) -> f64 {
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng >> 33) as f64) / (1u64 << 31) as f64
    }
}

impl Platform for MockPlatform {
    fn info(&self) -> HelloInfo {
        HelloInfo {
            engine: "redcast-mock-engine".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            features: [
                "lens",
                "network_camera",
                "gpu_post",
                "compare",
                "background",
                "auto_frame",
                "eye_contact",
                "relighting",
                "beauty",
                "capture",
                "obs_bridge",
            ]
            .map(String::from)
            .to_vec(),
            platform: std::env::consts::OS.into(),
        }
    }

    fn initial_state(&mut self) -> EngineState {
        let cold = self.opts.cold;
        let mut v = EngineState::config_defaults().to_value();
        let modes: Vec<Value> = ["quality", "balanced", "fast", "auto"]
            .iter()
            .map(|k| json!({"key": k, "available": true, "reason": ""}))
            .collect();
        let info = self.info();
        v["engine"] = json!({
            "name": info.engine, "version": info.version, "platform": info.platform,
            "gpu": { "name": "AMD Radeon RX 7700 XT (mock)", "backend": "mock", "precision": "fp16", "vram_mb": 3100 },
            "ready": !cold,
            "features": info.features,
            "modes": modes
        });
        v["cameras"] = json!([
            { "id": "dev0", "label": "Logitech C922 (mock)", "kind": "usb", "health": "ok",
              "modes": [ {"w": 1280, "h": 720, "fps": [15, 24, 30]}, {"w": 640, "h": 480, "fps": [30]}, {"w": 1920, "h": 1080, "fps": [30]} ] },
            { "id": "dev1", "label": "Pixel 8 (mock phone)", "kind": "network", "health": "ok",
              "modes": [ {"w": 1280, "h": 720, "fps": [30]}, {"w": 1920, "h": 1080, "fps": [30]} ] }
        ]);
        v["video"]["camera"] = json!("dev0");
        v["video"]["vcam_device"] = json!("/dev/video10");
        v["stream"]["engine_provider"] = json!("MockExecutionProvider");
        // an address to show; the mock serves nothing there
        v["stream"]["bridge"]["url"] = json!("http://127.0.0.1:43118/mock/");
        v["audio"]["devices"] = json!({
            "inputs": [ {"id": "mic0", "label": "Mock USB microphone"} ],
            "outputs": [ {"id": "spk0", "label": "Mock speakers"} ]
        });
        v["prepare"] = if cold {
            json!({ "needed": true, "progress": 0.0, "engines": [
                {"id": "rvm-quality-1280x720-fp16", "label": "Person matting, quality, 720p", "state": "waiting"},
                {"id": "rvm-balanced-1280x720-fp16", "label": "Person matting, balanced, 720p", "state": "waiting"},
                {"id": "gpu-post-kernels", "label": "GPU post-processing kernels", "state": "waiting"} ] })
        } else {
            json!({ "needed": false, "progress": 1.0, "engines": [] })
        };
        serde_json::from_value(v).expect("mock state fits the types")
    }

    fn start_stream(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        self.start_capture(state)?;
        state.stream.running = true;
        state.stream.vcam.live = true;
        Ok(())
    }

    fn start_capture(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        state.stream.capturing = true;
        state.stream.fps = 29.8;
        state.stream.latency_ms = 38.0;
        Ok(())
    }

    fn stop_publishing(&mut self, state: &mut EngineState) {
        state.stream.running = false;
        state.stream.vcam.live = false;
    }

    fn stop_stream(&mut self, state: &mut EngineState) {
        self.stop_publishing(state);
        state.stream.capturing = false;
        state.stream.fps = 0.0;
        state.stream.latency_ms = 0.0;
    }

    fn refresh_cameras(&mut self, state: &mut EngineState) {
        for cam in &mut state.cameras {
            if cam.health == "error" {
                cam.health = "ok".into();
            }
        }
    }

    fn probe_camera(&mut self, url: &Secret) -> Result<(bool, String), ApiError> {
        let host = redcast_engine_core::parse_address(&url.0)
            .map(|(_, h)| h)
            .unwrap_or_default();
        Ok(if host.contains("unreachable") {
            (false, "no route to host".into())
        } else {
            (true, "video stream found".into())
        })
    }

    fn add_camera(
        &mut self,
        state: &mut EngineState,
        name: &str,
        _url: &Secret,
    ) -> Result<(String, String), ApiError> {
        let n = self.next_net;
        self.next_net += 1;
        let id = format!("net{n}");
        let label = if name.is_empty() {
            format!("Phone / IP camera {n}")
        } else {
            name.to_string()
        };
        // the address is dropped here: a real engine keeps it in its own secret store, never in state
        state.cameras.push(Camera {
            id: id.clone(),
            label: label.clone(),
            kind: "network".into(),
            health: "ok".into(),
            modes: vec![CameraMode {
                w: 1280,
                h: 720,
                fps: vec![30],
            }],
        });
        Ok((id, label))
    }

    fn remove_camera(&mut self, state: &mut EngineState, id: &str) -> Result<(), ApiError> {
        let Some(idx) = state
            .cameras
            .iter()
            .position(|c| c.id == id && id.starts_with("net"))
        else {
            return Err(ApiError::invalid_value("unknown network camera"));
        };
        state.cameras.remove(idx);
        if state.video.camera == id {
            state.video.camera = "dev0".into();
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        _state: &mut EngineState,
        _only: Option<&[String]>,
    ) -> Result<bool, ApiError> {
        self.preparing = true;
        Ok(true)
    }

    fn cancel_prepare(&mut self, state: &mut EngineState) {
        self.preparing = false;
        for e in &mut state.prepare.engines {
            if e.state != "done" {
                e.state = "waiting".into();
            }
        }
    }

    fn recording_start(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        state.recording.state = "recording".into();
        state.recording.error.clear();
        Ok(())
    }

    fn recording_stop(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        self.finalizing = true;
        state.recording.state = "finalizing".into();
        Ok(())
    }

    fn reload_config(&mut self, state: &mut EngineState) -> Result<(), ApiError> {
        // settings come back from disk; engine facts and live streams stay
        let d = EngineState::config_defaults();
        let devices = state.audio.devices.clone();
        state.audio = d.audio;
        state.audio.devices = devices;
        state.hotkeys = d.hotkeys;
        state.app = d.app;
        let (camera, vcam) = (state.video.camera.clone(), state.video.vcam_device.clone());
        state.video = d.video;
        state.video.camera = camera;
        state.video.vcam_device = vcam;
        Ok(())
    }

    fn logs(&self, lines: usize) -> Vec<String> {
        let all = [
            "engine ready",
            "camera opened dev0 1280x720@30",
            "virtual camera /dev/video10 open",
            "preview client connected",
        ];
        let n = lines.min(all.len());
        all[all.len() - n..].iter().map(|s| s.to_string()).collect()
    }

    /// One 250 ms step of background life: prepare progress, recording finalizing, jitter, scripted unplug.
    fn tick(&mut self, state: &mut EngineState) -> Vec<Event> {
        self.ticks += 1;
        let mut events = Vec::new();
        let jitter_fps = (29.4 + self.rnd() * 0.6 * 10.0).round() / 10.0;
        let jitter_lat = (36.0 + self.rnd() * 6.0).round();
        let gpu = (35.0 + self.rnd() * 12.0).round();
        let cpu = (90.0 + self.rnd() * 10.0).round();
        if state.stream.capturing {
            state.stream.fps = jitter_fps;
            state.stream.latency_ms = jitter_lat;
            state.stats.gpu_pct = gpu;
            state.stats.cpu_pct = cpu;
        }
        if self.preparing {
            // one engine moves waiting -> running -> done per tick
            let es = &mut state.prepare.engines;
            if let Some(e) = es.iter_mut().find(|e| e.state == "running") {
                e.state = "done".into();
            } else if let Some(e) = es.iter_mut().find(|e| e.state == "waiting") {
                e.state = "running".into();
            }
            let total = es.len().max(1) as f64;
            let finished = es.iter().filter(|e| e.state == "done").count() as f64;
            state.prepare.progress = (finished / total * 100.0).round() / 100.0;
            if es.iter().all(|e| e.state == "done") {
                self.preparing = false;
                state.prepare.needed = false;
                state.engine.ready = true;
            }
        }
        if std::mem::take(&mut self.finalizing) {
            state.recording.state = "idle".into();
            state.recording.last_path = "recordings/redcast-0001.mkv".into();
        }
        if self.opts.unplug_after_ticks == Some(self.ticks) {
            events.push(Event::new(
                "toast",
                json!({"level": "warn", "key": "camera.reconnecting", "args": {"n": 1, "of": 30}}),
            ));
            if let Some(c) = state.cameras.first_mut() {
                c.health = "error".into();
            }
        }
        events
    }

    fn frame(&mut self, state: &EngineState, max_width: u32, t: f32) -> Option<Frame> {
        if !(state.engine.ready && state.stream.capturing) {
            return None;
        }
        let bg = &state.video.background;
        let (w, h) = (max_width.min(1280), max_width.min(1280) * 9 / 16);
        let mut rgba = redcast_synth::scene_rgba(w, h, bg.enabled && bg.mode == "blur", t);
        if state.video.mirror {
            for row in rgba.chunks_exact_mut(w as usize * 4) {
                let n = w as usize;
                for x in 0..n / 2 {
                    for c in 0..4 {
                        row.swap(x * 4 + c, (n - 1 - x) * 4 + c);
                    }
                }
            }
        }
        Some(Frame {
            width: w,
            height: h,
            rgba,
        })
    }

    fn raw_frame(&mut self, state: &EngineState, max_width: u32, t: f32) -> Option<Frame> {
        if !(state.engine.ready && state.stream.capturing) {
            return None;
        }
        let (w, h) = (max_width.min(1280), max_width.min(1280) * 9 / 16);
        Some(Frame {
            width: w,
            height: h,
            rgba: redcast_synth::scene_rgba(w, h, false, t),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use redcast_proto::msg::{ErrorCode, Method, SetItem};
    use redcast_proto::patch::PatchOp;
    use redcast_server::{Backend, Handled};

    fn set(e: &mut Engine, path: &str, v: Value) -> Handled {
        e.handle(&Method::Set(SetItem {
            path: path.into(),
            value: v,
        }))
    }

    #[test]
    fn mock_state_is_a_valid_state_with_defaults_from_config() {
        let e = new_engine(EngineOpts::default());
        assert!(e.state.engine.ready);
        assert_eq!(e.state.video.camera, "dev0");
        assert!(!e.state.video.lens.enabled);
    }

    #[test]
    fn set_returns_applied_and_a_patch_and_no_change_means_no_patch() {
        let mut e = new_engine(EngineOpts::default());
        let h = set(&mut e, "/video/mirror", json!(false));
        assert_eq!(h.result.unwrap(), json!({"ok": true, "applied": false}));
        assert_eq!(
            h.patch,
            vec![PatchOp::replace("/video/mirror", json!(false))]
        );
        let again = set(&mut e, "/video/mirror", json!(false));
        assert!(again.result.is_ok() && again.patch.is_empty());
    }

    #[test]
    fn rejections_leave_the_state_untouched() {
        let mut e = new_engine(EngineOpts::default());
        let before = e.state.clone();
        for (p, v, code) in [
            ("/video/lens/zoom", json!(9.0), ErrorCode::InvalidValue),
            ("/video/nope", json!(1), ErrorCode::InvalidParams),
            ("/stream/fps", json!(1), ErrorCode::InvalidParams),
            ("/video/width", json!(1280), ErrorCode::InvalidParams),
            ("/video/camera", json!("ghost"), ErrorCode::InvalidValue),
        ] {
            let h = set(&mut e, p, v);
            assert_eq!(h.result.unwrap_err().code, code, "{p}");
        }
        assert_eq!(e.state, before);
    }

    #[test]
    fn set_many_is_all_or_nothing_with_the_failing_index() {
        let mut e = new_engine(EngineOpts::default());
        let before = e.state.clone();
        let items = vec![
            SetItem {
                path: "/video/mirror".into(),
                value: json!(false),
            },
            SetItem {
                path: "/video/lens/zoom".into(),
                value: json!(99),
            },
        ];
        let err = e.handle(&Method::SetMany(items)).result.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidValue);
        assert_eq!(err.data, Some(json!({"index": 1})));
        assert_eq!(e.state, before);
    }

    #[test]
    fn resolution_needs_both_sides_and_a_real_camera_mode() {
        let mut e = new_engine(EngineOpts::default());
        let ok = e.handle(&Method::SetMany(vec![
            SetItem {
                path: "/video/width".into(),
                value: json!(640),
            },
            SetItem {
                path: "/video/height".into(),
                value: json!(480),
            },
        ]));
        assert!(ok.result.is_ok());
        assert_eq!(
            ok.patch.len(),
            4,
            "video + stream width/height in one patch: {:?}",
            ok.patch
        );
        let odd = e.handle(&Method::SetMany(vec![
            SetItem {
                path: "/video/width".into(),
                value: json!(641),
            },
            SetItem {
                path: "/video/height".into(),
                value: json!(480),
            },
        ]));
        assert_eq!(odd.result.unwrap_err().code, ErrorCode::InvalidValue);
        let half = e.handle(&Method::SetMany(vec![SetItem {
            path: "/video/width".into(),
            value: json!(1280),
        }]));
        assert_eq!(half.result.unwrap_err().code, ErrorCode::InvalidParams);
    }

    #[test]
    fn editing_a_lens_value_makes_the_preset_custom_and_presets_set_four_values() {
        let mut e = new_engine(EngineOpts::default());
        e.handle(&Method::LensPreset {
            name: "portrait".into(),
        });
        assert_eq!(
            (e.state.video.lens.preset.as_str(), e.state.video.lens.zoom),
            ("portrait", 1.45)
        );
        let h = set(&mut e, "/video/lens/vignette", json!(0.0));
        assert!(h.patch.iter().any(|o| o.path == "/video/lens/preset"));
        assert_eq!(e.state.video.lens.preset, "custom");
        e.handle(&Method::LensPreset { name: "off".into() });
        assert!(!e.state.video.lens.enabled);
        assert_eq!(e.state.video.lens.zoom, 1.45, "off keeps the values");
        assert_eq!(
            e.handle(&Method::LensPreset { name: "x".into() })
                .result
                .unwrap_err()
                .code,
            ErrorCode::InvalidValue
        );
    }

    #[test]
    fn network_cameras_never_expose_the_address() {
        let mut e = new_engine(EngineOpts::default());
        let h = e.handle(&Method::CameraAdd {
            name: "".into(),
            url: Secret("rtsp://user:hunter2@192.168.1.5/live".into()),
        });
        let res = h.result.unwrap();
        let dump = format!("{res} {:?} {}", h.patch, e.state.to_value());
        assert!(
            !dump.contains("hunter2") && !dump.contains("192.168"),
            "{dump}"
        );
        assert_eq!(res["id"], "net1");
        let bad = e.handle(&Method::CameraAdd {
            name: "rtsp://x".into(),
            url: Secret("rtsp://h/s".into()),
        });
        assert_eq!(bad.result.unwrap_err().code, ErrorCode::InvalidValue);
        assert!(
            e.handle(&Method::CameraRemove { id: "dev0".into() })
                .result
                .is_err(),
            "usb cameras cannot be removed"
        );
        assert!(e
            .handle(&Method::CameraRemove { id: "net1".into() })
            .result
            .is_ok());
    }

    #[test]
    fn cold_start_is_not_ready_until_prepared() {
        let mut e = new_engine(EngineOpts {
            cold: true,
            ..Default::default()
        });
        assert_eq!(
            e.handle(&Method::StreamStart).result.unwrap_err().code,
            ErrorCode::NotReady
        );
        e.handle(&Method::EnginePrepare { only: None });
        for _ in 0..8 {
            e.tick();
        }
        assert!(e.state.engine.ready);
        assert_eq!(e.state.prepare.progress, 1.0);
        assert!(e.handle(&Method::StreamStart).result.is_ok());
    }
}
