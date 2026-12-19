//! Settings on disk: one JSON object, API path -> value, for every settable path. The table in `redcast-proto`
//! decides what is valid, so a hand-edited or old file can never put the engine in an impossible state.

use redcast_proto::paths::SETTABLE;
use redcast_proto::state::EngineState;
use serde_json::{Map, Value};
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("RedCast")
}

fn file() -> PathBuf {
    dir().join("settings.json")
}

/// Settings that depend on the hardware found at start (the engine fixes them itself).
const HARDWARE_PATHS: [&str; 4] = [
    "/video/camera",
    "/video/width",
    "/video/height",
    "/video/fps",
];

/// Write every stored setting that is valid into `state`. Returns how many were applied.
pub fn load_into(state: &mut EngineState) -> usize {
    let Ok(text) = std::fs::read_to_string(file()) else {
        return 0;
    };
    let Ok(Value::Object(saved)) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    let mut v = state.to_value();
    let mut applied = 0;
    for spec in SETTABLE {
        if HARDWARE_PATHS.contains(&spec.path) {
            continue;
        }
        let Some(value) = saved.get(spec.path) else {
            continue;
        };
        let Ok(valid) = spec.validate(value) else {
            continue;
        };
        if let Some(slot) = v.pointer_mut(spec.path) {
            *slot = valid;
            applied += 1;
        }
    }
    if let Ok(s) = serde_json::from_value(v) {
        *state = s;
    }
    applied
}

/// Persist the current value of every settable path.
pub fn save(state: &EngineState) {
    let v = state.to_value();
    let mut out = Map::new();
    for spec in SETTABLE {
        if let Some(value) = v.pointer(spec.path) {
            out.insert(spec.path.to_string(), value.clone());
        }
    }
    let _ = std::fs::create_dir_all(dir());
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(out)) {
        // write to a temporary file and rename, so a crash never leaves half a file
        let tmp = file().with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, file());
        }
    }
}
