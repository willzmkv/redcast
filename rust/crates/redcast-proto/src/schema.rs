//! JSON Schema export. The committed file `schema/redcast-api-v1.schema.json` is what the Python server
//! validates incoming messages against; a test fails when it drifts from the Rust types.

use serde_json::{json, Value};

/// One document with a schema per top-level message type.
pub fn schema_document() -> Value {
    json!({
        "$comment": "Generated from redcast-proto. Regenerate with: UPDATE_SCHEMA=1 cargo test -p redcast-proto schema",
        "Request": schemars::schema_for!(crate::msg::Request),
        "Response": schemars::schema_for!(crate::msg::Response),
        "Event": schemars::schema_for!(crate::msg::Event),
        "ServerMessage": schemars::schema_for!(crate::msg::ServerMessage),
        "PatchOp": schemars::schema_for!(crate::patch::PatchOp),
        "EngineState": schemars::schema_for!(crate::state::EngineState),
        "SettablePaths": crate::paths::table_json(),
    })
}

/// The settable-path table as the Python engine reads it (`src/nvbroadcast/api/paths.json`), so the
/// ranges and enums have one source. Written next to the schema by the same command.
pub fn python_paths_json() -> String {
    serde_json::to_string_pretty(&crate::paths::table_json()).expect("table serializes")
        + "
"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare a generated file with the committed one; `UPDATE_SCHEMA=1` rewrites it instead.
    fn check_or_update(path: &str, fresh: &str, how: &str) {
        if std::env::var("UPDATE_SCHEMA").is_ok() {
            std::fs::create_dir_all(std::path::Path::new(path).parent().expect("parent")).unwrap();
            std::fs::write(path, fresh).unwrap();
            return;
        }
        let committed = std::fs::read_to_string(path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(committed == fresh, "{path} is out of date; run: {how}");
    }

    #[test]
    fn committed_schema_is_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/schema/redcast-api-v1.schema.json"
        );
        let fresh = serde_json::to_string_pretty(&schema_document()).unwrap() + "\n";
        check_or_update(
            path,
            &fresh,
            "UPDATE_SCHEMA=1 cargo test -p redcast-proto schema",
        );
    }

    #[test]
    fn python_paths_file_is_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/nvbroadcast/api/paths.json"
        );
        check_or_update(
            path,
            &python_paths_json(),
            "UPDATE_SCHEMA=1 cargo test -p redcast-proto schema",
        );
    }
}
