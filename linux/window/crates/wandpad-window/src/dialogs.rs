//! Modal consent and confirmation dialogs.
//!
//! Pairing consent, takeover consent and revoke confirmation all share the
//! shell's one serialized dialog lane, so a dialog opens above whichever page
//! is visible and a second request waits. libadwaita 1.1 has no
//! `AdwMessageDialog`, so every dialog is a `GtkMessageDialog` (deprecated only
//! in GTK 4.10, newer than the Ubuntu 22.04 baseline). None can be dismissed
//! without a decision: Escape and the window close button count as the safe
//! answer - Deny for a pairing or takeover, Cancel for a revoke.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use wandpad_window_core::protocol::{PairingView, PendingPairingView, TakeoverPendingView};
use wandpad_window_core::viewmodels::pairing::DEFAULT_DENY_REASON;

use crate::i18n::{tr, tr_format};

/// What the person decided about one pending pairing request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingConsentDecision {
    /// Allow the request; the core grants its own capabilities.
    Allow,
    /// Deny the request with the reason the phone receives.
    Deny { reason: String },
}

/// Normalise the reason entry: a blank value means the core's default code.
pub fn deny_reason(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        DEFAULT_DENY_REASON.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// A one-shot callback stored inside the dialog's signal handler.
type DecisionCallback = Rc<RefCell<Option<Box<dyn FnOnce(PairingConsentDecision)>>>>;

/// Guards the pairing dialog's two ways out: a button response and a
/// close-request (Escape or the window close button).
///
/// Both signals must not share one `replace(true)` flag. A programmatic close
/// (the request vanished from core state) emits close-request, which answers
/// with Deny; the response handler must still run so the dialog actually
/// closes and its callback lane is released. Sharing the flag made that
/// response a no-op, leaving a visible but dead dialog on screen.
#[derive(Debug, Default)]
struct ConsentGate {
    decided: Cell<bool>,
}

impl ConsentGate {
    /// Claim the one decision this dialog may report.
    fn begin_response(&self) -> bool {
        !self.decided.replace(true)
    }

    /// True once a decision was reported; a close may then proceed normally.
    fn is_decided(&self) -> bool {
        self.decided.get()
    }
}

/// Show the modal consent dialog for one pending pairing request.
///
/// `on_decision` runs once, in the main loop, after the dialog closes. The
/// caller completes the dialog lane and sends the matching core command.
pub fn present_pairing_consent(
    parent: &impl IsA<gtk::Window>,
    pending: &PendingPairingView,
    on_decision: impl FnOnce(PairingConsentDecision) + 'static,
) -> gtk::MessageDialog {
    let dialog = gtk::MessageDialog::builder()
        .transient_for(parent)
        .modal(true)
        .message_type(gtk::MessageType::Question)
        .text(tr("Pairing request"))
        .secondary_text(tr_format(
            "“{0}” wants to pair with this Host.\nRequest from {1}.",
            &[&pending.client_name, &pending.remote],
        ))
        .build();
    dialog.set_title(Some(&tr("Pairing request")));
    dialog.add_button(&tr("Deny"), gtk::ResponseType::No);
    dialog.add_button(&tr("Allow"), gtk::ResponseType::Yes);
    dialog.set_default_response(gtk::ResponseType::Yes);

    let area = dialog.message_area();
    let mut entry: Option<gtk::Entry> = None;
    if let Ok(area) = area.downcast::<gtk::Box>() {
        let hint = gtk::Label::new(Some(&tr(
            "Only allow a phone you are holding. Allow stores this Client's secret; Deny tells the phone it was refused.",
        )));
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        area.append(&hint);

        let caption = gtk::Label::new(Some(&tr("Reason sent to the phone")));
        caption.set_xalign(0.0);
        caption.add_css_class("dim-label");
        area.append(&caption);

        let reason = gtk::Entry::new();
        reason.set_text(DEFAULT_DENY_REASON);
        reason.set_tooltip_text(Some(&tr(
            "A reason code such as denied_by_user, or a sentence the phone can show.",
        )));
        area.append(&reason);
        entry = Some(reason);
    }

    let gate = Rc::new(ConsentGate::default());
    let callback: DecisionCallback = Rc::new(RefCell::new(Some(Box::new(on_decision))));
    {
        let gate = Rc::clone(&gate);
        let callback = Rc::clone(&callback);
        dialog.connect_response(move |dialog, response| {
            if !gate.begin_response() {
                return;
            }
            let decision = if response == gtk::ResponseType::Yes {
                PairingConsentDecision::Allow
            } else {
                let reason = entry
                    .as_ref()
                    .map(gtk::Entry::text)
                    .map(|text| deny_reason(text.as_str()))
                    .unwrap_or_else(|| DEFAULT_DENY_REASON.to_owned());
                PairingConsentDecision::Deny { reason }
            };
            // This also runs for the response emitted by a close-request; the
            // gate now lets the nested close through.
            dialog.close();
            if let Some(callback) = callback.borrow_mut().take() {
                callback(decision);
            }
        });
    }
    {
        let gate = Rc::clone(&gate);
        dialog.connect_close_request(move |dialog| {
            if gate.is_decided() {
                return gtk::glib::Propagation::Proceed;
            }
            // No dismissal without a decision: Escape and the window close
            // button both deny the request (with the entry's reason or the
            // default code). The response is emitted synchronously, so the
            // callback has already run when this handler returns; let the
            // close proceed. Returning Stop instead would abort this close,
            // and the nested `dialog.close()` from the response handler is a
            // no-op while a close is already in flight, leaving a dead dialog
            // on screen.
            dialog.response(gtk::ResponseType::No);
            gtk::glib::Propagation::Proceed
        });
    }

    dialog
}

/// Show the modal takeover consent dialog.
///
/// `on_decision` receives `true` for Allow and `false` for Deny (including a
/// close or Escape). The dialog names the requester and the Session it would
/// replace, and never closes without calling the callback.
pub fn takeover(
    parent: &adw::ApplicationWindow,
    pending: &TakeoverPendingView,
    on_decision: impl Fn(bool) + 'static,
) -> gtk::MessageDialog {
    let body = format!(
        "{} wants to take over from {}.",
        pending.requester, pending.active_client
    );
    let remote = format!("Request from {}.", pending.remote);
    let hint = tr("Allow ends the current Session with a reason. Deny leaves it untouched.");

    let dialog = gtk::MessageDialog::builder()
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .message_type(gtk::MessageType::Question)
        .text(tr("Takeover requested"))
        .secondary_text(format!("{body}\n{remote}\n{hint}"))
        .build();
    dialog.add_button(&tr("Deny"), gtk::ResponseType::Cancel);
    dialog.add_button(&tr("Allow"), gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Accept);

    let decided = Rc::new(Cell::new(false));
    dialog.connect_response(move |dialog, response| {
        if decided.replace(true) {
            return;
        }
        let allow = response == gtk::ResponseType::Accept;
        dialog.close();
        on_decision(allow);
    });
    dialog.present();
    dialog
}

/// Show the revoke confirmation.
///
/// `on_decision` receives `true` for Remove and `false` for Cancel (including a
/// close or Escape). It explains that revoking cuts off future Sessions.
pub fn revoke(
    parent: &adw::ApplicationWindow,
    pairing: &PairingView,
    on_decision: impl Fn(bool) + 'static,
) -> gtk::MessageDialog {
    let title = format!("Remove “{}”?", pairing.name);
    let body = tr("This phone will need to pair again. Future Sessions from it are cut off.");
    let hint = tr("Cancel changes nothing.");

    let dialog = gtk::MessageDialog::builder()
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .message_type(gtk::MessageType::Warning)
        .text(title)
        .secondary_text(format!("{body}\n{hint}"))
        .build();
    let cancel = dialog.add_button(&tr("Cancel"), gtk::ResponseType::Cancel);
    cancel.add_css_class("flat");
    let remove = dialog.add_button(&tr("Remove"), gtk::ResponseType::Accept);
    remove.add_css_class("destructive-action");

    let decided = Rc::new(Cell::new(false));
    dialog.connect_response(move |dialog, response| {
        if decided.replace(true) {
            return;
        }
        let remove = response == gtk::ResponseType::Accept;
        dialog.close();
        on_decision(remove);
    });
    dialog.present();
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_request_still_lets_its_deny_response_close_the_dialog() {
        let gate = ConsentGate::default();
        // close-request: no decision yet, so it answers with Deny.
        assert!(!gate.is_decided());
        // The response handler claims the decision once...
        assert!(gate.begin_response());
        // ...so the close that follows (and every later click) proceeds
        // without a second decision.
        assert!(gate.is_decided());
        assert!(!gate.begin_response());
    }

    #[test]
    fn a_stale_programmatic_close_never_claims_a_second_decision() {
        let gate = ConsentGate::default();
        assert!(gate.begin_response());
        assert!(!gate.begin_response());
        assert!(gate.is_decided());
    }

    #[test]
    fn a_blank_or_missing_reason_defaults_to_the_core_code() {
        assert_eq!(deny_reason(""), "denied_by_user");
        assert_eq!(deny_reason("   \n\t"), "denied_by_user");
    }

    #[test]
    fn a_reason_code_or_sentence_travels_trimmed() {
        assert_eq!(deny_reason("denied_by_user"), "denied_by_user");
        assert_eq!(
            deny_reason("  the Host is at lunch  "),
            "the Host is at lunch"
        );
    }
}
