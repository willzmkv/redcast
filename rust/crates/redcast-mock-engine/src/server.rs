//! The mock engine behind `redcast-server`: same options as before, plus the mock's own `EngineOpts`.

use crate::engine::{new_engine, EngineOpts};
use std::io;
use std::path::PathBuf;

pub use redcast_server::{write_engine_json, Failures, Running};

#[derive(Debug, Clone)]
pub struct Options {
    /// 0 picks a free port
    pub port: u16,
    pub token: Option<String>,
    pub engine_json_dir: Option<PathBuf>,
    pub failures: Failures,
    pub engine: EngineOpts,
    /// 0 disables the background ticker (contract tests drive ticks by hand)
    pub tick_ms: u64,
    pub preview: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: 0,
            token: None,
            engine_json_dir: None,
            failures: Failures::default(),
            engine: EngineOpts::default(),
            tick_ms: 250,
            preview: true,
        }
    }
}

pub fn start(opts: Options) -> io::Result<Running> {
    let mut engine = opts.engine.clone();
    if let (Some(ms), true) = (engine.unplug_after_ticks, opts.tick_ms > 0) {
        // the command line gives milliseconds; the engine counts ticks
        engine.unplug_after_ticks = Some((ms / opts.tick_ms).max(1));
    }
    redcast_server::start(
        redcast_server::Options {
            port: opts.port,
            token: opts.token,
            engine_json_dir: opts.engine_json_dir,
            failures: opts.failures,
            tick_ms: opts.tick_ms,
            preview: opts.preview,
        },
        Box::new(new_engine(engine)),
    )
}
