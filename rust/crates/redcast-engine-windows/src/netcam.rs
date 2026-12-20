//! A network camera (a phone running DroidCam, IP Webcam and the like): an `http://` address that serves motion JPEG,
//! either as a `multipart/x-mixed-replace` stream or as a snapshot picture that is fetched again and again. It runs on
//! its own thread and offers the same newest-frame view as a USB camera ([`crate::capture::FrameSource`]).
//!
//! The address can hold a password: it is never logged or put in an error message.

use crate::capture::FrameSource;
use redcast_server::Frame;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Gives up after this many connections in a row failed or ended without a picture.
const MAX_FAILURES: u32 = 6;

/// Decode one JPEG into a frame.
fn decode(jpeg: &[u8]) -> Option<Frame> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .to_rgba8();
    Some(Frame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

/// Cut the next complete JPEG (start FF D8 ... end FF D9, and it decodes) out of `buf`. Consumed bytes are removed.
fn next_jpeg(buf: &mut Vec<u8>) -> Option<Frame> {
    let start = buf.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
    // every FF D9 after the start is a candidate for the end: a thumbnail inside the file has its own
    let mut from = start + 2;
    for _ in 0..4 {
        let rel = buf[from..].windows(2).position(|w| w == [0xFF, 0xD9])?;
        let end = from + rel + 2;
        if let Some(f) = decode(&buf[start..end]) {
            buf.drain(..end);
            return Some(f);
        }
        from = end;
    }
    // nothing usable in the next four candidates: drop this start and look for the next one
    buf.drain(..start + 2);
    None
}

struct Link<'a> {
    stop: &'a AtomicBool,
    latest: &'a Mutex<Option<Arc<Frame>>>,
    count: &'a AtomicU64,
}

impl Link<'_> {
    fn publish(&self, f: Frame) {
        *self.latest.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(f));
        self.count.fetch_add(1, Ordering::Relaxed);
    }
}

/// One connection. Returns how many frames it delivered.
fn once(url: &str, link: &Link) -> Result<u64, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build();
    // the address (and a password in it) stays out of the message
    let resp = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("the camera answered with status {code}"),
        ureq::Error::Transport(t) => format!("cannot reach the camera ({:?})", t.kind()),
    })?;
    let ctype = resp.content_type().to_ascii_lowercase();
    let mut reader = resp.into_reader();
    let mut delivered = 0u64;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    while !link.stop.load(Ordering::SeqCst) {
        let n = reader
            .read(&mut chunk)
            .map_err(|e| format!("the picture stopped: {}", e.kind()))?;
        if n == 0 {
            // a snapshot address ends after one picture: the caller connects again
            return Ok(delivered);
        }
        buf.extend_from_slice(&chunk[..n]);
        while let Some(f) = next_jpeg(&mut buf) {
            link.publish(f);
            delivered += 1;
        }
        // a stream of unknown shape that never yields a picture must not grow without end
        if buf.len() > 16 * 1024 * 1024 {
            return Err(format!("this is not a motion JPEG stream ({ctype})"));
        }
    }
    Ok(delivered)
}

pub struct NetCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    count: Arc<AtomicU64>,
    failed: Arc<Mutex<Option<String>>>,
}

impl NetCapture {
    pub fn start(url: &str) -> NetCapture {
        let stop = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let count = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(Mutex::new(None));
        let (s2, l2, c2, f2, url) = (
            stop.clone(),
            latest.clone(),
            count.clone(),
            failed.clone(),
            url.to_string(),
        );
        let thread = thread::Builder::new()
            .name("redcast-netcam".into())
            .spawn(move || {
                let link = Link {
                    stop: &s2,
                    latest: &l2,
                    count: &c2,
                };
                let mut failures = 0u32;
                while !s2.load(Ordering::SeqCst) {
                    let t = Instant::now();
                    match once(&url, &link) {
                        Ok(n) if n > 0 => failures = 0,
                        Ok(_) => failures += 1,
                        Err(e) => {
                            failures += 1;
                            if failures >= MAX_FAILURES {
                                *f2.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                                return;
                            }
                        }
                    }
                    if failures >= MAX_FAILURES {
                        *f2.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some("the camera sends no picture".into());
                        return;
                    }
                    // a snapshot address is fetched again right away; a failing one waits a moment
                    let wait = if failures == 0 {
                        Duration::from_millis(20)
                    } else {
                        Duration::from_secs(1)
                    };
                    let until = t + wait;
                    while Instant::now() < until && !s2.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            })
            .expect("spawn network camera thread");
        NetCapture {
            stop,
            thread: Some(thread),
            latest,
            count,
            failed,
        }
    }
}

impl FrameSource for NetCapture {
    fn latest(&self) -> Option<Arc<Frame>> {
        self.latest
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn frames(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    fn error(&self) -> Option<String> {
        self.failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

impl Drop for NetCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Try the address: wait up to `secs` for the first picture. `Ok((width, height))` or why not.
pub fn probe(url: &str, secs: u64) -> Result<(u32, u32), String> {
    let cam = NetCapture::start(url);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if let Some(f) = cam.latest() {
            return Ok((f.width, f.height));
        }
        if let Some(e) = cam.error() {
            return Err(e);
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("no picture arrived in time".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn jpeg(r: u8, w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([r, 40, 90]));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .expect("encodes");
        out
    }

    #[test]
    fn frames_are_cut_out_of_a_byte_stream_split_anywhere() {
        let a = jpeg(200, 64, 48);
        let b = jpeg(20, 64, 48);
        let mut stream = Vec::new();
        for part in [&a, &b] {
            stream.extend_from_slice(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n");
            stream.extend_from_slice(part);
            stream.extend_from_slice(b"\r\n");
        }
        // feed it in awkward pieces
        let mut buf = Vec::new();
        let mut got = Vec::new();
        for piece in stream.chunks(37) {
            buf.extend_from_slice(piece);
            while let Some(f) = next_jpeg(&mut buf) {
                got.push(f);
            }
        }
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].width, got[0].height), (64, 48));
        assert!(
            got[0].rgba[0] > 150 && got[1].rgba[0] < 80,
            "the two pictures came in order"
        );
    }

    #[test]
    fn a_motion_jpeg_server_is_read_and_probed() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let port = listener.local_addr().expect("addr").port();
        let pic = jpeg(120, 80, 60);
        thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = s.read(&mut req);
                let _ = s.write_all(
                    b"HTTP/1.0 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\r\n",
                );
                for _ in 0..30 {
                    let head = format!(
                        "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                        pic.len()
                    );
                    if s.write_all(head.as_bytes()).is_err()
                        || s.write_all(&pic).is_err()
                        || s.write_all(b"\r\n").is_err()
                    {
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        });
        let got = probe(&format!("http://127.0.0.1:{port}/video"), 5);
        assert_eq!(got, Ok((80, 60)));
    }
}
