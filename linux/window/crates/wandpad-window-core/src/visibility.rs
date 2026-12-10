//! The window's visibility truth table, without GTK.
//!
//! The core suppresses the takeover notification only when a window reports
//! itself visible. A mapped but minimized window is not usable, so it must not
//! count as visible. Wayland may not expose the minimized state; that is
//! reported honestly as a best effort rather than guessed.

/// Whether the window should report itself visible to the core.
pub fn window_visible(mapped: bool, minimized: bool) -> bool {
    mapped && !minimized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mapped_non_minimized_window_is_visible() {
        assert!(window_visible(true, false));
        assert!(!window_visible(true, true));
        assert!(!window_visible(false, false));
        assert!(!window_visible(false, true));
    }
}
