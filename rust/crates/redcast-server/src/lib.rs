//! The wire side of a RedCast engine: sockets, the handshake rules of API section 1, response-before-patch
//! fan-out (2.1), preview delivery. What answers the requests is a [`Backend`].

mod backend;
mod server;

pub use backend::{Backend, Frame, Handled, HelloInfo};
pub use server::{random_token, start, write_engine_json, Failures, Options, Running};
