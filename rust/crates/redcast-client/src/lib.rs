//! Client for the RedCast engine API v1 (see `docs/rust/API.md`).
//!
//! One background thread owns the socket: it connects, says `hello`, fetches the state, applies every
//! `state.patch`, decodes preview frames and reconnects with a growing pause when the engine goes away.
//! The UI thread only sends [`Client::call`] / [`Client::set`] and reads [`Event`]s.

mod connection;
pub mod engine_json;

pub use connection::{Client, ConnectOptions, Event, PreviewFrame, Target};
pub use engine_json::EngineInfo;
