//! `EngineState` (API section 4): what the UI renders.
//!
//! Enum-like fields are plain strings on purpose: a newer engine may add a value and an older UI must
//! still deserialize the whole state. The allowed values live in [`crate::paths`].
//! Every struct is `#[serde(default)]` (unknown fields are ignored, missing ones fall back).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

macro_rules! model {
    ($(#[$m:meta])* pub struct $name:ident { $($(#[$fm:meta])* pub $f:ident : $t:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
        #[serde(default)]
        pub struct $name { $($(#[$fm])* pub $f: $t),* }
    };
}

model!(
    pub struct Gpu {
        pub name: String,
        pub backend: String,
        pub precision: String,
        pub vram_mb: i64,
    }
);
model!(
    pub struct ModeInfo {
        pub key: String,
        pub available: bool,
        pub reason: String,
    }
);
model!(
    pub struct Engine {
        pub name: String,
        pub version: String,
        pub platform: String,
        pub gpu: Gpu,
        pub ready: bool,
        pub features: Vec<String>,
        pub modes: Vec<ModeInfo>,
    }
);
model!(
    pub struct Vcam {
        pub name: String,
        pub live: bool,
    }
);
model!(
    /// The local motion-JPEG address other programs (OBS) can read while publishing.
    pub struct Bridge {
        /// empty when the engine has no bridge
        pub url: String,
        /// programs connected to it now
        pub clients: i64,
    }
);
model!(
    pub struct Stream {
        /// the camera is open and the preview runs
        pub capturing: bool,
        /// the picture is being published to other programs
        pub running: bool,
        pub fps: f64,
        pub latency_ms: f64,
        pub vcam: Vcam,
        pub bridge: Bridge,
        pub width: i64,
        pub height: i64,
        pub cpu_mode: bool,
        pub engine_provider: String,
    }
);
model!(
    pub struct Stats {
        pub gpu_pct: f64,
        pub cpu_pct: f64,
        pub compiles_live: i64,
    }
);
model!(
    pub struct CameraMode {
        pub w: i64,
        pub h: i64,
        pub fps: Vec<i64>,
    }
);
model!(
    pub struct Camera {
        pub id: String,
        pub label: String,
        /// `usb`, `network` or `bridge`
        pub kind: String,
        /// `ok`, `busy` or `error`
        pub health: String,
        pub modes: Vec<CameraMode>,
    }
);
model!(
    pub struct PrepEngine {
        pub id: String,
        pub label: String,
        /// `done`, `running`, `waiting` or `failed`
        pub state: String,
    }
);
model!(
    pub struct Prepare {
        pub needed: bool,
        pub progress: f64,
        pub engines: Vec<PrepEngine>,
    }
);

model!(
    pub struct Quality {
        /// `quality`, `balanced`, `fast` or `auto`
        pub mode: String,
        pub preset: String,
        /// `fp16` or `fp32`
        pub precision: String,
    }
);
model!(
    pub struct Edge {
        pub dilate_size: i64,
        pub blur_size: i64,
        pub sigmoid_strength: f64,
        pub sigmoid_midpoint: f64,
    }
);
model!(
    pub struct Background {
        pub enabled: bool,
        /// `blur`, `replace` or `remove`
        pub mode: String,
        pub image: String,
        pub blur_intensity: f64,
        pub blur_dim: f64,
        pub blur_desaturate: f64,
        /// `gaussian` (one soft blur for the whole room) or `lens` (blur grows with distance, disc-shaped bokeh)
        pub blur_kind: String,
        pub edge: Edge,
        pub edge_refine: bool,
    }
);
model!(
    pub struct AutoFrame {
        pub enabled: bool,
        pub zoom: f64,
        pub mode: String,
    }
);
model!(
    pub struct EyeContact {
        pub enabled: bool,
        pub intensity: f64,
        pub mode: String,
        pub status: String,
    }
);
model!(
    pub struct Relighting {
        pub enabled: bool,
        pub intensity: f64,
    }
);
model!(
    pub struct Beauty {
        pub enabled: bool,
        pub preset: String,
        pub skin_smooth: f64,
        pub denoise: f64,
        pub enhance: f64,
        pub sharpen: f64,
        pub edge_darken: f64,
    }
);
model!(
    pub struct Lens {
        pub enabled: bool,
        /// read-only: `webcam`, `phone`, `portrait`, `custom` or `off`
        pub preset: String,
        pub distortion: f64,
        pub zoom: f64,
        pub vignette: f64,
        pub sharpen: f64,
    }
);
model!(
    pub struct Advanced {
        pub ema_weight: f64,
        pub skip_interval: i64,
    }
);
model!(
    pub struct Video {
        pub camera: String,
        pub width: i64,
        pub height: i64,
        pub fps: i64,
        pub mirror: bool,
        pub shutter: String,
        pub output_format: String,
        pub vcam_device: String,
        pub model: String,
        pub quality: Quality,
        pub background: Background,
        pub auto_frame: AutoFrame,
        pub eye_contact: EyeContact,
        pub relighting: Relighting,
        pub beauty: Beauty,
        pub lens: Lens,
        pub advanced: Advanced,
    }
);

model!(
    pub struct AudioDevice {
        pub id: String,
        pub label: String,
    }
);
model!(
    pub struct AudioDevices {
        pub inputs: Vec<AudioDevice>,
        pub outputs: Vec<AudioDevice>,
    }
);
model!(
    pub struct VoiceFx {
        pub enabled: bool,
        pub use_gpu: bool,
        pub preset: String,
        pub bass_boost: f64,
        pub treble: f64,
        pub warmth: f64,
        pub compression: f64,
        pub gate_threshold: f64,
        pub gain: f64,
    }
);
model!(
    pub struct Audio {
        pub mic: String,
        pub speaker: String,
        pub devices: AudioDevices,
        pub noise_removal: bool,
        pub noise_intensity: f64,
        pub noise_engine: String,
        pub speaker_denoise: bool,
        pub voice_fx: VoiceFx,
        pub level_db: f64,
    }
);
model!(
    pub struct Recording {
        /// `idle`, `recording` or `finalizing`
        pub state: String,
        pub has_audio: bool,
        pub last_path: String,
        pub error: String,
    }
);
model!(
    pub struct HotkeyStatus {
        pub active: bool,
        pub error: String,
        pub display: BTreeMap<String, String>,
    }
);
model!(
    pub struct Hotkeys {
        pub enabled: bool,
        pub toggle_background: String,
        pub toggle_auto_frame: String,
        pub toggle_eye_contact: String,
        pub toggle_mirror: String,
        pub toggle_mic_noise: String,
        pub status: HotkeyStatus,
    }
);
model!(
    pub struct App {
        pub language: String,
        pub autostart: bool,
        pub minimize_on_close: bool,
        pub check_updates: bool,
        pub auto_idle: bool,
        pub compute_gpu: i64,
        pub compute_focus: String,
    }
);

model!(
    pub struct EngineState {
        pub api: u32,
        pub engine: Engine,
        pub stream: Stream,
        pub stats: Stats,
        pub cameras: Vec<Camera>,
        pub prepare: Prepare,
        pub video: Video,
        pub audio: Audio,
        pub recording: Recording,
        pub hotkeys: Hotkeys,
        pub app: App,
    }
);

impl EngineState {
    /// A state holding the defaults of `core/config.py` (not the illustrative values of API section 4).
    /// Engine facts (gpu, cameras, devices) are empty; a real engine or the mock fills them in.
    pub fn config_defaults() -> EngineState {
        let v = json!({
            "api": crate::API_VERSION,
            "engine": { "name": "", "version": "", "platform": "", "gpu": { "name": "", "backend": "", "precision": "fp16", "vram_mb": 0 },
                        "ready": false, "features": [], "modes": [] },
            "stream": { "capturing": false, "running": false, "fps": 0.0, "latency_ms": 0.0, "vcam": { "name": "RedCast Camera", "live": false },
                        "bridge": { "url": "", "clients": 0 },
                        "width": 1280, "height": 720, "cpu_mode": false, "engine_provider": "" },
            "stats": { "gpu_pct": 0.0, "cpu_pct": 0.0, "compiles_live": 0 },
            "cameras": [],
            "prepare": { "needed": false, "progress": 1.0, "engines": [] },
            "video": {
                "camera": "", "width": 1280, "height": 720, "fps": 30, "mirror": true, "shutter": "auto",
                "output_format": "YUY2", "vcam_device": "", "model": "rvm",
                "quality": { "mode": "quality", "preset": "quality", "precision": "fp16" },
                "background": { "enabled": false, "mode": "blur", "image": "",
                                "blur_intensity": 0.7, "blur_dim": 0.0, "blur_desaturate": 0.0,
                                "blur_kind": "gaussian",
                                "edge": { "dilate_size": 3, "blur_size": 5, "sigmoid_strength": 14.0, "sigmoid_midpoint": 0.45 },
                                "edge_refine": true },
                "auto_frame": { "enabled": false, "zoom": 1.5, "mode": "center" },
                "eye_contact": { "enabled": false, "intensity": 0.35, "mode": "natural", "status": "" },
                "relighting": { "enabled": false, "intensity": 0.6 },
                "beauty": { "enabled": false, "preset": "natural", "skin_smooth": 0.5, "denoise": 0.3, "enhance": 0.4, "sharpen": 0.3, "edge_darken": 0.2 },
                "lens": { "enabled": false, "preset": "custom", "distortion": 0.0, "zoom": 1.0, "vignette": 0.0, "sharpen": 0.0 },
                "advanced": { "ema_weight": 0.0, "skip_interval": 1 }
            },
            "audio": { "mic": "", "speaker": "", "devices": { "inputs": [], "outputs": [] },
                       "noise_removal": false, "noise_intensity": 1.0, "noise_engine": "auto", "speaker_denoise": false,
                       "voice_fx": { "enabled": false, "use_gpu": true, "preset": "Studio",
                                     "bass_boost": 0.15, "treble": 0.15, "warmth": 0.25, "compression": 0.7, "gate_threshold": 0.0, "gain": 0.05 },
                       "level_db": -90.0 },
            "recording": { "state": "idle", "has_audio": false, "last_path": "", "error": "" },
            "hotkeys": { "enabled": false, "toggle_background": "", "toggle_auto_frame": "", "toggle_eye_contact": "",
                         "toggle_mirror": "", "toggle_mic_noise": "", "status": { "active": false, "error": "", "display": {} } },
            "app": { "language": "en", "autostart": true, "minimize_on_close": true, "check_updates": true,
                     "auto_idle": true, "compute_gpu": 0, "compute_focus": "auto" }
        });
        serde_json::from_value(v).expect("config defaults match the state types")
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("state serializes")
    }

    /// Apply a patch received from the engine.
    pub fn apply_patch(
        &mut self,
        ops: &[crate::patch::PatchOp],
    ) -> Result<(), crate::patch::PatchError> {
        let mut v = self.to_value();
        crate::patch::apply(&mut v, ops)?;
        *self = serde_json::from_value(v)
            .map_err(|e| crate::patch::PatchError::Schema(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip_and_match_the_config_py_defaults() {
        let s = EngineState::config_defaults();
        let back: EngineState = serde_json::from_value(s.to_value()).unwrap();
        assert_eq!(s, back);
        // values copied from core/config.py
        assert!(!s.video.lens.enabled);
        assert_eq!(s.video.lens.preset, "custom");
        assert!(!s.video.background.enabled);
        assert_eq!(s.video.background.edge.sigmoid_strength, 14.0);
        assert_eq!(s.video.background.edge.sigmoid_midpoint, 0.45);
        assert_eq!(s.video.beauty.skin_smooth, 0.5);
        assert_eq!(s.video.auto_frame.zoom, 1.5);
        assert!(s.video.mirror);
    }

    #[test]
    fn unknown_fields_and_new_enum_values_do_not_break_deserialization() {
        let mut v = EngineState::config_defaults().to_value();
        v["video"]["background"]["mode"] = json!("a_future_mode");
        v["video"]["something_new"] = json!({"x": 1});
        let s: EngineState = serde_json::from_value(v).unwrap();
        assert_eq!(s.video.background.mode, "a_future_mode");
    }

    /// Every object key path, arrays and leaves ignored: the shape of a state.
    fn shape(v: &Value, prefix: &str, out: &mut std::collections::BTreeSet<String>) {
        if let Value::Object(m) = v {
            for (k, x) in m {
                let p = format!("{prefix}/{k}");
                out.insert(p.clone());
                shape(x, &p, out);
            }
        }
    }

    /// The Python engine writes a sample state (tests/fixtures/api_state_sample.json). It must have exactly
    /// the fields of the Rust types, or one side has drifted from API.md.
    #[test]
    fn python_engine_state_has_the_same_shape_as_the_rust_types() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/api_state_sample.json"
        );
        let text = std::fs::read_to_string(path)
            .expect("run tests/test_api_engine.py once to create the sample");
        let py: Value = serde_json::from_str(&text).unwrap();
        let typed: EngineState =
            serde_json::from_value(py.clone()).expect("python state fits the Rust types");
        let (mut a, mut b) = (Default::default(), Default::default());
        shape(&py, "", &mut a);
        shape(&typed.to_value(), "", &mut b);
        let only_py: Vec<_> = a.difference(&b).collect();
        let only_rust: Vec<_> = b.difference(&a).collect();
        assert!(
            only_py.is_empty(),
            "python sends fields the Rust types do not know: {only_py:?}"
        );
        assert!(
            only_rust.is_empty(),
            "python is missing fields the Rust types have: {only_rust:?}"
        );
        assert_eq!(typed.api, 1);
        let bad = redcast_paths_ok(&py);
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// Every settable path must exist in the Python state too, and its value must satisfy the spec.
    fn redcast_paths_ok(py: &Value) -> Vec<String> {
        crate::paths::SETTABLE
            .iter()
            .filter_map(|s| match py.pointer(s.path) {
                None => Some(format!("{} is missing from the python state", s.path)),
                Some(v) => s
                    .validate(v)
                    .err()
                    .map(|e| format!("python default for {} rejected: {e}", s.path)),
            })
            .collect()
    }

    #[test]
    fn missing_sections_fall_back_to_defaults() {
        let s: EngineState = serde_json::from_value(json!({"api": 1})).unwrap();
        assert_eq!(s.api, 1);
        assert_eq!(s.video.width, 0);
    }
}
