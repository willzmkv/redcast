//! Offline validation bench (developer tool, never part of a normal run):
//!
//!   redcastd --grab DIR [COUNT [INTERVAL_MS]]   save COUNT frames from the first camera into DIR as PNG
//!   redcastd --compare DIR                      run the SAME frames of DIR through every matting model and write
//!                                               contact sheets (original + each model) next to them
//!
//! The files are plain local files in a folder the caller chooses; nothing is sent anywhere and the caller deletes the
//! folder when done. Its job is to let a matte be judged by eye, on the same frames, model against model.

use crate::capture::{self, Capture};
use crate::depth::{self, DepthMap, DEPTH_SIZE};
use crate::effects::{BlurKind, Effects, Mode};
use crate::gpu::GpuPost;
use crate::matting::Matter;
use crate::models::{self, Model};
use crate::single::{guided_filter, SingleMatter};
use redcast_proto::state::EngineState;
use redcast_server::Frame;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn save_png(path: &Path, f: &Frame) -> Result<(), String> {
    image::save_buffer(
        path,
        &f.rgba,
        f.width,
        f.height,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| format!("{}: {e}", path.display()))
}

fn load_png(path: &Path) -> Result<Frame, String> {
    let img = image::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .to_rgba8();
    Ok(Frame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

/// Rate and brightness of the first camera for every shutter setting. Only numbers; no picture is kept.
pub fn probe_shutter() {
    use crate::shutter::Shutter;
    let Some(cam) = capture::list_cameras().into_iter().next() else {
        println!("no camera");
        return;
    };
    let c = Capture::start(&cam.link, 1280, 720, 30);
    for s in [Shutter::Auto, Shutter::Steady, Shutter::Fast, Shutter::Auto] {
        c.set_shutter(s);
        std::thread::sleep(Duration::from_millis(3500));
        let (n, t) = (c.frames(), Instant::now());
        std::thread::sleep(Duration::from_secs(3));
        let fps = (c.frames() - n) as f64 / t.elapsed().as_secs_f64();
        let light = c.latest().map_or(0.0, |f| {
            let px = f.rgba.as_chunks::<4>().0;
            px.iter().map(|p| p[1] as f64).sum::<f64>() / px.len() as f64
        });
        println!("{s:?}: {fps:.1} pictures/s, brightness {light:.0}");
    }
    if let Some(e) = c.error() {
        println!("camera: {e}");
    }
}

/// Save `count` frames, `interval_ms` apart, from the first camera.
pub fn grab(dir: &Path, count: usize, interval_ms: u64) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let cams = capture::list_cameras();
    let cam = cams.first().ok_or("no camera found")?;
    println!("camera: {}", cam.label);
    let cap = Capture::start(&cam.link, 1280, 720, 30);
    cap.set_shutter(crate::shutter::Shutter::Steady); // as the engine starts
    let t = Instant::now();
    while cap.latest().is_none() {
        if let Some(e) = cap.error() {
            return Err(format!("capture failed: {e}"));
        }
        if t.elapsed() > Duration::from_secs(10) {
            return Err("no frame from the camera in 10 s".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // let the exposure settle
    std::thread::sleep(Duration::from_secs(2));
    if interval_ms == 0 {
        // every picture the camera gives, kept in memory first: writing files would lose some
        println!("move now");
        let (mut seen, mut all) = (cap.frames(), Vec::with_capacity(count));
        while all.len() < count {
            if let Some(e) = cap.error() {
                return Err(format!("capture failed: {e}"));
            }
            if cap.frames() != seen {
                seen = cap.frames();
                all.extend(cap.latest());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("stop; saving");
        for (i, f) in all.iter().enumerate() {
            save_png(&dir.join(format!("frame_{i:03}.png")), f)?;
        }
        println!("saved {count} frames to {}", dir.display());
        return Ok(());
    }
    for i in 0..count {
        println!("frame {}/{count}: pose now", i + 1);
        std::thread::sleep(Duration::from_millis(interval_ms));
        let f = cap.latest().ok_or("the camera stopped")?;
        save_png(&dir.join(format!("frame_{i:02}.png")), &f)?;
    }
    println!("saved {count} frames to {}", dir.display());
    Ok(())
}

/// Average 2x2 blocks: a quarter-size copy for the contact sheet.
fn half(f: &Frame) -> Frame {
    let (w, h) = ((f.width / 2) as usize, (f.height / 2) as usize);
    let mut rgba = vec![255u8; w * h * 4];
    let src = |x: usize, y: usize, c: usize| f.rgba[(y * f.width as usize + x) * 4 + c] as u32;
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let s = src(2 * x, 2 * y, c)
                    + src(2 * x + 1, 2 * y, c)
                    + src(2 * x, 2 * y + 1, c)
                    + src(2 * x + 1, 2 * y + 1, c);
                rgba[(y * w + x) * 4 + c] = (s / 4) as u8;
            }
        }
    }
    Frame {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

/// A `w` x `h` window of `f` at full size, for looking at an edge closely.
fn crop(f: &Frame, x0: usize, y0: usize, w: usize, h: usize) -> Frame {
    let fw = f.width as usize;
    let mut rgba = vec![255u8; w * h * 4];
    for y in 0..h {
        let s = ((y0 + y) * fw + x0) * 4;
        rgba[y * w * 4..(y + 1) * w * 4].copy_from_slice(&f.rgba[s..s + w * 4]);
    }
    Frame {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

/// Cells in a grid, `cols` wide, with a 4 px grey gutter.
fn sheet(cells: &[Frame], cols: usize) -> Frame {
    let (cw, ch) = (cells[0].width as usize, cells[0].height as usize);
    let rows = cells.len().div_ceil(cols);
    let (w, h) = (cols * cw + (cols + 1) * 4, rows * ch + (rows + 1) * 4);
    let mut rgba = vec![60u8; w * h * 4];
    for p in rgba.chunks_mut(4) {
        p[3] = 255;
    }
    for (i, c) in cells.iter().enumerate() {
        let (ox, oy) = (4 + (i % cols) * (cw + 4), 4 + (i / cols) * (ch + 4));
        for y in 0..ch {
            let d = ((oy + y) * w + ox) * 4;
            let s = y * cw * 4;
            rgba[d..d + cw * 4].copy_from_slice(&c.rgba[s..s + cw * 4]);
        }
    }
    Frame {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

struct Config {
    name: &'static str,
    model: Model,
    ratio: f32,
}

const CONFIGS: [Config; 7] = [
    Config {
        name: "rvm-ultra",
        model: Model::ResNet50,
        ratio: 0.5,
    },
    Config {
        name: "rvm-quality",
        model: Model::ResNet50,
        ratio: 0.375,
    },
    Config {
        name: "rvm-fast",
        model: Model::MobileNet,
        ratio: 0.25,
    },
    Config {
        name: "modnet",
        model: Model::ModNet,
        ratio: 1.0,
    },
    Config {
        name: "isnet",
        model: Model::IsNet,
        ratio: 1.0,
    },
    Config {
        name: "birefnet",
        model: Model::BiRefNet,
        ratio: 1.0,
    },
    Config {
        name: "longpipe",
        model: Model::Longpipe,
        ratio: 1.0,
    },
];

/// The matte (and the foreground colour, for RVM) of `frame` with one configuration.
fn matte(
    cfg: &Config,
    frame: &Frame,
    rvm: &mut HashMap<Model, Matter>,
    single: &mut HashMap<Model, SingleMatter>,
) -> Result<(Vec<f32>, Option<Vec<u8>>), String> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if cfg.model.single_frame() {
        if let std::collections::hash_map::Entry::Vacant(slot) = single.entry(cfg.model) {
            slot.insert(SingleMatter::new(cfg.model)?);
        }
        let m = single.get_mut(&cfg.model).expect("just inserted");
        let mut alpha = m.matte(&frame.rgba, w, h)?;
        if cfg.model.needs_guided_filter() {
            guided_filter(&frame.rgba, &mut alpha, w, h);
        }
        let fgr = crate::effects::estimate_foreground(&frame.rgba, &alpha, w, h);
        return Ok((alpha, Some(fgr)));
    }
    if let std::collections::hash_map::Entry::Vacant(slot) = rvm.entry(cfg.model) {
        slot.insert(Matter::new(&models::path(cfg.model), 0)?);
    }
    let m = rvm.get_mut(&cfg.model).expect("just inserted");
    // a still picture: let the recurrent state settle on it before reading the result
    let mut last = m.matte(&frame.rgba, w, h, cfg.ratio)?;
    for _ in 0..3 {
        last = m.matte(&frame.rgba, w, h, cfg.ratio)?;
    }
    Ok((last.pha, Some(last.fgr)))
}

pub fn compare(dir: &Path) -> Result<(), String> {
    let mut frames: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with("frame_") && n.ends_with(".png") && !n.contains("sheet")
            })
        })
        .collect();
    frames.sort();
    if frames.is_empty() {
        return Err(format!("no frame_*.png in {}", dir.display()));
    }
    let mut gpu = GpuPost::new()?;
    let (mut rvm, mut single) = (HashMap::new(), HashMap::new());
    let st = EngineState::config_defaults();
    // the depth network, for the lens-blur sheet (skipped when its file is not there)
    let mut depth_net = if models::exists(Model::Depth) {
        Some(SingleMatter::new(Model::Depth)?)
    } else {
        println!("no depth model on disk: the lens-blur sheet is skipped");
        None
    };
    let mut depth_version = 0u64;
    for path in &frames {
        let frame = load_png(path)?;
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
        let mut remove_cells = vec![half(&frame)];
        let mut blur_cells = vec![half(&frame)];
        let mut quality_matte: Option<(Vec<f32>, Option<Vec<u8>>)> = None;
        // two full-size windows (the hair line and a shoulder) of every result, to judge the edge up close
        let (mut head_cells, mut shoulder_cells) = (
            vec![crop(&frame, 460, 150, 320, 240)],
            vec![crop(&frame, 260, 430, 320, 240)],
        );
        for cfg in &CONFIGS {
            let t = Instant::now();
            let (alpha, fgr) = matte(cfg, &frame, &mut rvm, &mut single)?;
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if cfg.name == "rvm-quality" {
                quality_matte = Some((alpha.clone(), fgr.clone()));
            }
            for (mode, cells) in [
                (Mode::Remove, &mut remove_cells),
                (Mode::Blur, &mut blur_cells),
            ] {
                let mut fx = Effects::from_state(&st, None);
                fx.background = true;
                fx.mode = mode;
                fx.mirror = false;
                fx.model = cfg.model;
                fx.ratio = cfg.ratio;
                fx.blur = 0.7;
                fx.dim = 0.0;
                fx.desaturate = 0.0;
                fx.lens.enabled = false;
                let out = gpu.process_with(&frame, Some(&alpha), fgr.as_deref(), &fx, None)?;
                if mode == Mode::Remove {
                    head_cells.push(crop(&out, 460, 150, 320, 240));
                    shoulder_cells.push(crop(&out, 260, 430, 320, 240));
                }
                cells.push(half(&out));
            }
            println!("{stem} {:<12} {ms:6.1} ms (a few runs inside)", cfg.name);
        }
        save_png(
            &dir.join(format!("{stem}_sheet_remove.png")),
            &sheet(&remove_cells, 3),
        )?;
        // the same matte (RVM Quality) with the soft blur and with the lens blur at three strengths, and the depth map
        if let (Some(net), Some((alpha, fgr))) = (depth_net.as_mut(), quality_matte.as_ref()) {
            let (raw, iw, ih) =
                net.raw(&frame.rgba, frame.width as usize, frame.height as usize)?;
            if iw != DEPTH_SIZE || ih != DEPTH_SIZE {
                return Err("unexpected depth map size".into());
            }
            let (mut near, _, _) = depth::normalise(&raw);
            let (w, h) = (frame.width as usize, frame.height as usize);
            let focus = depth::focus_depth(&near, DEPTH_SIZE, alpha, w, h);
            depth::remove_person(&mut near, DEPTH_SIZE, alpha, w, h);
            depth_version += 1;
            let map = DepthMap {
                near,
                focus,
                version: depth_version,
            };
            println!("{stem} focus depth {focus:?}");
            let mut cells = vec![half(&frame)];
            let mut grey = frame.clone();
            for y in 0..frame.height as usize {
                for x in 0..frame.width as usize {
                    let v = (map.near[(y * DEPTH_SIZE / frame.height as usize) * DEPTH_SIZE
                        + x * DEPTH_SIZE / frame.width as usize]
                        * 255.0) as u8;
                    let o = (y * frame.width as usize + x) * 4;
                    grey.rgba[o] = v;
                    grey.rgba[o + 1] = v;
                    grey.rgba[o + 2] = v;
                }
            }
            for (kind, blur) in [
                (BlurKind::Gaussian, 0.7),
                (BlurKind::Lens, 0.4),
                (BlurKind::Lens, 0.7),
                (BlurKind::Lens, 1.0),
            ] {
                let mut fx = Effects::from_state(&st, None);
                fx.background = true;
                fx.mode = Mode::Blur;
                fx.kind = kind;
                fx.mirror = false;
                fx.model = Model::ResNet50;
                fx.blur = blur;
                fx.dim = 0.0;
                fx.desaturate = 0.0;
                fx.lens.enabled = false;
                let out = gpu.process_with(
                    &frame,
                    Some(alpha),
                    fgr.as_deref(),
                    &fx,
                    focus.map(|f| (&map, f)),
                )?;
                cells.push(half(&out));
            }
            cells.push(half(&grey));
            save_png(
                &dir.join(format!("{stem}_sheet_lensblur.png")),
                &sheet(&cells, 3),
            )?;
        }
        let mut detail = head_cells;
        detail.extend(shoulder_cells);
        save_png(
            &dir.join(format!("{stem}_sheet_detail.png")),
            &sheet(&detail, CONFIGS.len() + 1),
        )?;
        save_png(
            &dir.join(format!("{stem}_sheet_blur.png")),
            &sheet(&blur_cells, 3),
        )?;
    }
    println!(
        "sheets written next to the frames in {} (original, rvm-ultra, rvm-quality, rvm-fast, modnet, isnet, birefnet, longpipe)",
        dir.display()
    );
    Ok(())
}
