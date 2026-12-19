// RedCast Studio front - prototype (Canon direction). In-process state only.
// Not a product yet: it exists to settle spike S6 (popups inside the window, HiDPI, performance) and the look.
//
// Usage:
//   redcast-ui                              run the window
//   redcast-ui --snapshot out.png [--tab 1] [--popup lens] [--hover x,y] [--compare] [--dialog]   render once off-screen and exit (for design review)
//   SLINT_SCALE_FACTOR=1.75 redcast-ui ...  emulate a 175 % display
slint::include_modules!();

use slint::{Image, ModelRc, Model, Rgba8Pixel, SharedPixelBuffer, SharedString, TimerMode, VecModel};
use std::cell::Cell;
use std::rc::Rc;

/// A synthetic scene (never a camera frame): room, shelf, window, string lights and a faceless figure.
/// `soften` = the processed (blurred background) look; false = the sharper original.
fn synthetic_preview(w: u32, h: u32, soften: bool) -> Image {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let px = buf.make_mut_slice();
    let (wf, hf) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / wf, y as f32 / hf);
            // wall gradient
            let mut c = [
                (0x3a as f32 * (1.0 - fy) + 0x1d as f32 * fy) as u8,
                (0x2c as f32 * (1.0 - fy) + 0x2a as f32 * fy) as u8,
                (0x36 as f32 * (1.0 - fy) + 0x35 as f32 * fy) as u8,
            ];
            if fy > 0.83 {
                c = [0x10, 0x16, 0x1c];
            }
            // window
            if (0.58..0.79).contains(&fx) && (0.13..0.55).contains(&fy) {
                c = [0xdd, 0x9c, 0x78];
            }
            // frames
            if (0.27..0.37).contains(&fx) && (0.15..0.29).contains(&fy) {
                c = [0xc9, 0xa1, 0x5a];
            }
            if (0.39..0.47).contains(&fx) && (0.11..0.32).contains(&fy) {
                c = [0x5a, 0x7e, 0xa6];
            }
            // shelf
            if fx > 0.82 && ((fy - 0.58).abs() < 0.008 || (fy - 0.73).abs() < 0.008) {
                c = [0x7b, 0x6a, 0x74];
            }
            // soften the background (blur look) by a coarse blend toward the average
            let k = if soften { 0.2 } else { 0.0 };
            let soft = |v: u8| ((v as f32) * (1.0 - k) + 52.0 * k) as u8;
            c = [soft(c[0]), soft(c[1]), soft(c[2])];
            // figure
            let cx = 0.497;
            let head = ((fx - cx) / 0.07).powi(2) + ((fy - 0.46) / 0.155).powi(2) < 1.0;
            let neck = (fx - cx).abs() < 0.026 && (0.56..0.70).contains(&fy);
            let shoulders = {
                let dx = (fx - cx) / 0.23;
                fy > 0.69 && dx.abs() < 1.0 && fy > 0.69 + 0.28 * dx * dx * 0.55
            };
            let hair = ((fx - cx) / 0.075).powi(2) + ((fy - 0.40) / 0.12).powi(2) < 1.0 && fy < 0.43;
            if shoulders {
                c = [0x3b, 0x45, 0x60];
            }
            if neck {
                c = [0xc9, 0x95, 0x78];
            }
            if head {
                c = [0xd9, 0xa9, 0x8c];
            }
            if hair {
                c = [0x2a, 0x1d, 0x1a];
            }
            px[(y * w + x) as usize] = Rgba8Pixel { r: c[0], g: c[1], b: c[2], a: 255 };
        }
    }
    Image::from_rgba8(buf)
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    let ui = AppWindow::new()?;
    ui.set_preview(synthetic_preview(1280, 720, true));
    ui.set_original(synthetic_preview(1280, 720, false));

    // Sources. The address typed in the dialog is only validated: it is never stored, printed or shown
    // (it can carry credentials); the list shows a generic label, like network_camera.label() does.
    let sources = Rc::new(VecModel::from(vec![SharedString::from("Logitech C922"), SharedString::from("Pixel 8 (phone)")]));
    ui.set_sources(ModelRc::from(sources.clone()));
    {
        let weak = ui.as_weak();
        let sources = sources.clone();
        ui.on_add_source(move |url| -> SharedString {
            let u = url.trim().to_ascii_lowercase();
            let label = if u.starts_with("rtsp://") || u.starts_with("rtsps://") {
                "RTSP camera"
            } else if u.starts_with("http://") || u.starts_with("https://") {
                "Phone / IP camera"
            } else {
                return "Use an address that starts with http://, https://, rtsp:// or rtsps://.".into();
            };
            let rest = u.split_once("://").map(|(_, r)| r).unwrap_or("");
            if rest.is_empty() || rest.starts_with('/') {
                return "The address has no host.".into();
            }
            let n = sources.row_count();
            sources.push(format!("{label} {}", n - 1).into());
            weak.unwrap().set_source_idx(n as i32);
            "".into()
        });
    }
    if args.iter().any(|a| a == "--compare") {
        ui.set_compare_on(true);
    }
    if args.iter().any(|a| a == "--dialog") {
        ui.set_dialog_open(true);
    }

    if let Some(tab) = arg_value(&args, "--tab").and_then(|t| t.parse::<i32>().ok()) {
        ui.set_tab(tab);
    }

    // --drag: replay a press, moves and a release on the first ruler (smoke test for crashes), then keep going
    if args.iter().any(|a| a == "--drag") {
        use slint::platform::{PointerEventButton, WindowEvent};
        ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
        ui.window().set_position(slint::PhysicalPosition::new(-6000, -6000));
        let weak = ui.as_weak();
        // hover long enough for the help to open, then drag, then hover a cell and a button
        let step = |ms: u64, f: Box<dyn FnOnce(&AppWindow)>, weak: slint::Weak<AppWindow>| {
            slint::Timer::single_shot(std::time::Duration::from_millis(ms), move || f(&weak.unwrap()));
        };
        let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
        let w1 = weak.clone();
        step(600, Box::new(move |ui| { ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(1000.0, 450.0) }); }), w1);
        step(1500, Box::new(move |ui| {
            let w = ui.window();
            w.dispatch_event(WindowEvent::PointerPressed { position: at(1000.0, 450.0), button: PointerEventButton::Left });
            for x in [1020.0, 1060.0, 1100.0, 1150.0, 1180.0, 1230.0, 900.0, 1100.0] {
                w.dispatch_event(WindowEvent::PointerMoved { position: at(x, 452.0) });
            }
            w.dispatch_event(WindowEvent::PointerReleased { position: at(1100.0, 452.0), button: PointerEventButton::Left });
            println!("drag replayed; blur = {}", ui.get_blur());
        }), weak.clone());
        step(1700, Box::new(move |ui| { ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(980.0, 190.0) }); }), weak.clone());
        step(2600, Box::new(move |ui| { ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(300.0, 757.0) }); }), weak.clone());
        step(3500, Box::new(move |ui| { ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(1100.0, 455.0) }); }), weak.clone());
        step(4400, Box::new(move |ui| { println!("hover sequence finished; blur = {}", ui.get_blur()); slint::quit_event_loop().ok(); }), weak.clone());
        ui.show()?;
        slint::run_event_loop()?;
        return Ok(());
    }

    if let Some(out) = arg_value(&args, "--snapshot") {
        let popup = arg_value(&args, "--popup");
        let hover = arg_value(&args, "--hover");
        let size = slint::LogicalSize::new(1280.0, 800.0);
        ui.window().set_size(size);
        ui.window().set_position(slint::PhysicalPosition::new(-6000, -6000));
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(700), move || {
            let ui = weak.unwrap();
            if popup.as_deref() == Some("lens") {
                ui.set_tab(1);
                let weak_p = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
                    weak_p.unwrap().set_demo_lens_popup(true);
                });
            }
            // --hover x,y: park the pointer there so the help overlay is part of the picture
            if let Some((x, y)) = hover.as_deref().and_then(|h| h.split_once(',')).and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                ui.window().dispatch_event(slint::platform::WindowEvent::PointerMoved { position: slint::LogicalPosition::new(x, y) });
            }
            let weak2 = ui.as_weak();
            let out = out.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(1100), move || {
                let ui = weak2.unwrap();
                match ui.window().take_snapshot() {
                    Ok(buf) => {
                        let (w, h) = (buf.width(), buf.height());
                        image::save_buffer(&out, buf.as_bytes(), w, h, image::ColorType::Rgba8).expect("save png");
                        println!("snapshot {}x{} -> {}", w, h, out);
                    }
                    Err(e) => eprintln!("snapshot failed: {e}"),
                }
                slint::quit_event_loop().ok();
            });
        });
        ui.show()?;
        slint::run_event_loop()?;
        return Ok(());
    }

    // broadcast clock for the LIVE label
    let secs = Rc::new(Cell::new(0u32));
    let rec_timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        rec_timer.start(TimerMode::Repeated, std::time::Duration::from_secs(1), move || {
            let ui = weak.unwrap();
            secs.set(if ui.get_live() { secs.get() + 1 } else { 0 });
            let s = secs.get();
            ui.set_rec_time(format!("{:02}:{:02}", s / 60, s % 60).into());
        });
    }
    ui.run()
}
