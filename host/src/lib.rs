//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam, Session state and the
//! plaintext WebSocket transport exist; TLS, Pairing, real platform backends
//! and the GUI arrive in later slices.

pub mod cli;
pub mod input;
pub mod latency;
pub mod net;
pub mod proto;
pub mod session;
