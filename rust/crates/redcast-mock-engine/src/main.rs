//! `redcast-mock-engine`: serve a fake engine on 127.0.0.1 for UI development.
//!
//! redcast-mock-engine [--port N] [--token T] [--engine-json DIR] [--cold] [--no-preview]
//!                     [--fail drop-after=N|busy-sets|slow-ms=N|unplug-ms=N]...
//!
//! It prints one line, `ready port=<port>`, and never prints the token unless `--print-token` is given.

use redcast_mock_engine::server::{self, Failures, Options};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = Options::default();
    let mut print_token = false;
    let mut f = Failures::default();
    let mut i = 0;
    while i < args.len() {
        let next = |i: &mut usize| -> String {
            *i += 1;
            args.get(*i).cloned().unwrap_or_else(|| {
                eprintln!("missing value after {}", args[*i - 1]);
                std::process::exit(2)
            })
        };
        match args[i].as_str() {
            "--port" => opts.port = next(&mut i).parse().unwrap_or(0),
            "--token" => opts.token = Some(next(&mut i)),
            "--engine-json" => opts.engine_json_dir = Some(next(&mut i).into()),
            "--cold" => opts.engine.cold = true,
            "--no-preview" => opts.preview = false,
            "--print-token" => print_token = true,
            "--fail" => {
                let spec = next(&mut i);
                let (k, v) = spec.split_once('=').unwrap_or((spec.as_str(), ""));
                match k {
                    "drop-after" => f.drop_after = v.parse().ok(),
                    "busy-sets" => f.busy_sets = true,
                    "slow-ms" => f.slow_ms = v.parse().unwrap_or(0),
                    "unplug-ms" => opts.engine.unplug_after_ticks = v.parse().ok(),
                    _ => {
                        eprintln!("unknown failure {k}");
                        std::process::exit(2);
                    }
                }
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    opts.failures = f;
    let running = server::start(opts).unwrap_or_else(|e| {
        eprintln!("cannot start: {e}");
        std::process::exit(1)
    });
    println!("ready port={}", running.port);
    if print_token {
        println!("token={}", running.token);
    }
    while !running.stopped() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    running.stop();
}
