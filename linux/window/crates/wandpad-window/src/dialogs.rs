//! Modal dialogs for consent and revoke.
//!
//! libadwaita 1.1 predates `AdwMessageDialog`, so the baseline uses the stable
//! `GtkMessageDialog` (deprecated only in GTK 4.10, which is newer than the
//! Ubuntu 22.04 target). Both dialogs are modal and transient for the main
//! window, and are presented from the shell's one serialized lane. Closing a
//! dialog with Escape or the window button counts as the safe answer: Deny for
//! a takeover, Cancel for a revoke.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use wandpad_window_core::protocol::{PairingView, TakeoverPendingView};

use crate::i18n::tr;

/// Build and show the takeover consent dialog.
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

/// Build and show the revoke confirmation.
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
