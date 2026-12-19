//! What an engine has to provide to be served.

use redcast_proto::msg::{ApiError, Event, PreviewConfig};
use redcast_proto::patch::PatchOp;
use serde_json::Value;

/// What one request produced. `patch` is sent as one `state.patch` event after the response.
#[derive(Debug)]
pub struct Handled {
    pub result: Result<Value, ApiError>,
    pub patch: Vec<PatchOp>,
    pub events: Vec<Event>,
    pub shutdown: bool,
}

impl Handled {
    pub fn ok(result: Value) -> Self {
        Self {
            result: Ok(result),
            patch: vec![],
            events: vec![],
            shutdown: false,
        }
    }
    pub fn err(e: ApiError) -> Self {
        Self {
            result: Err(e),
            patch: vec![],
            events: vec![],
            shutdown: false,
        }
    }
    pub fn with_patch(mut self, patch: Vec<PatchOp>) -> Self {
        self.patch = patch;
        self
    }
}

/// The answer to `hello`.
#[derive(Debug, Clone)]
pub struct HelloInfo {
    pub engine: String,
    pub version: String,
    pub features: Vec<String>,
    pub platform: String,
}

/// An RGBA8 picture. Frames are never stored by the server.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub trait Backend: Send + 'static {
    fn hello(&self) -> HelloInfo;
    fn handle(&mut self, method: &redcast_proto::msg::Method) -> Handled;
    /// One background step (about every 250 ms): returns the patch it caused and any events.
    fn tick(&mut self) -> (Vec<PatchOp>, Vec<Event>);

    /// Clamp a `preview.configure` request to what will be sent.
    fn clamp_preview(&self, c: &PreviewConfig) -> Result<PreviewConfig, ApiError> {
        if c.format != "jpeg" && c.format != "bgra8" {
            return Err(ApiError::invalid_value("format must be jpeg or bgra8"));
        }
        Ok(PreviewConfig {
            max_fps: c.max_fps.clamp(1, 60),
            max_width: c.max_width.clamp(160, 3840),
            format: c.format.clone(),
            compare: c.compare,
        })
    }

    /// The processed picture (what the virtual camera outputs), or `None` while nothing is live. `max_width`
    /// is a hint: a backend may return a wider frame, the server scales it down. `t` is seconds since start.
    fn frame(&mut self, max_width: u32, t: f32) -> Option<Frame>;

    /// The raw source, for compare. `None` when the engine has no such stream.
    fn raw_frame(&mut self, _max_width: u32, _t: f32) -> Option<Frame> {
        None
    }
}
