//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11 and Windows
//! backends, Session state and the plaintext WebSocket transport exist. TLS,
//! Pairing, the uinput/Wayland backend and the GUI arrive in later slices.

pub mod cli;
pub mod input;
pub mod latency;
pub mod net;
pub mod proto;
pub mod session;
