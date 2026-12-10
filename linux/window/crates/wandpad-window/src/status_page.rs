//! The Status page: a thin renderer over [`StatusViewModel`].
//!
//! Every value here comes from the core through the bridge; the page owns no
//! data and sends only the one user action it is allowed to send (Start Host is
//! wired by the shell, copy is local).

use adw::prelude::*;
use gtk::{gdk, glib, pango};

use wandpad_window_core::notices;
use wandpad_window_core::viewmodels::status::StatusViewModel;

use crate::i18n::tr;

/// The Status page's widgets.
#[derive(Clone)]
pub struct StatusPage {
    pub root: adw::PreferencesPage,
    connection_group: adw::PreferencesGroup,
    connection_row: adw::ActionRow,
    start_button: gtk::Button,
    details_group: adw::PreferencesGroup,
    listener_row: adw::ActionRow,
    restart_row: adw::ActionRow,
    override_row: adw::ActionRow,
    fingerprint_row: adw::ActionRow,
    fingerprint_value: gtk::Label,
    copy_button: gtk::Button,
    copied_label: gtk::Label,
    session_row: adw::ActionRow,
    text_row: adw::ActionRow,
    config_error_row: adw::ActionRow,
}

impl StatusPage {
    /// Build the page. `start_host` runs when the person asks for a new Host.
    pub fn new(start_host: impl Fn() + 'static) -> Self {
        let root = adw::PreferencesPage::new();

        let connection_group = adw::PreferencesGroup::new();
        let connection_row = adw::ActionRow::new();
        connection_row.set_title(&tr("Cannot talk to this Host"));
        connection_row.set_title_lines(2);
        connection_row.set_subtitle_lines(4);
        let start_button = gtk::Button::with_label(&tr("Start Host"));
        start_button.add_css_class("suggested-action");
        start_button.set_valign(gtk::Align::Center);
        start_button.set_tooltip_text(Some(tr("Start the Wandpad Host").as_str()));
        connection_row.add_suffix(&start_button);
        connection_group.add(&connection_row);
        connection_group.set_visible(false);
        start_button.connect_clicked(move |_| start_host());
        root.add(&connection_group);

        let details_group = adw::PreferencesGroup::new();
        details_group.set_title(&tr("Host"));

        let listener_row = adw::ActionRow::new();
        listener_row.set_title(&tr("Listener"));
        listener_row.set_subtitle_lines(2);
        details_group.add(&listener_row);

        let restart_row = adw::ActionRow::new();
        restart_row.set_title(&tr("Restart required"));
        restart_row.set_subtitle_lines(3);
        restart_row.set_visible(false);
        details_group.add(&restart_row);

        let override_row = adw::ActionRow::new();
        override_row.set_title(&tr("Port override"));
        override_row.set_subtitle_lines(3);
        override_row.set_visible(false);
        details_group.add(&override_row);

        let fingerprint_row = adw::ActionRow::new();
        fingerprint_row.set_title(&tr("Host fingerprint"));
        let fingerprint_value = gtk::Label::new(None);
        fingerprint_value.add_css_class("monospace");
        fingerprint_value.set_selectable(true);
        fingerprint_value.set_ellipsize(pango::EllipsizeMode::Middle);
        fingerprint_value.set_max_width_chars(48);
        fingerprint_value.set_xalign(1.0);
        let copy_button = gtk::Button::with_label(&tr("Copy"));
        copy_button.add_css_class("flat");
        copy_button.set_valign(gtk::Align::Center);
        copy_button.set_tooltip_text(Some(tr("Copy the Host fingerprint").as_str()));
        let copied_label = gtk::Label::new(Some(tr("Copied").as_str()));
        copied_label.add_css_class("dim-label");
        copied_label.set_visible(false);
        let fingerprint_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        fingerprint_box.set_valign(gtk::Align::Center);
        fingerprint_box.append(&fingerprint_value);
        fingerprint_box.append(&copy_button);
        fingerprint_box.append(&copied_label);
        fingerprint_row.add_suffix(&fingerprint_box);
        details_group.add(&fingerprint_row);

        {
            let source = fingerprint_value.clone();
            let copied = copied_label.clone();
            copy_button.connect_clicked(move |_| {
                let fingerprint = source.text();
                if fingerprint.is_empty() {
                    return;
                }
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(fingerprint.as_str());
                    copied.set_visible(true);
                    let copied = copied.clone();
                    glib::timeout_add_seconds_local_once(2, move || copied.set_visible(false));
                }
            });
        }

        let session_row = adw::ActionRow::new();
        session_row.set_title(&tr("Session"));
        session_row.set_subtitle_lines(3);
        details_group.add(&session_row);

        let text_row = adw::ActionRow::new();
        text_row.set_title(&tr("Full text"));
        text_row.set_subtitle_lines(2);
        details_group.add(&text_row);

        let config_error_row = adw::ActionRow::new();
        config_error_row.set_title(&tr("Configuration error"));
        config_error_row.set_subtitle_lines(4);
        config_error_row.set_visible(false);
        details_group.add(&config_error_row);

        details_group.set_visible(false);
        root.add(&details_group);

        let footer = adw::PreferencesGroup::new();
        let footer_row = adw::ActionRow::new();
        footer_row.set_title(&tr("Closing this window leaves the Host running."));
        footer_row.set_subtitle(&tr(
            "The Host, the tray and any live Session keep going. Open Wandpad again to return.",
        ));
        footer_row.set_subtitle_lines(2);
        footer.add(&footer_row);
        root.add(&footer);

        Self {
            root,
            connection_group,
            connection_row,
            start_button,
            details_group,
            listener_row,
            restart_row,
            override_row,
            fingerprint_row,
            fingerprint_value,
            copy_button,
            copied_label,
            session_row,
            text_row,
            config_error_row,
        }
    }

    /// Render one consistent view model.
    pub fn render(&self, view: &StatusViewModel) {
        let connected = view.is_connected() && view.has_snapshot();
        self.details_group.set_visible(connected);
        self.connection_group.set_visible(!view.is_connected());
        self.start_button.set_visible(view.is_host_unavailable());

        self.connection_row
            .set_title(notices::connection_title(view.connection_code()));
        self.connection_row.set_subtitle(&connection_message(view));

        self.listener_row.set_subtitle(&listener_summary(view));

        self.restart_row.set_visible(view.restart_required());
        self.restart_row.set_subtitle(&format!(
            "The saved port is {}. The live listener stays on port {} until the Host restarts.",
            view.configured_port(),
            view.port()
        ));

        self.override_row.set_visible(view.uses_port_override());
        self.override_row.set_subtitle(&format!(
            "This run uses --port {}. The change is not written to config.",
            view.override_port().unwrap_or(0)
        ));

        match view.fingerprint() {
            Some(fingerprint) if !fingerprint.is_empty() => {
                self.fingerprint_value.set_text(fingerprint);
                self.fingerprint_value.set_tooltip_text(Some(fingerprint));
                self.copy_button.set_sensitive(true);
            }
            _ => {
                self.fingerprint_value.set_text(&tr("Unavailable"));
                self.fingerprint_value.set_tooltip_text(None);
                self.copy_button.set_sensitive(false);
                self.copied_label.set_visible(false);
            }
        }

        let session = if let Some(client) = view.active_client() {
            if view.session_summary().is_empty() {
                format!("Active: {client}")
            } else {
                format!("Active: {client} — {}", view.session_summary())
            }
        } else if view.session_summary().is_empty() {
            tr("Idle")
        } else {
            format!("Idle — {}", view.session_summary())
        };
        self.session_row.set_subtitle(&session);

        let label = view.text_label();
        let text = if label.is_empty() {
            tr("Unknown")
        } else {
            label.to_owned()
        };
        self.text_row.set_subtitle(&text);

        match view.config_error_text() {
            Some(error) => {
                self.config_error_row.set_subtitle(&error);
                self.config_error_row.set_visible(true);
            }
            None => self.config_error_row.set_visible(false),
        }

        // The row is hidden while disconnected, but its controls still need a
        // truthful sensitivity for screen readers and keyboard users.
        self.fingerprint_row.set_sensitive(connected);
    }
}

fn listener_summary(view: &StatusViewModel) -> String {
    if view.is_listening() {
        if view.port() == 0 {
            tr("Running")
        } else {
            format!("Running on port {}", view.port())
        }
    } else if view.port() == 0 {
        tr("Not running")
    } else {
        format!("Not running (live port {})", view.port())
    }
}

fn connection_message(view: &StatusViewModel) -> String {
    let mut message = if let Some(message) = view.connection_message() {
        message.to_owned()
    } else if let Some(template) = notices::connection_message(view.connection_code()) {
        let path = view.core_path().unwrap_or("");
        notices::format_template(template, &[path]).unwrap_or_else(|| template.to_owned())
    } else {
        tr("The Host is not reachable.")
    };

    if let Some(path) = view.core_path() {
        let label = format!("\nExpected Host executable: {path}");
        if !message.contains(path) {
            message.push_str(&label);
        }
    }
    message
}
