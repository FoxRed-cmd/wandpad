//! GTK-free page view models.
//!
//! Each module projects [`crate::state::HostState`] into the data one page
//! renders. They expose codes and values only; the GTK binary owns all widgets
//! and all gettext.

use crate::bridge::CommandResult;
use crate::protocol::Notice;

pub mod clients;
pub mod pairing;
pub mod settings;
pub mod status;
pub mod takeover;
pub mod text;

/// Turn a command outcome into the failure the page displays.
///
/// Only a typed refusal carries a code the window knows; the transport-level
/// outcomes get an honest local sentence instead. `Ok` clears the failure.
pub(crate) fn command_failure(result: &CommandResult, fallback_code: &str) -> Option<Notice> {
    Some(match result {
        CommandResult::Ok => return None,
        CommandResult::Refused { code, message } => Notice::plain(code.as_str(), message.as_str()),
        CommandResult::NotAvailable => {
            Notice::plain("host_not_running", "There is no live Host connection.")
        }
        CommandResult::Stopped => {
            Notice::plain("host_stopped", "The Host stopped before it answered.")
        }
        CommandResult::Timeout => Notice::plain(fallback_code, "The Host did not answer in time."),
    })
}
