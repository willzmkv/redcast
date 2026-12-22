//! Wire envelope: requests, responses, events, error codes, and the typed method list.

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unauthorized,
    InvalidParams,
    InvalidValue,
    Unsupported,
    Busy,
    Unavailable,
    NotReady,
    CameraError,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidParams, message)
    }
    pub fn invalid_value(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidValue, message)
    }
}

/// client -> engine
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// engine -> client, answers exactly one request
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }
    pub fn err(id: u64, error: ApiError) -> Self {
        Self {
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// engine -> client, unsolicited (no id)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub event: String,
    #[serde(default)]
    pub data: Value,
}

impl Event {
    pub fn new(event: &str, data: Value) -> Self {
        Self {
            event: event.to_string(),
            data,
        }
    }
}

/// Any text frame the engine sends. A frame with an `event` key is an event, otherwise a response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ServerMessage {
    Event(Event),
    Response(Response),
}

/// A value that must never reach a log, an error message or the state (a camera url can hold credentials).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    #[serde(default)]
    pub client: String,
    pub api: u32,
    #[serde(default)]
    pub token: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetItem {
    pub path: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewConfig {
    pub max_fps: u32,
    pub max_width: u32,
    pub format: String,
    #[serde(default)]
    pub compare: bool,
}

/// Every method of API section 3, parsed and checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Method {
    Hello(Hello),
    StateGet,
    Set(SetItem),
    SetMany(Vec<SetItem>),
    LensPreset { name: String },
    StreamStart,
    StreamStop,
    CaptureStart,
    CaptureStop,
    CameraRefresh,
    CameraSelect { device: String },
    CameraProbe { url: Secret },
    CameraAdd { name: String, url: Secret },
    CameraRemove { id: String },
    PreviewConfigure(PreviewConfig),
    EnginePrepare { only: Option<Vec<String>> },
    EngineCancelPrepare,
    BackgroundImage { path: String },
    LogsTail { lines: u32 },
    RecordingStart,
    RecordingStop,
    ConfigReload,
    Shutdown,
}

fn params<T: DeserializeOwned>(method: &str, p: &Value) -> Result<T, ApiError> {
    // a missing `params` and `{}` are the same
    let p = if p.is_null() { json!({}) } else { p.clone() };
    serde_json::from_value(p).map_err(|e| ApiError::invalid_params(format!("{method}: {e}")))
}

#[derive(Deserialize)]
struct SetMany {
    items: Vec<SetItem>,
}
#[derive(Deserialize)]
struct Name {
    name: String,
}
#[derive(Deserialize)]
struct Device {
    device: String,
}
#[derive(Deserialize)]
struct Url {
    url: Secret,
}
#[derive(Deserialize)]
struct AddCam {
    name: String,
    url: Secret,
}
#[derive(Deserialize)]
struct Id {
    id: String,
}
#[derive(Deserialize)]
struct Only {
    #[serde(default)]
    only: Option<Vec<String>>,
}
#[derive(Deserialize)]
struct PathP {
    path: String,
}
#[derive(Deserialize)]
struct Lines {
    lines: u32,
}

impl Method {
    /// Parse a request. Unknown methods are `unsupported`; bad params are `invalid_params`.
    pub fn parse(method: &str, p: &Value) -> Result<Method, ApiError> {
        Ok(match method {
            "hello" => Method::Hello(params(method, p)?),
            "state.get" => Method::StateGet,
            "set" => Method::Set(params(method, p)?),
            "set.many" => Method::SetMany(params::<SetMany>(method, p)?.items),
            "lens.preset" => Method::LensPreset {
                name: params::<Name>(method, p)?.name,
            },
            "stream.start" => Method::StreamStart,
            "stream.stop" => Method::StreamStop,
            "capture.start" => Method::CaptureStart,
            "capture.stop" => Method::CaptureStop,
            "camera.refresh" => Method::CameraRefresh,
            "camera.select" => Method::CameraSelect {
                device: params::<Device>(method, p)?.device,
            },
            "camera.probe" => Method::CameraProbe {
                url: params::<Url>(method, p)?.url,
            },
            "camera.add" => {
                let a: AddCam = params(method, p)?;
                Method::CameraAdd {
                    name: a.name,
                    url: a.url,
                }
            }
            "camera.remove" => Method::CameraRemove {
                id: params::<Id>(method, p)?.id,
            },
            "preview.configure" => Method::PreviewConfigure(params(method, p)?),
            "engine.prepare" => Method::EnginePrepare {
                only: params::<Only>(method, p)?.only,
            },
            "engine.cancel_prepare" => Method::EngineCancelPrepare,
            "background.image" => Method::BackgroundImage {
                path: params::<PathP>(method, p)?.path,
            },
            "logs.tail" => Method::LogsTail {
                lines: params::<Lines>(method, p)?.lines,
            },
            "recording.start" => Method::RecordingStart,
            "recording.stop" => Method::RecordingStop,
            "config.reload" => Method::ConfigReload,
            "shutdown" => Method::Shutdown,
            other => {
                return Err(ApiError::new(
                    ErrorCode::Unsupported,
                    format!("unknown method {other}"),
                ))
            }
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Method::Hello(_) => "hello",
            Method::StateGet => "state.get",
            Method::Set(_) => "set",
            Method::SetMany(_) => "set.many",
            Method::LensPreset { .. } => "lens.preset",
            Method::StreamStart => "stream.start",
            Method::StreamStop => "stream.stop",
            Method::CaptureStart => "capture.start",
            Method::CaptureStop => "capture.stop",
            Method::CameraRefresh => "camera.refresh",
            Method::CameraSelect { .. } => "camera.select",
            Method::CameraProbe { .. } => "camera.probe",
            Method::CameraAdd { .. } => "camera.add",
            Method::CameraRemove { .. } => "camera.remove",
            Method::PreviewConfigure(_) => "preview.configure",
            Method::EnginePrepare { .. } => "engine.prepare",
            Method::EngineCancelPrepare => "engine.cancel_prepare",
            Method::BackgroundImage { .. } => "background.image",
            Method::LogsTail { .. } => "logs.tail",
            Method::RecordingStart => "recording.start",
            Method::RecordingStop => "recording.stop",
            Method::ConfigReload => "config.reload",
            Method::Shutdown => "shutdown",
        }
    }

    /// Methods a read-only (`?readonly=1`) client may call.
    pub fn allowed_read_only(&self) -> bool {
        matches!(
            self,
            Method::Hello(_) | Method::StateGet | Method::LogsTail { .. }
        )
    }

    /// The request that carries this method.
    pub fn to_request(&self, id: u64) -> Request {
        let params = match self {
            Method::Hello(h) => serde_json::to_value(h).unwrap_or(Value::Null),
            Method::Set(i) => json!({"path": i.path, "value": i.value}),
            Method::SetMany(items) => json!({"items": items}),
            Method::LensPreset { name } => json!({"name": name}),
            Method::CameraSelect { device } => json!({"device": device}),
            Method::CameraProbe { url } => json!({"url": url}),
            Method::CameraAdd { name, url } => json!({"name": name, "url": url}),
            Method::CameraRemove { id } => json!({"id": id}),
            Method::PreviewConfigure(c) => serde_json::to_value(c).unwrap_or(Value::Null),
            Method::EnginePrepare { only: Some(o) } => json!({"only": o}),
            Method::BackgroundImage { path } => json!({"path": path}),
            Method::LogsTail { lines } => json!({"lines": lines}),
            _ => json!({}),
        };
        Request {
            id,
            method: self.name().to_string(),
            params,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_method_round_trips_through_a_request() {
        let all = vec![
            Method::Hello(Hello {
                client: "t".into(),
                api: 1,
                token: Some(Secret("x".into())),
            }),
            Method::StateGet,
            Method::Set(SetItem {
                path: "/video/mirror".into(),
                value: json!(false),
            }),
            Method::SetMany(vec![SetItem {
                path: "/video/width".into(),
                value: json!(1280),
            }]),
            Method::LensPreset {
                name: "webcam".into(),
            },
            Method::StreamStart,
            Method::StreamStop,
            Method::CaptureStart,
            Method::CaptureStop,
            Method::CameraRefresh,
            Method::CameraSelect {
                device: "dev0".into(),
            },
            Method::CameraProbe {
                url: Secret("rtsp://u:p@h/s".into()),
            },
            Method::CameraAdd {
                name: "n".into(),
                url: Secret("rtsp://u:p@h/s".into()),
            },
            Method::CameraRemove { id: "net1".into() },
            Method::PreviewConfigure(PreviewConfig {
                max_fps: 30,
                max_width: 1280,
                format: "jpeg".into(),
                compare: false,
            }),
            Method::EnginePrepare { only: None },
            Method::EnginePrepare {
                only: Some(vec!["a".into()]),
            },
            Method::EngineCancelPrepare,
            Method::BackgroundImage { path: "/x".into() },
            Method::LogsTail { lines: 50 },
            Method::RecordingStart,
            Method::RecordingStop,
            Method::ConfigReload,
            Method::Shutdown,
        ];
        for m in all {
            let r = m.to_request(7);
            assert_eq!(
                Method::parse(&r.method, &r.params).unwrap(),
                m,
                "{}",
                r.method
            );
        }
    }

    #[test]
    fn unknown_method_is_unsupported_and_bad_params_are_invalid_params() {
        assert_eq!(
            Method::parse("nope", &Value::Null).unwrap_err().code,
            ErrorCode::Unsupported
        );
        assert_eq!(
            Method::parse("set", &json!({"path": 3})).unwrap_err().code,
            ErrorCode::InvalidParams
        );
        assert_eq!(
            Method::parse("state.get", &Value::Null).unwrap(),
            Method::StateGet
        );
    }

    #[test]
    fn a_camera_url_never_appears_in_debug_output() {
        let m = Method::CameraAdd {
            name: "n".into(),
            url: Secret("rtsp://user:hunter2@10.0.0.9/s".into()),
        };
        let dbg = format!("{m:?}");
        assert!(
            !dbg.contains("hunter2") && !dbg.contains("10.0.0.9"),
            "{dbg}"
        );
    }

    #[test]
    fn server_messages_tell_events_from_responses() {
        let e: ServerMessage =
            serde_json::from_str(r#"{"event":"toast","data":{"level":"warn"}}"#).unwrap();
        assert!(matches!(e, ServerMessage::Event(_)));
        let r: ServerMessage = serde_json::from_str(r#"{"id":3,"result":{"ok":true}}"#).unwrap();
        assert!(matches!(r, ServerMessage::Response(_)));
        let x: ServerMessage =
            serde_json::from_str(r#"{"id":3,"error":{"code":"busy","message":"m"}}"#).unwrap();
        assert!(matches!(
            x,
            ServerMessage::Response(Response { error: Some(_), .. })
        ));
    }
}
