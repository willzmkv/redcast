//! RedCast engine API v1 (see `docs/rust/API.md`, the contract this crate implements).
//!
//! * [`msg`]     wire envelope, error codes and the typed [`msg::Method`] list
//! * [`state`]   the typed `EngineState` the UI renders
//! * [`paths`]   the single table of settable paths (Appendix B) with validation
//! * [`patch`]   RFC 6902 subset (`add`, `replace`, `remove`) and a diff
//! * [`preview`] the 24-byte binary preview header

pub mod msg;
pub mod patch;
pub mod paths;
pub mod preview;
pub mod schema;
pub mod state;

/// Integer API version carried by `hello` and `state.api`.
pub const API_VERSION: u32 = 1;

/// WebSocket subprotocol prefix; the token follows it (`redcast.v1.<token>`).
pub const SUBPROTOCOL_PREFIX: &str = "redcast.v1.";
