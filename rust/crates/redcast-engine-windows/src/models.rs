//! The matting models: where they live, and how they are fetched. On Windows this is the whole "prepare" step
//! (DirectML compiles nothing ahead of time), so it is what `prepare` and `engine.ready` describe.
//!
//! RobustVideoMatting v1.0.0 (public): MobileNetV3 is small and fast; ResNet50 cuts hair and thin outlines more
//! precisely and is what the Quality mode uses. Both are fetched on first run. The two single-frame models of the
//! original app (IS-Net: any object; BiRefNet: best edges, much slower) are fetched when they are first chosen.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    MobileNet,
    ResNet50,
    IsNet,
    BiRefNet,
}

impl Model {
    pub const ALL: [Model; 4] = [
        Model::MobileNet,
        Model::ResNet50,
        Model::IsNet,
        Model::BiRefNet,
    ];

    /// Single-frame models: no recurrent state, a fixed square input, much slower than RVM.
    pub fn single_frame(self) -> bool {
        matches!(self, Model::IsNet | Model::BiRefNet)
    }

    /// Side of the square input of a single-frame model.
    pub fn input_size(self) -> usize {
        1024
    }

    /// (mean, std) the single-frame model was trained with.
    pub fn normalisation(self) -> ([f32; 3], [f32; 3]) {
        match self {
            Model::BiRefNet => ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]),
            _ => ([0.5; 3], [1.0; 3]),
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Model::MobileNet => "rvm_mobilenetv3_fp32.onnx",
            Model::ResNet50 => "rvm_resnet50_fp32.onnx",
            Model::IsNet => "isnet-general-use.onnx",
            Model::BiRefNet => "BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx",
        }
    }

    fn url(self) -> String {
        match self {
            Model::IsNet | Model::BiRefNet => format!(
                "https://github.com/danielgatis/rembg/releases/download/v0.0.0/{}",
                self.file()
            ),
            _ => format!(
                "https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/{}",
                self.file()
            ),
        }
    }

    fn sha256(self) -> &'static str {
        match self {
            Model::MobileNet => "88d4531297118f595bf2fd60f6f566aec2e559393802d1f436c380f0cbbd2828",
            Model::ResNet50 => "25db300fcb6ee27f941a1b52c97856e8d1f13c7f35817f81a612f89af0e8a85c",
            Model::IsNet => "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a",
            Model::BiRefNet => "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
        }
    }

    /// Id and label in `/prepare/engines`.
    pub fn id(self) -> &'static str {
        match self {
            Model::MobileNet => "rvm-mobilenetv3",
            Model::ResNet50 => "rvm-resnet50",
            Model::IsNet => "isnet",
            Model::BiRefNet => "birefnet",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Model::MobileNet => "Person matting, fast model (15 MB)",
            Model::ResNet50 => "Person matting, detailed model (107 MB)",
            Model::IsNet => "General objects, IS-Net (179 MB)",
            Model::BiRefNet => "Best quality edges, BiRefNet (224 MB)",
        }
    }

    fn size_hint(self) -> f32 {
        match self {
            Model::MobileNet => 15_000_000.0,
            Model::ResNet50 => 107_000_000.0,
            Model::IsNet => 178_648_008.0,
            Model::BiRefNet => 224_005_088.0,
        }
    }
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("RedCast")
        .join("models")
}

pub fn path(m: Model) -> PathBuf {
    dir().join(m.file())
}

/// The file is there (it is only renamed into place once its checksum matched, so this is cheap and safe).
pub fn exists(m: Model) -> bool {
    path(m).is_file()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The file exists and its SHA-256 matches.
pub fn ok(m: Model) -> bool {
    let Ok(mut f) = std::fs::File::open(path(m)) else {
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
    hex(&h.finalize()) == m.sha256()
}

/// Download one model, checking the hash, reporting progress 0..1. Writes to a temporary file first.
pub fn download(m: Model, mut progress: impl FnMut(f32)) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let resp = ureq::get(&m.url())
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let total: f32 = resp
        .header("Content-Length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(m.size_hint());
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
    if hex(&Sha256::digest(&data)) != m.sha256() {
        return Err("the downloaded model does not match its checksum".into());
    }
    let tmp = path(m).with_extension("part");
    std::fs::write(&tmp, &data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path(m)).map_err(|e| e.to_string())?;
    progress(1.0);
    Ok(())
}
