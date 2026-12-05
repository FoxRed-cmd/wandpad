//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11 and Windows
//! backends, Session state, the pinned TLS 1.3 WebSocket transport, the Host
//! identity store and the native window shell exist. Pairing, the
//! uinput/Wayland backend and the tray arrive in later slices.

pub mod cli;
pub mod config;
pub mod identity;
pub mod input;
pub mod latency;
pub mod net;
pub mod proto;
pub mod session;
pub mod single_instance;
pub mod status;
pub mod ui;
