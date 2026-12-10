//! GTK-free behaviour for the Wandpad Linux Host window.
//!
//! Nothing in this crate may depend on GTK, libadwaita, glib or the locale:
//! the window binary owns the toolkit and gettext, the library stays testable
//! without a display.
//!
//! The modules mirror the Windows `Wandpad.HostWindow.Core` library:
//!
//! - [`protocol`] duplicates the core's local-channel wire types and is checked
//!   against the shared fixtures in `protocol/ipc/fixtures/`;
//! - [`transport`] is the newline-delimited JSON seam (and the real per-user
//!   unix-socket implementation);
//! - [`state`] is the window's projection of the core's state;
//! - [`bridge`] runs the handshake, subscription, deltas and commands on a
//!   background thread and reports typed events;
//! - [`startup`] starts the sibling core when nothing is listening and retries
//!   with bounded backoff;
//! - [`dialog`] is the single serialized consent dialog lane;
//! - [`notices`] formats the core's machine-readable notices;
//! - [`placement`] remembers the window size without GTK;
//! - [`viewmodels`] project core state into what each page shows;
//! - [`visibility`] is the mapped-and-not-minimized truth table;
//! - [`cli`] keeps `--page` parsing testable without a display.
//!
//! The GTK binary is the only place that imports a toolkit. It drives this
//! library from its main loop by draining the bridge's
//! [`std::sync::mpsc`] event receiver; no method in this crate needs a display.

pub mod bridge;
pub mod cli;
pub mod dialog;
pub mod notices;
pub mod placement;
pub mod protocol;
pub mod startup;
pub mod state;
pub mod transport;
pub mod viewmodels;
pub mod visibility;
