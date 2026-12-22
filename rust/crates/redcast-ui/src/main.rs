// RedCast Studio front - prototype (Canon direction). In-process state only.
// Not a product yet: it exists to settle spike S6 (popups inside the window, HiDPI, performance) and the look.
//
// Usage:
//   redcast-ui                              run the window
//   redcast-ui --snapshot out.png [--tab 1] [--scroll 400] [--popup lens] [--hover x,y] [--compare] [--dialog]   render once off-screen and exit (for design review)
//   SLINT_SCALE_FACTOR=1.75 redcast-ui ...  emulate a 175 % display
slint::include_modules!();

use slint::{
    Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, TimerMode, VecModel,
};
mod binding;
mod engine_selftest;

use std::cell::Cell;
use std::rc::Rc;

/// `soften` = the processed (blurred background) look; false = the sharper original.
fn synthetic_preview(w: u32, h: u32, soften: bool) -> Image {
    let rgba = redcast_synth::scene_rgba(w, h, soften, 0.0);
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &rgba, w, h,
    ))
}

type Step = (u64, Box<dyn Fn(&AppWindow)>);
type Check = Rc<dyn Fn(&str, bool)>;
type Results = Rc<std::cell::RefCell<Vec<(String, bool)>>>;

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1).cloned())
}

/// `--mock` starts the in-process mock engine; `--engine [engine.json]` connects to a running engine.
fn engine_options(
    args: &[String],
    keep: &mut Option<redcast_mock_engine::server::Running>,
) -> Option<redcast_client::ConnectOptions> {
    use redcast_client::{engine_json, ConnectOptions, Target};
    let target = if args.iter().any(|a| a == "--mock") {
        let running = redcast_mock_engine::server::start(redcast_mock_engine::server::Options {
            token: Some("mock-token".into()),
            ..Default::default()
        })
        .expect("mock engine starts");
        let target = Target::Fixed {
            port: running.port,
            token: redcast_proto::msg::Secret("mock-token".into()),
        };
        *keep = Some(running);
        target
    } else {
        let i = args.iter().position(|a| a == "--engine")?;
        let path = args
            .get(i + 1)
            .filter(|p| !p.starts_with("--"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(engine_json::default_path);
        Target::File(path)
    };
    Some(ConnectOptions {
        target,
        client_name: "redcast-ui".into(),
        preview: None,
        readonly: false,
    })
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    let ui = AppWindow::new()?;
    ui.set_preview(synthetic_preview(1280, 720, true));
    ui.set_original(synthetic_preview(1280, 720, false));

    // Sources. The address typed in the dialog is only validated: it is never stored, printed or shown
    // (it can carry credentials); the list shows a generic label, like network_camera.label() does.
    let sources = Rc::new(VecModel::from(vec![
        SharedString::from("Logitech C922"),
        SharedString::from("Pixel 8 (phone)"),
    ]));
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
                return "Use an address that starts with http://, https://, rtsp:// or rtsps://."
                    .into();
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
    if args.iter().any(|a| a == "--disable-effects") {
        // look of an engine that only has background and lens
        ui.set_feat_frame(false);
        ui.set_feat_eye(false);
        ui.set_feat_relight(false);
        ui.set_feat_beauty(false);
    }
    if args.iter().any(|a| a == "--compare") {
        ui.set_compare_on(true);
    }
    if args.iter().any(|a| a == "--dialog") {
        ui.set_dialog_open(true);
    }

    if let Some(px) = arg_value(&args, "--scroll").and_then(|t| t.parse::<f32>().ok()) {
        ui.set_fx_scroll_start(px);
    }
    if let Some(tab) = arg_value(&args, "--tab").and_then(|t| t.parse::<i32>().ok()) {
        ui.set_tab(tab);
    }

    if args.iter().any(|a| a == "--selftest-engine") {
        return engine_selftest::run(ui, args.iter().any(|a| a == "cold"));
    }

    // --selftest: drive the real window with pointer and key events and check the state after each action.
    // Coordinates are logical pixels of the 1280x800 layout (see snapshots/main_100.png).
    if args.iter().any(|a| a == "--selftest") {
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        use std::cell::RefCell;
        ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
        ui.window()
            .set_position(slint::PhysicalPosition::new(-6000, -6000));
        let results: Results = Rc::new(RefCell::new(Vec::new()));
        let ck: Check = {
            let r = results.clone();
            Rc::new(move |name: &str, ok: bool| {
                println!("{} {}", if ok { "PASS" } else { "FAIL" }, name);
                r.borrow_mut().push((name.to_string(), ok));
            })
        };
        let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
        let mv = move |ui: &AppWindow, x: f32, y: f32| {
            ui.window()
                .dispatch_event(WindowEvent::PointerMoved { position: at(x, y) })
        };
        let down = move |ui: &AppWindow, x: f32, y: f32| {
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: at(x, y),
                button: PointerEventButton::Left,
            })
        };
        let up = move |ui: &AppWindow, x: f32, y: f32| {
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: at(x, y),
                button: PointerEventButton::Left,
            })
        };
        let click = move |ui: &AppWindow, x: f32, y: f32| {
            mv(ui, x, y);
            down(ui, x, y);
            up(ui, x, y);
        };
        let typ = move |ui: &AppWindow, s: &str| {
            for ch in s.chars() {
                ui.window().dispatch_event(WindowEvent::KeyPressed {
                    text: ch.to_string().into(),
                });
                ui.window().dispatch_event(WindowEvent::KeyReleased {
                    text: ch.to_string().into(),
                });
            }
        };
        let key = move |ui: &AppWindow, k: Key| {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: k.into() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: k.into() });
        };
        let tip = |ui: &AppWindow| ui.global::<Tips>().get_shown();

        let mut steps: Vec<Step> = Vec::new();
        let mut t = 500u64;
        macro_rules! step {
            ($gap:expr, $f:expr) => {{
                t += $gap;
                steps.push((t, Box::new($f)));
            }};
        }

        // quick effect cell toggles both ways
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 958.0, 175.0);
                ck("cell Background turns off", !ui.get_bg_on());
                click(ui, 958.0, 175.0);
                ck("cell Background turns on", ui.get_bg_on());
            });
        }
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 1085.0, 175.0);
                ck("cell Lens toggles", !ui.get_lens_on());
                click(ui, 1085.0, 175.0);
            });
        }
        // segmented control
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 1083.0, 380.0);
                ck("segment Replace selects mode 1", ui.get_bg_mode() == 1);
                click(ui, 1203.0, 380.0);
                ck("segment Remove selects mode 2", ui.get_bg_mode() == 2);
                click(ui, 973.0, 380.0);
                ck("segment Blur selects mode 0", ui.get_bg_mode() == 0);
            });
        }
        {
            step!(200, move |ui| {
                // the quality and shutter rows are below the fold: scroll the panel to its end and back
                ui.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: at(1100.0, 300.0),
                    delta_x: 0.0,
                    delta_y: -900.0,
                });
            });
        }
        {
            let ck = ck.clone();
            step!(250, move |ui| {
                click(ui, 1232.0, 696.0);
                ck("quality Auto selects 4", ui.get_quality() == 4);
                click(ui, 955.0, 696.0);
                ck("quality Ultra selects 0", ui.get_quality() == 0);
                click(ui, 1203.0, 766.0);
                ck("shutter Fast selects 2", ui.get_shutter() == 2);
                click(ui, 973.0, 766.0);
                ck("shutter Auto selects 0", ui.get_shutter() == 0);
                ui.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: at(1100.0, 300.0),
                    delta_x: 0.0,
                    delta_y: 900.0,
                });
            });
        }
        // ruler: click, drag, clamp both ends
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 1062.0, 490.0);
                ck("ruler click near 50 %", (ui.get_blur() - 50.0).abs() < 4.0);
                mv(ui, 931.0, 490.0);
                down(ui, 931.0, 490.0);
            });
        }
        {
            let ck = ck.clone();
            step!(250, move |ui| {
                // (the panel has now decided that the press is not a scroll)
                for x in [960.0, 1040.0, 1120.0, 1193.0, 1300.0] {
                    mv(ui, x, 492.0);
                }
                ck(
                    "ruler drag past the end clamps to 100",
                    (ui.get_blur() - 100.0).abs() < 0.01,
                );
                for x in [1100.0, 1000.0, 900.0, 700.0] {
                    mv(ui, x, 492.0);
                }
                ck(
                    "ruler drag past the start clamps to 0",
                    ui.get_blur().abs() < 0.01,
                );
                mv(ui, 1062.0, 492.0);
                up(ui, 1062.0, 492.0);
                ck(
                    "ruler follows the pointer back to 50 %",
                    (ui.get_blur() - 50.0).abs() < 4.0,
                );
                mv(ui, 1150.0, 492.0);
                ck(
                    "ruler ignores the pointer after release",
                    (ui.get_blur() - 50.0).abs() < 4.0,
                );
            });
        }
        // tabs
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 1036.0, 69.0);
                ck("tab Lens", ui.get_tab() == 1);
                click(ui, 960.0, 69.0);
                ck("tab Effects", ui.get_tab() == 0);
            });
        }
        // action bar toggles
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 580.0, 757.0);
                ck("Grid turns on", ui.get_grid_on());
                click(ui, 580.0, 757.0);
                ck("Grid turns off", !ui.get_grid_on());
                click(ui, 670.0, 757.0);
                ck("Mirror turns off", !ui.get_mirror_on());
                click(ui, 670.0, 757.0);
                ck("Mirror turns on", ui.get_mirror_on());
            });
        }
        // compare: toggle, drag the divider
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 480.0, 757.0);
                ck("Compare turns on", ui.get_compare_on());
                mv(ui, 238.0, 300.0);
                down(ui, 238.0, 300.0);
                ck(
                    "Compare divider jumps to the press",
                    (ui.get_compare_x() - 0.25).abs() < 0.03,
                );
                mv(ui, 22.0 + 864.0 * 0.75, 300.0);
                ck(
                    "Compare divider follows the drag",
                    (ui.get_compare_x() - 0.75).abs() < 0.03,
                );
                up(ui, 22.0 + 864.0 * 0.75, 300.0);
                click(ui, 480.0, 757.0);
                ck("Compare turns off", !ui.get_compare_on());
            });
        }
        // record button
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 860.0, 757.0);
                ck("record stops", !ui.get_live());
                click(ui, 860.0, 757.0);
                ck("record starts", ui.get_live());
            });
        }
        // top bar chips
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 218.0, 24.0);
                ck(
                    "camera chip picks the next source",
                    ui.get_source_idx() == 1,
                );
                click(ui, 218.0, 24.0);
                ck("camera chip wraps around", ui.get_source_idx() == 0);
                click(ui, 415.0, 24.0);
                ck("GPU chip opens the Engine tab", ui.get_tab() == 3);
                click(ui, 960.0, 69.0);
            });
        }
        // dropdown: open, pick an option inside the window, selection sticks
        step!(200, move |ui| {
            click(ui, 100.0, 757.0);
        });
        {
            let ck = ck.clone();
            step!(300, move |ui| {
                click(ui, 100.0, 711.0);
                ck(
                    "dropdown option picks the second source",
                    ui.get_source_idx() == 1,
                );
                click(ui, 100.0, 757.0);
            });
        }
        {
            let ck = ck.clone();
            step!(300, move |ui| {
                click(ui, 100.0, 675.0);
                ck(
                    "dropdown picks the first source back",
                    ui.get_source_idx() == 0,
                );
            });
        }
        // add-camera dialog: bad address, then a good one with credentials
        {
            let ck = ck.clone();
            step!(200, move |ui| {
                click(ui, 399.0, 757.0);
                ck("+ opens the dialog", ui.get_dialog_open());
            });
        }
        {
            let ck = ck.clone();
            step!(250, move |ui| {
                typ(ui, "not-an-address");
                key(ui, Key::Return);
                ck("bad address keeps the dialog open", ui.get_dialog_open());
                ck(
                    "bad address adds no source",
                    ui.get_sources().row_count() == 2,
                );
                for _ in 0..14 {
                    key(ui, Key::Backspace);
                }
                typ(ui, "rtsp://user:secret@192.168.1.5/stream");
                key(ui, Key::Return);
                ck("good address closes the dialog", !ui.get_dialog_open());
                ck(
                    "good address adds one source",
                    ui.get_sources().row_count() == 3,
                );
                ck("new source is selected", ui.get_source_idx() == 2);
                let label = ui.get_sources().row_data(2).unwrap_or_default().to_string();
                ck(
                    "source label never shows the address or password",
                    !label.contains("secret")
                        && !label.contains("192.168")
                        && !label.contains("rtsp"),
                );
            });
        }
        {
            let ck = ck.clone();
            step!(250, move |ui| {
                click(ui, 399.0, 757.0);
                ck("+ opens the dialog again", ui.get_dialog_open());
                click(ui, 716.0, 434.0);
                ck("Cancel closes the dialog", !ui.get_dialog_open());
                ck("Cancel adds nothing", ui.get_sources().row_count() == 3);
                click(ui, 399.0, 757.0);
                click(ui, 100.0, 100.0);
                ck("click outside closes the dialog", !ui.get_dialog_open());
            });
        }
        // help overlay: opens once after the pause, not after a click, again after leaving
        {
            step!(300, move |ui| {
                mv(ui, 1085.0, 175.0);
            });
        }
        {
            let ck = ck.clone();
            step!(300, move |ui| {
                ck("help is not shown before the pause", !tip(ui));
            });
        }
        {
            let ck = ck.clone();
            step!(500, move |ui| {
                ck("help opens after the pause on a cell", tip(ui));
                down(ui, 1085.0, 175.0);
            });
        }
        {
            let ck = ck.clone();
            // the panel scrolls, so it holds a press for a moment to see whether it becomes a drag
            step!(250, move |ui| {
                ck("help closes on press", !tip(ui));
                up(ui, 1085.0, 175.0);
            });
        }
        {
            let ck = ck.clone();
            step!(1000, move |ui| {
                ck("help does not reopen right after a click", !tip(ui));
                mv(ui, 600.0, 400.0);
                mv(ui, 1085.0, 175.0);
            });
        }
        {
            let ck = ck.clone();
            step!(900, move |ui| {
                ck("help opens again after leaving and re-entering", tip(ui));
                mv(ui, 600.0, 400.0);
                ck("help closes when the pointer leaves", !tip(ui));
                mv(ui, 1000.0, 380.0);
            });
        }
        {
            let ck = ck.clone();
            step!(900, move |ui| {
                ck("help opens on a segment option", tip(ui));
                mv(ui, 600.0, 400.0);
                mv(ui, 120.0, 757.0);
            });
        }
        {
            let ck = ck.clone();
            step!(900, move |ui| {
                ck("help opens on the Source dropdown", tip(ui));
                mv(ui, 600.0, 400.0);
                mv(ui, 860.0, 757.0);
            });
        }
        {
            let ck = ck.clone();
            step!(900, move |ui| {
                ck("help opens on the record button", tip(ui));
                mv(ui, 1000.0, 490.0);
            });
        }
        {
            let ck = ck.clone();
            step!(900, move |ui| {
                ck("help opens on a ruler", tip(ui));
                mv(ui, 600.0, 400.0);
            });
        }
        // finish
        {
            let results = results.clone();
            step!(300, move |_ui| {
                let r = results.borrow();
                let failed: Vec<_> = r.iter().filter(|(_, ok)| !ok).collect();
                println!("\n{} checks, {} failed", r.len(), failed.len());
                for (n, _) in &failed {
                    println!("  failed: {n}");
                }
                if !failed.is_empty() {
                    std::process::exit(1);
                }
                slint::quit_event_loop().ok();
            });
        }
        let timers: Vec<slint::Timer> = steps
            .into_iter()
            .map(|(ms, f)| {
                let timer = slint::Timer::default();
                let weak = ui.as_weak();
                timer.start(
                    TimerMode::SingleShot,
                    std::time::Duration::from_millis(ms),
                    move || f(&weak.unwrap()),
                );
                timer
            })
            .collect();
        ui.show()?;
        slint::run_event_loop()?;
        drop(timers);
        return Ok(());
    }

    // --drag: replay a press, moves and a release on the first ruler (smoke test for crashes), then keep going
    if args.iter().any(|a| a == "--drag") {
        use slint::platform::{PointerEventButton, WindowEvent};
        ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
        ui.window()
            .set_position(slint::PhysicalPosition::new(-6000, -6000));
        let weak = ui.as_weak();
        // hover long enough for the help to open, then drag, then hover a cell and a button
        let step = |ms: u64, f: Box<dyn FnOnce(&AppWindow)>, weak: slint::Weak<AppWindow>| {
            slint::Timer::single_shot(std::time::Duration::from_millis(ms), move || {
                f(&weak.unwrap())
            });
        };
        let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
        let w1 = weak.clone();
        step(
            600,
            Box::new(move |ui| {
                ui.window().dispatch_event(WindowEvent::PointerMoved {
                    position: at(1000.0, 490.0),
                });
            }),
            w1,
        );
        step(
            1500,
            Box::new(move |ui| {
                let w = ui.window();
                w.dispatch_event(WindowEvent::PointerPressed {
                    position: at(1000.0, 490.0),
                    button: PointerEventButton::Left,
                });
                for x in [
                    1020.0, 1060.0, 1100.0, 1150.0, 1180.0, 1230.0, 900.0, 1100.0,
                ] {
                    w.dispatch_event(WindowEvent::PointerMoved {
                        position: at(x, 492.0),
                    });
                }
                w.dispatch_event(WindowEvent::PointerReleased {
                    position: at(1100.0, 452.0),
                    button: PointerEventButton::Left,
                });
                println!("drag replayed; blur = {}", ui.get_blur());
            }),
            weak.clone(),
        );
        step(
            1700,
            Box::new(move |ui| {
                ui.window().dispatch_event(WindowEvent::PointerMoved {
                    position: at(980.0, 190.0),
                });
            }),
            weak.clone(),
        );
        step(
            2600,
            Box::new(move |ui| {
                ui.window().dispatch_event(WindowEvent::PointerMoved {
                    position: at(300.0, 757.0),
                });
            }),
            weak.clone(),
        );
        step(
            3500,
            Box::new(move |ui| {
                ui.window().dispatch_event(WindowEvent::PointerMoved {
                    position: at(1100.0, 455.0),
                });
            }),
            weak.clone(),
        );
        step(
            4400,
            Box::new(move |ui| {
                println!("hover sequence finished; blur = {}", ui.get_blur());
                slint::quit_event_loop().ok();
            }),
            weak.clone(),
        );
        ui.show()?;
        slint::run_event_loop()?;
        return Ok(());
    }

    if let Some(out) = arg_value(&args, "--snapshot") {
        let popup = arg_value(&args, "--popup");
        let hover = arg_value(&args, "--hover");
        let size = slint::LogicalSize::new(1280.0, 800.0);
        ui.window().set_size(size);
        ui.window()
            .set_position(slint::PhysicalPosition::new(-6000, -6000));
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(700), move || {
            let ui = weak.unwrap();
            if popup.as_deref() == Some("source") {
                let weak_p = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
                    weak_p.unwrap().set_demo_source_popup(true);
                });
            }
            if popup.as_deref() == Some("lens") {
                ui.set_tab(1);
                let weak_p = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
                    weak_p.unwrap().set_demo_lens_popup(true);
                });
            }
            // --hover x,y: park the pointer there so the help overlay is part of the picture
            if let Some((x, y)) = hover
                .as_deref()
                .and_then(|h| h.split_once(','))
                .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
            {
                ui.window()
                    .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(x, y),
                    });
            }
            let weak2 = ui.as_weak();
            let out = out.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(1100), move || {
                let ui = weak2.unwrap();
                match ui.window().take_snapshot() {
                    Ok(buf) => {
                        let (w, h) = (buf.width(), buf.height());
                        image::save_buffer(&out, buf.as_bytes(), w, h, image::ColorType::Rgba8)
                            .expect("save png");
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
        rec_timer.start(
            TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || {
                let ui = weak.unwrap();
                secs.set(if ui.get_live() { secs.get() + 1 } else { 0 });
                let s = secs.get();
                ui.set_rec_time(format!("{:02}:{:02}", s / 60, s % 60).into());
            },
        );
    }
    let mut mock = None;
    if let Some(opts) = engine_options(&args, &mut mock) {
        ui.set_preview(Image::default());
        binding::start(&ui, opts, !args.iter().any(|a| a == "--no-autostart"));
    }
    let result = ui.run();
    drop(mock);
    result
}
