//! Contract script runner. A script is a JSONL file; the first line picks the server options and
//! every other line is one step. The same files are replayed against the Python engine later
//! (WP-1.4b), so a step only uses what is on the wire.
//!
//! ```text
//! {"server": {"cold": false, "busy_sets": false, "slow_ms": 0, "drop_after": null, "tick_ms": 0, "preview": true}}
//! {"connect": "a", "query": "?readonly=1", "origin": "null", "subprotocol_token": true, "expect_status": 403}
//! {"conn": "a", "send": {"id": 1, "method": "hello", "params": {"api": 1, "token": "$TOKEN"}}}
//! {"conn": "a", "send_text": "not json"}
//! {"conn": "a", "expect": {"id": 1, "result": {"api": 1}}, "not_contains": ["hunter2"]}
//! {"conn": "a", "expect_binary": {"kind": 1, "stream": 0}}
//! {"conn": "a", "expect_none": true, "within_ms": 300}
//! {"conn": "a", "expect_closed": true}
//! {"conn": "a", "drain": true}
//! {"close": "a"}
//! {"server_tick": 4}
//! {"sleep_ms": 100}
//! ```
//! `expect` is a subset match: every key written must be present and equal; arrays must have the same
//! length; `"$any"` matches anything, `"$absent"` requires the key to be missing and `{"$unordered": [..]}`
//! matches an array in any order (patch operations have no defined order). Binary frames are
//! skipped while a text message is awaited, and the other way round.

use crate::engine::EngineOpts;
use crate::server::{self, Failures, Options, Running};
use redcast_proto::preview::Header;
use serde_json::Value;
use std::collections::HashMap;
use std::io;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub fn script_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract")
}

/// Every `*.jsonl` in `dir`, sorted by name.
pub fn scripts(dir: &Path) -> Vec<PathBuf> {
    let only = std::env::var("CONTRACT_ONLY").ok();
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect()
        })
        .unwrap_or_default();
    if let Some(o) = only {
        v.retain(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(&o))
        });
    }
    v.sort();
    v
}

fn subst(v: &Value, token: &str) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace("$TOKEN", token)),
        Value::Array(a) => Value::Array(a.iter().map(|x| subst(x, token)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), subst(x, token)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn matches(expected: &Value, actual: &Value, at: &str) -> Result<(), String> {
    if expected == "$any" {
        return Ok(());
    }
    if let (Some(items), Value::Array(a)) =
        (expected.get("$unordered").and_then(Value::as_array), actual)
    {
        if items.len() != a.len() {
            return Err(format!(
                "{at}: expected {} items in any order, got {}",
                items.len(),
                a.len()
            ));
        }
        let mut used = vec![false; a.len()];
        for ev in items {
            let hit = (0..a.len()).find(|i| !used[*i] && matches(ev, &a[*i], at).is_ok());
            match hit {
                Some(i) => used[i] = true,
                None => return Err(format!("{at}: nothing matches {ev}")),
            }
        }
        return Ok(());
    }
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for (k, ev) in e {
                match (ev, a.get(k)) {
                    (Value::String(s), None) if s == "$absent" => {}
                    (Value::String(s), Some(_)) if s == "$absent" => {
                        return Err(format!("{at}/{k} must be absent"))
                    }
                    (_, None) => return Err(format!("{at}/{k} is missing")),
                    (_, Some(av)) => matches(ev, av, &format!("{at}/{k}"))?,
                }
            }
            Ok(())
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                return Err(format!("{at}: expected {} items, got {}", e.len(), a.len()));
            }
            e.iter()
                .zip(a)
                .enumerate()
                .try_for_each(|(i, (ev, av))| matches(ev, av, &format!("{at}/{i}")))
        }
        (Value::Number(e), Value::Number(a)) if e.as_f64() == a.as_f64() => Ok(()),
        (e, a) if e == a => Ok(()),
        (e, a) => Err(format!("{at}: expected {e}, got {a}")),
    }
}

enum Got {
    Text(String),
    Binary(Vec<u8>),
    Closed,
    Nothing,
}

fn recv(ws: &mut Ws, wait: Duration) -> Result<Got, String> {
    let deadline = Instant::now() + wait;
    loop {
        if let MaybeTlsStream::Plain(s) = ws.get_mut() {
            let left = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let _ = s.set_read_timeout(Some(left));
        }
        match ws.read() {
            Ok(Message::Text(t)) => return Ok(Got::Text(t.as_str().to_string())),
            Ok(Message::Binary(b)) => return Ok(Got::Binary(b.to_vec())),
            Ok(Message::Close(_)) => return Ok(Got::Closed),
            Ok(_) => {}
            Err(WsError::ConnectionClosed | WsError::AlreadyClosed | WsError::Protocol(_)) => {
                return Ok(Got::Closed)
            }
            Err(WsError::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    return Ok(Got::Nothing);
                }
            }
            Err(WsError::Io(_)) => return Ok(Got::Closed), // reset by the peer counts as closed
            Err(e) => return Err(format!("socket error: {e}")),
        }
        if Instant::now() >= deadline {
            return Ok(Got::Nothing);
        }
    }
}

fn server_options(header: &Value) -> Options {
    let s = &header["server"];
    Options {
        tick_ms: s["tick_ms"].as_u64().unwrap_or(0),
        preview: s["preview"].as_bool().unwrap_or(true),
        engine: EngineOpts {
            cold: s["cold"].as_bool().unwrap_or(false),
            unplug_after_ticks: None,
        },
        failures: Failures {
            drop_after: s["drop_after"].as_u64().map(|n| n as u32),
            busy_sets: s["busy_sets"].as_bool().unwrap_or(false),
            slow_ms: s["slow_ms"].as_u64().unwrap_or(0),
        },
        ..Options::default()
    }
}

/// Run one script against a fresh in-process mock engine. Returns the number of steps run.
pub fn run_script(path: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lines: Vec<(usize, Value)> = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map(|(i, l)| {
            serde_json::from_str(l)
                .map(|v| (i + 1, v))
                .map_err(|e| format!("{}:{}: bad json: {e}", path.display(), i + 1))
        })
        .collect::<Result<_, _>>()?;
    let first = lines
        .first()
        .filter(|(_, v)| v.get("server").is_some())
        .map(|(_, v)| v.clone())
        .unwrap_or(Value::Null);
    let running: Running =
        server::start(server_options(&first)).map_err(|e| format!("start: {e}"))?;
    let mut conns: HashMap<String, Ws> = HashMap::new();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("?")
        .to_string();
    let mut steps = 0;
    // a script that hangs must fail loudly with the step it hung on, never block the test run
    let at = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    {
        let (at, done, name) = (at.clone(), done.clone(), name.clone());
        std::thread::spawn(move || {
            for _ in 0..600 {
                std::thread::sleep(Duration::from_millis(100));
                if done.load(Ordering::SeqCst) {
                    return;
                }
            }
            eprintln!(
                "contract script {name} hung at line {}",
                at.load(Ordering::SeqCst)
            );
            std::process::exit(101);
        });
    }
    let trace = std::env::var("CONTRACT_TRACE").is_ok();
    let outcome = (|| -> Result<(), String> {
        for (n, step) in &lines {
            if step.get("server").is_some() {
                continue;
            }
            steps += 1;
            at.store(*n, Ordering::SeqCst);
            if trace {
                eprintln!("{name}:{n}");
            }
            run_step(&running, &mut conns, step)
                .map_err(|e| format!("{name}:{n}: {e}\n  step: {step}"))?;
        }
        Ok(())
    })();
    drop(conns);
    running.stop();
    done.store(true, Ordering::SeqCst);
    outcome.map(|_| steps)
}

fn run_step(
    running: &Running,
    conns: &mut HashMap<String, Ws>,
    step: &Value,
) -> Result<(), String> {
    let token = running.token.clone();
    if step.get("note").is_some() {
        return Ok(());
    }
    if let Some(ms) = step["sleep_ms"].as_u64() {
        std::thread::sleep(Duration::from_millis(ms));
        return Ok(());
    }
    if let Some(name) = step["close"].as_str() {
        conns.remove(name);
        return Ok(());
    }
    if let Some(n) = step["server_tick"].as_u64() {
        (0..n).for_each(|_| running.tick_now());
        return Ok(());
    }
    if let Some(name) = step["connect"].as_str() {
        let url = format!(
            "ws://127.0.0.1:{}/v1{}",
            running.port,
            step["query"].as_str().unwrap_or("")
        );
        let mut req = url.into_client_request().map_err(|e| e.to_string())?;
        if let Some(o) = step["origin"].as_str() {
            req.headers_mut().insert(
                "Origin",
                HeaderValue::from_str(o).map_err(|e| e.to_string())?,
            );
        }
        if let Some(t) = step["subprotocol_token"].as_bool() {
            let tok = if t {
                token.clone()
            } else {
                "wrong".to_string()
            };
            req.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                HeaderValue::from_str(&format!("redcast.v1.{tok}")).map_err(|e| e.to_string())?,
            );
        }
        let want = step["expect_status"].as_u64();
        return match tungstenite::connect(req) {
            Ok((ws, _)) if want.is_none() => {
                conns.insert(name.to_string(), ws);
                Ok(())
            }
            Ok(_) => Err(format!(
                "connection was accepted, expected HTTP {}",
                want.unwrap_or(0)
            )),
            Err(WsError::Http(resp)) if want == Some(resp.status().as_u16() as u64) => Ok(()),
            Err(WsError::Http(resp)) => Err(format!("HTTP {} (expected {want:?})", resp.status())),
            Err(e) => Err(format!("connect failed: {e}")),
        };
    }
    let cname = step["conn"].as_str().ok_or("step has no conn")?;
    let ws = conns
        .get_mut(cname)
        .ok_or_else(|| format!("no connection named {cname}"))?;
    if let Some(m) = step.get("send") {
        let text = serde_json::to_string(&subst(m, &token)).map_err(|e| e.to_string())?;
        return ws
            .send(Message::text(text))
            .map_err(|e| format!("send: {e}"));
    }
    if let Some(t) = step["send_text"].as_str() {
        return ws
            .send(Message::text(t.to_string()))
            .map_err(|e| format!("send: {e}"));
    }
    if step["drain"].as_bool() == Some(true) {
        // pending messages are discarded until silence; a live preview never goes silent, so cap the wait
        let cap = Instant::now() + Duration::from_millis(600);
        while Instant::now() < cap
            && !matches!(
                recv(ws, Duration::from_millis(150))?,
                Got::Nothing | Got::Closed
            )
        {}
        return Ok(());
    }
    if let Some(exp) = step.get("expect") {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match recv(ws, deadline.saturating_duration_since(Instant::now()))? {
                Got::Text(t) => {
                    let actual: Value = serde_json::from_str(&t)
                        .map_err(|e| format!("engine sent invalid json: {e}"))?;
                    matches(&subst(exp, &token), &actual, "")
                        .map_err(|e| format!("{e}\n  got: {t}"))?;
                    for bad in step["not_contains"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if t.contains(bad) {
                            return Err(format!("message must not contain {bad:?}\n  got: {t}"));
                        }
                    }
                    return Ok(());
                }
                Got::Binary(_) => continue,
                Got::Closed => return Err("socket closed while waiting for a message".into()),
                Got::Nothing => return Err("timed out waiting for a message".into()),
            }
        }
    }
    if let Some(exp) = step.get("expect_binary") {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut last_mismatch = String::new();
        loop {
            match recv(ws, deadline.saturating_duration_since(Instant::now()))? {
                Got::Binary(b) => {
                    let (h, payload) = Header::decode(&b).map_err(|e| e.to_string())?;
                    let got = serde_json::json!({"kind": h.kind as u8, "stream": h.stream as u8, "width": h.width, "height": h.height, "payload": payload.len()});
                    match matches(exp, &got, "") {
                        Ok(()) => {
                            if h.kind as u8 == 1 && !payload.starts_with(&[0xFF, 0xD8]) {
                                return Err("jpeg payload does not start with FF D8".into());
                            }
                            return Ok(());
                        }
                        Err(e) => {
                            last_mismatch = format!(
                                "{e}
  got: {got}"
                            )
                        }
                    }
                }
                Got::Text(_) => continue,
                Got::Closed => return Err("socket closed while waiting for a frame".into()),
                Got::Nothing => {
                    return Err(format!("no matching binary frame in 3 s. {last_mismatch}"))
                }
            }
        }
    }
    if step["expect_none"].as_bool() == Some(true) {
        let wait = Duration::from_millis(step["within_ms"].as_u64().unwrap_or(300));
        return match recv(ws, wait)? {
            Got::Nothing => Ok(()),
            Got::Text(t) => Err(format!("expected silence, got text: {t}")),
            Got::Binary(b) => Err(format!(
                "expected silence, got a {} byte binary frame",
                b.len()
            )),
            Got::Closed => Err("expected silence, the socket closed".into()),
        };
    }
    if step["expect_closed"].as_bool() == Some(true) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Got::Closed = recv(ws, Duration::from_millis(200))? {
                return Ok(());
            }
        }
        return Err("socket is still open".into());
    }
    Err("unknown step".into())
}
