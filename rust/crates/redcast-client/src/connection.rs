//! The connection thread, and the handle the UI uses.

use crate::engine_json::{self, EngineInfo};
use redcast_proto::msg::{ApiError, Hello, Method, PreviewConfig, Request, Secret, ServerMessage};
use redcast_proto::patch::PatchOp;
use redcast_proto::preview::{Header, Kind};
use redcast_proto::state::EngineState;
use redcast_proto::API_VERSION;
use serde_json::Value;
use std::collections::HashMap;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Error as WsError, Message};

const READ_SLICE: Duration = Duration::from_millis(5);
const IDLE_LIMIT: Duration = Duration::from_secs(15);

/// Where to find the engine.
#[derive(Clone)]
pub enum Target {
    /// Read `engine.json` on every attempt, so a restarted engine (new token) is picked up.
    File(PathBuf),
    Fixed {
        port: u16,
        token: Secret,
    },
}

#[derive(Clone)]
pub struct ConnectOptions {
    pub target: Target,
    pub client_name: String,
    pub preview: Option<PreviewConfig>,
    /// connect as a read-only observer (`?readonly=1`): it never takes the UI's place
    pub readonly: bool,
}

/// A decoded preview frame (RGBA8). Never stored by this crate.
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    /// 0 = processed (virtual camera output), 1 = raw source
    pub stream: u8,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub seq: u32,
}

#[derive(Debug)]
pub enum Event {
    Connecting {
        attempt: u32,
    },
    Connected {
        engine: String,
        version: String,
        features: Vec<String>,
    },
    /// Full typed state, after `state.get` and after every patch.
    State(Box<EngineState>),
    Toast {
        level: String,
        key: String,
        args: Value,
    },
    /// Answer to a `set` (`path` is empty for `set.many`).
    SetResult {
        id: u64,
        path: String,
        result: Result<Value, ApiError>,
    },
    /// Answer to any other method.
    Reply {
        id: u64,
        method: String,
        result: Result<Value, ApiError>,
    },
    /// A new preview frame is waiting: call [`Client::take_preview`].
    PreviewReady,
    Disconnected {
        reason: String,
    },
}

enum Cmd {
    Call { id: u64, method: Method },
    Preview(PreviewConfig),
}

pub struct Client {
    cmds: Sender<Cmd>,
    next_id: AtomicU64,
    stop: Arc<AtomicBool>,
    preview: Arc<PreviewSlot>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct PreviewSlot {
    frame: Mutex<Option<PreviewFrame>>,
    /// the raw source (compare); its own slot, so it never replaces a processed frame
    raw: Mutex<Option<PreviewFrame>>,
    signalled: AtomicBool,
}

impl Client {
    pub fn connect(opts: ConnectOptions) -> (Client, Receiver<Event>) {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let slot = Arc::new(PreviewSlot::default());
        let (s2, p2) = (stop.clone(), slot.clone());
        let thread = thread::Builder::new()
            .name("redcast-client".into())
            .spawn(move || run(opts, cmd_rx, ev_tx, s2, p2))
            .expect("spawn client thread");
        let client = Client {
            cmds: cmd_tx,
            next_id: AtomicU64::new(1_000),
            stop,
            preview: slot,
            thread: Some(thread),
        };
        (client, ev_rx)
    }

    fn id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    /// Send a method; the answer arrives as an [`Event`] carrying the returned id.
    pub fn call(&self, method: Method) -> u64 {
        let id = self.id();
        let _ = self.cmds.send(Cmd::Call { id, method });
        id
    }

    pub fn set(&self, path: &str, value: Value) -> u64 {
        self.call(Method::Set(redcast_proto::msg::SetItem {
            path: path.to_string(),
            value,
        }))
    }

    /// Ask for preview frames (re-sent after every reconnect).
    pub fn configure_preview(&self, cfg: PreviewConfig) {
        let _ = self.cmds.send(Cmd::Preview(cfg));
    }

    /// The newest preview frame, if one arrived since the last call.
    pub fn take_preview(&self) -> Option<PreviewFrame> {
        self.preview.signalled.store(false, Ordering::SeqCst);
        self.preview.frame.lock().ok()?.take()
    }

    /// The newest frame of the raw source; they only come while `compare` is configured.
    pub fn take_raw_preview(&self) -> Option<PreviewFrame> {
        self.preview.raw.lock().ok()?.take()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    opts: ConnectOptions,
    cmds: Receiver<Cmd>,
    ev: Sender<Event>,
    stop: Arc<AtomicBool>,
    slot: Arc<PreviewSlot>,
) {
    let mut preview = opts.preview.clone();
    let mut backoff = Duration::from_millis(500);
    let mut attempt = 0u32;
    while !stop.load(Ordering::SeqCst) {
        attempt += 1;
        let _ = ev.send(Event::Connecting { attempt });
        let mut connected = false;
        let outcome = session(
            &opts,
            &mut preview,
            &cmds,
            &ev,
            &stop,
            &slot,
            &mut connected,
        );
        if let Err(reason) = outcome {
            let _ = ev.send(Event::Disconnected { reason });
        }
        if connected {
            backoff = Duration::from_millis(500);
            attempt = 0;
        }
        let until = Instant::now() + backoff;
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            // commands sent while offline are answered with an error instead of piling up
            while let Ok(c) = cmds.try_recv() {
                match c {
                    Cmd::Call { id, method } => {
                        let _ = ev.send(Event::Reply {
                            id,
                            method: method.name().to_string(),
                            result: Err(ApiError::new(
                                redcast_proto::msg::ErrorCode::Unavailable,
                                "engine is offline",
                            )),
                        });
                    }
                    Cmd::Preview(cfg) => preview = Some(cfg),
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        backoff = (backoff * 2).min(Duration::from_secs(5));
    }
}

fn target_info(t: &Target) -> Result<EngineInfo, String> {
    match t {
        Target::Fixed { port, token } => Ok(EngineInfo {
            port: *port,
            token: token.clone(),
        }),
        Target::File(p) => engine_json::read(p).map_err(|e| e.to_string()),
    }
}

fn is_idle(e: &WsError) -> bool {
    matches!(e, WsError::Io(i) if matches!(i.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

fn send_request(ws: &mut tungstenite::WebSocket<TcpStream>, req: &Request) -> Result<(), String> {
    let text = serde_json::to_string(req).map_err(|e| e.to_string())?;
    ws.send(Message::text(text))
        .map_err(|e| format!("send failed: {e}"))
}

fn session(
    opts: &ConnectOptions,
    preview: &mut Option<PreviewConfig>,
    cmds: &Receiver<Cmd>,
    ev: &Sender<Event>,
    stop: &AtomicBool,
    slot: &PreviewSlot,
    connected: &mut bool,
) -> Result<(), String> {
    let info = target_info(&opts.target)?;
    let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("cannot reach the engine: {e}"))?;
    let _ = stream.set_nodelay(true);
    let url = if opts.readonly {
        "ws://127.0.0.1/v1?readonly=1"
    } else {
        "ws://127.0.0.1/v1"
    };
    let request = url.into_client_request().map_err(|e| e.to_string())?;
    let (mut ws, _) =
        tungstenite::client(request, stream).map_err(|e| format!("handshake failed: {e}"))?;
    ws.get_mut()
        .set_read_timeout(Some(READ_SLICE))
        .map_err(|e| e.to_string())?;

    // hello must come first and be answered before anything else is sent
    let hello = Method::Hello(Hello {
        client: opts.client_name.clone(),
        api: API_VERSION,
        token: Some(info.token),
    })
    .to_request(1);
    send_request(&mut ws, &hello)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let (engine, version, features) = loop {
        if Instant::now() > deadline || stop.load(Ordering::SeqCst) {
            return Err("the engine did not answer hello".into());
        }
        match ws.read() {
            Ok(Message::Text(t)) => match serde_json::from_str::<ServerMessage>(t.as_str()) {
                Ok(ServerMessage::Response(r)) if r.id == 1 => match (r.result, r.error) {
                    (Some(v), _) => {
                        let s =
                            |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                        let features = v
                            .get("features")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        break (s("engine"), s("version"), features);
                    }
                    (_, Some(e)) => return Err(format!("the engine refused hello: {}", e.message)),
                    _ => return Err("empty hello answer".into()),
                },
                _ => {}
            },
            Ok(Message::Close(_)) => return Err("the engine closed the connection".into()),
            Ok(_) => {}
            Err(e) if is_idle(&e) => {}
            Err(e) => return Err(format!("connection lost: {e}")),
        }
    };
    *connected = true;
    let _ = ev.send(Event::Connected {
        engine,
        version,
        features,
    });

    let mut pending: HashMap<u64, (String, Option<String>)> = HashMap::new();
    let mut state = EngineState::default();
    const STATE_GET: u64 = 2;
    send_request(&mut ws, &Method::StateGet.to_request(STATE_GET))?;
    pending.insert(STATE_GET, ("state.get".into(), None));
    if let Some(cfg) = preview.clone() {
        let id = 3;
        send_request(&mut ws, &Method::PreviewConfigure(cfg).to_request(id))?;
        pending.insert(id, ("preview.configure".into(), None));
    }

    let mut last_rx = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = ws.close(None);
            return Ok(());
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_rx = Instant::now();
                handle_text(t.as_str(), &mut state, &mut pending, &mut ws, ev)?;
            }
            Ok(Message::Binary(b)) => {
                last_rx = Instant::now();
                handle_binary(&b, slot, ev);
            }
            Ok(Message::Close(_)) => return Err("the engine closed the connection".into()),
            Ok(_) => last_rx = Instant::now(), // ping or pong: the library answers pings
            Err(e) if is_idle(&e) => {}
            Err(e) => return Err(format!("connection lost: {e}")),
        }
        while let Ok(c) = cmds.try_recv() {
            match c {
                Cmd::Call { id, method } => {
                    let path = match &method {
                        Method::Set(i) => Some(i.path.clone()),
                        Method::SetMany(_) => Some(String::new()),
                        _ => None,
                    };
                    pending.insert(id, (method.name().to_string(), path));
                    send_request(&mut ws, &method.to_request(id))?;
                }
                Cmd::Preview(cfg) => {
                    *preview = Some(cfg.clone());
                    let id = 3;
                    pending.insert(id, ("preview.configure".into(), None));
                    send_request(&mut ws, &Method::PreviewConfigure(cfg).to_request(id))?;
                }
            }
        }
        if last_rx.elapsed() > IDLE_LIMIT {
            return Err("the engine stopped answering".into());
        }
    }
}

fn handle_text(
    text: &str,
    state: &mut EngineState,
    pending: &mut HashMap<u64, (String, Option<String>)>,
    ws: &mut tungstenite::WebSocket<TcpStream>,
    ev: &Sender<Event>,
) -> Result<(), String> {
    let Ok(msg) = serde_json::from_str::<ServerMessage>(text) else {
        return Ok(());
    };
    match msg {
        ServerMessage::Event(e) => match e.event.as_str() {
            "state.patch" => {
                let ops: Vec<PatchOp> = serde_json::from_value(e.data).unwrap_or_default();
                if state.apply_patch(&ops).is_err() {
                    // out of step with the engine: start again from a full state
                    let id = 2;
                    pending.insert(id, ("state.get".into(), None));
                    send_request(ws, &Method::StateGet.to_request(id))?;
                } else {
                    let _ = ev.send(Event::State(Box::new(state.clone())));
                }
            }
            "toast" => {
                let s = |k: &str| {
                    e.data
                        .get(k)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                let _ = ev.send(Event::Toast {
                    level: s("level"),
                    key: s("key"),
                    args: e.data.get("args").cloned().unwrap_or(Value::Null),
                });
            }
            _ => {} // unknown events are ignored (API 6)
        },
        ServerMessage::Response(r) => {
            let Some((method, path)) = pending.remove(&r.id) else {
                return Ok(());
            };
            let result = match (r.result, r.error) {
                (_, Some(e)) => Err(e),
                (Some(v), None) => Ok(v),
                (None, None) => Ok(Value::Null),
            };
            if method == "state.get" {
                if let Ok(v) = &result {
                    if let Ok(s) = serde_json::from_value::<EngineState>(v.clone()) {
                        *state = s;
                        let _ = ev.send(Event::State(Box::new(state.clone())));
                    }
                }
                return Ok(());
            }
            match path {
                Some(path) => {
                    let _ = ev.send(Event::SetResult {
                        id: r.id,
                        path,
                        result,
                    });
                }
                None => {
                    let _ = ev.send(Event::Reply {
                        id: r.id,
                        method,
                        result,
                    });
                }
            }
        }
    }
    Ok(())
}

fn handle_binary(bytes: &[u8], slot: &PreviewSlot, ev: &Sender<Event>) {
    let Ok((h, payload)) = Header::decode(bytes) else {
        return;
    };
    let rgba = match h.kind {
        Kind::Jpeg => {
            match image::load_from_memory_with_format(payload, image::ImageFormat::Jpeg) {
                Ok(img) => img.to_rgba8().into_raw(),
                Err(_) => return,
            }
        }
        Kind::Bgra8 => {
            if payload.len() != (h.width as usize) * (h.height as usize) * 4 {
                return;
            }
            let mut v = payload.to_vec();
            for px in v.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            v
        }
        _ => return,
    };
    let frame = PreviewFrame {
        stream: h.stream as u8,
        width: h.width,
        height: h.height,
        rgba,
        seq: h.seq,
    };
    let target = match h.stream {
        redcast_proto::preview::Stream::Raw => &slot.raw,
        _ => &slot.frame,
    };
    if let Ok(mut g) = target.lock() {
        *g = Some(frame); // latest wins
    }
    if !slot.signalled.swap(true, Ordering::SeqCst) {
        let _ = ev.send(Event::PreviewReady);
    }
}
