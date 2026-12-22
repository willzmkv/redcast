//! The single table of settable paths (API Appendix B): type, range or enum, `config.toml` key, engine setter.
//! `set` validates against it; the UI generates slider limits from it. A test parses Appendix B out of
//! `docs/rust/API.md` and fails when the two drift.

use crate::msg::ApiError;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Int(i64, i64),
    Float(f64, f64),
    Enum(&'static [&'static str]),
    Str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathSpec {
    pub path: &'static str,
    pub kind: Kind,
    /// `config.toml` key, or `-` for runtime only
    pub config_key: &'static str,
    /// engine setter (Python today), or `config only`
    pub setter: &'static str,
}

const fn r(
    path: &'static str,
    kind: Kind,
    config_key: &'static str,
    setter: &'static str,
) -> PathSpec {
    PathSpec {
        path,
        kind,
        config_key,
        setter,
    }
}

use Kind::{Bool, Enum, Float, Int, Str};

const BEAUTY: &str = "set_beautify_param(name)";
const VOICE: &str = "set_voice_fx_param(name)";

pub static SETTABLE: &[PathSpec] = &[
    r("/video/camera", Str, "video.camera_device", "switch_camera"),
    r(
        "/video/width",
        Int(160, 7680),
        "video.width",
        "set_resolution",
    ),
    r(
        "/video/height",
        Int(120, 4320),
        "video.height",
        "set_resolution",
    ),
    r("/video/fps", Int(5, 60), "video.fps", "set_fps"),
    r("/video/mirror", Bool, "video.mirror", "set_mirror"),
    r(
        "/video/output_format",
        Enum(&["YUY2", "I420", "NV12"]),
        "video.output_format",
        "set_output_format",
    ),
    r(
        "/video/vcam_device",
        Str,
        "video.vcam_device",
        "set_vcam_device",
    ),
    r(
        "/video/shutter",
        Enum(&["auto", "steady", "fast"]),
        "video.shutter",
        "set_shutter",
    ),
    r(
        "/video/model",
        Enum(&["rvm", "isnet", "birefnet", "modnet", "longpipe"]),
        "video.model",
        "set_model",
    ),
    r(
        "/video/quality/mode",
        Enum(&["ultra", "quality", "balanced", "fast", "auto"]),
        "mode_key",
        "apply_mode_key",
    ),
    r(
        "/video/quality/preset",
        Str,
        "video.quality_preset",
        "set_quality",
    ),
    r(
        "/video/quality/precision",
        Enum(&["fp16", "fp32"]),
        "video.ai_precision",
        "set_precision",
    ),
    r(
        "/video/background/enabled",
        Bool,
        "video.background_removal",
        "set_bg_removal",
    ),
    r(
        "/video/background/mode",
        Enum(&["blur", "replace", "remove"]),
        "video.background_mode",
        "set_bg_mode",
    ),
    r(
        "/video/background/blur_intensity",
        Float(0.0, 1.0),
        "video.blur_intensity",
        "set_blur_intensity",
    ),
    r(
        "/video/background/blur_dim",
        Float(0.0, 1.0),
        "video.blur_dim",
        "set_blur_dim",
    ),
    r(
        "/video/background/blur_desaturate",
        Float(0.0, 1.0),
        "video.blur_desaturate",
        "set_blur_desaturate",
    ),
    r(
        "/video/background/blur_kind",
        Enum(&["gaussian", "lens"]),
        "video.blur_kind",
        "set_blur_kind",
    ),
    r(
        "/video/background/edge/dilate_size",
        Int(0, 15),
        "video.edge.dilate_size",
        "set_edge_param(\"dilate_size\")",
    ),
    r(
        "/video/background/edge/blur_size",
        Int(1, 25),
        "video.edge.blur_size",
        "set_edge_param(\"blur_size\")",
    ),
    r(
        "/video/background/edge/sigmoid_strength",
        Float(1.0, 40.0),
        "video.edge.sigmoid_strength",
        "set_edge_param(...)",
    ),
    r(
        "/video/background/edge/sigmoid_midpoint",
        Float(0.0, 1.0),
        "video.edge.sigmoid_midpoint",
        "set_edge_param(...)",
    ),
    r(
        "/video/background/edge_refine",
        Bool,
        "premium_edge_refine",
        "set_edge_refine",
    ),
    r(
        "/video/auto_frame/enabled",
        Bool,
        "video.auto_frame",
        "set_autoframe",
    ),
    r(
        "/video/auto_frame/zoom",
        Float(1.0, 3.0),
        "video.auto_frame_zoom",
        "set_autoframe_zoom",
    ),
    r(
        "/video/auto_frame/mode",
        Enum(&["center", "stable"]),
        "video.auto_frame_mode",
        "set_autoframe_mode",
    ),
    r(
        "/video/eye_contact/enabled",
        Bool,
        "video.eye_contact",
        "set_eye_contact",
    ),
    r(
        "/video/eye_contact/intensity",
        Float(0.0, 1.0),
        "video.eye_contact_intensity",
        "set_eye_contact_intensity",
    ),
    r(
        "/video/eye_contact/mode",
        Enum(&["natural", "gaze_lock"]),
        "video.eye_contact_mode",
        "set_eye_contact_mode",
    ),
    r(
        "/video/relighting/enabled",
        Bool,
        "video.relighting",
        "set_relighting",
    ),
    r(
        "/video/relighting/intensity",
        Float(0.0, 1.0),
        "video.relighting_intensity",
        "set_relighting_intensity",
    ),
    r(
        "/video/beauty/enabled",
        Bool,
        "video.beauty.enabled",
        "set_beautify",
    ),
    r(
        "/video/beauty/skin_smooth",
        Float(0.0, 1.0),
        "video.beauty.skin_smooth",
        BEAUTY,
    ),
    r(
        "/video/beauty/denoise",
        Float(0.0, 1.0),
        "video.beauty.denoise",
        BEAUTY,
    ),
    r(
        "/video/beauty/enhance",
        Float(0.0, 1.0),
        "video.beauty.enhance",
        BEAUTY,
    ),
    r(
        "/video/beauty/sharpen",
        Float(0.0, 1.0),
        "video.beauty.sharpen",
        BEAUTY,
    ),
    r(
        "/video/beauty/edge_darken",
        Float(0.0, 1.0),
        "video.beauty.edge_darken",
        BEAUTY,
    ),
    r(
        "/video/beauty/preset",
        Enum(&["natural", "broadcast", "glamour", "custom"]),
        "video.beauty.preset",
        "set_beautify_param(\"preset\")",
    ),
    r(
        "/video/lens/enabled",
        Bool,
        "video.lens_enabled",
        "set_lens",
    ),
    r(
        "/video/lens/distortion",
        Float(-1.0, 1.0),
        "video.lens_distortion",
        "set_lens_param(\"distortion\")",
    ),
    r(
        "/video/lens/zoom",
        Float(1.0, 2.5),
        "video.lens_zoom",
        "set_lens_param(\"zoom\")",
    ),
    r(
        "/video/lens/vignette",
        Float(-1.0, 1.0),
        "video.lens_vignette",
        "set_lens_param(\"vignette\")",
    ),
    r(
        "/video/lens/sharpen",
        Float(0.0, 1.0),
        "video.lens_sharpen",
        "set_lens_param(\"sharpen\")",
    ),
    r(
        "/video/advanced/ema_weight",
        Float(0.0, 0.5),
        "-",
        "set_ema_weight",
    ),
    r(
        "/video/advanced/skip_interval",
        Int(1, 10),
        "-",
        "set_skip_interval",
    ),
    r("/audio/mic", Str, "audio.mic_device", "set_microphone"),
    r(
        "/audio/speaker",
        Str,
        "audio.speaker_device",
        "set_speaker_device",
    ),
    r(
        "/audio/noise_removal",
        Bool,
        "audio.noise_removal",
        "set_noise_removal",
    ),
    r(
        "/audio/noise_intensity",
        Float(0.0, 1.0),
        "audio.noise_intensity",
        "set_noise_intensity",
    ),
    r(
        "/audio/noise_engine",
        Enum(&["auto", "rnnoise", "deepfilter"]),
        "audio.noise_engine",
        "set_noise_engine",
    ),
    r(
        "/audio/speaker_denoise",
        Bool,
        "audio.speaker_denoise",
        "set_speaker_denoise",
    ),
    r(
        "/audio/voice_fx/enabled",
        Bool,
        "audio.voice_fx_enabled",
        "set_voice_fx_enabled",
    ),
    r(
        "/audio/voice_fx/use_gpu",
        Bool,
        "audio.voice_fx_use_gpu",
        "set_voice_fx_use_gpu",
    ),
    r(
        "/audio/voice_fx/preset",
        Str,
        "audio.voice_fx_preset",
        "set_voice_fx_preset",
    ),
    r(
        "/audio/voice_fx/bass_boost",
        Float(-1.0, 1.0),
        "audio.voice_fx_bass_boost",
        VOICE,
    ),
    r(
        "/audio/voice_fx/treble",
        Float(-1.0, 1.0),
        "audio.voice_fx_treble",
        VOICE,
    ),
    r(
        "/audio/voice_fx/gain",
        Float(-1.0, 1.0),
        "audio.voice_fx_gain",
        VOICE,
    ),
    r(
        "/audio/voice_fx/warmth",
        Float(0.0, 1.0),
        "audio.voice_fx_warmth",
        VOICE,
    ),
    r(
        "/audio/voice_fx/compression",
        Float(0.0, 1.0),
        "audio.voice_fx_compression",
        VOICE,
    ),
    r(
        "/audio/voice_fx/gate_threshold",
        Float(0.0, 1.0),
        "audio.voice_fx_gate_threshold",
        VOICE,
    ),
    r(
        "/hotkeys/enabled",
        Bool,
        "hotkeys.enabled",
        "set_hotkeys_enabled",
    ),
    r(
        "/hotkeys/toggle_background",
        Str,
        "hotkeys.toggle_background",
        "set_hotkey_binding(name)",
    ),
    r(
        "/hotkeys/toggle_auto_frame",
        Str,
        "hotkeys.toggle_auto_frame",
        "set_hotkey_binding(name)",
    ),
    r(
        "/hotkeys/toggle_eye_contact",
        Str,
        "hotkeys.toggle_eye_contact",
        "set_hotkey_binding(name)",
    ),
    r(
        "/hotkeys/toggle_mirror",
        Str,
        "hotkeys.toggle_mirror",
        "set_hotkey_binding(name)",
    ),
    r(
        "/hotkeys/toggle_mic_noise",
        Str,
        "hotkeys.toggle_mic_noise",
        "set_hotkey_binding(name)",
    ),
    r(
        "/app/compute_gpu",
        Int(0, 15),
        "compute_gpu",
        "set_compute_gpu",
    ),
    r(
        "/app/compute_focus",
        Enum(&["auto", "gpu", "cpu"]),
        "compute_focus",
        "set_compute_focus",
    ),
    r("/app/auto_idle", Bool, "auto_idle", "set_auto_idle"),
    r("/app/autostart", Bool, "auto_start", "config only"),
    r(
        "/app/minimize_on_close",
        Bool,
        "minimize_on_close",
        "config only",
    ),
    r(
        "/app/check_updates",
        Bool,
        "check_for_updates",
        "config only",
    ),
    r(
        "/app/language",
        Enum(&["en", "pt-BR"]),
        "language",
        "config only",
    ),
];

/// Longest string a `Str` path accepts.
pub const MAX_STR_LEN: usize = 4096;

pub fn lookup(path: &str) -> Option<&'static PathSpec> {
    SETTABLE.iter().find(|s| s.path == path)
}

/// Width and height are only accepted together inside one `set.many` (API 2.1 rule 8).
pub fn is_resolution_path(path: &str) -> bool {
    path == "/video/width" || path == "/video/height"
}

impl PathSpec {
    /// Check `value` against the type and range. Returns the value as it will be stored: integers
    /// without a fraction become integers, floats become JSON floats. Never clamps.
    pub fn validate(&self, value: &Value) -> Result<Value, ApiError> {
        let bad = |what: String| ApiError::invalid_value(format!("{}: {what}", self.path));
        match self.kind {
            Bool => value
                .as_bool()
                .map(Value::Bool)
                .ok_or_else(|| bad("expected true or false".into())),
            Int(lo, hi) => {
                let n = value
                    .as_i64()
                    .or_else(|| {
                        value
                            .as_f64()
                            .filter(|f| f.fract() == 0.0 && f.abs() < 9.0e15)
                            .map(|f| f as i64)
                    })
                    .ok_or_else(|| bad("expected a whole number".into()))?;
                if n < lo || n > hi {
                    return Err(bad(format!("must be {lo}-{hi}")));
                }
                Ok(json!(n))
            }
            Float(lo, hi) => {
                let f = value
                    .as_f64()
                    .ok_or_else(|| bad("expected a number".into()))?;
                if !f.is_finite() || f < lo || f > hi {
                    return Err(bad(format!("must be {lo}..{hi}")));
                }
                Ok(json!(f))
            }
            Enum(values) => match value.as_str() {
                Some(s) if values.contains(&s) => Ok(Value::String(s.to_string())),
                _ => Err(bad(format!("must be one of {}", values.join(", ")))),
            },
            Str => match value.as_str() {
                Some(s) if s.len() <= MAX_STR_LEN => Ok(Value::String(s.to_string())),
                Some(_) => Err(bad(format!("longer than {MAX_STR_LEN} bytes"))),
                None => Err(bad("expected a string".into())),
            },
        }
    }
}

/// The table as JSON, for the UI (slider limits and dropdown values come from here).
pub fn table_json() -> Value {
    SETTABLE
        .iter()
        .map(|s| {
            let (ty, extra) = match s.kind {
                Bool => ("bool", json!({})),
                Int(a, b) => ("int", json!({"min": a, "max": b})),
                Float(a, b) => ("float", json!({"min": a, "max": b})),
                Enum(v) => ("enum", json!({"values": v})),
                Str => ("string", json!({})),
            };
            let mut o =
                json!({"path": s.path, "type": ty, "config_key": s.config_key, "setter": s.setter});
            if let (Some(o), Some(e)) = (o.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            o
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::ErrorCode;

    #[test]
    fn paths_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for s in SETTABLE {
            assert!(seen.insert(s.path), "duplicate {}", s.path);
        }
    }

    #[test]
    fn every_settable_path_exists_in_the_state() {
        let state = crate::state::EngineState::config_defaults().to_value();
        for s in SETTABLE {
            assert!(
                state.pointer(s.path).is_some(),
                "{} is not in EngineState",
                s.path
            );
        }
    }

    #[test]
    fn defaults_satisfy_their_own_specs() {
        let state = crate::state::EngineState::config_defaults().to_value();
        for s in SETTABLE {
            let v = state.pointer(s.path).unwrap();
            // the mic/speaker/camera strings are empty in the defaults, still valid strings
            s.validate(v)
                .unwrap_or_else(|e| panic!("{}: default {v} rejected: {e}", s.path));
        }
    }

    #[test]
    fn ranges_are_inclusive_and_never_clamp() {
        let z = lookup("/video/lens/zoom").unwrap();
        assert_eq!(z.validate(&json!(1)).unwrap(), json!(1.0));
        assert_eq!(z.validate(&json!(2.5)).unwrap(), json!(2.5));
        for bad in [
            json!(0.99),
            json!(2.51),
            json!("2"),
            json!(null),
            json!(true),
        ] {
            assert_eq!(
                z.validate(&bad).unwrap_err().code,
                ErrorCode::InvalidValue,
                "{bad}"
            );
        }
    }

    #[test]
    fn integers_accept_whole_floats_only() {
        let f = lookup("/video/fps").unwrap();
        assert_eq!(f.validate(&json!(30)).unwrap(), json!(30));
        assert_eq!(f.validate(&json!(30.0)).unwrap(), json!(30));
        assert!(f.validate(&json!(30.5)).is_err());
        assert!(f.validate(&json!(4)).is_err());
        assert!(f.validate(&json!(61)).is_err());
    }

    #[test]
    fn enums_and_strings() {
        let m = lookup("/video/background/mode").unwrap();
        assert!(m.validate(&json!("blur")).is_ok());
        assert!(m.validate(&json!("Blur")).is_err());
        let s = lookup("/audio/mic").unwrap();
        assert!(s.validate(&json!("x".repeat(MAX_STR_LEN + 1))).is_err());
        assert!(s.validate(&json!(3)).is_err());
    }

    /// Appendix B of API.md is the human-readable copy of [`SETTABLE`]; they must not drift.
    #[test]
    fn table_matches_appendix_b_of_api_md() {
        let md_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/rust/API.md");
        let md = std::fs::read_to_string(md_path).expect("docs/rust/API.md");
        let section = md.split("## Appendix B").nth(1).expect("Appendix B");
        let mut rows = 0;
        let mut seen = std::collections::BTreeSet::new();
        for line in section.lines().filter(|l| l.starts_with("| `/")) {
            let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
            assert!(cells.len() >= 4, "bad row {line}");
            let paths = expand_all(&ticks(cells[0]));
            let keys = ticks_or_text(cells[2]);
            let setters = ticks_or_text(cells[3]);
            for (i, p) in paths.iter().enumerate() {
                let (path, name) = p;
                let spec = lookup(path)
                    .unwrap_or_else(|| panic!("{path} is in API.md but not in SETTABLE"));
                let pick = |v: &Vec<String>| {
                    if v.len() == paths.len() {
                        v[i].clone()
                    } else {
                        v[0].clone()
                    }
                };
                let key = pick(&keys).replace("<name>", name);
                assert_eq!(spec.config_key, key, "{path}: config key");
                assert_eq!(spec.setter, pick(&setters), "{path}: setter");
                check_type(spec, cells[1]);
                assert!(seen.insert(path.clone()), "{path} listed twice in API.md");
                rows += 1;
            }
        }
        assert_eq!(
            rows,
            SETTABLE.len(),
            "paths in API.md vs SETTABLE: {:?}",
            SETTABLE
                .iter()
                .map(|s| s.path)
                .filter(|p| !seen.contains(*p))
                .collect::<Vec<_>>()
        );
    }

    fn ticks(cell: &str) -> Vec<String> {
        cell.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }
    fn ticks_or_text(cell: &str) -> Vec<String> {
        let t = ticks(cell);
        if t.is_empty() {
            vec![cell.to_string()]
        } else {
            t
        }
    }
    /// `/a/{b,c}/d` -> [(`/a/b/d`, `b`), (`/a/c/d`, `c`)]; plain paths give their last segment as the name
    fn expand_all(paths: &[String]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for p in paths {
            if let (Some(a), Some(b)) = (p.find('{'), p.find('}')) {
                for item in p[a + 1..b].split(',') {
                    out.push((
                        format!("{}{}{}", &p[..a], item, &p[b + 1..]),
                        item.to_string(),
                    ));
                }
            } else {
                out.push((p.clone(), p.rsplit('/').next().unwrap().to_string()));
            }
        }
        out
    }
    fn range(tok: &str) -> (f64, f64) {
        if let Some((a, b)) = tok.split_once("..") {
            return (a.parse().unwrap(), b.parse().unwrap());
        }
        let i = tok[1..]
            .find('-')
            .map(|i| i + 1)
            .unwrap_or_else(|| panic!("no range in {tok}"));
        (tok[..i].parse().unwrap(), tok[i + 1..].parse().unwrap())
    }
    fn check_type(spec: &PathSpec, cell: &str) {
        let letter = cell.chars().next().unwrap();
        let rest = cell[1..].trim();
        match (spec.kind, letter) {
            (Bool, 'b') | (Str, 's') => {}
            (Int(lo, hi), 'i') => {
                let (a, b) = range(rest.split_whitespace().next().unwrap());
                assert_eq!((lo as f64, hi as f64), (a, b), "{}: int range", spec.path);
            }
            (Float(lo, hi), 'f') => {
                let (a, b) = range(rest.split_whitespace().next().unwrap());
                assert_eq!((lo, hi), (a, b), "{}: float range", spec.path);
            }
            (Enum(values), 'e') => {
                let md: Vec<&str> = rest.split(',').map(str::trim).collect();
                assert_eq!(values.to_vec(), md, "{}: enum values", spec.path);
            }
            (k, l) => panic!("{}: table says {k:?}, API.md says `{l}`", spec.path),
        }
    }
}
