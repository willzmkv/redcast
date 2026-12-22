//! The OBS bridge: the published picture as motion JPEG on 127.0.0.1, for programs that can read an address (OBS
//! Browser Source or Media Source) while there is no virtual camera.
//!
//! * Only this PC can connect, and only with the secret in the address: any program or web page could try a local port.
//! * While nothing is published (or the effects cannot run) a black picture is sent, never the raw camera and never a
//!   frozen last frame.
//! * Pictures are encoded on their own thread, and only while somebody is connected.

use crate::secrets;
use redcast_server::Frame;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// High, because the receiver compresses the picture again.
const JPEG_QUALITY: u8 = 92;
const MAX_CLIENTS: usize = 4;
/// How often the black picture is repeated while nothing is published (it also finds out who left).
const IDLE_EVERY: Duration = Duration::from_millis(500);
const BOUNDARY: &str = "redcastframe";
/// What OBS opens: it plays `video.mjpg`, goes black when the engine closes and reconnects when it is back.
const PAGE: &str = include_str!("bridge.html");

/// Where the published pictures come from.
pub trait Feed: Send + Sync {
    /// Pictures finished so far: a new number means a new picture.
    fn count(&self) -> u64;
    /// The newest picture, `None` while the effects cannot run.
    fn latest(&self) -> Option<Arc<Frame>>;
}

#[derive(Default)]
struct Published {
    feed: Option<Arc<dyn Feed>>,
    /// goes up with every change of `feed`, so the encoder forgets the old count
    generation: u64,
}

#[derive(Default)]
struct Encoded {
    seq: u64,
    jpeg: Arc<Vec<u8>>,
}

struct Shared {
    port: u16,
    token: String,
    published: Mutex<Published>,
    encoded: Mutex<Encoded>,
    fresh: Condvar,
    clients: AtomicUsize,
    /// somebody connected: the encoder has work
    wake: (Mutex<()>, Condvar),
    stop: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Bridge {
    shared: Arc<Shared>,
}

impl Bridge {
    /// Listen on `port`, or on any free port when it is taken.
    pub fn start(port: u16, token: String) -> io::Result<Bridge> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?;
        let shared = Arc::new(Shared {
            port: listener.local_addr()?.port(),
            token,
            published: Mutex::default(),
            encoded: Mutex::default(),
            fresh: Condvar::new(),
            clients: AtomicUsize::new(0),
            wake: (Mutex::new(()), Condvar::new()),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        thread::Builder::new()
            .name("redcast-bridge-jpeg".into())
            .spawn(move || encode_loop(&s))?;
        let s = shared.clone();
        thread::Builder::new()
            .name("redcast-bridge".into())
            .spawn(move || accept_loop(&listener, &s))?;
        Ok(Bridge { shared })
    }

    /// The address to give to OBS. It holds the secret: never log it.
    pub fn url(&self) -> String {
        format!(
            "http://127.0.0.1:{}/{}/",
            self.shared.port, self.shared.token
        )
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn clients(&self) -> usize {
        self.shared.clients.load(Ordering::SeqCst)
    }

    /// Publish this feed, or nothing (`None`).
    pub fn publish(&self, feed: Option<Arc<dyn Feed>>) {
        let mut p = lock(&self.shared.published);
        p.feed = feed;
        p.generation += 1;
        // what was published before must not reach a program that connects now
        lock(&self.shared.encoded).jpeg = Arc::default();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.wake.1.notify_all();
        self.shared.fresh.notify_all();
        // accept() blocks: one connection makes it look at `stop`
        let _ = TcpStream::connect(("127.0.0.1", self.shared.port));
    }
}

fn token_file() -> PathBuf {
    crate::settings::dir().join("bridge.json")
}

/// The secret in the address. Kept (encrypted for this Windows user) so the address saved in OBS works after a restart.
pub fn saved_token() -> String {
    let saved = std::fs::read_to_string(token_file())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| secrets::unprotect(v.get("token")?.as_str()?).ok())
        .filter(|t| t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit()));
    if let Some(t) = saved {
        return t;
    }
    let token = redcast_server::random_token();
    if let Ok(enc) = secrets::protect(&token) {
        let _ = std::fs::create_dir_all(crate::settings::dir());
        let _ = std::fs::write(
            token_file(),
            serde_json::json!({ "token": enc }).to_string(),
        );
    }
    token
}

fn jpeg(frame: &Frame) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::with_capacity(rgb.len() / 8);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode(
            &rgb,
            frame.width,
            frame.height,
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out)
}

fn encode_loop(s: &Shared) {
    // the black picture has the size of the last real one, so the source in OBS does not jump
    let mut size = (1280, 720);
    let mut black: Option<((u32, u32), Vec<u8>)> = None;
    let mut seen: Option<(u64, u64)> = None;
    let mut last_idle: Option<Instant> = None;
    while !s.stop.load(Ordering::SeqCst) {
        if s.clients.load(Ordering::SeqCst) == 0 {
            // nobody is watching: no work at all, and nothing old for the next one who connects
            lock(&s.encoded).jpeg = Arc::default();
            (seen, last_idle) = (None, None);
            let g = lock(&s.wake.0);
            let _ = s.wake.1.wait_timeout(g, IDLE_EVERY);
            continue;
        }
        let (feed, generation) = {
            let p = lock(&s.published);
            (p.feed.clone(), p.generation)
        };
        let picture = feed.and_then(|f| {
            let n = f.count();
            f.latest().map(|frame| (n, frame))
        });
        let data = match picture {
            Some((n, _)) if seen == Some((generation, n)) => {
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            Some((n, frame)) => {
                seen = Some((generation, n));
                last_idle = None;
                size = (frame.width, frame.height);
                jpeg(&frame)
            }
            None => {
                if last_idle.is_some_and(|t| t.elapsed() < IDLE_EVERY) {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                last_idle = Some(Instant::now());
                seen = None;
                if black.as_ref().is_none_or(|(at, _)| *at != size) {
                    let (w, h) = size;
                    black = jpeg(&Frame {
                        width: w,
                        height: h,
                        rgba: vec![0; w as usize * h as usize * 4],
                    })
                    .map(|j| (size, j));
                }
                black.as_ref().map(|(_, j)| j.clone())
            }
        };
        let Some(data) = data else { continue };
        // stopped or switched while this picture was being encoded: it must not go out any more
        let published = lock(&s.published);
        if published.generation != generation {
            continue;
        }
        let mut e = lock(&s.encoded);
        e.seq += 1;
        e.jpeg = Arc::new(data);
        drop(e);
        drop(published);
        s.fresh.notify_all();
    }
}

fn accept_loop(listener: &TcpListener, s: &Arc<Shared>) {
    for stream in listener.incoming() {
        if s.stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let s = s.clone();
        let _ = thread::Builder::new()
            .name("redcast-bridge-client".into())
            .spawn(move || {
                let _ = client(stream, &s);
            });
    }
}

/// The request head, at most 8 KB.
fn read_head(stream: &mut TcpStream) -> io::Result<String> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    let deadline = Instant::now() + Duration::from_secs(3);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf)?;
        if n == 0 || head.len() + n > 8192 || Instant::now() > deadline {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.extend_from_slice(&buf[..n]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Route {
    Page,
    Video,
}

/// What a request may have, or the HTTP status that refuses it: only the exact address, asked for by name of this PC and not from a web page
/// of somebody else (a page can make the browser call 127.0.0.1; DNS tricks change the Host).
fn check(head: &str, port: u16, token: &str) -> Result<Route, u16> {
    let mut lines = head.split("\r\n");
    let mut request = lines.next().unwrap_or("").split(' ');
    let (method, target) = (request.next().unwrap_or(""), request.next().unwrap_or(""));
    let header = |name: &str| {
        head.split("\r\n")
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_ascii_lowercase())
    };
    let host_ok = header("host")
        .is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"));
    let foreign_page =
        header("sec-fetch-site").is_some_and(|v| v == "cross-site" || v == "same-site");
    if !host_ok || foreign_page {
        return Err(403);
    }
    if method != "GET" {
        return Err(405);
    }
    let path = target.split('?').next().unwrap_or("");
    let (given, file) = path
        .strip_prefix('/')
        .and_then(|p| p.split_once('/'))
        .unwrap_or_default();
    // compare every byte, so the time does not tell how much of a guess was right
    let same = given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0, |acc, (a, b)| acc | (a ^ b))
            == 0;
    match file {
        "" if same => Ok(Route::Page),
        "video.mjpg" if same => Ok(Route::Video),
        _ => Err(404),
    }
}

/// Counts a connected program for as long as it lives.
struct Seat<'a>(&'a Shared);

impl<'a> Seat<'a> {
    fn take(s: &'a Shared) -> Option<Seat<'a>> {
        if s.clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            s.clients.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        s.wake.1.notify_all();
        Some(Seat(s))
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::SeqCst);
    }
}

fn client(mut stream: TcpStream, s: &Shared) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    // a program that stops reading is dropped, it cannot hold a seat for ever
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let head = read_head(&mut stream)?;
    let refuse = |stream: &mut TcpStream, status: &str| {
        stream.write_all(
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
    };
    let route = match check(&head, s.port, &s.token) {
        Ok(r) => r,
        Err(403) => return refuse(&mut stream, "403 Forbidden"),
        Err(405) => return refuse(&mut stream, "405 Method Not Allowed"),
        Err(_) => return refuse(&mut stream, "404 Not Found"),
    };
    if route == Route::Page {
        return stream.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
                 Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
                 Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
                 connect-src 'self'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            )
            .as_bytes(),
        );
    }
    let Some(_seat) = Seat::take(s) else {
        return refuse(&mut stream, "503 Service Unavailable");
    };
    stream.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary={BOUNDARY}\r\n\
             Cache-Control: no-store\r\nCross-Origin-Resource-Policy: same-origin\r\n\
             X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n--{BOUNDARY}\r\n"
        )
        .as_bytes(),
    )?;
    let mut sent = 0u64;
    while !s.stop.load(Ordering::SeqCst) {
        let picture = {
            let e = lock(&s.encoded);
            // always the newest: a slow reader skips pictures instead of falling behind
            let (e, _) = s
                .fresh
                .wait_timeout_while(e, IDLE_EVERY, |e| {
                    (e.seq == sent || e.jpeg.is_empty()) && !s.stop.load(Ordering::SeqCst)
                })
                .unwrap_or_else(|p| p.into_inner());
            if e.seq == sent || e.jpeg.is_empty() {
                continue;
            }
            sent = e.seq;
            e.jpeg.clone()
        };
        let mut part = format!(
            "Content-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
            picture.len()
        )
        .into_bytes();
        part.extend_from_slice(&picture);
        // the next boundary goes out now: a browser shows a picture only once it has seen where it ends
        part.extend_from_slice(format!("\r\n--{BOUNDARY}\r\n").as_bytes());
        stream.write_all(&part)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::sync::atomic::AtomicU64;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    /// A picture of one colour whose count goes up on every look.
    struct Solid(AtomicU64, [u8; 4]);

    impl Feed for Solid {
        fn count(&self) -> u64 {
            self.0.fetch_add(1, Ordering::SeqCst)
        }
        fn latest(&self) -> Option<Arc<Frame>> {
            Some(Arc::new(Frame {
                width: 64,
                height: 48,
                rgba: self.1.repeat(64 * 48),
            }))
        }
    }

    /// Pictures that never come (the effects cannot run).
    struct Paused;

    impl Feed for Paused {
        fn count(&self) -> u64 {
            0
        }
        fn latest(&self) -> Option<Arc<Frame>> {
            None
        }
    }

    fn connect(b: &Bridge) -> BufReader<TcpStream> {
        let mut c = TcpStream::connect(("127.0.0.1", b.port())).expect("connects");
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            c,
            "GET /{TOKEN}/video.mjpg HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            b.port()
        )
        .unwrap();
        let mut r = BufReader::new(c);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("200"), "{line}");
        r
    }

    /// The mean colour of the next picture.
    fn next(r: &mut BufReader<TcpStream>) -> [u8; 3] {
        let len: usize = loop {
            let mut line = String::new();
            assert!(r.read_line(&mut line).unwrap() > 0, "the stream ended");
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                break n.trim().parse().unwrap();
            }
        };
        let mut blank = String::new();
        r.read_line(&mut blank).unwrap();
        let mut data = vec![0; len];
        r.read_exact(&mut data).unwrap();
        let img = image::load_from_memory(&data).expect("a jpeg").to_rgb8();
        let n = (img.width() * img.height()) as u64;
        let mut sum = [0u64; 3];
        for p in img.pixels() {
            for c in 0..3 {
                sum[c] += p.0[c] as u64;
            }
        }
        sum.map(|v| (v / n) as u8)
    }

    fn until(r: &mut BufReader<TcpStream>, ok: impl Fn([u8; 3]) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if ok(next(r)) {
                return true;
            }
        }
        false
    }

    #[test]
    fn publishes_the_picture_and_goes_black_when_publishing_stops() {
        let b = Bridge::start(0, TOKEN.into()).expect("starts");
        let mut r = connect(&b);
        assert_eq!(next(&mut r), [0, 0, 0], "nothing is published yet");
        b.publish(Some(Arc::new(Solid(AtomicU64::new(1), [200, 30, 40, 255]))));
        assert!(until(&mut r, |c| c[0] > 180 && c[1] < 60));
        assert_eq!(b.clients(), 1);
        b.publish(None);
        assert!(until(&mut r, |c| c == [0, 0, 0]), "no frozen last picture");
        for _ in 0..2 {
            assert_eq!(next(&mut r), [0, 0, 0], "and it stays black");
        }
        b.publish(Some(Arc::new(Paused)));
        assert_eq!(next(&mut r), [0, 0, 0], "paused effects are black too");
        drop(r);
        let end = Instant::now() + Duration::from_secs(5);
        while b.clients() != 0 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(b.clients(), 0, "a program that left is not counted");
    }

    #[test]
    fn who_connects_late_never_sees_an_old_picture() {
        let b = Bridge::start(0, TOKEN.into()).expect("starts");
        b.publish(Some(Arc::new(Solid(AtomicU64::new(1), [200, 30, 40, 255]))));
        let mut r = connect(&b);
        assert!(until(&mut r, |c| c[0] > 180));
        drop(r);
        while b.clients() != 0 {
            thread::sleep(Duration::from_millis(20));
        }
        b.publish(None);
        // the encoder forgets the old picture on its next look
        thread::sleep(IDLE_EVERY + Duration::from_millis(100));
        assert_eq!(next(&mut connect(&b)), [0, 0, 0]);
    }

    #[test]
    fn only_the_exact_address_from_this_pc_is_served() {
        let ask = |line: &str, headers: &str| {
            check(
                &format!("{line} HTTP/1.1\r\n{headers}\r\n\r\n"),
                43118,
                TOKEN,
            )
        };
        let good = format!("GET /{TOKEN}/video.mjpg");
        assert_eq!(ask(&good, "Host: 127.0.0.1:43118"), Ok(Route::Video));
        assert_eq!(ask(&good, "host: localhost:43118"), Ok(Route::Video));
        assert_eq!(
            ask(&good, "Host: 127.0.0.1:43118\r\nSec-Fetch-Site: none"),
            Ok(Route::Video)
        );
        assert_eq!(ask("GET /video.mjpg", "Host: 127.0.0.1:43118"), Err(404));
        assert_eq!(
            ask("GET /wrong/video.mjpg", "Host: 127.0.0.1:43118"),
            Err(404)
        );
        assert_eq!(ask(&good, "Host: evil.example:43118"), Err(403));
        assert_eq!(ask(&good, "X: y"), Err(403));
        assert_eq!(
            ask(&good, "Host: 127.0.0.1:43118\r\nSec-Fetch-Site: cross-site"),
            Err(403)
        );
        let page = format!("GET /{TOKEN}/");
        assert_eq!(ask(&page, "Host: 127.0.0.1:43118"), Ok(Route::Page));
        assert_eq!(ask("GET /wrong/", "Host: 127.0.0.1:43118"), Err(404));
        assert_eq!(ask("GET /", "Host: 127.0.0.1:43118"), Err(404));
        let post = good.replace("GET", "POST");
        assert_eq!(ask(&post, "Host: 127.0.0.1:43118"), Err(405));
    }
}
