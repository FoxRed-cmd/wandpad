//! GTK-free page view models.
//!
//! Each module projects [`crate::state::HostState`] into the data one page
//! renders. They expose codes and values only; the GTK binary owns all widgets
//! and all gettext.

pub mod settings;
pub mod status;
pub mod text;
