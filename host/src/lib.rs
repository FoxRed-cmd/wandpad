//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11, Windows and
//! Wayland/uinput backends, Session state, the pinned TLS 1.3 WebSocket
//! transport, the Host identity store, setup, the native window shell and the
//! full-text portal worker exist. Pairing and the tray arrive in later
//! slices.

pub mod cli;
pub mod config;
pub mod identity;
pub mod input;
pub mod latency;
pub mod net;
pub mod proto;
pub mod session;
pub mod setup;
pub mod single_instance;
pub mod status;
pub mod text;
pub mod ui;
