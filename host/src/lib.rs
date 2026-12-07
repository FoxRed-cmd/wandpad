//! Wandpad Host.
//!
//! The CLI, protocol models, Input backend seam with X11, Windows and
//! Wayland/uinput backends, Session state, the pinned TLS 1.3 WebSocket
//! transport, the Host identity and pairing stores, QR/HMAC pairing, setup,
//! the native window shell, the tray, autostart, notifications and the
//! full-text portal worker.

pub mod arbiter;
pub mod auth;
pub mod autostart;
pub mod cli;
pub mod config;
pub mod identity;
pub mod input;
pub mod ipc;
pub mod ipc_protocol;
pub mod latency;
pub mod live;
pub mod net;
pub mod notify;
pub mod pairing;
pub mod proto;
pub mod session;
pub mod settings;
pub mod setup;
pub mod single_instance;
pub mod status;
pub mod text;
pub mod tray;
pub mod window;

mod store;
#[cfg(test)]
pub(crate) mod test_support;
/// The interim egui Host window. Linux only; Windows uses the separate WinUI
/// 3 window over [`ipc`].
#[cfg(target_os = "linux")]
pub mod ui;
