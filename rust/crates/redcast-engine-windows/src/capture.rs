//! Camera capture through Media Foundation (Windows). Cameras are listed with their native modes; a capture
//! thread reads decoded frames (MJPEG/YUY2/NV12 -> RGB32 by the source reader) and keeps only the newest.
//! Frames live in memory only: nothing here writes a frame anywhere.

use crate::shutter::{Control, Shutter};
use redcast_server::Frame;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{GUID, PWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// One camera as found on the machine. `link` is the symbolic link Windows uses; it never leaves the engine.
#[derive(Debug, Clone)]
pub struct CameraInfo {
    pub label: String,
    pub link: String,
    pub modes: Vec<Mode>,
}

/// A native mode: size and the frame rates the camera offers at that size.
#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fps: Vec<u32>,
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    });
}

fn init_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    init();
}

unsafe fn string_attr(a: &IMFActivate, key: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    if a.GetAllocatedString(key, &mut p, &mut len).is_ok() && !p.is_null() {
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len as usize));
        CoTaskMemFree(Some(p.0 as *const _));
        s
    } else {
        String::new()
    }
}

unsafe fn activates() -> windows::core::Result<Vec<IMFActivate>> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.expect("attributes");
    attrs.SetGUID(
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    )?;
    let mut raw: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    MFEnumDeviceSources(&attrs, &mut raw, &mut count)?;
    let mut out = Vec::new();
    for i in 0..count as usize {
        if let Some(a) = (*raw.add(i)).take() {
            out.push(a);
        }
    }
    CoTaskMemFree(Some(raw as *const _));
    Ok(out)
}

fn size_of_type(t: &IMFMediaType) -> Option<(u32, u32)> {
    let v = unsafe { t.GetUINT64(&MF_MT_FRAME_SIZE) }.ok()?;
    Some(((v >> 32) as u32, v as u32))
}

fn rate_of_type(t: &IMFMediaType) -> Option<f64> {
    let v = unsafe { t.GetUINT64(&MF_MT_FRAME_RATE) }.ok()?;
    let (n, d) = ((v >> 32) as f64, (v & 0xffff_ffff) as f64);
    (d > 0.0).then_some(n / d)
}

/// Every camera Windows reports, with its native modes (empty when the camera could not be opened to ask, for
/// example because another program holds it).
pub fn list_cameras() -> Vec<CameraInfo> {
    init_thread();
    let mut out = Vec::new();
    unsafe {
        let Ok(list) = activates() else { return out };
        for a in list {
            let label = string_attr(&a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
            let link = string_attr(&a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
            let mut modes: Vec<Mode> = Vec::new();
            if let Ok(source) = a.ActivateObject::<IMFMediaSource>() {
                if let Ok(reader) = MFCreateSourceReaderFromMediaSource(&source, None) {
                    let mut i = 0;
                    while let Ok(t) = reader.GetNativeMediaType(VIDEO_STREAM, i) {
                        i += 1;
                        if let (Some((w, h)), Some(fps)) = (size_of_type(&t), rate_of_type(&t)) {
                            let fps = fps.round() as u32;
                            match modes.iter_mut().find(|m| m.width == w && m.height == h) {
                                Some(m) => {
                                    if !m.fps.contains(&fps) {
                                        m.fps.push(fps);
                                    }
                                }
                                None => modes.push(Mode {
                                    width: w,
                                    height: h,
                                    fps: vec![fps],
                                }),
                            }
                        }
                    }
                }
                let _ = source.Shutdown();
            }
            for m in &mut modes {
                m.fps.sort_unstable();
            }
            modes.sort_by_key(|m| std::cmp::Reverse((m.width * m.height, m.width)));
            out.push(CameraInfo { label, link, modes });
        }
    }
    out
}

/// Where the pictures come from: a USB camera through Media Foundation ([`Capture`]) or a network camera
/// ([`crate::netcam::NetCapture`]).
pub trait FrameSource: Send + Sync {
    /// The newest frame (shared, never copied here).
    fn latest(&self) -> Option<Arc<Frame>>;
    /// Frames delivered so far.
    fn frames(&self) -> u64;
    /// Why the source ended, if it did.
    fn error(&self) -> Option<String>;
    /// How the camera exposes from the next picture on. Network cameras decide for themselves.
    fn set_shutter(&self, _shutter: Shutter) {}
    /// Whether [`Shutter::Steady`] can make this camera keep its rate.
    fn can_hold_rate(&self) -> bool {
        false
    }
}

impl FrameSource for Capture {
    fn latest(&self) -> Option<Arc<Frame>> {
        Capture::latest(self)
    }

    fn frames(&self) -> u64 {
        Capture::frames(self)
    }

    fn error(&self) -> Option<String> {
        Capture::error(self)
    }
    fn set_shutter(&self, shutter: Shutter) {
        Capture::set_shutter(self, shutter)
    }

    fn can_hold_rate(&self) -> bool {
        self.holds.load(Ordering::Relaxed)
    }
}

/// A running capture. Dropping it stops the thread and releases the camera.
pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    count: Arc<AtomicU64>,
    failed: Arc<Mutex<Option<String>>>,
    shutter: Arc<AtomicU8>,
    /// the camera has the control behind `Shutter::Steady` (known once it is open)
    holds: Arc<AtomicBool>,
}

impl Capture {
    /// Open the camera `link` at about `width`x`height` @ `fps`.
    pub fn start(link: &str, width: u32, height: u32, fps: u32) -> Capture {
        let stop = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let count = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(Mutex::new(None));
        let shutter = Arc::new(AtomicU8::new(0));
        let sh2 = shutter.clone();
        let holds = Arc::new(AtomicBool::new(false));
        let h2 = holds.clone();
        let (s2, l2, c2, f2, link) = (
            stop.clone(),
            latest.clone(),
            count.clone(),
            failed.clone(),
            link.to_string(),
        );
        let thread = thread::Builder::new()
            .name("redcast-capture".into())
            .spawn(move || {
                if let Err(e) =
                    unsafe { run(&link, (width, height, fps), &s2, &l2, &c2, (&sh2, &h2)) }
                {
                    *f2.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
                }
            })
            .expect("spawn capture thread");
        Capture {
            stop,
            thread: Some(thread),
            latest,
            count,
            failed,
            shutter,
            holds,
        }
    }

    /// How the camera exposes from the next picture on.
    pub fn set_shutter(&self, shutter: Shutter) {
        self.shutter.store(shutter as u8, Ordering::Relaxed);
    }

    /// The newest frame (shared, never copied here).
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.latest
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Frames delivered so far.
    pub fn frames(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    /// Why the capture ended, if it did.
    pub fn error(&self) -> Option<String> {
        self.failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn at<T>(what: &str, r: windows::core::Result<T>) -> windows::core::Result<T> {
    r.map_err(|e| windows::core::Error::new(e.code(), format!("{what}: {}", e.message())))
}

unsafe fn run(
    link: &str,
    (width, height, fps): (u32, u32, u32),
    stop: &AtomicBool,
    latest: &Mutex<Option<Arc<Frame>>>,
    count: &AtomicU64,
    (shutter, holds): (&AtomicU8, &AtomicBool),
) -> windows::core::Result<()> {
    init_thread();
    let activate = activates()?
        .into_iter()
        .find(|a| string_attr(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == link)
        .ok_or_else(|| {
            windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "camera not found")
        })?;
    let source: IMFMediaSource = at("activate camera", activate.ActivateObject())?;

    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 2)?;
    let attrs = attrs.expect("attributes");
    // let the reader insert the MJPEG decoder and the colour converter
    at(
        "reader attributes",
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1),
    )?;
    let reader = at(
        "create reader",
        MFCreateSourceReaderFromMediaSource(&source, &attrs),
    )?;

    // pick the native type closest to the request (same size, nearest rate, MJPEG preferred: it carries 30 fps over USB 2)
    let mut best: Option<(i64, IMFMediaType)> = None;
    let mut i = 0;
    while let Ok(t) = reader.GetNativeMediaType(VIDEO_STREAM, i) {
        i += 1;
        let (Some((w, h)), Some(r)) = (size_of_type(&t), rate_of_type(&t)) else {
            continue;
        };
        let sub = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
        let mut score = (w as i64 - width as i64).abs() * 4
            + (h as i64 - height as i64).abs() * 4
            + ((r - fps as f64).abs() * 50.0) as i64;
        if sub != MFVideoFormat_MJPG {
            score += 20;
        }
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, t));
        }
    }
    let (_, native) = best.ok_or_else(|| {
        windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "no video modes")
    })?;
    at(
        "set native type",
        reader.SetCurrentMediaType(VIDEO_STREAM, None, &native),
    )?;
    let (w, h) = size_of_type(&native).unwrap_or((width, height));

    // ask for 32-bit RGB at the same size and rate
    let out: IMFMediaType = MFCreateMediaType()?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
    at(
        "set RGB32 output type",
        reader.SetCurrentMediaType(VIDEO_STREAM, None, &out),
    )?;
    let current = at("get current type", reader.GetCurrentMediaType(VIDEO_STREAM))?;
    // negative stride = bottom-up rows
    let stride = current
        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
        .map(|v| v as i32)
        .unwrap_or((w * 4) as i32);
    let bottom_up = stride < 0;

    let row = (w * 4) as usize;
    let mut control = Control::open(&source);
    holds.store(
        control.as_ref().is_some_and(Control::can_hold_rate),
        Ordering::Relaxed,
    );
    let mut exposing = Shutter::Auto;
    while !stop.load(Ordering::SeqCst) {
        let wanted = Shutter::from_index(shutter.load(Ordering::Relaxed));
        if wanted != exposing {
            exposing = wanted;
            match control.as_mut().map(|c| (c.apply(wanted), c.describe())) {
                Some((Ok(()), now)) => eprintln!("[redcastd] shutter {wanted:?}: {now}"),
                Some((Err(e), now)) => {
                    eprintln!("[redcastd] shutter {wanted:?} refused: {e}; {now}")
                }
                None => eprintln!("[redcastd] this camera has no shutter control"),
            }
        }
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        at(
            "read sample",
            reader.ReadSample(
                VIDEO_STREAM,
                0,
                None,
                Some(&mut flags),
                None,
                Some(&mut sample),
            ),
        )?;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
        let Some(sample) = sample else {
            thread::sleep(Duration::from_millis(2));
            continue;
        };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut data, None, Some(&mut len))?;
        if !data.is_null() && len as usize >= row * h as usize {
            let src = std::slice::from_raw_parts(data, row * h as usize);
            let mut rgba = vec![255u8; row * h as usize];
            for y in 0..h as usize {
                let from = if bottom_up {
                    (h as usize - 1 - y) * row
                } else {
                    y * row
                };
                let (s, d) = (&src[from..from + row], &mut rgba[y * row..(y + 1) * row]);
                for (sp, dp) in s
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(d.as_chunks_mut::<4>().0.iter_mut())
                {
                    dp[0] = sp[2]; // B G R X -> R G B A
                    dp[1] = sp[1];
                    dp[2] = sp[0];
                }
            }
            *latest.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(Frame {
                width: w,
                height: h,
                rgba,
            }));
            count.fetch_add(1, Ordering::Relaxed);
        }
        let _ = buffer.Unlock();
    }
    // the camera gets its own settings back before it closes
    drop(control);
    let _ = source.Shutdown();
    Ok(())
}
