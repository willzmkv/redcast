//! Saved network cameras. The address of a phone camera can carry a password, so it is never written in the clear:
//! it is encrypted with the Windows user's key (DPAPI), which only this user on this PC can undo.
//!
//! `%APPDATA%\RedCast\network_cameras.json`: `[{"id": "net1", "name": "Phone camera", "url": "<base64 of the DPAPI blob>"}]`

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};

#[derive(Debug, Clone, PartialEq)]
pub struct NetCam {
    pub id: String,
    pub name: String,
    /// the address, in the clear, only in memory
    pub url: String,
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    }
}

fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe {
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
    }
    v
}

pub fn protect(plain: &str) -> Result<String, String> {
    let input = blob(plain.as_bytes());
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, PCWSTR::null(), None, None, None, 0, &mut out)
            .map_err(|e| format!("cannot encrypt: {e}"))?;
    }
    Ok(STANDARD.encode(take(out)))
}

pub fn unprotect(b64: &str) -> Result<String, String> {
    let bytes = STANDARD
        .decode(b64)
        .map_err(|e| format!("bad stored address: {e}"))?;
    let input = blob(&bytes);
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out)
            .map_err(|e| format!("cannot decrypt: {e}"))?;
    }
    String::from_utf8(take(out)).map_err(|e| e.to_string())
}

fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("RedCast")
        .join("network_cameras.json")
}

pub fn load() -> Vec<NetCam> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| {
            Some(NetCam {
                id: v.get("id")?.as_str()?.to_string(),
                name: v.get("name")?.as_str()?.to_string(),
                url: unprotect(v.get("url")?.as_str()?).ok()?,
            })
        })
        .collect()
}

pub fn save(cams: &[NetCam]) -> Result<(), String> {
    let items: Vec<Value> = cams
        .iter()
        .map(|c| Ok(json!({"id": c.id, "name": c.name, "url": protect(&c.url)?})))
        .collect::<Result<_, String>>()?;
    let p = path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, serde_json::to_string_pretty(&items).unwrap_or_default())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_round_trips_and_is_not_stored_in_the_clear() {
        let url = "http://user:secret@192.168.1.20:8080/video";
        let stored = protect(url).expect("encrypts");
        assert!(!stored.contains("secret") && !stored.contains("192.168"));
        assert_eq!(unprotect(&stored).expect("decrypts"), url);
    }
}
