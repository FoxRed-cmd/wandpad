//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11, Windows and
//! Wayland/uinput backends, Session state, the pinned TLS 1.3 WebSocket
//! transport, the Host identity and pairing stores, QR/HMAC pairing, setup
//! and the native window shell exist. The text portal and the tray arrive in
//! later slices.

pub mod auth;
pub mod cli;
pub mod config;
pub mod identity;
pub mod input;
pub mod latency;
pub mod net;
pub mod pairing;
pub mod proto;
pub mod session;
pub mod setup;
pub mod single_instance;
pub mod status;
mod store;
#[cfg(test)]
pub(crate) mod test_support;
pub mod ui;
