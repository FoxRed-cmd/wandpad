//! GTK-free behaviour for the Wandpad Linux Host window.
//!
//! Nothing in this crate may depend on GTK, libadwaita, glib or the locale:
//! the window binary owns the toolkit and gettext, the library stays testable
//! without a display.

pub mod cli;
