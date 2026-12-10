//! The shared full-text projection for the banner and the Settings page.
//!
//! The core owns the full-text state; the window only chooses a label, the
//! notice it already supplied, and whether a single Restore/Grant action is
//! offerable. Keeping this in one module means the banner above every page and
//! the Settings page cannot disagree about what the core said.

use crate::notices::{format_notice, text_state_label};
use crate::protocol::TextStateView;

/// The state codes the core sends.
pub mod states {
    pub const UNAVAILABLE: &str = "unavailable";
    pub const NEEDS_GRANT: &str = "needs_grant";
    pub const GRANTED: &str = "granted";
    pub const RESTORE_FAILED: &str = "restore_failed";
    pub const NATIVE: &str = "native";
    pub const CLIPBOARD: &str = "clipboard";
}

/// The state's short label: the core's own label when it supplied one, else
/// the window's mapping of the typed state, else the raw code.
pub fn label(text: Option<&TextStateView>) -> Option<&str> {
    let text = text?;
    if !text.label.is_empty() {
        return Some(text.label.as_str());
    }
    text_state_label(&text.state).or(Some(text.state.as_str()))
}

/// The core's explanation formatted through the window's notice templates.
pub fn notice_text(text: Option<&TextStateView>) -> Option<String> {
    text.and_then(|text| text.notice.as_ref())
        .map(format_notice)
}

/// Whether full-text typing currently works.
pub fn is_full(text: Option<&TextStateView>) -> bool {
    text.is_some_and(|text| text.text_full)
}

/// Whether the core offers a one-click Restore/Grant for this state.
pub fn offers_action(text: Option<&TextStateView>) -> bool {
    text.is_some_and(|text| {
        text.can_restore
            || matches!(
                text.state.as_str(),
                states::NEEDS_GRANT | states::RESTORE_FAILED
            )
    })
}

/// The single action's label, or `None` when no action is offered.
///
/// A stored restore token always wins: restoring is safer than asking for a
/// fresh grant.
pub fn action_label(text: Option<&TextStateView>) -> Option<&'static str> {
    let text = text?;
    if !offers_action(Some(text)) {
        return None;
    }
    Some(if text.can_restore { "Restore" } else { "Grant" })
}

/// Whether the banner belongs on the page: whenever typing is limited or the
/// core has something to explain.
pub fn show_banner(text: Option<&TextStateView>) -> bool {
    text.is_some_and(|text| !text.text_full || text.notice.is_some())
}

/// The banner body: the core's notice when there is one, else the label.
pub fn banner_text(text: Option<&TextStateView>) -> Option<String> {
    let text = text?;
    if let Some(notice) = notice_text(Some(text)) {
        return Some(notice);
    }
    if text.text_full {
        return None;
    }
    Some(format!("Full text: {}", label(Some(text)).unwrap_or("")))
}

/// A short explanation for states that do not need a grant, for Settings.
pub fn explanation(text: Option<&TextStateView>) -> Option<&'static str> {
    let text = text?;
    Some(match text.state.as_str() {
        states::GRANTED => "A grant is active.",
        states::NATIVE => {
            "This backend types arbitrary Unicode directly; no desktop portal grant is needed."
        }
        states::CLIPBOARD => {
            "This compositor types arbitrary Unicode through the clipboard and Shift+Insert; \
             no desktop portal grant is needed."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Notice;

    fn text(state: &str, text_full: bool, can_restore: bool) -> TextStateView {
        TextStateView {
            state: state.to_owned(),
            label: state.replace('_', " "),
            notice: None,
            text_full,
            can_restore,
        }
    }

    #[test]
    fn the_core_label_wins_and_a_missing_one_falls_back_to_the_state() {
        let mut value = text("needs_grant", false, false);
        assert_eq!(label(Some(&value)), Some("needs grant"));
        value.label.clear();
        assert_eq!(label(Some(&value)), Some("Permission needed"));
        value.state = "future_state".to_owned();
        assert_eq!(label(Some(&value)), Some("future_state"));
    }

    #[test]
    fn only_regrant_states_offer_an_action_and_restore_wins() {
        assert_eq!(
            action_label(Some(&text("needs_grant", false, false))),
            Some("Grant")
        );
        assert_eq!(
            action_label(Some(&text("needs_grant", false, true))),
            Some("Restore")
        );
        assert_eq!(
            action_label(Some(&text("restore_failed", false, true))),
            Some("Restore")
        );
        for state in ["granted", "native", "clipboard", "unavailable"] {
            assert_eq!(
                action_label(Some(&text(state, true, false))),
                None,
                "{state}"
            );
        }
    }

    #[test]
    fn an_unknown_notice_keeps_the_cores_english_message() {
        let mut value = text("needs_grant", false, false);
        value.notice = Some(Notice::plain("future_text_code", "explained by the core"));
        assert_eq!(
            notice_text(Some(&value)).as_deref(),
            Some("explained by the core")
        );
    }
}
