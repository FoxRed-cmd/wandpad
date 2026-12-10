//! Command-line contract of the window binary.
//!
//! Parsing lives in the GTK-free crate so `--version`, `--help` and the
//! `--page` spelling are testable without a display. The binary parses first
//! and only then constructs the GTK application, which is why `--version`
//! works with no `DISPLAY`.

use clap::{Parser, ValueEnum};
use std::fmt;

/// The page the window opens on, matching the core's `--page` argument.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum WindowPage {
    /// Host status: listener, fingerprint and the live Session.
    #[default]
    Status,
    /// Pairing: the offer, its code and its countdown.
    Pair,
    /// The paired Clients.
    Clients,
    /// Host settings.
    Settings,
}

impl WindowPage {
    /// The spelling used by the core when it launches the window.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Pair => "pair",
            Self::Clients => "clients",
            Self::Settings => "settings",
        }
    }
}

impl fmt::Display for WindowPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Parse the process arguments, exiting for `--help`/`--version`/errors.
pub fn parse() -> WindowArgs {
    WindowArgs::parse()
}

/// Everything the core may pass to `wandpad-window`.
#[derive(Debug, Clone, PartialEq, Eq, Parser)]
#[command(
    name = "wandpad-window",
    version,
    about = "The Wandpad Host window",
    long_about = None
)]
pub struct WindowArgs {
    /// Page to open on.
    #[arg(long, value_enum, default_value_t = WindowPage::Status)]
    pub page: WindowPage,

    /// Ask for the window without taking focus, where the desktop allows it.
    #[arg(long)]
    pub no_focus: bool,

    /// Build and present the window, then quit: the headless CI smoke.
    #[arg(long, hide = true)]
    pub self_test: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_as_str_round_trips_through_clap() {
        for page in [
            WindowPage::Status,
            WindowPage::Pair,
            WindowPage::Clients,
            WindowPage::Settings,
        ] {
            let args = WindowArgs::try_parse_from(["wandpad-window", "--page", page.as_str()])
                .expect("every page spelling parses");
            assert_eq!(args.page, page);
        }
    }
}
