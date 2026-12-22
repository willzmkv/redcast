//! Binds the Slint window to a RedCast engine through `redcast-client`.
//!
//! Engine -> UI: every `State` event is written into the window's properties (units converted: the UI uses
//! 0-100 style sliders, the API 0-1 and so on).
//! UI -> engine: the window reports a user change with `ui-changed(name)`; the change is compared with the last
//! known engine state and, when different, sent as an API call. Sliders are coalesced (latest value, 60 ms).
//! A rejected call reverts the controls to the engine's state and shows its message.

use crate::AppWindow;
use redcast_client::{Client, ConnectOptions, Event};
use redcast_proto::msg::{Method, PreviewConfig, Secret, SetItem};
use redcast_proto::state::{EngineState, Lens};
use serde_json::{json, Value};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel, Weak,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

const QUALITY: [&str; 5] = ["ultra", "quality", "balanced", "fast", "auto"];
const MODELS: [&str; 5] = ["rvm", "modnet", "isnet", "birefnet", "longpipe"];
const BLUR_KINDS: [&str; 2] = ["gaussian", "lens"];
const SHUTTERS: [&str; 3] = ["auto", "steady", "fast"];
const BG_MODES: [&str; 3] = ["blur", "replace", "remove"];
const LENS_LOOKS: [&str; 5] = ["off", "webcam", "phone", "portrait", "custom"];
/// What the looks 1 to 3 set: distortion, zoom, vignette, sharpen (the table in API.md).
const LENS_LOOK_VALUES: [[f64; 4]; 3] = [
    [0.45, 1.0, -0.2, 0.25],
    [0.85, 1.05, -0.3, 0.30],
    [0.5, 1.45, 0.2, 0.30],
];

/// The entry of the Look list that describes what is on the picture. The engine keeps the name of a look also while the
/// correction is off, and forgets it when it restarts, so the switch and the values decide, not the name.
fn lens_look(l: &Lens) -> usize {
    if !l.enabled {
        return 0;
    }
    let have = [l.distortion, l.zoom, l.vignette, l.sharpen];
    LENS_LOOK_VALUES
        .iter()
        .position(|v| v.iter().zip(&have).all(|(a, b)| (a - b).abs() < 0.005))
        .map_or(4, |i| i + 1)
}
const SLIDERS: [&str; 7] = ["blur", "dim", "desat", "dist", "zoom", "vig", "sharp"];
/// After the user touched a control, engine echoes for it are ignored this long (no fight while dragging).
const TOUCH_GRACE: Duration = Duration::from_millis(700);

thread_local! {
    static BINDING: RefCell<Option<Binding>> = const { RefCell::new(None) };
}

struct Binding {
    ui: Weak<AppWindow>,
    client: Client,
    state: EngineState,
    connected: bool,
    ever_connected: bool,
    /// the first time the engine is ready the window starts the preview by itself
    auto_started: bool,
    touched: HashMap<&'static str, Instant>,
    dirty: BTreeSet<&'static str>,
    flush: Timer,
    toast: Timer,
    reapply: Timer,
    camera_ids: Vec<String>,
    camera_labels: Vec<String>,
    sizes: Vec<(i64, i64, i64)>,
    size_labels: Vec<String>,
}

fn preview_config(compare: bool) -> PreviewConfig {
    PreviewConfig {
        max_fps: 30,
        max_width: 1280,
        format: "jpeg".into(),
        compare,
    }
}

/// What is really happening, in words: the header, and the title and detail next to the broadcast button. "Live" on a
/// camera device is only said when the engine reports one.
fn status_words(st: &EngineState) -> (&'static str, &'static str, String) {
    let s = &st.stream;
    if s.running && s.vcam.live {
        return (
            "Live on RedCast Camera",
            "Broadcasting",
            "to RedCast Camera".into(),
        );
    }
    if s.running {
        return match (s.bridge.url.is_empty(), s.bridge.clients) {
            (true, _) => (
                "Live, no output",
                "Broadcasting",
                "but this engine has no output yet".into(),
            ),
            (_, 0) => (
                "Live, nothing connected",
                "Broadcasting",
                "waiting for OBS (see Engine)".into(),
            ),
            (_, 1) => ("Live to OBS", "Broadcasting", "1 program connected".into()),
            (_, n) => (
                "Live to OBS",
                "Broadcasting",
                format!("{n} programs connected"),
            ),
        };
    }
    let header = if s.capturing {
        "Preview only"
    } else {
        "Camera off"
    };
    (header, "Not broadcasting", "Only you see this".into())
}

/// Connect the window to an engine. Call once, on the UI thread, before the event loop runs.
pub fn start(ui: &AppWindow, mut opts: ConnectOptions, auto_start: bool) {
    opts.preview = Some(preview_config(false));
    let (client, rx) = Client::connect(opts);
    let weak = ui.as_weak();
    BINDING.with(|b| {
        *b.borrow_mut() = Some(Binding {
            ui: weak.clone(),
            client,
            state: EngineState::default(),
            connected: false,
            ever_connected: false,
            auto_started: !auto_start,
            touched: HashMap::new(),
            dirty: BTreeSet::new(),
            flush: Timer::default(),
            toast: Timer::default(),
            reapply: Timer::default(),
            camera_ids: vec![],
            camera_labels: vec![],
            sizes: vec![],
            size_labels: vec![],
        });
    });
    ui.set_engine_status("Connecting to the engine...".into());
    ui.set_has_compare(false);
    ui.set_obs_url("".into());
    ui.set_status_text("Camera off".into());
    ui.set_demo(false);
    ui.on_ui_changed(|name| with(|b| b.ui_changed(name.as_str())));
    ui.on_pick_image(|| {
        // the dialog blocks, so it runs off the window thread; the engine call goes back through the event loop
        std::thread::spawn(|| {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Background picture")
                .add_filter("Pictures", &["png", "jpg", "jpeg", "webp"])
                .pick_file()
            else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let _ = slint::invoke_from_event_loop(move || {
                with(|b| {
                    b.client.call(Method::BackgroundImage { path });
                })
            });
        });
    });
    ui.on_add_source(|url| {
        let mut answer = String::new();
        with(|b| answer = b.add_source(url.as_str()));
        answer.into()
    });
    // events come from the client thread; apply them on the UI thread
    std::thread::spawn(move || {
        for ev in rx {
            if slint::invoke_from_event_loop(move || with(|b| b.on_event(ev))).is_err() {
                break;
            }
        }
    });
}

fn with(f: impl FnOnce(&mut Binding)) {
    BINDING.with(|b| {
        // busy means we are inside apply(): a change reported from there is our own echo, drop it
        if let Ok(mut g) = b.try_borrow_mut() {
            if let Some(b) = g.as_mut() {
                f(b);
            }
        }
    });
}

/// Send one request as the window would (self-test only: the window starts its preview by itself).
pub fn call(m: Method) {
    with(|b| {
        b.client.call(m);
    });
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.006
}

impl Binding {
    fn recent(&self, name: &str) -> bool {
        self.touched
            .get(name)
            .is_some_and(|t| t.elapsed() < TOUCH_GRACE)
    }

    /// The "Add a phone or network camera" dialog: check the address, then ask the engine to add it. The answer of
    /// the engine (an unsupported kind of address, a full disk) comes back as a toast. Returns the error to show in
    /// the dialog, or an empty string to close it.
    fn add_source(&mut self, url: &str) -> String {
        let url = url.trim();
        let lower = url.to_ascii_lowercase();
        if !["http://", "https://", "rtsp://", "rtsps://"]
            .iter()
            .any(|p| lower.starts_with(p))
        {
            return "The address must start with http:// (or https://). Your phone app shows it on its screen."
                .into();
        }
        // a label without the address: it is shown in the camera list
        let host = url
            .split("://")
            .nth(1)
            .and_then(|r| r.split(['/', '?', '#']).next())
            .and_then(|a| a.rsplit('@').next())
            .and_then(|h| h.split(':').next())
            .unwrap_or("");
        let name = if host.is_empty() {
            "Phone camera".to_string()
        } else {
            format!("Phone camera ({host})")
        };
        self.client.call(Method::CameraAdd {
            name,
            url: Secret(url.to_string()),
        });
        String::new()
    }

    fn on_event(&mut self, ev: Event) {
        let Some(ui) = self.ui.upgrade() else { return };
        match ev {
            Event::Connecting { .. } => {}
            Event::Connected { features, .. } => {
                self.connected = true;
                self.ever_connected = true;
                ui.set_has_compare(features.iter().any(|f| f == "compare"));
            }
            Event::State(st) => {
                self.state = *st;
                self.apply(&ui);
                if !self.auto_started
                    && self.state.engine.ready
                    && !self.state.stream.running
                    && !self.state.stream.capturing
                    && !self.state.cameras.is_empty()
                {
                    // there is no point in a camera app that waits for a click before showing the camera
                    self.auto_started = true;
                    let own_preview = self.state.engine.features.iter().any(|f| f == "capture");
                    // an older engine has one switch for the camera and the broadcast
                    self.client.call(if own_preview {
                        Method::CaptureStart
                    } else {
                        Method::StreamStart
                    });
                }
            }
            Event::Toast {
                level: _,
                key,
                args,
            } => self.show_toast(&ui, &toast_text(&key, &args)),
            Event::SetResult { result, .. } | Event::Reply { result, .. } => {
                if let Err(e) = result {
                    self.show_toast(&ui, &e.message);
                    self.touched.clear();
                    self.apply(&ui); // revert to what the engine really has
                }
            }
            Event::PreviewReady => {
                if let Some(f) = self.client.take_preview() {
                    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        &f.rgba, f.width, f.height,
                    );
                    ui.set_preview(Image::from_rgba8(buf));
                }
                if let Some(f) = self.client.take_raw_preview() {
                    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        &f.rgba, f.width, f.height,
                    );
                    ui.set_original(Image::from_rgba8(buf));
                }
            }
            Event::Disconnected { reason } => {
                self.connected = false;
                ui.set_engine_status(if self.ever_connected {
                    "Engine offline, reconnecting...".into()
                } else {
                    SharedString::from(format!("Waiting for the engine ({reason})"))
                });
            }
        }
    }

    fn show_toast(&mut self, ui: &AppWindow, text: &str) {
        ui.set_toast_text(text.into());
        let weak = self.ui.clone();
        self.toast
            .start(TimerMode::SingleShot, Duration::from_secs(5), move || {
                if let Some(u) = weak.upgrade() {
                    u.set_toast_text("".into());
                }
            });
    }

    /// Engine state -> window properties.
    fn apply(&mut self, ui: &AppWindow) {
        let st = &self.state;
        let v = &st.video;
        let bg = &v.background;
        let mut skipped = false;
        macro_rules! put {
            ($name:literal, $set:expr) => {
                if self.recent($name) {
                    skipped = true;
                } else {
                    $set;
                }
            };
        }
        put!("live", ui.set_live(st.stream.running));
        let (header, title, detail) = status_words(st);
        ui.set_status_text(header.into());
        ui.set_publish_title(title.into());
        ui.set_publish_detail(detail.into());
        ui.set_obs_url(st.stream.bridge.url.as_str().into());
        ui.set_obs_clients(st.stream.bridge.clients as i32);
        put!("bg-on", ui.set_bg_on(bg.enabled));
        put!(
            "bg-mode",
            ui.set_bg_mode(BG_MODES.iter().position(|m| *m == bg.mode).unwrap_or(0) as i32)
        );
        put!(
            "quality",
            ui.set_quality(
                QUALITY
                    .iter()
                    .position(|m| *m == v.quality.mode)
                    .unwrap_or(0) as i32
            )
        );
        put!(
            "shutter",
            ui.set_shutter(SHUTTERS.iter().position(|m| *m == v.shutter).unwrap_or(0) as i32)
        );
        put!(
            "blur-kind",
            ui.set_blur_kind(
                BLUR_KINDS
                    .iter()
                    .position(|m| *m == bg.blur_kind)
                    .unwrap_or(0) as i32
            )
        );
        put!(
            "model",
            ui.set_model(MODELS.iter().position(|m| *m == v.model).unwrap_or(0) as i32)
        );
        put!("lens-on", ui.set_lens_on(v.lens.enabled));
        put!("lens-look", ui.set_lens_look(lens_look(&v.lens) as i32));
        put!("frame-on", ui.set_frame_on(v.auto_frame.enabled));
        put!("eye-on", ui.set_eye_on(v.eye_contact.enabled));
        put!("relight-on", ui.set_relight_on(v.relighting.enabled));
        put!("beauty-on", ui.set_beauty_on(v.beauty.enabled));
        put!("mirror-on", ui.set_mirror_on(v.mirror));
        put!("blur", ui.set_blur((bg.blur_intensity * 100.0) as f32));
        let picture = std::path::Path::new(&bg.image)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.set_bg_image_name(picture.into());
        put!("dim", ui.set_dim_level((bg.blur_dim * 100.0) as f32));
        put!("desat", ui.set_desat((bg.blur_desaturate * 100.0) as f32));
        put!("soft", ui.set_soft(bg.edge.blur_size as f32));
        put!("dist", ui.set_dist((v.lens.distortion * 100.0) as f32));
        put!("zoom", ui.set_zoom((v.lens.zoom * 100.0) as f32));
        put!("vig", ui.set_vig((v.lens.vignette * 100.0) as f32));
        put!("sharp", ui.set_sharp((v.lens.sharpen * 100.0) as f32));

        // cameras
        let ids: Vec<String> = st.cameras.iter().map(|c| c.id.clone()).collect();
        let labels: Vec<String> = st.cameras.iter().map(|c| c.label.clone()).collect();
        if labels != self.camera_labels {
            ui.set_sources(ModelRc::new(VecModel::from(
                labels
                    .iter()
                    .map(|l| SharedString::from(l.as_str()))
                    .collect::<Vec<_>>(),
            )));
            self.camera_labels = labels;
        }
        self.camera_ids = ids;
        if self.recent("source-idx") {
            skipped = true;
        } else {
            ui.set_source_idx(
                self.camera_ids
                    .iter()
                    .position(|i| *i == v.camera)
                    .unwrap_or(0) as i32,
            );
        }
        // sizes of the selected camera: one entry per mode and fps
        let mut sizes = vec![];
        let mut size_labels = vec![];
        if let Some(cam) = st.cameras.iter().find(|c| c.id == v.camera) {
            for m in &cam.modes {
                for fps in &m.fps {
                    sizes.push((m.w, m.h, *fps));
                    size_labels.push(format!("{}p / {} fps", m.h, fps));
                }
            }
        }
        if size_labels != self.size_labels {
            ui.set_sizes(ModelRc::new(VecModel::from(
                size_labels
                    .iter()
                    .map(|l| SharedString::from(l.as_str()))
                    .collect::<Vec<_>>(),
            )));
            self.size_labels = size_labels;
        }
        self.sizes = sizes;
        if self.recent("size-idx") {
            skipped = true;
        } else {
            if let Some(i) = self
                .sizes
                .iter()
                .position(|s| *s == (v.width, v.height, v.fps))
            {
                ui.set_size_idx(i as i32);
            }
        }

        ui.set_mode_text(format!("{}x{} / {}", v.width, v.height, v.fps).into());
        ui.set_fps_text(format!("{:.1}", st.stream.fps).into());
        ui.set_latency_text(format!("{:.0}", st.stream.latency_ms).into());
        if !st.engine.gpu.name.is_empty() {
            let gb = if st.engine.gpu.vram_mb > 0 {
                format!(" / {:.1} GB", st.engine.gpu.vram_mb as f64 / 1024.0)
            } else {
                String::new()
            };
            ui.set_gpu_text(
                format!(
                    "{}   {}{}",
                    st.engine.gpu.name.replace("AMD Radeon ", ""),
                    st.engine.gpu.precision,
                    gb
                )
                .into(),
            );
        }
        let has = |f: &str| st.engine.features.iter().any(|x| x == f);
        ui.set_has_compare(has("compare"));
        ui.set_feat_bg(has("background"));
        ui.set_feat_frame(has("auto_frame"));
        ui.set_feat_eye(has("eye_contact"));
        ui.set_feat_relight(has("relighting"));
        ui.set_feat_beauty(has("beauty"));
        ui.set_feat_lens(has("lens"));
        let status = if !self.connected {
            "Engine offline, reconnecting...".to_string()
        } else if !st.engine.ready {
            format!(
                "Preparing engines {}%",
                (st.prepare.progress * 100.0).round() as i64
            )
        } else {
            String::new()
        };
        ui.set_engine_status(status.into());
        if skipped {
            // some echoes were ignored while the user was touching them: look again once that is over
            self.reapply.start(
                TimerMode::SingleShot,
                TOUCH_GRACE + Duration::from_millis(50),
                || {
                    with(|b| {
                        if let Some(ui) = b.ui.upgrade() {
                            b.apply(&ui);
                        }
                    })
                },
            );
        }
    }

    /// The window changed `name` because of the user (or an echo of our own `apply`, which compares equal and sends nothing).
    fn ui_changed(&mut self, name: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        if name == "compare" {
            // the raw picture is only sent while it is being looked at
            self.client
                .configure_preview(preview_config(ui.get_compare_on()));
            return;
        }
        let Some(name) = ALL.iter().copied().find(|n| *n == name) else {
            return;
        };
        if SLIDERS.contains(&name) || name == "soft" {
            if self.slider_value(&ui, name).is_some_and(|(_, want)| {
                self.state_slider(name)
                    .is_some_and(|have| close(want, have))
            }) {
                return;
            }
            self.touched.insert(name, Instant::now());
            self.dirty.insert(name);
            if !self.flush.running() {
                self.flush
                    .start(TimerMode::SingleShot, Duration::from_millis(60), || {
                        with(|b| b.flush_sliders())
                    });
            }
            return;
        }
        if let Some(calls) = self.plan(name, &ui) {
            self.touched.insert(name, Instant::now());
            for c in calls {
                self.client.call(c);
            }
        }
    }

    /// (api path, value in API units) of a slider as the window shows it.
    fn slider_value(&self, ui: &AppWindow, name: &str) -> Option<(&'static str, f64)> {
        Some(match name {
            "blur" => (
                "/video/background/blur_intensity",
                ui.get_blur() as f64 / 100.0,
            ),
            "dim" => (
                "/video/background/blur_dim",
                ui.get_dim_level() as f64 / 100.0,
            ),
            "desat" => (
                "/video/background/blur_desaturate",
                ui.get_desat() as f64 / 100.0,
            ),
            "soft" => (
                "/video/background/edge/blur_size",
                ui.get_soft().round() as f64,
            ),
            "dist" => ("/video/lens/distortion", ui.get_dist() as f64 / 100.0),
            "zoom" => ("/video/lens/zoom", ui.get_zoom() as f64 / 100.0),
            "vig" => ("/video/lens/vignette", ui.get_vig() as f64 / 100.0),
            "sharp" => ("/video/lens/sharpen", ui.get_sharp() as f64 / 100.0),
            _ => return None,
        })
    }

    fn state_slider(&self, name: &str) -> Option<f64> {
        let v = &self.state.video;
        Some(match name {
            "blur" => v.background.blur_intensity,
            "dim" => v.background.blur_dim,
            "desat" => v.background.blur_desaturate,
            "soft" => v.background.edge.blur_size as f64,
            "dist" => v.lens.distortion,
            "zoom" => v.lens.zoom,
            "vig" => v.lens.vignette,
            "sharp" => v.lens.sharpen,
            _ => return None,
        })
    }

    fn flush_sliders(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        for name in std::mem::take(&mut self.dirty) {
            let Some((path, value)) = self.slider_value(&ui, name) else {
                continue;
            };
            if self
                .state_slider(name)
                .is_some_and(|have| close(value, have))
            {
                continue;
            }
            self.touched.insert(name, Instant::now());
            let json = if name == "soft" {
                json!(value as i64)
            } else {
                json!(value)
            };
            self.client.set(path, json);
            // moving a lens slider asks for the correction: without this nothing would change on the picture
            if path.starts_with("/video/lens/") && !self.state.video.lens.enabled {
                self.client.set("/video/lens/enabled", json!(true));
            }
        }
    }

    /// API calls that make the engine match the window for a discrete control, or `None` when it already does.
    fn plan(&self, name: &str, ui: &AppWindow) -> Option<Vec<Method>> {
        let v = &self.state.video;
        let set = |path: &str, value: Value| {
            Method::Set(SetItem {
                path: path.to_string(),
                value,
            })
        };
        let toggle = |path: &str, want: bool, have: bool| {
            (want != have).then(|| vec![set(path, json!(want))])
        };
        match name {
            "live" => {
                let want = ui.get_live();
                (want != self.state.stream.running).then(|| {
                    vec![if want {
                        Method::StreamStart
                    } else {
                        Method::StreamStop
                    }]
                })
            }
            "bg-on" => toggle(
                "/video/background/enabled",
                ui.get_bg_on(),
                v.background.enabled,
            ),
            "lens-on" => {
                let l = &v.lens;
                let nothing_set =
                    l.distortion == 0.0 && l.zoom == 1.0 && l.vignette == 0.0 && l.sharpen == 0.0;
                let mut calls = toggle("/video/lens/enabled", ui.get_lens_on(), l.enabled)?;
                if ui.get_lens_on() && nothing_set {
                    // switched on for the first time: start from the look made for a webcam
                    calls.push(Method::LensPreset {
                        name: "webcam".into(),
                    });
                }
                Some(calls)
            }
            "frame-on" => toggle(
                "/video/auto_frame/enabled",
                ui.get_frame_on(),
                v.auto_frame.enabled,
            ),
            "eye-on" => toggle(
                "/video/eye_contact/enabled",
                ui.get_eye_on(),
                v.eye_contact.enabled,
            ),
            "relight-on" => toggle(
                "/video/relighting/enabled",
                ui.get_relight_on(),
                v.relighting.enabled,
            ),
            "beauty-on" => toggle(
                "/video/beauty/enabled",
                ui.get_beauty_on(),
                v.beauty.enabled,
            ),
            "mirror-on" => toggle("/video/mirror", ui.get_mirror_on(), v.mirror),
            "bg-mode" => {
                let want = *BG_MODES.get(ui.get_bg_mode() as usize)?;
                (want != v.background.mode)
                    .then(|| vec![set("/video/background/mode", json!(want))])
            }
            "shutter" => {
                let want = *SHUTTERS.get(ui.get_shutter() as usize)?;
                (want != v.shutter).then(|| vec![set("/video/shutter", json!(want))])
            }
            "blur-kind" => {
                let want = *BLUR_KINDS.get(ui.get_blur_kind() as usize)?;
                (want != v.background.blur_kind)
                    .then(|| vec![set("/video/background/blur_kind", json!(want))])
            }
            "model" => {
                let want = *MODELS.get(ui.get_model() as usize)?;
                (want != v.model).then(|| vec![set("/video/model", json!(want))])
            }
            "quality" => {
                let want = *QUALITY.get(ui.get_quality() as usize)?;
                (want != v.quality.mode).then(|| vec![set("/video/quality/mode", json!(want))])
            }
            "lens-look" => {
                let index = ui.get_lens_look() as usize;
                let want = *LENS_LOOKS.get(index)?;
                if index == lens_look(&v.lens) {
                    return None;
                }
                // `lens.preset` leaves the switch alone, so a look picked while the correction is off turns it on too
                let mut calls = Vec::new();
                if want != "off" && !v.lens.enabled {
                    calls.push(set("/video/lens/enabled", json!(true)));
                }
                // "custom" keeps the values that are there: nothing else to ask for
                if want != "custom" {
                    calls.push(Method::LensPreset {
                        name: want.to_string(),
                    });
                }
                (!calls.is_empty()).then_some(calls)
            }
            "source-idx" => {
                let id = self.camera_ids.get(ui.get_source_idx() as usize)?;
                (*id != v.camera).then(|| vec![Method::CameraSelect { device: id.clone() }])
            }
            "size-idx" => {
                let (w, h, fps) = *self.sizes.get(ui.get_size_idx() as usize)?;
                let mut calls = vec![];
                if (w, h) != (v.width, v.height) {
                    calls.push(Method::SetMany(vec![
                        SetItem {
                            path: "/video/width".into(),
                            value: json!(w),
                        },
                        SetItem {
                            path: "/video/height".into(),
                            value: json!(h),
                        },
                    ]));
                }
                if fps != v.fps {
                    calls.push(set("/video/fps", json!(fps)));
                }
                (!calls.is_empty()).then_some(calls)
            }
            _ => None,
        }
    }
}

const ALL: [&str; 24] = [
    "live",
    "bg-on",
    "bg-mode",
    "quality",
    "model",
    "blur-kind",
    "shutter",
    "lens-on",
    "lens-look",
    "frame-on",
    "eye-on",
    "relight-on",
    "beauty-on",
    "mirror-on",
    "blur",
    "dim",
    "desat",
    "soft",
    "dist",
    "zoom",
    "vig",
    "sharp",
    "source-idx",
    "size-idx",
];

fn toast_text(key: &str, args: &Value) -> String {
    let n = |k: &str| args.get(k).and_then(Value::as_i64).unwrap_or(0);
    match key {
        "camera.reconnecting" => format!("Camera lost, reconnecting ({} of {})", n("n"), n("of")),
        "camera.failed" => "The camera stopped. Check that no other app is using it.".to_string(),
        "camera.slow" => format!("The camera gives {} pictures per second instead of {}, probably because the room is dim. More light helps; Shutter on Steady keeps the rate, with a darker picture.", n("fps"), n("of")),
        "shutter.dark" => "Too little light for the Fast shutter: the picture is dark and the cut-out suffers. Use Steady, or put a light in front of you.".to_string(),
        "matting.failed" => "The AI model could not run on the GPU, so the picture is paused instead of showing your room.".to_string(),
        "model.download_failed" => "The AI model could not be downloaded. Check your connection and try again.".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slow_camera_message_carries_both_rates() {
        let text = toast_text("camera.slow", &json!({"fps": 15, "of": 30}));
        assert!(text.contains("15") && text.contains("30"), "{text}");
    }

    #[test]
    fn the_words_only_claim_what_is_true() {
        let mut st = EngineState::default();
        assert_eq!(status_words(&st).0, "Camera off");
        st.stream.capturing = true;
        assert_eq!(status_words(&st).0, "Preview only");
        st.stream.running = true;
        assert_eq!(status_words(&st).0, "Live, no output");
        st.stream.bridge.url = "http://127.0.0.1:1/x/".into();
        assert_eq!(status_words(&st).0, "Live, nothing connected");
        st.stream.bridge.clients = 1;
        assert_eq!(status_words(&st).0, "Live to OBS");
        assert_eq!(status_words(&st).2, "1 program connected");
        st.stream.vcam.live = true;
        assert_eq!(status_words(&st).0, "Live on RedCast Camera");
    }
}
