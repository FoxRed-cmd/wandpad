//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11, Windows and
//! Wayland/uinput backends, Session state, the plaintext WebSocket transport
//! and the native window shell exist. TLS, Pairing, the text portal and the
//! tray arrive in later slices.

pub mod cli;
pub mod config;
pub mod input;
pub mod latency;
pub mod net;
pub mod proto;
pub mod session;
pub mod setup;
pub mod single_instance;
pub mod status;
pub mod ui;
