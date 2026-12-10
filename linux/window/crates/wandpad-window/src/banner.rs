//! The composed banner above the view stack.
//!
//! libadwaita 1.1 predates `AdwBanner`, so the banner is a stable `GtkRevealer`
//! with a card, an icon, a wrapping label and at most one flat action. It sits
//! above the `AdwViewStack`, which is how the full-text limitation stays visible
//! on every page.

use adw::prelude::*;

use crate::i18n::tr;

/// A composed banner row.
#[derive(Clone)]
pub struct Banner {
    revealer: gtk::Revealer,
    card: gtk::Box,
    label: gtk::Label,
    action: gtk::Button,
}

impl Banner {
    /// Build a banner. When `on_action` is `None` the banner never shows an
    /// action, which is the shape a configuration warning needs.
    pub fn new(icon_name: &str, on_action: Option<Box<dyn Fn() + 'static>>) -> Self {
        let card = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        card.add_css_class("card");

        // The margins sit on the inner box, so the card keeps its background
        // around them and the icon/text never touch the card's edge.
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        content.set_margin_top(12);
        content.set_margin_bottom(12);
        content.set_margin_start(16);
        content.set_margin_end(16);
        card.append(&content);

        let icon = gtk::Image::from_icon_name(icon_name);
        icon.set_valign(gtk::Align::Center);
        icon.add_css_class("dim-label");
        content.append(&icon);

        let label = gtk::Label::new(None);
        label.set_wrap(true);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_valign(gtk::Align::Center);
        content.append(&label);

        let action = gtk::Button::new();
        action.add_css_class("flat");
        action.set_valign(gtk::Align::Center);
        action.set_visible(false);
        content.append(&action);

        if let Some(on_action) = on_action {
            action.connect_clicked(move |_| on_action());
        }

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_reveal_child(false);
        revealer.set_child(Some(&card));

        Self {
            revealer,
            card,
            label,
            action,
        }
    }

    /// The widget to place in the shell.
    pub fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    /// Outer spacing around the card. Keeping it on the card, inside the
    /// revealer, means a hidden banner contributes no empty space to the shell.
    pub fn set_outer_margins(&self, top: i32, start: i32, end: i32) {
        self.card.set_margin_top(top);
        self.card.set_margin_start(start);
        self.card.set_margin_end(end);
    }

    /// Show `message` with an optional single action, or hide the banner.
    pub fn render(&self, message: Option<&str>, action_label: Option<&str>) {
        match message {
            Some(message) if !message.is_empty() => {
                self.label.set_text(message);
                self.revealer.set_reveal_child(true);
                match action_label {
                    Some(label) => {
                        self.action.set_label(label);
                        self.action.set_visible(true);
                    }
                    None => self.action.set_visible(false),
                }
            }
            _ => {
                self.revealer.set_reveal_child(false);
                self.action.set_visible(false);
            }
        }
    }
}

/// A convenience for the configuration wording, which has no action.
pub fn config_banner() -> Banner {
    Banner::new("dialog-warning-symbolic", None)
}

/// The full-text banner's action is the shell's `text_open` command.
pub fn full_text_banner(on_action: Box<dyn Fn() + 'static>) -> Banner {
    let banner = Banner::new("dialog-warning-symbolic", Some(on_action));
    banner
        .action
        .set_tooltip_text(Some(&tr("Ask the desktop for full-text input permission")));
    banner
}
