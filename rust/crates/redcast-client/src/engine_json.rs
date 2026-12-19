//! `engine.json`: how a UI finds the engine and its token (API section 1). The token is a secret: it is never
//! logged, never part of a URL, and `EngineInfo`'s `Debug` hides it.

use redcast_proto::msg::Secret;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct EngineInfo {
    pub port: u16,
    pub token: Secret,
}

impl std::fmt::Debug for EngineInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EngineInfo {{ port: {}, token: <redacted> }}", self.port)
    }
}

#[derive(Deserialize)]
struct Raw {
    port: u16,
    token: String,
    #[serde(default)]
    api: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineJsonError {
    #[error("cannot read {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0} is not a valid engine.json")]
    Invalid(PathBuf),
    #[error("{0} is for api {1}, this UI speaks api 1")]
    Api(PathBuf, u32),
}

/// Where the engine writes it: `%LOCALAPPDATA%\RedCast\engine.json` on Windows,
/// `$XDG_RUNTIME_DIR/redcast/engine.json` elsewhere.
pub fn default_path() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_default();
        base.join("RedCast").join("engine.json")
    } else {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("redcast").join("engine.json")
    }
}

pub fn read(path: &Path) -> Result<EngineInfo, EngineJsonError> {
    let text =
        std::fs::read_to_string(path).map_err(|e| EngineJsonError::Read(path.to_path_buf(), e))?;
    let raw: Raw =
        serde_json::from_str(&text).map_err(|_| EngineJsonError::Invalid(path.to_path_buf()))?;
    if raw.api != 0 && raw.api != 1 {
        return Err(EngineJsonError::Api(path.to_path_buf(), raw.api));
    }
    Ok(EngineInfo {
        port: raw.port,
        token: Secret(raw.token),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_file_and_hides_the_token() {
        let dir = std::env::temp_dir().join(format!("redcast-ej-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("engine.json");
        std::fs::write(
            &p,
            r#"{"pid": 1, "port": 43117, "token": "s3cret", "api": 1}"#,
        )
        .unwrap();
        let info = read(&p).unwrap();
        assert_eq!(info.port, 43117);
        assert_eq!(info.token.0, "s3cret");
        assert!(!format!("{info:?}").contains("s3cret"));
        std::fs::write(&p, r#"{"port": 1, "token": "x", "api": 7}"#).unwrap();
        assert!(matches!(read(&p), Err(EngineJsonError::Api(_, 7))));
        std::fs::write(&p, "nope").unwrap();
        assert!(matches!(read(&p), Err(EngineJsonError::Invalid(_))));
        std::fs::remove_dir_all(&dir).ok();
    }
}
