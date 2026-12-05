//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam, Session state, plaintext
//! WebSocket transport and the native window shell exist; TLS, Pairing, real
//! platform backends and the tray arrive in later slices.

pub mod cli;
pub mod config;
pub mod input;
pub mod net;
pub mod proto;
pub mod session;
pub mod single_instance;
pub mod status;
pub mod ui;
