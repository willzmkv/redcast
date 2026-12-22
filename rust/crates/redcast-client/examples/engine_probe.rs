//! `engine_probe [--engine-json PATH] [--start] [--effects] [--mode quality|balanced|fast] [--model rvm|isnet|modnet|birefnet|longpipe] [--blur-kind gaussian|lens] [--seconds N]`: connect to a running engine, optionally start the
//! stream and report fps, load and preview-frame statistics. Frames are only counted and averaged in memory:
//! nothing is written to disk and no frame is ever shown or logged.

use redcast_client::{engine_json, Client, ConnectOptions, Event, Target};
use redcast_proto::msg::{Method, PreviewConfig};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |n: &str| args.iter().any(|a| a == n);
    let value = |n: &str| {
        args.iter()
            .position(|a| a == n)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let path = value("--engine-json")
        .map(PathBuf::from)
        .unwrap_or_else(engine_json::default_path);
    let seconds: u64 = value("--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);

    let (client, rx) = Client::connect(ConnectOptions {
        target: Target::File(path),
        client_name: "engine_probe".into(),
        preview: Some(PreviewConfig {
            max_fps: 30,
            max_width: 640,
            format: "jpeg".into(),
            compare: false,
        }),
        readonly: false,
    });
    let mut state = None;
    let started = Instant::now();
    let mut asked_start = false;
    let mut asked_effects = false;
    let mut frames = 0u32;
    let mut last_report = Instant::now();
    let mut sampling_since: Option<Instant> = None;
    let mut last_size = (0, 0);
    let mut luma_sum = 0f64;
    let mut luma_n = 0u32;
    let mut changed = 0u32;
    let mut prev_mean = f64::NAN;
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Connecting { attempt }) => println!("connecting (attempt {attempt})"),
            Ok(Event::Connected {
                engine,
                version,
                features,
            }) => println!("connected: {engine} {version}, features {features:?}"),
            Ok(Event::Disconnected { reason }) => println!("disconnected: {reason}"),
            Ok(Event::State(s)) => {
                if state.is_none() {
                    println!(
                        "gpu: {} ({}, {}), ready: {}, prepare needed: {}",
                        s.engine.gpu.name,
                        s.engine.gpu.backend,
                        s.video.quality.precision,
                        s.engine.ready,
                        s.prepare.needed
                    );
                    println!(
                        "cameras: {:?}",
                        s.cameras
                            .iter()
                            .map(|c| (c.id.as_str(), c.label.as_str(), c.kind.as_str()))
                            .collect::<Vec<_>>()
                    );
                    println!(
                        "mode: {}x{} @ {}, quality {}",
                        s.video.width, s.video.height, s.video.fps, s.video.quality.mode
                    );
                }
                if flag("--start") && !asked_start && s.engine.ready {
                    println!("-> stream.start");
                    client.call(Method::StreamStart);
                    asked_start = true;
                }
                if flag("--effects") && s.stream.running && !asked_effects {
                    if let Some(kind) = value("--blur-kind") {
                        println!("-> blur kind {kind}");
                        client.set("/video/background/blur_kind", serde_json::json!(kind));
                    }
                    if let Some(model) = value("--model") {
                        println!("-> model {model}");
                        client.set("/video/model", serde_json::json!(model));
                    }
                    if let Some(mode) = value("--mode") {
                        println!("-> quality mode {mode}");
                        client.set("/video/quality/mode", serde_json::json!(mode));
                    }
                    println!("-> background blur + lens preset webcam on");
                    client.set("/video/background/enabled", serde_json::json!(true));
                    client.set("/video/background/blur_intensity", serde_json::json!(0.7));
                    client.call(Method::LensPreset {
                        name: "webcam".into(),
                    });
                    client.set("/video/lens/enabled", serde_json::json!(true));
                    asked_effects = true;
                }
                if s.stream.running && sampling_since.is_none() {
                    println!(
                        "stream running after {:.0} s",
                        started.elapsed().as_secs_f32()
                    );
                    sampling_since = Some(Instant::now());
                    last_report = Instant::now();
                    frames = 0;
                }
                state = Some(s);
            }
            Ok(Event::Reply { method, result, .. }) => println!(
                "{method}: {}",
                match result {
                    Ok(_) => "ok".to_string(),
                    Err(e) => format!("{:?} {}", e.code, e.message),
                }
            ),
            Ok(Event::SetResult { path, result, .. }) => println!(
                "set {path}: {}",
                if result.is_ok() { "ok" } else { "error" }
            ),
            Ok(Event::Toast { key, args, .. }) => println!("toast: {key} {args}"),
            Ok(Event::PreviewReady) => {
                if let Some(f) = client.take_preview() {
                    frames += 1;
                    last_size = (f.width, f.height);
                    // mean luma of a sparse sample, kept only as a number
                    let step = 4 * 97;
                    let (mut sum, mut n) = (0f64, 0u32);
                    for px in f.rgba.chunks(step) {
                        sum +=
                            0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
                        n += 1;
                    }
                    let mean = sum / n.max(1) as f64;
                    luma_sum += mean;
                    luma_n += 1;
                    if prev_mean.is_finite() && (mean - prev_mean).abs() > 0.05 {
                        changed += 1;
                    }
                    prev_mean = mean;
                }
            }
            Err(_) => {}
        }
        if let Some(since) = sampling_since {
            if last_report.elapsed() >= Duration::from_secs(1) {
                if let Some(s) = &state {
                    println!(
                        "t+{:>2}s engine fps {:>5.1} | preview {:>2} frames/s {}x{} | cpu {:>5.1}% gpu {:>3.0}% | lens {} bg {}",
                        since.elapsed().as_secs(), s.stream.fps, frames, last_size.0, last_size.1, s.stats.cpu_pct, s.stats.gpu_pct,
                        s.video.lens.enabled, s.video.background.enabled
                    );
                }
                frames = 0;
                last_report = Instant::now();
            }
            if since.elapsed() >= Duration::from_secs(seconds) {
                break;
            }
        } else if started.elapsed() > Duration::from_secs(if asked_start { 240 } else { 20 }) {
            println!("giving up: the stream did not start");
            break;
        }
    }
    if luma_n > 0 {
        println!("preview: {} frames sampled, mean brightness {:.1}/255, brightness changed in {} frames (a live scene moves)", luma_n, luma_sum / luma_n as f64, changed);
    }
    if flag("--start") {
        client.call(Method::StreamStop);
        std::thread::sleep(Duration::from_millis(800));
        println!("-> stream.stop");
    }
}
