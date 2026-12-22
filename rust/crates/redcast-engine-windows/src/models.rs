//! The matting models: where they live, and how they are fetched. On Windows this is the whole "prepare" step
//! (DirectML compiles nothing ahead of time), so it is what `prepare` and `engine.ready` describe.
//!
//! RobustVideoMatting v1.0.0 (public): MobileNetV3 is small and fast; ResNet50 cuts hair and thin outlines more
//! precisely and is what the Quality mode uses. Both are fetched on first run. IS-Net (the single-frame model of the
//! original app: any foreground object) and MODNet (a light person matting network, Apache-2.0) are fetched when they
//! are first chosen. BiRefNet is offered as the *lite* network at 512x512 (about 0.1 s per matte); the original app's
//! 1024x1024 file takes seconds through DirectML. Longpipe XL is a fast person network for video calls.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    MobileNet,
    ResNet50,
    IsNet,
    ModNet,
    /// BiRefNet lite at 512x512: any subject, the most reliable shape, slow
    BiRefNet,
    /// Longpipe XL: people in video calls, needs to see a face
    Longpipe,
    /// Depth Anything V2 Small: not a matte, the distance of everything in the picture (for the lens blur)
    Depth,
}

impl Model {
    pub const ALL: [Model; 7] = [
        Model::MobileNet,
        Model::ResNet50,
        Model::IsNet,
        Model::ModNet,
        Model::Depth,
        Model::BiRefNet,
        Model::Longpipe,
    ];

    /// Single-frame models: no recurrent state, a fixed square input, much slower than RVM.
    pub fn single_frame(self) -> bool {
        matches!(
            self,
            Model::IsNet | Model::ModNet | Model::BiRefNet | Model::Longpipe
        )
    }

    /// Too slow to run in step with the camera: it gets its own thread and the picture uses its newest matte.
    pub fn on_worker(self) -> bool {
        matches!(self, Model::IsNet | Model::BiRefNet)
    }

    /// The matte needs the guided filter to close around the outline. Not BiRefNet: it follows brightness, and would
    /// open a white cap in front of a white wall again.
    pub fn needs_guided_filter(self) -> bool {
        matches!(self, Model::IsNet)
    }

    /// Size of the input of a single-frame model for a `w` x `h` frame: IS-Net takes a fixed 1024x1024 square (the
    /// frame is squeezed); MODNet keeps the shape, with the shortest side at 512 and both sides a multiple of 32.
    pub fn input_size(self, w: usize, h: usize) -> (usize, usize) {
        match self {
            Model::ModNet => {
                let r = 512.0 / w.min(h) as f32;
                // like the official MODNet demo: scale to 512 on the short side, then round each side down to 32
                let round = |v: usize| (((v as f32 * r) / 32.0).floor() as usize).max(1) * 32;
                (round(w), round(h))
            }
            Model::Depth => (518, 518),
            Model::BiRefNet => (512, 512),
            Model::Longpipe => (1280, 768),
            _ => (1024, 1024),
        }
    }

    /// (mean, std) the single-frame model was trained with.
    pub fn normalisation(self) -> ([f32; 3], [f32; 3]) {
        match self {
            Model::ModNet => ([0.5; 3], [0.5; 3]),
            Model::Depth | Model::BiRefNet => ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]),
            Model::Longpipe => ([0.0; 3], [1.0; 3]),
            _ => ([0.5; 3], [1.0; 3]),
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Model::MobileNet => "rvm_mobilenetv3_fp16.onnx",
            Model::ResNet50 => "rvm_resnet50_fp16.onnx",
            Model::IsNet => "isnet-general-use.onnx",
            Model::ModNet => "modnet.onnx",
            Model::Depth => "depth_anything_v2_small.onnx",
            Model::BiRefNet => "birefnet_lite_512_fp16.onnx",
            Model::Longpipe => "longpipe_xl_landscape.onnx",
        }
    }

    fn url(self) -> String {
        match self {
            Model::ModNet => {
                "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model.onnx".to_string()
            }
            Model::Depth => "https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/main/onnx/model.onnx".to_string(),
            Model::BiRefNet => "https://huggingface.co/shozebDev/birefnet-lite-512-onnx/resolve/a1ef059c89d8982b4b5f801915024d8e2d55ea87/onnx/model_fp16.onnx".to_string(),
            Model::Longpipe => "https://huggingface.co/Longpipe/longpipe/resolve/521aefefe13e238aeb8bab0916e6dfe2456bbdd1/onnx/xl/matting_landscape.onnx".to_string(),
            Model::IsNet => format!(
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
            Model::MobileNet => "6a0d5ce6cc17702613be548559879b4521ed424cfe14ddc48d1acaa44d616f64",
            Model::ResNet50 => "a9266f5046411d604bbff38e18c54bf8c70d85d93bbc400564697590f5712738",
            Model::IsNet => "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a",
            Model::ModNet => "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
            Model::Depth => "afb6a5c28f3b6bf1618c6e43f02073ef9dfdc70e937502d51603e57b0a1df10c",
            Model::BiRefNet => "cdcc278ab17011c8507c83f368935527a7cde826dec4dff7f3dc6e18474f4a81",
            Model::Longpipe => "9ee02f5a73df90d5b62af667eaf57ca85a4065e7fe676e845d4a28d410f56daa",
        }
    }

    /// The number format the network runs in.
    pub fn precision(self) -> &'static str {
        match self {
            Model::MobileNet | Model::ResNet50 | Model::BiRefNet => "fp16",
            _ => "fp32",
        }
    }

    /// Id and label in `/prepare/engines`.
    pub fn id(self) -> &'static str {
        match self {
            Model::MobileNet => "rvm-mobilenetv3",
            Model::ResNet50 => "rvm-resnet50",
            Model::IsNet => "isnet",
            Model::ModNet => "modnet",
            Model::Depth => "depth",
            Model::BiRefNet => "birefnet",
            Model::Longpipe => "longpipe",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Model::MobileNet => "Person matting, fast model (8 MB)",
            Model::ResNet50 => "Person matting, detailed model (54 MB)",
            Model::IsNet => "General objects, IS-Net (179 MB)",
            Model::ModNet => "Person matting, MODNet (26 MB)",
            Model::Depth => "Depth for the lens blur (99 MB)",
            Model::BiRefNet => "Any subject, BiRefNet lite (98 MB)",
            Model::Longpipe => "Person matting, Longpipe XL (29 MB)",
        }
    }

    fn size_hint(self) -> f32 {
        match self {
            Model::MobileNet => 7_503_483.0,
            Model::ResNet50 => 53_752_431.0,
            Model::IsNet => 178_648_008.0,
            Model::ModNet => 25_888_640.0,
            Model::Depth => 99_060_839.0,
            Model::BiRefNet => 98_451_949.0,
            Model::Longpipe => 29_198_204.0,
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
