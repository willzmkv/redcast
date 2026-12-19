//! A fake engine for the RedCast UI: same wire contract as the Python engine, synthetic data.
//! `engine` is the pure core (state + semantics), `server` the WebSocket layer, `contract` the script runner.

pub mod contract;
pub mod engine;
pub mod server;
