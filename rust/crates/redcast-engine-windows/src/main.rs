//! `redcastd`: the RedCast engine for Windows, served over API v1 on 127.0.0.1.
//!
//! redcastd [--port N] [--engine-json DIR]     run the engine (default port 43117, engine.json in %LOCALAPPDATA%\RedCast)
//! redcastd --probe-camera                      list cameras and capture 4 s from the first one (fps and brightness only)
//! redcastd --grab DIR [N [MS]]                 developer bench: save N frames to DIR (local files); MS 0 = every picture, for movement
//! redcastd --probe-shutter                     developer bench: rate and brightness per shutter setting (no picture saved)
//! redcastd --compare DIR                       developer bench: every model on the same frames, contact sheets in DIR

#[cfg(windows)]
mod assist;
#[cfg(windows)]
mod bridge;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod depth;
#[cfg(windows)]
mod effects;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod matting;
#[cfg(windows)]
mod models;
#[cfg(windows)]
mod netcam;
#[cfg(windows)]
mod offline;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod processor;
#[cfg(windows)]
mod room;
#[cfg(windows)]
mod secrets;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shutter;
mod single;

#[cfg(windows)]
fn probe_camera() {
    let cams = capture::list_cameras();
    if cams.is_empty() {
        println!("no cameras found");
        return;
    }
    for (i, c) in cams.iter().enumerate() {
        println!("camera {i}: {} ({} modes)", c.label, c.modes.len());
        for m in c.modes.iter().take(6) {
            println!("    {}x{} @ {:?}", m.width, m.height, m.fps);
        }
    }
    let Some(cam) = cams.first() else { return };
    println!("capturing 4 s from {} at 1280x720@30 ...", cam.label);
    let cap = capture::Capture::start(&cam.link, 1280, 720, 30);
    let start = std::time::Instant::now();
    let (mut luma, mut n, mut size) = (0f64, 0u32, (0, 0));
    let mut last = 0u64;
    while start.elapsed().as_secs() < 4 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if cap.frames() != last {
            last = cap.frames();
            if let Some(f) = cap.latest() {
                size = (f.width, f.height);
                let (mut s, mut k) = (0f64, 0u32);
                for px in f.rgba.chunks(4 * 97) {
                    s += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
                    k += 1;
                }
                luma += s / k.max(1) as f64;
                n += 1;
            }
        }
        if let Some(e) = cap.error() {
            println!("capture failed: {e}");
            return;
        }
    }
    println!(
        "{}x{}: {} frames in {:.1} s = {:.1} fps, mean brightness {:.0}/255 (sampled, nothing stored)",
        size.0,
        size.1,
        cap.frames(),
        start.elapsed().as_secs_f32(),
        cap.frames() as f32 / start.elapsed().as_secs_f32(),
        luma / n.max(1) as f64
    );
}

#[cfg(windows)]
fn serve(args: &[String]) -> std::io::Result<()> {
    use redcast_engine_core::Core;
    // Windows sleeps in 15.6 ms steps by default, which would hold the preview at about 21 fps
    unsafe {
        windows::Win32::Media::timeBeginPeriod(1);
    }
    let value = |n: &str| {
        args.iter()
            .position(|a| a == n)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let port: u16 = value("--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(43117);
    // the OBS address sits next to the API port; port 0 (any free one) stays 0
    let bridge_port = if port == 0 {
        0
    } else {
        port.checked_add(1).unwrap_or(0)
    };
    let dir = value("--engine-json")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
                .join("RedCast")
        });
    let running = redcast_server::start(
        redcast_server::Options {
            port,
            engine_json_dir: Some(dir),
            ..Default::default()
        },
        Box::new(Core::new(
            platform::WinPlatform::new().with_bridge(bridge_port),
        )),
    )?;
    println!("[redcastd] listening on 127.0.0.1:{} (api 1)", running.port);
    while !running.stopped() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    running.stop();
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    {
        if args.iter().any(|a| a == "--probe-camera") {
            probe_camera();
            return;
        }
        if args.iter().any(|a| a == "--probe-shutter") {
            offline::probe_shutter();
            return;
        }
        // developer bench: frames to a local folder, then every model on the same frames (see offline.rs)
        let value = |name: &str, off: usize| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + off))
        };
        if let Some(dir) = value("--grab", 1) {
            let count = value("--grab", 2)
                .and_then(|v| v.parse().ok())
                .unwrap_or(10);
            let interval = value("--grab", 3)
                .and_then(|v| v.parse().ok())
                .unwrap_or(1500);
            if let Err(e) = offline::grab(std::path::Path::new(dir), count, interval) {
                eprintln!("redcastd --grab: {e}");
                std::process::exit(1);
            }
            return;
        }
        if let Some(dir) = value("--compare", 1) {
            if let Err(e) = offline::compare(std::path::Path::new(dir)) {
                eprintln!("redcastd --compare: {e}");
                std::process::exit(1);
            }
            return;
        }
        if let Err(e) = serve(&args) {
            eprintln!("redcastd: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        eprintln!("redcastd: this build is for Windows; Linux has its own engine");
    }
}
