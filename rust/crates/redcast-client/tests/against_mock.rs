//! The client against the mock engine: connect, state, set results, patches, preview, reconnect.

use redcast_client::{Client, ConnectOptions, Event, Target};
use redcast_mock_engine::engine::EngineOpts;
use redcast_mock_engine::server::{self, Failures, Options, Running};
use redcast_proto::msg::{ErrorCode, Method, PreviewConfig, Secret};
use serde_json::json;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

fn mock(opts: Options) -> Running {
    server::start(Options {
        tick_ms: 0,
        token: Some("tok".into()),
        ..opts
    })
    .expect("mock starts")
}

fn client_for(port: u16, preview: Option<PreviewConfig>) -> (Client, Receiver<Event>) {
    Client::connect(ConnectOptions {
        target: Target::Fixed {
            port,
            token: Secret("tok".into()),
        },
        client_name: "test".into(),
        preview,
        readonly: false,
    })
}

/// Wait for the first event `pick` accepts; fail after `secs`.
fn wait<T>(rx: &Receiver<Event>, secs: u64, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(100)) {
            if let Some(v) = pick(e) {
                return v;
            }
        }
    }
    panic!("timed out after {secs} s");
}

#[test]
fn connects_reads_the_state_and_applies_a_set() {
    let m = mock(Options::default());
    let (c, rx) = client_for(m.port, None);
    let features = wait(&rx, 5, |e| match e {
        Event::Connected { features, .. } => Some(features),
        _ => None,
    });
    assert!(features.contains(&"lens".to_string()));
    let st = wait(&rx, 5, |e| match e {
        Event::State(s) => Some(s),
        _ => None,
    });
    assert!(st.video.mirror && st.engine.ready);

    let id = c.set("/video/mirror", json!(false));
    let applied = wait(&rx, 5, |e| match e {
        Event::SetResult {
            id: i,
            path,
            result,
        } if i == id => {
            assert_eq!(path, "/video/mirror");
            Some(result)
        }
        _ => None,
    });
    assert_eq!(applied.unwrap(), json!({"ok": true, "applied": false}));
    let after = wait(&rx, 5, |e| match e {
        Event::State(s) if !s.video.mirror => Some(s),
        _ => None,
    });
    assert!(!after.video.mirror, "the patch reaches the typed state");
    m.stop();
}

#[test]
fn errors_come_back_as_errors_and_change_nothing() {
    let m = mock(Options::default());
    let (c, rx) = client_for(m.port, None);
    wait(&rx, 5, |e| matches!(e, Event::State(_)).then_some(()));
    let id = c.set("/video/lens/zoom", json!(9));
    let r = wait(&rx, 5, |e| match e {
        Event::SetResult { id: i, result, .. } if i == id => Some(result),
        _ => None,
    });
    assert_eq!(r.unwrap_err().code, ErrorCode::InvalidValue);
    let id = c.call(Method::LensPreset {
        name: "fisheye".into(),
    });
    let r = wait(&rx, 5, |e| match e {
        Event::Reply { id: i, result, .. } if i == id => Some(result),
        _ => None,
    });
    assert_eq!(r.unwrap_err().code, ErrorCode::InvalidValue);
    m.stop();
}

#[test]
fn preview_frames_are_decoded_and_latest_wins() {
    let m = mock(Options::default());
    let cfg = PreviewConfig {
        max_fps: 30,
        max_width: 320,
        format: "jpeg".into(),
        compare: false,
    };
    let (c, rx) = client_for(m.port, Some(cfg));
    wait(&rx, 5, |e| matches!(e, Event::State(_)).then_some(()));
    c.call(Method::StreamStart);
    wait(&rx, 5, |e| matches!(e, Event::PreviewReady).then_some(()));
    let f = c.take_preview().expect("a frame is waiting");
    assert_eq!((f.stream, f.width, f.height), (0, 320, 180));
    assert_eq!(f.rgba.len(), 320 * 180 * 4);
    assert!(
        f.rgba.chunks(4).any(|p| p[0] != p[2]),
        "decoded colours, not a blank frame"
    );
    m.stop();
}

#[test]
fn a_bgra_preview_is_swapped_to_rgba() {
    let m = mock(Options::default());
    let cfg = PreviewConfig {
        max_fps: 30,
        max_width: 320,
        format: "bgra8".into(),
        compare: false,
    };
    let (c, rx) = client_for(m.port, Some(cfg));
    wait(&rx, 5, |e| matches!(e, Event::State(_)).then_some(()));
    c.call(Method::StreamStart);
    wait(&rx, 5, |e| matches!(e, Event::PreviewReady).then_some(()));
    let f = c.take_preview().unwrap();
    assert_eq!(f.rgba.len(), 320 * 180 * 4);
    assert!(f.rgba.chunks(4).all(|p| p[3] == 255));
    m.stop();
}

#[test]
fn a_wrong_token_is_refused_and_reported() {
    let m = mock(Options::default());
    let (_c, rx) = Client::connect(ConnectOptions {
        target: Target::Fixed {
            port: m.port,
            token: Secret("zq9-not-the-token".into()),
        },
        client_name: "test".into(),
        preview: None,
        readonly: false,
    });
    let reason = wait(&rx, 5, |e| match e {
        Event::Disconnected { reason } => Some(reason),
        _ => None,
    });
    assert!(
        reason.contains("refused") && !reason.contains("zq9"),
        "{reason}"
    );
    m.stop();
}

#[test]
fn an_engine_that_drops_the_connection_is_reconnected() {
    let m = mock(Options {
        failures: Failures {
            drop_after: Some(1),
            ..Default::default()
        },
        ..Options::default()
    });
    let (c, rx) = client_for(m.port, None);
    wait(&rx, 5, |e| {
        matches!(e, Event::Connected { .. }).then_some(())
    });
    wait(&rx, 5, |e| matches!(e, Event::State(_)).then_some(()));
    // the second request after hello is over the limit: the engine hangs up without an answer
    c.set("/video/mirror", json!(false));
    c.set("/video/mirror", json!(true));
    wait(&rx, 8, |e| {
        matches!(e, Event::Disconnected { .. }).then_some(())
    });
    wait(&rx, 8, |e| {
        matches!(e, Event::Connected { .. }).then_some(())
    });
    m.stop();
}

#[test]
fn nothing_listening_is_retried_until_the_engine_appears() {
    // find a free port, leave it unused for a moment
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (_c, rx) = client_for(free, None);
    wait(&rx, 5, |e| {
        matches!(e, Event::Disconnected { .. }).then_some(())
    });
    let m = server::start(Options {
        port: free,
        tick_ms: 0,
        token: Some("tok".into()),
        engine: EngineOpts::default(),
        ..Options::default()
    })
    .expect("mock takes the port");
    wait(&rx, 15, |e| {
        matches!(e, Event::Connected { .. }).then_some(())
    });
    m.stop();
}
