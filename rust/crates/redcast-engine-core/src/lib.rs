//! The behaviour every RedCast engine shares: the semantics of `docs/rust/API.md` section 2.1.
//!
//! [`Core`] owns the typed `EngineState`, validates and applies every request, computes the `state.patch`, and
//! calls a [`Platform`] for whatever is specific to an operating system or a test double (camera, inference,
//! compositing, files). The mock engine and the Windows engine are both a `Platform`, so the contract scripts in
//! `rust/contract/` hold for both.

use redcast_proto::msg::{ApiError, ErrorCode, Event, Method, Secret, SetItem};
use redcast_proto::patch::{diff, PatchOp};
use redcast_proto::paths::{is_resolution_path, lookup};
use redcast_proto::state::EngineState;
use redcast_server::{Backend, Frame, Handled, HelloInfo};
use serde_json::{json, Value};

const LENS_PRESETS: [(&str, [f64; 4]); 3] = [
    ("webcam", [0.45, 1.0, -0.2, 0.25]),
    ("phone", [0.85, 1.05, -0.3, 0.30]),
    ("portrait", [0.5, 1.45, 0.2, 0.30]),
];

/// What differs between engines. Methods that change the state take `&mut EngineState`; the core diffs before and
/// after, so a platform never builds a patch. A method that returns `Err` leaves the state as it was.
pub trait Platform: Send + 'static {
    fn info(&self) -> HelloInfo;
    /// The state at start: `EngineState::config_defaults()` plus the facts this engine knows (gpu, cameras, devices).
    fn initial_state(&mut self) -> EngineState;

    /// Settings in `changed` (JSON pointers) now have new values in `state`: push them into the pipeline.
    fn apply(&mut self, _state: &EngineState, _changed: &[String]) -> Result<(), ApiError> {
        Ok(())
    }

    /// The core already checked that the engine is ready and the selected camera is not in error.
    fn start_stream(&mut self, state: &mut EngineState) -> Result<(), ApiError>;
    fn stop_stream(&mut self, state: &mut EngineState);

    /// Open the camera for the preview only: nothing is published. Same checks as [`Platform::start_stream`].
    fn start_capture(&mut self, _state: &mut EngineState) -> Result<(), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot show a preview without streaming",
        ))
    }
    /// Stop publishing but keep the camera and the preview. Only called after a successful `start_capture`.
    fn stop_publishing(&mut self, state: &mut EngineState) {
        self.stop_stream(state);
    }

    fn refresh_cameras(&mut self, _state: &mut EngineState) {}
    /// The core already validated the address. Never echo it.
    fn probe_camera(&mut self, _url: &Secret) -> Result<(bool, String), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot probe network cameras",
        ))
    }
    /// Store the camera (the address stays in the engine's own secret store) and add its entry to `state.cameras`.
    /// Returns `(id, label)`.
    fn add_camera(
        &mut self,
        _state: &mut EngineState,
        _name: &str,
        _url: &Secret,
    ) -> Result<(String, String), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot add network cameras",
        ))
    }
    fn remove_camera(&mut self, _state: &mut EngineState, _id: &str) -> Result<(), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot remove network cameras",
        ))
    }

    /// Start preparing; true when work started. Progress is reported by changing `state.prepare` in [`Platform::tick`].
    fn prepare(
        &mut self,
        _state: &mut EngineState,
        _only: Option<&[String]>,
    ) -> Result<bool, ApiError> {
        Ok(false)
    }
    fn cancel_prepare(&mut self, _state: &mut EngineState) {}

    /// The core already checked the state machine (idle, stream running).
    fn recording_start(&mut self, _state: &mut EngineState) -> Result<(), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot record yet",
        ))
    }
    fn recording_stop(&mut self, _state: &mut EngineState) -> Result<(), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot record yet",
        ))
    }
    /// Settings come back from storage; engine facts and the running stream stay.
    fn reload_config(&mut self, _state: &mut EngineState) -> Result<(), ApiError> {
        Err(ApiError::new(
            ErrorCode::Unsupported,
            "this engine cannot reload its config",
        ))
    }
    /// Copy a background image into the engine cache; returns the path to store in the state.
    fn cache_background(&mut self, path: &str) -> Result<String, ApiError> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        Ok(format!("cache/{name}"))
    }
    /// Redacted log lines, oldest first.
    fn logs(&self, _lines: usize) -> Vec<String> {
        vec![]
    }

    /// About every 250 ms: fps, load, prepare progress, camera health. Returns events (toasts).
    fn tick(&mut self, state: &mut EngineState) -> Vec<Event>;

    /// The processed picture, or `None` while nothing is live.
    fn frame(&mut self, state: &EngineState, max_width: u32, t: f32) -> Option<Frame>;
    fn raw_frame(&mut self, _state: &EngineState, _max_width: u32, _t: f32) -> Option<Frame> {
        None
    }
}

pub struct Core<P: Platform> {
    pub state: EngineState,
    pub platform: P,
    /// a client asked for the preview itself (`capture.start`), so `stream.stop` must not close the camera
    capture_held: bool,
}

/// `(scheme, host)` of a camera address, or `None` when it is not http(s)/rtsp(s) with a host.
pub fn parse_address(url: &str) -> Option<(String, String)> {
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

fn net_label_ok(s: &str) -> bool {
    !s.contains("://") && !s.contains('@')
}

const BAD_ADDRESS: &str = "address must be http://, https://, rtsp:// or rtsps:// with a host";

impl<P: Platform> Core<P> {
    pub fn new(mut platform: P) -> Self {
        let state = platform.initial_state();
        Self {
            state,
            platform,
            capture_held: false,
        }
    }

    /// Run `f`; on `Ok` return the patch it caused, on `Err` put the state back as it was.
    fn edit<T>(
        &mut self,
        f: impl FnOnce(&mut P, &mut EngineState) -> Result<T, ApiError>,
    ) -> Result<(T, Vec<PatchOp>), ApiError> {
        let before = self.state.clone();
        match f(&mut self.platform, &mut self.state) {
            Ok(v) => Ok((v, diff(&before.to_value(), &self.state.to_value()))),
            Err(e) => {
                self.state = before;
                Err(e)
            }
        }
    }

    /// Change the state through `f` (edits of the JSON value) and return the patch.
    fn edit_json(&mut self, f: impl FnOnce(&mut Value)) -> Vec<PatchOp> {
        let old = self.state.to_value();
        let mut new = old.clone();
        f(&mut new);
        self.state = serde_json::from_value(new).expect("an edit keeps the state valid");
        diff(&old, &self.state.to_value())
    }

    fn done(&self, r: Result<(Value, Vec<PatchOp>), ApiError>) -> Handled {
        match r {
            Ok((v, p)) => Handled::ok(v).with_patch(p),
            Err(e) => Handled::err(e),
        }
    }

    /// Tell the platform which settings changed; on refusal the state is restored.
    fn apply_changes(&mut self, before: EngineState, patch: &[PatchOp]) -> Result<(), ApiError> {
        let changed: Vec<String> = patch.iter().map(|o| o.path.clone()).collect();
        if changed.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.platform.apply(&self.state, &changed) {
            self.state = before;
            return Err(e);
        }
        Ok(())
    }

    /// What has to hold before the camera is opened.
    fn can_open_camera(&self) -> Result<(), ApiError> {
        if !self.state.engine.ready {
            return Err(ApiError::new(
                ErrorCode::NotReady,
                "engines are still being prepared",
            ));
        }
        if self.cam_health() == "error" {
            return Err(ApiError::new(
                ErrorCode::CameraError,
                "the selected camera is not available",
            ));
        }
        Ok(())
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
        let before = self.state.clone();
        let patch = self.edit_json(|st| {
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
        if let Err(e) = self.apply_changes(before, &patch) {
            return Handled::err(e);
        }
        let result = if is_batch {
            json!({"ok": true, "applied": applied})
        } else {
            json!({"ok": true, "applied": applied[0]})
        };
        Handled::ok(result).with_patch(patch)
    }

    fn lens_preset(&mut self, name: &str) -> Handled {
        let before = self.state.clone();
        let patch = if name == "off" {
            self.edit_json(|v| {
                v["video"]["lens"]["enabled"] = json!(false);
                v["video"]["lens"]["preset"] = json!("off");
            })
        } else {
            let Some((_, vals)) = LENS_PRESETS.iter().find(|(n, _)| *n == name) else {
                return Handled::err(ApiError::invalid_value(
                    "lens preset must be off, webcam, phone or portrait",
                ));
            };
            let (vals, name) = (*vals, name.to_string());
            self.edit_json(|v| {
                let l = &mut v["video"]["lens"];
                l["distortion"] = json!(vals[0]);
                l["zoom"] = json!(vals[1]);
                l["vignette"] = json!(vals[2]);
                l["sharpen"] = json!(vals[3]);
                l["preset"] = json!(name);
            })
        };
        if let Err(e) = self.apply_changes(before, &patch) {
            return Handled::err(e);
        }
        Handled::ok(json!({"ok": true})).with_patch(patch)
    }
}

impl<P: Platform> Backend for Core<P> {
    fn hello(&self) -> HelloInfo {
        self.platform.info()
    }

    fn handle(&mut self, m: &Method) -> Handled {
        match m {
            Method::Hello(_) => Handled::err(ApiError::invalid_params("hello was already sent")),
            Method::StateGet => Handled::ok(self.state.to_value()),
            Method::Set(item) => self.set_many(std::slice::from_ref(item), false),
            Method::SetMany(items) => self.set_many(items, true),
            Method::LensPreset { name } => self.lens_preset(name),
            Method::StreamStart => {
                if let Err(e) = self.can_open_camera() {
                    return Handled::err(e);
                }
                let r = self.edit(|p, st| p.start_stream(st).map(|_| json!({"ok": true})));
                self.done(r)
            }
            Method::StreamStop => {
                let keep_preview = self.capture_held && self.state.stream.capturing;
                let r = self.edit(|p, st| {
                    if keep_preview {
                        p.stop_publishing(st);
                    } else {
                        p.stop_stream(st);
                    }
                    Ok(json!({"ok": true}))
                });
                self.done(r)
            }
            Method::CaptureStart => {
                if let Err(e) = self.can_open_camera() {
                    return Handled::err(e);
                }
                let open = self.state.stream.capturing;
                let r = self.edit(|p, st| {
                    if !open {
                        p.start_capture(st)?;
                    }
                    Ok(json!({"ok": true}))
                });
                self.capture_held |= r.is_ok();
                self.done(r)
            }
            Method::CaptureStop => {
                // no camera, nothing to publish either
                self.capture_held = false;
                let r = self.edit(|p, st| {
                    p.stop_stream(st);
                    Ok(json!({"ok": true}))
                });
                self.done(r)
            }
            Method::CameraRefresh => {
                let r = self.edit(|p, st| {
                    p.refresh_cameras(st);
                    Ok(json!({"ok": true}))
                });
                self.done(r)
            }
            Method::CameraSelect { device } => self.set_many(
                &[SetItem {
                    path: "/video/camera".into(),
                    value: json!(device),
                }],
                false,
            ),
            Method::CameraProbe { url } => {
                if parse_address(&url.0).is_none() {
                    return Handled::err(ApiError::invalid_value(BAD_ADDRESS));
                }
                match self.platform.probe_camera(url) {
                    Ok((ok, message)) => Handled::ok(json!({"ok": ok, "message": message})),
                    Err(e) => Handled::err(e),
                }
            }
            Method::CameraAdd { name, url } => {
                if parse_address(&url.0).is_none() {
                    return Handled::err(ApiError::invalid_value(BAD_ADDRESS));
                }
                let name = name.trim();
                if !net_label_ok(name) || name.chars().count() > 60 {
                    return Handled::err(ApiError::invalid_value(
                        "the name must be short and must not contain an address",
                    ));
                }
                let r = self.edit(|p, st| {
                    p.add_camera(st, name, url)
                        .map(|(id, label)| json!({"id": id, "label": label}))
                });
                self.done(r)
            }
            Method::CameraRemove { id } => {
                if !self
                    .state
                    .cameras
                    .iter()
                    .any(|c| c.id == *id && c.kind == "network")
                {
                    return Handled::err(ApiError::invalid_value("unknown network camera"));
                }
                let r = self.edit(|p, st| p.remove_camera(st, id).map(|_| json!({"ok": true})));
                self.done(r)
            }
            Method::PreviewConfigure(c) => match self.clamp_preview(c) {
                Ok(c) => Handled::ok(
                    json!({"max_fps": c.max_fps, "max_width": c.max_width, "format": c.format, "compare": c.compare}),
                ),
                Err(e) => Handled::err(e),
            },
            Method::EnginePrepare { only } => {
                if let Some(only) = only {
                    if let Some(bad) = only
                        .iter()
                        .find(|id| !self.state.prepare.engines.iter().any(|e| &e.id == *id))
                    {
                        return Handled::err(ApiError::invalid_value(format!(
                            "unknown engine {bad}"
                        )));
                    }
                }
                if !self.state.prepare.needed {
                    return Handled::ok(json!({"ok": true, "started": false}));
                }
                let r = self.edit(|p, st| {
                    p.prepare(st, only.as_deref())
                        .map(|started| json!({"ok": true, "started": started}))
                });
                self.done(r)
            }
            Method::EngineCancelPrepare => {
                let r = self.edit(|p, st| {
                    p.cancel_prepare(st);
                    Ok(json!({"ok": true}))
                });
                self.done(r)
            }
            Method::BackgroundImage { path } => {
                let lower = path.to_ascii_lowercase();
                if path.is_empty()
                    || ![".png", ".jpg", ".jpeg", ".webp"]
                        .iter()
                        .any(|e| lower.ends_with(e))
                {
                    return Handled::err(ApiError::invalid_value(
                        "background image must be a png, jpg or webp file",
                    ));
                }
                let cached = match self.platform.cache_background(path) {
                    Ok(c) => c,
                    Err(e) => return Handled::err(e),
                };
                let before = self.state.clone();
                let patch = self.edit_json(|v| v["video"]["background"]["image"] = json!(cached));
                if let Err(e) = self.apply_changes(before, &patch) {
                    return Handled::err(e);
                }
                Handled::ok(json!({"ok": true, "image": cached})).with_patch(patch)
            }
            Method::LogsTail { lines } => {
                Handled::ok(json!({"lines": self.platform.logs(*lines as usize)}))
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
                let r = self.edit(|p, st| p.recording_start(st).map(|_| json!({"ok": true})));
                self.done(r)
            }
            Method::RecordingStop => {
                if self.state.recording.state != "recording" {
                    return Handled::err(ApiError::new(
                        ErrorCode::Unavailable,
                        "no recording is running",
                    ));
                }
                let r = self.edit(|p, st| p.recording_stop(st).map(|_| json!({"ok": true})));
                self.done(r)
            }
            Method::ConfigReload => {
                let before = self.state.clone();
                let r = self.edit(|p, st| p.reload_config(st).map(|_| json!({"ok": true})));
                match r {
                    Ok((v, patch)) => {
                        if let Err(e) = self.apply_changes(before, &patch) {
                            return Handled::err(e);
                        }
                        Handled::ok(v).with_patch(patch)
                    }
                    Err(e) => Handled::err(e),
                }
            }
            Method::Shutdown => {
                let mut h = Handled::ok(json!({"ok": true}));
                h.shutdown = true;
                h
            }
        }
    }

    fn tick(&mut self) -> (Vec<PatchOp>, Vec<Event>) {
        let before = self.state.to_value();
        let events = self.platform.tick(&mut self.state);
        (diff(&before, &self.state.to_value()), events)
    }

    fn frame(&mut self, max_width: u32, t: f32) -> Option<Frame> {
        self.platform.frame(&self.state, max_width, t)
    }

    fn raw_frame(&mut self, max_width: u32, t: f32) -> Option<Frame> {
        self.platform.raw_frame(&self.state, max_width, t)
    }
}
