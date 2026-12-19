//! WebSocket server: the security rules of API section 1 and the fan-out rules of 2.1.

use crate::backend::{Backend, Frame, Handled};
use redcast_proto::msg::{ApiError, ErrorCode, Event, Method, PreviewConfig, Request, Response};
use redcast_proto::preview::{Header, Kind, Stream};
use redcast_proto::{API_VERSION, SUBPROTOCOL_PREFIX};
use serde_json::json;
use std::collections::HashMap;
use std::io;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request as HsRequest, Response as HsResponse};
use tungstenite::http::{self, HeaderValue};
use tungstenite::{accept_hdr, Error as WsError, Message};

/// Scripted failures, set from the command line (`--fail ...`).
#[derive(Debug, Clone, Default)]
pub struct Failures {
    /// close the socket without a reply once a client has sent more than N requests
    pub drop_after: Option<u32>,
    /// answer every `set` / `set.many` with `busy`
    pub busy_sets: bool,
    /// wait this long before every reply
    pub slow_ms: u64,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// 0 picks a free port
    pub port: u16,
    pub token: Option<String>,
    pub engine_json_dir: Option<PathBuf>,
    pub failures: Failures,
    /// 0 disables the background ticker (contract tests drive ticks by hand)
    pub tick_ms: u64,
    pub preview: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: 0,
            token: None,
            engine_json_dir: None,
            failures: Failures::default(),
            tick_ms: 250,
            preview: true,
        }
    }
}

enum Out {
    Text(String),
}

#[derive(Default)]
struct Slot {
    cfg: Option<PreviewConfig>,
    frame: Option<Vec<u8>>,
    raw: Option<Vec<u8>>,
}

struct Client {
    id: u64,
    tx: Sender<Out>,
    slot: Arc<Mutex<Slot>>,
}

struct Shared {
    engine: Box<dyn Backend>,
    clients: Vec<Client>,
    ui_taken: bool,
    next_id: u64,
}

struct Ctx {
    shared: Mutex<Shared>,
    token: String,
    failures: Failures,
    stop: AtomicBool,
    started: Instant,
}

impl Ctx {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn send_event(sh: &Shared, ev: &Event) {
    let text = serde_json::to_string(ev).expect("event serializes");
    for c in &sh.clients {
        let _ = c.tx.send(Out::Text(text.clone()));
    }
}

fn broadcast_patch(sh: &Shared, patch: &[redcast_proto::patch::PatchOp]) {
    if !patch.is_empty() {
        send_event(
            sh,
            &Event::new(
                "state.patch",
                serde_json::to_value(patch).expect("patch serializes"),
            ),
        );
    }
}

pub struct Running {
    pub port: u16,
    pub token: String,
    ctx: Arc<Ctx>,
    threads: Vec<JoinHandle<()>>,
}

impl Running {
    /// Run one background step by hand (contract tests and scripted scenarios).
    pub fn tick_now(&self) {
        let mut sh = self.ctx.lock();
        let (patch, events) = sh.engine.tick();
        broadcast_patch(&sh, &patch);
        for e in &events {
            send_event(&sh, e);
        }
    }

    /// True once a client asked for `shutdown`.
    pub fn stopped(&self) -> bool {
        self.ctx.stop.load(Ordering::SeqCst)
    }

    pub fn stop(mut self) {
        self.ctx.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn random_token() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("os randomness");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `{pid, port, token, api}`, mode 0600 on unix; the UI reads it, nothing is announced on the network.
pub fn write_engine_json(dir: &Path, port: u16, token: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("engine.json");
    let body = serde_json::to_string(
        &json!({"pid": std::process::id(), "port": port, "token": token, "api": API_VERSION}),
    )?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        f.write_all(body.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&path, body)?;
    Ok(path)
}

pub fn start(opts: Options, backend: Box<dyn Backend>) -> io::Result<Running> {
    let listener = TcpListener::bind(("127.0.0.1", opts.port))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let token = opts.token.clone().unwrap_or_else(random_token);
    if let Some(dir) = &opts.engine_json_dir {
        write_engine_json(dir, port, &token)?;
    }
    let ctx = Arc::new(Ctx {
        shared: Mutex::new(Shared {
            engine: backend,
            clients: Vec::new(),
            ui_taken: false,
            next_id: 1,
        }),
        token: token.clone(),
        failures: opts.failures.clone(),
        stop: AtomicBool::new(false),
        started: Instant::now(),
    });
    let mut threads = Vec::new();

    let c = ctx.clone();
    threads.push(thread::spawn(move || {
        let mut conns: Vec<JoinHandle<()>> = Vec::new();
        while !c.stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let c2 = c.clone();
                    conns.push(thread::spawn(move || serve(stream, c2)));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(_) => break,
            }
            conns.retain(|h| !h.is_finished());
        }
        for h in conns {
            let _ = h.join();
        }
    }));

    if opts.tick_ms > 0 {
        let c = ctx.clone();
        let ms = opts.tick_ms;
        threads.push(thread::spawn(move || {
            while !c.stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(ms));
                let mut sh = c.lock();
                let (patch, events) = sh.engine.tick();
                broadcast_patch(&sh, &patch);
                for e in &events {
                    send_event(&sh, e);
                }
            }
        }));
    }
    if opts.preview {
        let c = ctx.clone();
        threads.push(thread::spawn(move || preview_loop(c)));
    }
    Ok(Running {
        port,
        token,
        ctx,
        threads,
    })
}

fn err_response(status: u16, body: &str) -> ErrorResponse {
    http::Response::builder()
        .status(status)
        .body(Some(body.to_string()))
        .expect("static response")
}

#[derive(Default)]
struct Conn {
    readonly: bool,
    authed: bool,
}

fn serve(stream: TcpStream, ctx: Arc<Ctx>) {
    let _ = stream.set_nodelay(true);
    let mut conn = Conn::default();
    let token = ctx.token.clone();
    let callback = |req: &HsRequest, mut resp: HsResponse| -> Result<HsResponse, ErrorResponse> {
        if req.uri().path() != "/v1" {
            return Err(err_response(404, "not found"));
        }
        // a browser, a file:// page or a sandboxed iframe sends Origin; native clients never do
        if req.headers().contains_key("origin") {
            return Err(err_response(403, "forbidden"));
        }
        conn.readonly = req
            .uri()
            .query()
            .is_some_and(|q| q.split('&').any(|kv| kv == "readonly=1"));
        let proto = req
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(',')
                    .map(str::trim)
                    .find(|p| p.starts_with(SUBPROTOCOL_PREFIX))
            });
        if let Some(p) = proto {
            if p[SUBPROTOCOL_PREFIX.len()..] != token {
                return Err(err_response(401, "unauthorized"));
            }
            conn.authed = true;
            resp.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                HeaderValue::from_str(p).expect("ascii token"),
            );
        }
        Ok(resp)
    };
    let Ok(mut ws) = accept_hdr(stream, callback) else {
        return;
    };
    let _ = ws
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(40)));

    let (tx, rx): (Sender<Out>, Receiver<Out>) = channel();
    let slot = Arc::new(Mutex::new(Slot::default()));
    let mut my_id: Option<u64> = None;
    let mut requests = 0u32;
    let mut last_rx = Instant::now();
    let mut last_ping = Instant::now();

    'conn: loop {
        if ctx.stop.load(Ordering::SeqCst) {
            break;
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_rx = Instant::now();
                let Ok(req) = serde_json::from_str::<Request>(t.as_str()) else {
                    let r = Response::err(0, ApiError::invalid_params("not a request"));
                    let _ = ws.send(Message::text(serde_json::to_string(&r).expect("response")));
                    continue;
                };
                if my_id.is_none() {
                    match handshake(&ctx, &conn, &req, &tx, &slot) {
                        Ok(id) => my_id = Some(id),
                        Err(reply) => {
                            let _ = ws.send(Message::text(reply));
                            let _ = ws.close(None);
                            let _ = ws.flush();
                            break 'conn;
                        }
                    }
                    continue;
                }
                requests += 1;
                if ctx.failures.drop_after.is_some_and(|n| requests > n) {
                    break 'conn; // abrupt close, no reply
                }
                if ctx.failures.slow_ms > 0 {
                    thread::sleep(Duration::from_millis(ctx.failures.slow_ms));
                }
                dispatch(&ctx, &conn, &req, &tx, &slot);
            }
            Ok(Message::Close(_)) => break 'conn,
            Ok(_) => last_rx = Instant::now(), // ping, pong, binary: the library answers pings
            Err(WsError::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break 'conn,
        }
        while let Ok(Out::Text(t)) = rx.try_recv() {
            if ws.send(Message::text(t)).is_err() {
                break 'conn;
            }
        }
        // preview: latest frame wins, an unsent older one is overwritten
        let (frame, raw) = {
            let mut s = slot.lock().unwrap_or_else(|p| p.into_inner());
            (s.frame.take(), s.raw.take())
        };
        for f in [raw, frame].into_iter().flatten() {
            if ws.send(Message::binary(f)).is_err() {
                break 'conn;
            }
        }
        if last_ping.elapsed() >= Duration::from_secs(5) {
            last_ping = Instant::now();
            if ws.send(Message::Ping(Default::default())).is_err() {
                break 'conn;
            }
        }
        if last_rx.elapsed() >= Duration::from_secs(15) {
            break 'conn; // no traffic for 15 s
        }
    }
    if let Some(id) = my_id {
        let mut sh = ctx.lock();
        sh.clients.retain(|c| c.id != id);
        if !conn.readonly {
            sh.ui_taken = false;
        }
    }
}

/// First message of a connection. Ok = registered (the reply is queued); Err = text to send before closing.
fn handshake(
    ctx: &Ctx,
    conn: &Conn,
    req: &Request,
    tx: &Sender<Out>,
    slot: &Arc<Mutex<Slot>>,
) -> Result<u64, String> {
    let reply = |e: ApiError| serde_json::to_string(&Response::err(req.id, e)).expect("response");
    let hello = match Method::parse(&req.method, &req.params) {
        Ok(Method::Hello(h)) => h,
        _ => {
            return Err(reply(ApiError::new(
                ErrorCode::Unauthorized,
                "send hello with the token first",
            )))
        }
    };
    let token_ok = conn.authed || hello.token.as_ref().is_some_and(|t| t.0 == ctx.token);
    if !token_ok {
        return Err(reply(ApiError::new(
            ErrorCode::Unauthorized,
            "missing or wrong token",
        )));
    }
    if hello.api != API_VERSION {
        return Err(reply(ApiError::new(
            ErrorCode::Unsupported,
            format!("this engine speaks api {API_VERSION}"),
        )));
    }
    let mut sh = ctx.lock();
    if !conn.readonly && sh.ui_taken {
        return Err(reply(ApiError::new(
            ErrorCode::Busy,
            "another UI is connected",
        )));
    }
    let id = sh.next_id;
    sh.next_id += 1;
    sh.clients.push(Client {
        id,
        tx: tx.clone(),
        slot: slot.clone(),
    });
    if !conn.readonly {
        sh.ui_taken = true;
    }
    let e = sh.engine.hello();
    let result = json!({"api": API_VERSION, "engine": e.engine, "version": e.version, "features": e.features, "platform": e.platform});
    let _ = tx.send(Out::Text(
        serde_json::to_string(&Response::ok(req.id, result)).expect("response"),
    ));
    Ok(id)
}

fn dispatch(ctx: &Ctx, conn: &Conn, req: &Request, tx: &Sender<Out>, slot: &Arc<Mutex<Slot>>) {
    let respond = |r: Response| {
        let _ = tx.send(Out::Text(serde_json::to_string(&r).expect("response")));
    };
    let method = match Method::parse(&req.method, &req.params) {
        Ok(m) => m,
        Err(e) => return respond(Response::err(req.id, e)),
    };
    if conn.readonly && !method.allowed_read_only() {
        return respond(Response::err(
            req.id,
            ApiError::new(ErrorCode::Unsupported, "read-only connection"),
        ));
    }
    if ctx.failures.busy_sets && matches!(method, Method::Set(_) | Method::SetMany(_)) {
        return respond(Response::err(
            req.id,
            ApiError::new(ErrorCode::Busy, "engine is busy"),
        ));
    }
    let mut sh = ctx.lock();
    let Handled {
        result,
        patch,
        events,
        shutdown,
    } = sh.engine.handle(&method);
    // API 2.1 rule 5: the response goes first, then one patch to everybody, the sender included
    match result {
        Ok(v) => {
            if let Method::PreviewConfigure(_) = method {
                if let Ok(cfg) = serde_json::from_value::<PreviewConfig>(v.clone()) {
                    slot.lock().unwrap_or_else(|p| p.into_inner()).cfg = Some(cfg);
                }
            }
            respond(Response::ok(req.id, v));
        }
        Err(e) => respond(Response::err(req.id, e)),
    }
    broadcast_patch(&sh, &patch);
    for e in &events {
        send_event(&sh, e);
    }
    if shutdown {
        ctx.stop.store(true, Ordering::SeqCst);
    }
}

fn encode_frame(rgba: &[u8], w: u32, h: u32, format: &str) -> (Kind, Vec<u8>) {
    if format == "bgra8" {
        let mut v = rgba.to_vec();
        for px in v.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        return (Kind::Bgra8, v);
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .expect("jpeg encodes");
    (Kind::Jpeg, out)
}

/// Scale a frame down to at most `max_width` with an area average (no-op when it already fits).
fn fit_width(f: Frame, max_width: u32) -> Frame {
    if f.width <= max_width || max_width == 0 {
        return f;
    }
    let (sw, sh) = (f.width as usize, f.height as usize);
    let dw = max_width as usize;
    let dh = ((sh * dw) / sw).max(1);
    let mut out = vec![255u8; dw * dh * 4];
    for dy in 0..dh {
        let (y0, y1) = (
            dy * sh / dh,
            ((dy + 1) * sh / dh).max(dy * sh / dh + 1).min(sh),
        );
        for dx in 0..dw {
            let (x0, x1) = (
                dx * sw / dw,
                ((dx + 1) * sw / dw).max(dx * sw / dw + 1).min(sw),
            );
            let mut acc = [0u32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * sw + x) * 4;
                    acc[0] += f.rgba[i] as u32;
                    acc[1] += f.rgba[i + 1] as u32;
                    acc[2] += f.rgba[i + 2] as u32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (dy * dw + dx) * 4;
            out[o] = (acc[0] / n) as u8;
            out[o + 1] = (acc[1] / n) as u8;
            out[o + 2] = (acc[2] / n) as u8;
        }
    }
    Frame {
        width: dw as u32,
        height: dh as u32,
        rgba: out,
    }
}

/// Frames for every client that asked for them, asked from the backend (which returns `None` while nothing is
/// live: not ready, stream stopped). Frames are encoded here and are never stored anywhere.
fn preview_loop(ctx: Arc<Ctx>) {
    let mut last: HashMap<u64, Instant> = HashMap::new();
    let mut seq: HashMap<u64, u32> = HashMap::new();
    while !ctx.stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(8));
        let wanted: Vec<(u64, Arc<Mutex<Slot>>, PreviewConfig)> = {
            let sh = ctx.lock();
            sh.clients
                .iter()
                .filter_map(|c| {
                    let cfg = c
                        .slot
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .cfg
                        .clone()?;
                    Some((c.id, c.slot.clone(), cfg))
                })
                .collect()
        };
        let t = ctx.started.elapsed().as_secs_f32();
        // one frame per distinct (width, raw) request in this round
        let mut cache: HashMap<(u32, bool), Option<Frame>> = HashMap::new();
        for (id, slot, cfg) in wanted {
            let due = last.get(&id).is_none_or(|l| {
                l.elapsed() >= Duration::from_micros(1_000_000 / cfg.max_fps.max(1) as u64)
            });
            if !due {
                continue;
            }
            let mut get = |raw: bool| -> Option<Frame> {
                cache
                    .entry((cfg.max_width, raw))
                    .or_insert_with(|| {
                        let f = {
                            let mut sh = ctx.lock();
                            if raw {
                                sh.engine.raw_frame(cfg.max_width, t)
                            } else {
                                sh.engine.frame(cfg.max_width, t)
                            }
                        };
                        f.map(|f| fit_width(f, cfg.max_width))
                    })
                    .clone()
            };
            let Some(frame) = get(false) else { continue };
            last.insert(id, Instant::now());
            let n = seq.entry(id).or_insert(0);
            *n = n.wrapping_add(1);
            let ts = ctx.started.elapsed().as_micros() as u64;
            let build = |f: &Frame, stream: Stream| {
                let (kind, payload) = encode_frame(&f.rgba, f.width, f.height, &cfg.format);
                Header {
                    kind,
                    stream,
                    width: f.width,
                    height: f.height,
                    timestamp_us: ts,
                    seq: *n,
                }
                .frame(&payload)
            };
            let processed = build(&frame, Stream::Processed);
            let raw = if cfg.compare {
                get(true).map(|r| build(&r, Stream::Raw))
            } else {
                None
            };
            let mut s = slot.lock().unwrap_or_else(|p| p.into_inner());
            s.frame = Some(processed);
            s.raw = raw;
        }
    }
}
