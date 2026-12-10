//! The Clients page: one Adwaita row per saved Pairing.
//!
//! Every value comes from [`ClientsViewModel`]: the page owns no Host state and
//! sends only the one action it is allowed to send, "Revoke", which the shell
//! turns into a confirmation in its one dialog lane. Revoke is therefore never
//! immediate and never hidden behind a stray click.

use std::rc::Rc;

use adw::prelude::*;

use wandpad_window_core::viewmodels::clients::{ClientEntry, ClientsViewModel};

use crate::i18n::tr;

/// The Clients page's widgets.
#[derive(Clone)]
pub struct ClientsPage {
    pub root: adw::PreferencesPage,
    rows_group: adw::PreferencesGroup,
    empty_group: adw::PreferencesGroup,
    error_group: adw::PreferencesGroup,
    error_row: adw::ActionRow,
    rows: Rc<std::cell::RefCell<Vec<adw::ActionRow>>>,
    on_revoke: Rc<dyn Fn(String)>,
}

impl ClientsPage {
    /// Build the page. `on_revoke` asks the shell to queue a confirmation.
    pub fn new(on_revoke: impl Fn(String) + 'static) -> Self {
        let root = adw::PreferencesPage::new();

        let rows_group = adw::PreferencesGroup::new();
        rows_group.set_title(&tr("Paired phones"));
        rows_group.set_description(Some(&tr(
            "A phone can ask to take over the Session; you decide in a dialog.",
        )));
        rows_group.set_visible(false);
        root.add(&rows_group);

        let empty_group = adw::PreferencesGroup::new();
        let empty_row = adw::ActionRow::new();
        empty_row.set_title(&tr("No paired Clients yet"));
        empty_row.set_subtitle(&tr(
            "A phone appears here after it is paired from the Pair page.",
        ));
        empty_row.set_subtitle_lines(2);
        empty_row.add_prefix(&gtk::Image::from_icon_name("system-users-symbolic"));
        empty_group.add(&empty_row);
        root.add(&empty_group);

        let error_group = adw::PreferencesGroup::new();
        let error_row = adw::ActionRow::new();
        error_row.set_title(&tr("Could not remove the phone"));
        error_row.set_subtitle_lines(3);
        error_group.add(&error_row);
        error_group.set_visible(false);
        root.add(&error_group);

        let footer = adw::PreferencesGroup::new();
        let footer_row = adw::ActionRow::new();
        footer_row.set_title(&tr("Removing a phone cuts off future Sessions."));
        footer_row.set_subtitle(&tr(
            "The phone must pair again. The current Session from that phone also ends.",
        ));
        footer_row.set_subtitle_lines(2);
        footer.add(&footer_row);
        root.add(&footer);

        Self {
            root,
            rows_group,
            empty_group,
            error_group,
            error_row,
            rows: Rc::new(std::cell::RefCell::new(Vec::new())),
            on_revoke: Rc::new(on_revoke),
        }
    }

    /// Rebuild the rows from one consistent view model.
    pub fn render(&self, view: &ClientsViewModel) {
        for row in self.rows.borrow_mut().drain(..) {
            self.rows_group.remove(&row);
        }

        for entry in view.entries() {
            let row = self.build_row(entry);
            self.rows_group.add(&row);
            self.rows.borrow_mut().push(row);
        }

        self.rows_group.set_visible(view.has_pairings());
        self.empty_group.set_visible(view.is_empty());

        match view.failure_text() {
            Some(text) => {
                self.error_row.set_subtitle(&text);
                self.error_group.set_visible(true);
            }
            None => self.error_group.set_visible(false),
        }
    }

    fn build_row(&self, entry: &ClientEntry) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&entry.name);
        row.set_subtitle(&entry.capability_summary());
        row.set_subtitle_lines(2);

        let state = gtk::Label::new(Some(entry.state_label()));
        if entry.connected {
            state.add_css_class("success");
        } else {
            state.add_css_class("dim-label");
        }
        let id = gtk::Label::new(Some(&entry.id));
        id.add_css_class("monospace");
        id.add_css_class("dim-label");
        id.set_tooltip_text(Some(&tr("The Pairing id, never the secret.")));

        let details = gtk::Box::new(gtk::Orientation::Vertical, 2);
        details.append(&state);
        details.append(&id);

        let revoke = gtk::Button::with_label(&tr("Revoke"));
        revoke.add_css_class("destructive-action");
        revoke.set_valign(gtk::Align::Center);
        revoke.set_tooltip_text(Some(&tr("Ask to remove this phone")));
        let on_revoke = Rc::clone(&self.on_revoke);
        let id = entry.id.clone();
        revoke.connect_clicked(move |_| on_revoke(id.clone()));

        let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        suffix.append(&details);
        suffix.append(&revoke);
        row.add_suffix(&suffix);
        row.set_activatable_widget(Some(&revoke));

        row
    }
}
