//! The matting model: where it lives, and how it is fetched. On Windows this is the whole "prepare" step (DirectML
//! compiles nothing ahead of time), so it is what `prepare` and `engine.ready` describe.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

pub const RVM_FILE: &str = "rvm_mobilenetv3_fp32.onnx";
pub const RVM_URL: &str = "https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp32.onnx";
pub const RVM_SHA256: &str = "88d4531297118f595bf2fd60f6f566aec2e559393802d1f436c380f0cbbd2828";

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("RedCast")
        .join("models")
}

pub fn rvm_path() -> PathBuf {
    dir().join(RVM_FILE)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The file exists and its SHA-256 matches.
pub fn rvm_ok() -> bool {
    let Ok(mut f) = std::fs::File::open(rvm_path()) else {
        return false;
    };
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    hex(&h.finalize()) == RVM_SHA256
}

/// Download the model, checking the hash, reporting progress 0..1. Writes to a temporary file first.
pub fn download_rvm(mut progress: impl FnMut(f32)) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let resp = ureq::get(RVM_URL)
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let total: f32 = resp
        .header("Content-Length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(15_000_000.0);
    let mut reader = resp.into_reader();
    let (mut data, mut buf) = (Vec::new(), vec![0u8; 256 * 1024]);
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress((data.len() as f32 / total).min(0.99));
    }
    if hex(&Sha256::digest(&data)) != RVM_SHA256 {
        return Err("the downloaded model does not match its checksum".into());
    }
    let tmp = rvm_path().with_extension("part");
    std::fs::write(&tmp, &data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, rvm_path()).map_err(|e| e.to_string())?;
    progress(1.0);
    Ok(())
}
