//! gettext plumbing for the window binary.
//!
//! The GTK-free library never translates: it exposes machine-readable codes
//! and English text, and this module is the only place that looks up a
//! catalog. English is the source language, so with no catalog installed
//! `tr()` returns the msgid unchanged.

use std::path::PathBuf;

pub const DOMAIN: &str = "wandpad";

/// Bind the `wandpad` text domain before GTK starts.
///
/// `WANDPAD_LOCALEDIR` overrides the install location so tests and a
/// development tree can point at `linux/window/po` without installing.
pub fn init() {
    let _ = gettextrs::setlocale(gettextrs::LocaleCategory::LcAll, "");
    let locale_dir = std::env::var_os("WANDPAD_LOCALEDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/locale"));
    let _ = gettextrs::bindtextdomain(DOMAIN, locale_dir);
    let _ = gettextrs::bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = gettextrs::textdomain(DOMAIN);
}

/// Translate a user-visible string.
pub fn tr(msgid: &str) -> String {
    gettextrs::dgettext(DOMAIN, msgid)
}

#[cfg(test)]
mod tests {
    use super::tr;

    #[test]
    fn returns_the_msgid_when_no_catalog_is_installed() {
        assert_eq!(tr("Wandpad"), "Wandpad");
        assert_eq!(
            tr("The Host window is not connected yet."),
            "The Host window is not connected yet."
        );
    }
}
