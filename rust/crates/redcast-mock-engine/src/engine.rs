//! The mock engine core: state plus the semantics of API section 2.1, with no sockets in sight.
//! The Python engine must behave the same way; the contract scripts in `rust/contract/` assert it.

use redcast_proto::msg::{ApiError, ErrorCode, Event, Method, PreviewConfig, Secret, SetItem};
use redcast_proto::patch::{diff, PatchOp};
use redcast_proto::paths::{is_resolution_path, lookup};
use redcast_proto::state::EngineState;
use serde_json::{json, Value};

/// What one request produced. `patch` is sent as one `state.patch` event after the response.
#[derive(Debug)]
pub struct Handled {
    pub result: Result<Value, ApiError>,
    pub patch: Vec<PatchOp>,
    pub events: Vec<Event>,
    pub shutdown: bool,
}

impl Handled {
    fn ok(result: Value) -> Self {
        Self {
            result: Ok(result),
            patch: vec![],
            events: vec![],
            shutdown: false,
        }
    }
    fn err(e: ApiError) -> Self {
        Self {
            result: Err(e),
            patch: vec![],
            events: vec![],
            shutdown: false,
        }
    }
    fn with_patch(mut self, patch: Vec<PatchOp>) -> Self {
        self.patch = patch;
        self
    }
}

#[derive(Debug, Clone, Default)]
pub struct EngineOpts {
    /// start with engines not prepared (`engine.ready = false`, `prepare.needed = true`)
    pub cold: bool,
    /// unplug the first camera after this many ticks (scripted failure)
    pub unplug_after_ticks: Option<u64>,
}

pub struct Engine {
    pub state: EngineState,
    opts: EngineOpts,
    ticks: u64,
    rng: u64,
    next_net: u32,
    preparing: bool,
    finalizing: bool,
}

const LENS_PRESETS: [(&str, [f64; 4]); 3] = [
    ("webcam", [0.45, 1.0, -0.2, 0.25]),
    ("phone", [0.85, 1.05, -0.3, 0.30]),
    ("portrait", [0.5, 1.45, 0.2, 0.30]),
];

fn net_label_ok(s: &str) -> bool {
    !s.contains("://") && !s.contains('@')
}

/// `(scheme, host)` of a camera address, or `None` when it is not http(s)/rtsp(s) with a host.
fn parse_address(url: &str) -> Option<(String, String)> {
    let u = url.trim().to_ascii_lowercase();
    let (scheme, rest) = u.split_once("://")?;
    if !["http", "https", "rtsp", "rtsps"].contains(&scheme) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_string(), host.to_string()))
}

impl Engine {
    pub fn new(opts: EngineOpts) -> Self {
        let mut v = EngineState::config_defaults().to_value();
        let modes: Vec<Value> = ["quality", "balanced", "fast", "auto"]
            .iter()
            .map(|k| json!({"key": k, "available": true, "reason": ""}))
            .collect();
        v["engine"] = json!({
            "name": "redcast-mock-engine", "version": env!("CARGO_PKG_VERSION"), "platform": std::env::consts::OS,
            "gpu": { "name": "AMD Radeon RX 7700 XT (mock)", "backend": "mock", "precision": "fp16", "vram_mb": 3100 },
            "ready": !opts.cold,
            "features": ["lens", "network_camera", "gpu_post", "compare"],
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
        v["audio"]["devices"] = json!({
            "inputs": [ {"id": "mic0", "label": "Mock USB microphone"} ],
            "outputs": [ {"id": "spk0", "label": "Mock speakers"} ]
        });
        v["prepare"] = if opts.cold {
            json!({ "needed": true, "progress": 0.0, "engines": [
                {"id": "rvm-quality-1280x720-fp16", "label": "Person matting, quality, 720p", "state": "waiting"},
                {"id": "rvm-balanced-1280x720-fp16", "label": "Person matting, balanced, 720p", "state": "waiting"},
                {"id": "gpu-post-kernels", "label": "GPU post-processing kernels", "state": "waiting"} ] })
        } else {
            json!({ "needed": false, "progress": 1.0, "engines": [] })
        };
        let state: EngineState = serde_json::from_value(v).expect("mock state fits the types");
        Self {
            state,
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

    /// Change the state through `f` and return the patch that describes the change.
    fn edit(&mut self, f: impl FnOnce(&mut Value)) -> Vec<PatchOp> {
        let old = self.state.to_value();
        let mut new = old.clone();
        f(&mut new);
        self.state = serde_json::from_value(new).expect("an edit keeps the state valid");
        diff(&old, &self.state.to_value())
    }

    pub fn handle(&mut self, m: &Method) -> Handled {
        match m {
            Method::Hello(_) => Handled::err(ApiError::invalid_params("hello was already sent")),
            Method::StateGet => Handled::ok(self.state.to_value()),
            Method::Set(item) => self.set_many(std::slice::from_ref(item), false),
            Method::SetMany(items) => self.set_many(items, true),
            Method::LensPreset { name } => self.lens_preset(name),
            Method::StreamStart => {
                if !self.state.engine.ready {
                    return Handled::err(ApiError::new(
                        ErrorCode::NotReady,
                        "engines are still being prepared",
                    ));
                }
                if self.cam_health() == "error" {
                    return Handled::err(ApiError::new(
                        ErrorCode::CameraError,
                        "the selected camera is not available",
                    ));
                }
                let p = self.edit(|v| {
                    v["stream"]["running"] = json!(true);
                    v["stream"]["vcam"]["live"] = json!(true);
                    v["stream"]["fps"] = json!(29.8);
                    v["stream"]["latency_ms"] = json!(38.0);
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::StreamStop => {
                let p = self.edit(|v| {
                    v["stream"]["running"] = json!(false);
                    v["stream"]["vcam"]["live"] = json!(false);
                    v["stream"]["fps"] = json!(0.0);
                    v["stream"]["latency_ms"] = json!(0.0);
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::CameraRefresh => {
                let p = self.edit(|v| {
                    if let Some(c) = v["cameras"].as_array_mut() {
                        for cam in c {
                            if cam["health"] == "error" {
                                cam["health"] = json!("ok");
                            }
                        }
                    }
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::CameraSelect { device } => self.set_many(
                &[SetItem {
                    path: "/video/camera".into(),
                    value: json!(device),
                }],
                false,
            ),
            Method::CameraProbe { url } => self.probe(url),
            Method::CameraAdd { name, url } => self.camera_add(name, url),
            Method::CameraRemove { id } => self.camera_remove(id),
            Method::PreviewConfigure(c) => match self.clamp_preview(c) {
                Ok(c) => Handled::ok(
                    json!({"max_fps": c.max_fps, "max_width": c.max_width, "format": c.format, "compare": c.compare}),
                ),
                Err(e) => Handled::err(e),
            },
            Method::EnginePrepare { only } => self.prepare(only.as_deref()),
            Method::EngineCancelPrepare => {
                self.preparing = false;
                let p = self.edit(|v| {
                    if let Some(es) = v["prepare"]["engines"].as_array_mut() {
                        for e in es {
                            if e["state"] != "done" {
                                e["state"] = json!("waiting");
                            }
                        }
                    }
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::BackgroundImage { path } => {
                let lower = path.to_ascii_lowercase();
                let ok = !path.is_empty()
                    && [".png", ".jpg", ".jpeg", ".webp"]
                        .iter()
                        .any(|e| lower.ends_with(e));
                if !ok {
                    return Handled::err(ApiError::invalid_value(
                        "background image must be a png, jpg or webp file",
                    ));
                }
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
                let cached = format!("cache/{name}");
                let p = self.edit(|v| v["video"]["background"]["image"] = json!(cached));
                Handled::ok(json!({"ok": true, "image": cached})).with_patch(p)
            }
            Method::LogsTail { lines } => {
                let all = [
                    "engine ready",
                    "camera opened dev0 1280x720@30",
                    "virtual camera /dev/video10 open",
                    "preview client connected",
                ];
                let n = (*lines as usize).min(all.len());
                Handled::ok(json!({"lines": all[all.len() - n..]}))
            }
            Method::RecordingStart => {
                if self.state.recording.state != "idle" {
                    return Handled::err(ApiError::new(
                        ErrorCode::Busy,
                        "a recording is already running",
                    ));
                }
                if !self.state.stream.running {
                    return Handled::err(ApiError::new(
                        ErrorCode::NotReady,
                        "start the stream first",
                    ));
                }
                let p = self.edit(|v| {
                    v["recording"]["state"] = json!("recording");
                    v["recording"]["error"] = json!("");
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::RecordingStop => {
                if self.state.recording.state != "recording" {
                    return Handled::err(ApiError::new(
                        ErrorCode::Unavailable,
                        "no recording is running",
                    ));
                }
                self.finalizing = true;
                let p = self.edit(|v| v["recording"]["state"] = json!("finalizing"));
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::ConfigReload => {
                let d = EngineState::config_defaults().to_value();
                let p = self.edit(|v| {
                    // settings come back from disk; engine facts and live streams stay
                    let devices = v["audio"]["devices"].clone();
                    for k in ["audio", "hotkeys", "app"] {
                        v[k] = d[k].clone();
                    }
                    v["audio"]["devices"] = devices;
                    let keep = v["video"].clone();
                    v["video"] = d["video"].clone();
                    for k in ["camera", "vcam_device"] {
                        v["video"][k] = keep[k].clone();
                    }
                });
                Handled::ok(json!({"ok": true})).with_patch(p)
            }
            Method::Shutdown => {
                let mut h = Handled::ok(json!({"ok": true}));
                h.shutdown = true;
                h
            }
        }
    }

    pub fn clamp_preview(&self, c: &PreviewConfig) -> Result<PreviewConfig, ApiError> {
        if c.format != "jpeg" && c.format != "bgra8" {
            return Err(ApiError::invalid_value("format must be jpeg or bgra8"));
        }
        Ok(PreviewConfig {
            max_fps: c.max_fps.clamp(1, 60),
            max_width: c.max_width.clamp(160, 3840),
            format: c.format.clone(),
            compare: c.compare,
        })
    }

    fn cam_health(&self) -> String {
        self.state
            .cameras
            .iter()
            .find(|c| c.id == self.state.video.camera)
            .map(|c| c.health.clone())
            .unwrap_or_default()
    }

    /// Validate every item first, then apply them all (API 2.1 rules 2, 3, 7, 8, 9, 10).
    fn set_many(&mut self, items: &[SetItem], is_batch: bool) -> Handled {
        let fail = |i: usize, e: ApiError| {
            Handled::err(if is_batch {
                e.with_data(json!({"index": i}))
            } else {
                e
            })
        };
        let mut checked: Vec<(String, Value)> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let Some(spec) = lookup(&it.path) else {
                return fail(
                    i,
                    ApiError::invalid_params(format!("{} is not a settable path", it.path)),
                );
            };
            let v = match spec.validate(&it.value) {
                Ok(v) => v,
                Err(e) => return fail(i, e),
            };
            if it.path == "/video/camera" {
                let Some(cam) = self
                    .state
                    .cameras
                    .iter()
                    .find(|c| Some(c.id.as_str()) == v.as_str())
                else {
                    return fail(i, ApiError::invalid_value("unknown camera device"));
                };
                if cam.health == "error" {
                    return fail(
                        i,
                        ApiError::new(ErrorCode::CameraError, "the camera is not available"),
                    );
                }
            }
            checked.push((it.path.clone(), v));
        }
        // width and height travel together, and the pair must be a mode of the selected camera
        let has = |p: &str| checked.iter().any(|(q, _)| q == p);
        if let Some(i) = items.iter().position(|it| is_resolution_path(&it.path)) {
            if !is_batch || !(has("/video/width") && has("/video/height")) {
                return fail(
                    i,
                    ApiError::invalid_params(
                        "width and height are only accepted together in one set.many",
                    ),
                );
            }
            let get = |p: &str| {
                checked
                    .iter()
                    .rev()
                    .find(|(q, _)| q == p)
                    .and_then(|(_, v)| v.as_i64())
                    .unwrap_or(0)
            };
            let (w, h) = (get("/video/width"), get("/video/height"));
            let cam_id = checked
                .iter()
                .rev()
                .find(|(q, _)| q == "/video/camera")
                .and_then(|(_, v)| v.as_str().map(str::to_string))
                .unwrap_or_else(|| self.state.video.camera.clone());
            let supported = self
                .state
                .cameras
                .iter()
                .find(|c| c.id == cam_id)
                .map(|c| c.modes.iter().any(|m| m.w == w && m.h == h))
                .unwrap_or(false);
            if !supported {
                return fail(
                    i,
                    ApiError::invalid_value(format!(
                        "{w}x{h} is not a mode of the selected camera"
                    )),
                );
            }
        }
        let touches_lens_value = checked.iter().any(|(p, _)| {
            ["distortion", "zoom", "vignette", "sharpen"]
                .iter()
                .any(|k| *p == format!("/video/lens/{k}"))
        });
        let applied: Vec<Value> = checked.iter().map(|(_, v)| v.clone()).collect();
        let patch = self.edit(|st| {
            for (p, v) in &checked {
                if let Some(slot) = st.pointer_mut(p) {
                    *slot = v.clone();
                }
            }
            if touches_lens_value {
                st["video"]["lens"]["preset"] = json!("custom");
            }
            if st["video"]["width"] != st["stream"]["width"]
                || st["video"]["height"] != st["stream"]["height"]
            {
                st["stream"]["width"] = st["video"]["width"].clone();
                st["stream"]["height"] = st["video"]["height"].clone();
            }
        });
        let result = if is_batch {
            json!({"ok": true, "applied": applied})
        } else {
            json!({"ok": true, "applied": applied[0]})
        };
        Handled::ok(result).with_patch(patch)
    }

    fn lens_preset(&mut self, name: &str) -> Handled {
        if name == "off" {
            let p = self.edit(|v| {
                v["video"]["lens"]["enabled"] = json!(false);
                v["video"]["lens"]["preset"] = json!("off");
            });
            return Handled::ok(json!({"ok": true})).with_patch(p);
        }
        let Some((_, vals)) = LENS_PRESETS.iter().find(|(n, _)| *n == name) else {
            return Handled::err(ApiError::invalid_value(
                "lens preset must be off, webcam, phone or portrait",
            ));
        };
        let vals = *vals;
        let name = name.to_string();
        let p = self.edit(|v| {
            let l = &mut v["video"]["lens"];
            l["distortion"] = json!(vals[0]);
            l["zoom"] = json!(vals[1]);
            l["vignette"] = json!(vals[2]);
            l["sharpen"] = json!(vals[3]);
            l["preset"] = json!(name);
        });
        Handled::ok(json!({"ok": true})).with_patch(p)
    }

    fn probe(&mut self, url: &Secret) -> Handled {
        match parse_address(&url.0) {
            None => Handled::err(ApiError::invalid_value(
                "address must be http://, https://, rtsp:// or rtsps:// with a host",
            )),
            Some((_, host)) if host.contains("unreachable") => {
                Handled::ok(json!({"ok": false, "message": "no route to host"}))
            }
            Some(_) => Handled::ok(json!({"ok": true, "message": "video stream found"})),
        }
    }

    fn camera_add(&mut self, name: &str, url: &Secret) -> Handled {
        if parse_address(&url.0).is_none() {
            return Handled::err(ApiError::invalid_value(
                "address must be http://, https://, rtsp:// or rtsps:// with a host",
            ));
        }
        let name = name.trim();
        if !net_label_ok(name) || name.chars().count() > 60 {
            return Handled::err(ApiError::invalid_value(
                "the name must be short and must not contain an address",
            ));
        }
        let n = self.next_net;
        self.next_net += 1;
        let id = format!("net{n}");
        let label = if name.is_empty() {
            format!("Phone / IP camera {n}")
        } else {
            name.to_string()
        };
        let cam = json!({"id": id, "label": label, "kind": "network", "health": "ok",
                         "modes": [{"w": 1280, "h": 720, "fps": [30]}]});
        let p = self.edit(|v| v["cameras"].as_array_mut().expect("cameras").push(cam));
        // the address is dropped here: the engine would keep it in its own secret store, never in state
        Handled::ok(json!({"id": id, "label": label})).with_patch(p)
    }

    fn camera_remove(&mut self, id: &str) -> Handled {
        let Some(idx) = self
            .state
            .cameras
            .iter()
            .position(|c| c.id == id && c.kind == "network" && id.starts_with("net"))
        else {
            return Handled::err(ApiError::invalid_value("unknown network camera"));
        };
        let was_selected = self.state.video.camera == id;
        let p = self.edit(|v| {
            v["cameras"].as_array_mut().expect("cameras").remove(idx);
            if was_selected {
                v["video"]["camera"] = json!("dev0");
            }
        });
        Handled::ok(json!({"ok": true})).with_patch(p)
    }

    fn prepare(&mut self, only: Option<&[String]>) -> Handled {
        if let Some(only) = only {
            if let Some(bad) = only
                .iter()
                .find(|id| !self.state.prepare.engines.iter().any(|e| &e.id == *id))
            {
                return Handled::err(ApiError::invalid_value(format!("unknown engine {bad}")));
            }
        }
        if !self.state.prepare.needed {
            return Handled::ok(json!({"ok": true, "started": false}));
        }
        self.preparing = true;
        Handled::ok(json!({"ok": true, "started": true}))
    }

    /// One 250 ms step of background life: prepare progress, recording finalizing, jitter, scripted unplug.
    pub fn tick(&mut self) -> (Vec<PatchOp>, Vec<Event>) {
        self.ticks += 1;
        let mut events = Vec::new();
        let jitter_fps = (29.4 + self.rnd() * 0.6 * 10.0).round() / 10.0;
        let jitter_lat = (36.0 + self.rnd() * 6.0).round();
        let gpu = (35.0 + self.rnd() * 12.0).round();
        let cpu = (90.0 + self.rnd() * 10.0).round();
        let preparing = self.preparing;
        let finalizing = std::mem::take(&mut self.finalizing);
        let unplug = self.opts.unplug_after_ticks == Some(self.ticks);
        if unplug {
            events.push(Event::new(
                "toast",
                json!({"level": "warn", "key": "camera.reconnecting", "args": {"n": 1, "of": 30}}),
            ));
        }
        let mut done = false;
        let patch = self.edit(|v| {
            if v["stream"]["running"] == true {
                v["stream"]["fps"] = json!(jitter_fps);
                v["stream"]["latency_ms"] = json!(jitter_lat);
                v["stats"]["gpu_pct"] = json!(gpu);
                v["stats"]["cpu_pct"] = json!(cpu);
            }
            if preparing {
                let mut progress = None;
                if let Some(es) = v["prepare"]["engines"].as_array_mut() {
                    // one engine moves waiting -> running -> done per tick
                    if let Some(e) = es.iter_mut().find(|e| e["state"] == "running") {
                        e["state"] = json!("done");
                    } else if let Some(e) = es.iter_mut().find(|e| e["state"] == "waiting") {
                        e["state"] = json!("running");
                    }
                    let total = es.len().max(1) as f64;
                    let finished = es.iter().filter(|e| e["state"] == "done").count() as f64;
                    progress = Some((
                        (finished / total * 100.0).round() / 100.0,
                        es.iter().all(|e| e["state"] == "done"),
                    ));
                }
                if let Some((p, all_done)) = progress {
                    v["prepare"]["progress"] = json!(p);
                    if all_done {
                        done = true;
                        v["prepare"]["needed"] = json!(false);
                        v["engine"]["ready"] = json!(true);
                    }
                }
            }
            if finalizing {
                v["recording"]["state"] = json!("idle");
                v["recording"]["last_path"] = json!("recordings/redcast-0001.mkv");
            }
            if unplug {
                if let Some(c) = v["cameras"].as_array_mut().and_then(|c| c.first_mut()) {
                    c["health"] = json!("error");
                }
            }
        });
        if done {
            self.preparing = false;
        }
        (patch, events)
    }

    /// What the preview thread needs to draw one frame.
    pub fn preview_look(&self) -> (bool, bool, bool) {
        let bg = &self.state.video.background;
        (
            self.state.engine.ready && self.state.stream.running,
            bg.enabled && bg.mode == "blur",
            self.state.video.mirror,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(e: &mut Engine, path: &str, v: Value) -> Handled {
        e.handle(&Method::Set(SetItem {
            path: path.into(),
            value: v,
        }))
    }

    #[test]
    fn mock_state_is_a_valid_state_with_defaults_from_config() {
        let e = Engine::new(EngineOpts::default());
        assert!(e.state.engine.ready);
        assert_eq!(e.state.video.camera, "dev0");
        assert!(!e.state.video.lens.enabled);
    }

    #[test]
    fn set_returns_applied_and_a_patch_and_no_change_means_no_patch() {
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts::default());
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
        let mut e = Engine::new(EngineOpts {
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
