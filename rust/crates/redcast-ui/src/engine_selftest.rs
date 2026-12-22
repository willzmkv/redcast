//! `redcast-ui --selftest-engine [cold]`: the real window bound to an in-process mock engine.
//!
//! A test thread drives the window (pointer events, property changes) through the event loop and
//! checks the engine's own state through a second, read-only client. Nothing here reads a camera.

use crate::{binding, AppWindow};
use redcast_client::{Client, ConnectOptions, Event, Target};
use redcast_mock_engine::engine::EngineOpts;
use redcast_mock_engine::server::{self, Options};
use redcast_proto::msg::Secret;
use redcast_proto::state::EngineState;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Weak};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

type Ui = Weak<AppWindow>;

/// Run `f` on the UI thread and hand back its result.
fn on_ui<R: Send + 'static>(ui: &Ui, f: impl FnOnce(&AppWindow) -> R + Send + 'static) -> R {
    let (tx, rx) = channel();
    let w = ui.clone();
    slint::invoke_from_event_loop(move || {
        if let Some(u) = w.upgrade() {
            let _ = tx.send(f(&u));
        }
    })
    .expect("event loop is running");
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the UI answered")
}

fn pointer(ui: &Ui, events: Vec<WindowEvent>) {
    on_ui(ui, move |u| {
        for e in events {
            u.window().dispatch_event(e);
        }
    });
}

fn click(ui: &Ui, x: f32, y: f32) {
    let p = slint::LogicalPosition::new(x, y);
    pointer(
        ui,
        vec![
            WindowEvent::PointerMoved { position: p },
            WindowEvent::PointerPressed {
                position: p,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: p,
                button: PointerEventButton::Left,
            },
        ],
    );
}

struct Observer {
    rx: Receiver<Event>,
    state: EngineState,
    _client: Client,
}

impl Observer {
    fn poll(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            if let Event::State(s) = e {
                self.state = *s;
            }
        }
    }
    /// Poll until `cond` holds on the engine's state; false after `secs`.
    fn until(&mut self, secs: u64, cond: impl Fn(&EngineState) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            self.poll();
            if cond(&self.state) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.poll();
        cond(&self.state)
    }
}

fn wait_ui<R: Send + PartialEq + 'static>(
    ui: &Ui,
    secs: u64,
    f: impl Fn(&AppWindow) -> R + Send + Clone + 'static,
    want: R,
) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        let g = f.clone();
        if on_ui(ui, move |u| g(u)) == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

pub fn run(ui: AppWindow, cold: bool) -> Result<(), slint::PlatformError> {
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.window()
        .set_position(slint::PhysicalPosition::new(-6000, -6000));
    let mock = server::start(Options {
        token: Some("t".into()),
        tick_ms: 0,
        engine: EngineOpts {
            cold,
            ..Default::default()
        },
        ..Default::default()
    })
    .expect("mock starts");
    let target = Target::Fixed {
        port: mock.port,
        token: Secret("t".into()),
    };
    let opt = |readonly| ConnectOptions {
        target: target.clone(),
        client_name: "selftest".into(),
        preview: None,
        readonly,
    };
    binding::start(&ui, opt(false), false);
    let (client, rx) = Client::connect(opt(true));
    let mut obs = Observer {
        rx,
        state: EngineState::default(),
        _client: client,
    };
    let weak = ui.as_weak();

    std::thread::spawn(move || {
        let mut results: Vec<(String, bool)> = vec![];
        let mut ck = |name: &str, ok: bool| {
            println!("{} {}", if ok { "PASS" } else { "FAIL" }, name);
            results.push((name.to_string(), ok));
        };
        if cold {
            cold_scenario(&weak, &mut obs, &mut ck);
        } else {
            normal_scenario(&weak, &mut obs, &mut ck);
        }
        let failed: Vec<_> = results.iter().filter(|(_, ok)| !ok).collect();
        println!("\n{} checks, {} failed", results.len(), failed.len());
        for (n, _) in &failed {
            println!("  failed: {n}");
        }
        std::process::exit(if failed.is_empty() { 0 } else { 1 });
    });
    ui.show()?;
    slint::run_event_loop()?;
    drop(mock);
    Ok(())
}

fn normal_scenario(ui: &Ui, obs: &mut Observer, ck: &mut dyn FnMut(&str, bool)) {
    ck(
        "window connects and clears the status",
        wait_ui(ui, 10, |u| u.get_engine_status().to_string(), String::new()),
    );
    obs.until(5, |s| s.engine.ready);
    ck(
        "camera list comes from the engine",
        wait_ui(ui, 5, |u| slint::Model::row_count(&u.get_sources()), 2),
    );
    ck(
        "mode text comes from the engine",
        wait_ui(
            ui,
            5,
            |u| u.get_mode_text().to_string(),
            "1280x720 / 30".to_string(),
        ),
    );
    ck(
        "Compare is offered because the engine has it",
        wait_ui(ui, 5, |u| u.get_has_compare(), true),
    );

    click(ui, 670.0, 757.0); // Mirror
    ck(
        "Mirror reaches the engine",
        obs.until(5, |s| !s.video.mirror),
    );
    click(ui, 670.0, 757.0);
    ck("Mirror back on", obs.until(5, |s| s.video.mirror));

    click(ui, 958.0, 175.0); // Background cell
    ck(
        "Background cell enables the effect in the engine",
        obs.until(5, |s| s.video.background.enabled),
    );
    click(ui, 1083.0, 380.0); // Replace
    ck(
        "Replace segment sets the mode",
        obs.until(5, |s| s.video.background.mode == "replace"),
    );
    click(ui, 973.0, 380.0); // Blur
    ck(
        "Blur segment sets the mode",
        obs.until(5, |s| s.video.background.mode == "blur"),
    );

    // ruler: press at the left end, drag to the right end
    pointer(
        ui,
        vec![
            WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(931.0, 490.0),
            },
            WindowEvent::PointerPressed {
                position: slint::LogicalPosition::new(931.0, 490.0),
                button: PointerEventButton::Left,
            },
        ],
    );
    for x in [980.0, 1060.0, 1140.0, 1193.0, 1250.0] {
        pointer(
            ui,
            vec![WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, 492.0),
            }],
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    pointer(
        ui,
        vec![WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(1250.0, 492.0),
            button: PointerEventButton::Left,
        }],
    );
    ck(
        "ruler drag sets blur to 1.0 in API units",
        obs.until(5, |s| {
            (s.video.background.blur_intensity - 1.0).abs() < 0.01
        }),
    );
    ck(
        "the ruler still shows 100 after the engine echoed",
        wait_ui(ui, 3, |u| u.get_blur().round() as i32, 100),
    );

    on_ui(ui, |u| u.set_lens_look(2));
    ck(
        "lens preset phone is sent as lens.preset",
        obs.until(5, |s| s.video.lens.preset == "phone"),
    );
    ck(
        "preset values appear in the window",
        wait_ui(ui, 5, |u| u.get_dist().round() as i32, 85),
    );
    on_ui(ui, |u| u.set_dist(10.0));
    ck(
        "moving a lens slider sends the value in API units",
        obs.until(5, |s| (s.video.lens.distortion - 0.1).abs() < 0.01),
    );
    ck(
        "the engine turned the preset into custom and the window follows",
        obs.until(5, |s| s.video.lens.preset == "custom")
            && wait_ui(ui, 5, |u| u.get_lens_look(), 4),
    );

    on_ui(ui, |u| u.set_lens_look(0));
    ck(
        "the look Off turns the lens off",
        obs.until(5, |s| !s.video.lens.enabled) && wait_ui(ui, 5, |u| u.get_lens_on(), false),
    );
    for (look, name) in [(3, "portrait"), (1, "webcam"), (2, "phone")] {
        on_ui(ui, move |u| u.set_lens_look(look));
        ck(
            &format!("the look {name} is applied and the lens is on"),
            obs.until(5, move |s| {
                s.video.lens.enabled && s.video.lens.preset == name
            }) && wait_ui(ui, 5, |u| u.get_lens_look(), look),
        );
    }
    on_ui(ui, |u| u.set_lens_on(false));
    ck(
        "the lens switch shows the look Off",
        obs.until(5, |s| !s.video.lens.enabled) && wait_ui(ui, 5, |u| u.get_lens_look(), 0),
    );
    on_ui(ui, |u| u.set_zoom(130.0));
    ck(
        "moving a lens slider while it is off turns the lens on",
        obs.until(5, |s| {
            s.video.lens.enabled && (s.video.lens.zoom - 1.3).abs() < 0.01
        }) && wait_ui(ui, 5, |u| u.get_lens_look(), 4),
    );

    on_ui(ui, |u| u.set_quality(4));
    ck(
        "quality Auto is sent as mode auto",
        obs.until(5, |s| s.video.quality.mode == "auto"),
    );

    on_ui(ui, |u| u.set_size_idx(3));
    ck(
        "choosing 480p sets width and height together",
        obs.until(5, |s| s.video.width == 640 && s.video.height == 480),
    );
    ck(
        "the window shows the new mode",
        wait_ui(
            ui,
            5,
            |u| u.get_mode_text().to_string(),
            "640x480 / 30".to_string(),
        ),
    );

    on_ui(ui, |u| u.set_source_idx(1));
    ck(
        "choosing the second camera selects it by id",
        obs.until(5, |s| s.video.camera == "dev1"),
    );

    // the preview alone: the camera is open, nothing is broadcast
    ck(
        "the header says the camera is off",
        wait_ui(
            ui,
            3,
            |u| u.get_status_text().to_string(),
            "Camera off".into(),
        ),
    );
    on_ui(ui, |_| {
        crate::binding::call(redcast_proto::msg::Method::CaptureStart)
    });
    ck(
        "the preview runs without broadcasting",
        obs.until(5, |s| s.stream.capturing && !s.stream.running)
            && wait_ui(
                ui,
                3,
                |u| u.get_status_text().to_string(),
                "Preview only".into(),
            ),
    );
    ck("Compare brings the raw picture", {
        on_ui(ui, |u| {
            u.set_original(Default::default());
            u.set_compare_on(true);
        });
        wait_ui(ui, 15, |u| u.get_original().size().width > 0, true)
    });
    on_ui(ui, |u| u.set_compare_on(false));

    click(ui, 860.0, 757.0); // record
    ck(
        "the record button starts the stream",
        obs.until(5, |s| s.stream.running),
    );
    ck(
        "a preview frame reaches the window",
        wait_ui(ui, 15, |u| u.get_preview().size().width > 0, true),
    );
    ck(
        "the LIVE label state follows",
        wait_ui(ui, 3, |u| u.get_live(), true),
    );
    click(ui, 860.0, 757.0);
    ck(
        "the record button stops the stream",
        obs.until(5, |s| !s.stream.running),
    );
    ck(
        "the preview keeps running after the broadcast ends",
        obs.until(2, |s| s.stream.capturing),
    );
}

fn cold_scenario(ui: &Ui, obs: &mut Observer, ck: &mut dyn FnMut(&str, bool)) {
    ck(
        "an engine that is not ready is shown as preparing",
        wait_ui(
            ui,
            10,
            |u| u.get_engine_status().starts_with("Preparing engines"),
            true,
        ),
    );
    obs.until(5, |s| !s.engine.ready);
    on_ui(ui, |u| u.set_live(true));
    ck(
        "starting the stream is refused (not_ready)",
        wait_ui(
            ui,
            5,
            |u| u.get_toast_text().to_string().contains("prepared"),
            true,
        ),
    );
    ck(
        "the record button goes back to idle",
        wait_ui(ui, 5, |u| u.get_live(), false),
    );
    ck(
        "the engine never started streaming",
        !obs.state.stream.running,
    );
    // settings still work while preparing (API 2.1 rule 11)
    click(ui, 670.0, 757.0);
    ck(
        "settings still reach a preparing engine",
        obs.until(5, |s| !s.video.mirror),
    );
}
