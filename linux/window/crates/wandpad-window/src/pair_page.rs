//! The Pair page: a thin renderer over [`PairingViewModel`].
//!
//! The QR is drawn as vector rectangles by [`crate::qr`], so every module edge
//! is a device-pixel edge at 100%, 125%, 150% and 200% scaling. The manual
//! address and six-digit code stay visible (and in the QR's accessible label)
//! beside it, so a screen reader or a narrow window never depends on the
//! camera path. The page owns no Host state and sends no secret: New code and
//! Cancel are the only actions, and both go to the core.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib, pango};

use wandpad_window_core::viewmodels::pairing::PairingViewModel;

use crate::banner::Banner;
use crate::i18n::{tr, tr_format};
use crate::qr::{self, QrSymbol};

/// The Pair page's widgets.
#[derive(Clone)]
pub struct PairPage {
    pub root: gtk::ScrolledWindow,
    offer_box: gtk::Box,
    empty_box: gtk::Box,
    error_banner: Banner,
    notice_banner: Banner,
    qr_area: gtk::DrawingArea,
    qr_uri: Rc<RefCell<String>>,
    qr_symbol: Rc<RefCell<Option<QrSymbol>>>,
    instruction_label: gtk::Label,
    code_label: gtk::Label,
    countdown_label: gtk::Label,
    manual_offer_value: gtk::Label,
    manual_empty_value: gtk::Label,
    copy_offer_button: gtk::Button,
    copy_empty_button: gtk::Button,
    new_code_button: gtk::Button,
    cancel_button: gtk::Button,
    create_button: gtk::Button,
}

impl PairPage {
    /// Build the page. `start_code` creates or replaces the offer; `cancel_code`
    /// ends it. Both are wired to the core by the shell.
    pub fn new(start_code: impl Fn() + 'static, cancel_code: impl Fn() + 'static) -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
        content.set_margin_top(24);
        content.set_margin_bottom(32);
        content.set_margin_start(24);
        content.set_margin_end(24);

        let title = gtk::Label::new(Some(&tr("Pair a phone")));
        title.add_css_class("title-1");
        title.set_xalign(0.0);
        content.append(&title);

        let subtitle = gtk::Label::new(Some(&tr(
            "Scan the code with the Wandpad Client, or type the address and six-digit code by hand.",
        )));
        subtitle.set_wrap(true);
        subtitle.set_xalign(0.0);
        subtitle.add_css_class("dim-label");
        content.append(&subtitle);

        let error_banner = Banner::new("dialog-error-symbolic", None);
        content.append(error_banner.widget());

        let notice_banner = Banner::new("emblem-ok-symbolic", None);
        content.append(notice_banner.widget());

        // A live offer: crisp QR, code, countdown, manual path and the two
        // actions. Everything is vertical so a narrow window cannot clip the
        // manual address behind the QR.
        let offer_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        offer_card.add_css_class("card");
        let offer_box = gtk::Box::new(gtk::Orientation::Vertical, 16);
        offer_box.set_margin_top(20);
        offer_box.set_margin_bottom(20);
        offer_box.set_margin_start(20);
        offer_box.set_margin_end(20);

        let instruction_label = gtk::Label::new(Some(&tr(
            "Scan this QR code with the Wandpad Client. The code is one-time and expires shortly.",
        )));
        instruction_label.set_wrap(true);
        instruction_label.set_xalign(0.0);
        offer_box.append(&instruction_label);

        let qr_symbol: Rc<RefCell<Option<QrSymbol>>> = Rc::new(RefCell::new(None));
        let qr_uri = Rc::new(RefCell::new(String::new()));
        let qr_area = gtk::DrawingArea::new();
        qr_area.set_size_request(qr::TARGET_SIZE, qr::TARGET_SIZE);
        qr_area.set_halign(gtk::Align::Center);
        qr_area.set_valign(gtk::Align::Center);
        qr_area.set_tooltip_text(Some(&tr(
            "Pairing QR code. The address and six-digit code are shown below.",
        )));
        {
            let symbol = Rc::clone(&qr_symbol);
            qr_area.set_draw_func(move |area, context, width, height| {
                draw_symbol(area, context, width, height, symbol.borrow().as_ref());
            });
        }
        offer_box.append(&qr_area);

        let code_label_caption = gtk::Label::new(Some(&tr("Six-digit code")));
        code_label_caption.set_xalign(0.0);
        code_label_caption.add_css_class("dim-label");
        offer_box.append(&code_label_caption);

        let code_label = gtk::Label::new(None);
        code_label.add_css_class("title-1");
        code_label.add_css_class("monospace");
        code_label.set_selectable(true);
        code_label.set_xalign(0.0);
        offer_box.append(&code_label);

        let countdown_label = gtk::Label::new(None);
        countdown_label.set_xalign(0.0);
        countdown_label.add_css_class("dim-label");
        offer_box.append(&countdown_label);

        let (manual_offer_row, manual_offer_value, copy_offer_button) = manual_row(&tr("Address"));
        offer_box.append(&manual_offer_row);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let new_code_button = gtk::Button::with_label(&tr("New code"));
        new_code_button.add_css_class("suggested-action");
        let cancel_button = gtk::Button::with_label(&tr("Cancel"));
        actions.append(&new_code_button);
        actions.append(&cancel_button);
        offer_box.append(&actions);
        offer_card.append(&offer_box);
        content.append(&offer_card);

        // No live offer: create one and keep the manual address visible.
        let empty_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        empty_card.add_css_class("card");
        let empty_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
        empty_box.set_margin_top(20);
        empty_box.set_margin_bottom(20);
        empty_box.set_margin_start(20);
        empty_box.set_margin_end(20);

        let empty_title = gtk::Label::new(Some(&tr("No live code")));
        empty_title.add_css_class("title-4");
        empty_title.set_xalign(0.0);
        empty_box.append(&empty_title);

        let empty_body = gtk::Label::new(Some(&tr(
            "Create a one-time code, then scan it or enter it in the Client. Nothing is approved until you allow it.",
        )));
        empty_body.set_wrap(true);
        empty_body.set_xalign(0.0);
        empty_body.add_css_class("dim-label");
        empty_box.append(&empty_body);

        let (manual_empty_row, manual_empty_value, copy_empty_button) = manual_row(&tr("Address"));
        empty_box.append(&manual_empty_row);

        let create_button = gtk::Button::with_label(&tr("Create 6-digit code"));
        create_button.add_css_class("suggested-action");
        create_button.set_halign(gtk::Align::Start);
        empty_box.append(&create_button);
        empty_card.append(&empty_box);
        content.append(&empty_card);

        let footer = gtk::Label::new(Some(&tr(
            "Only allow a phone you are holding. Nothing is paired until you answer the request on this Host.",
        )));
        footer.set_wrap(true);
        footer.set_xalign(0.0);
        footer.add_css_class("caption");
        footer.add_css_class("dim-label");
        content.append(&footer);

        let explanation = gtk::Label::new(Some(&tr(
            "The QR carries the Host address, port, fingerprint and a one-time token. The six-digit code is for the manual path when the camera is unavailable.",
        )));
        explanation.set_wrap(true);
        explanation.set_xalign(0.0);
        explanation.add_css_class("caption");
        explanation.add_css_class("dim-label");
        content.append(&explanation);

        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(640);
        clamp.set_tightening_threshold(420);
        clamp.set_child(Some(&content));

        let root = gtk::ScrolledWindow::new();
        root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        root.set_vexpand(true);
        root.set_child(Some(&clamp));

        let start_code: Rc<dyn Fn()> = Rc::new(start_code);
        let cancel_code: Rc<dyn Fn()> = Rc::new(cancel_code);
        {
            let start_code = Rc::clone(&start_code);
            new_code_button.connect_clicked(move |_| start_code());
        }
        {
            let start_code = Rc::clone(&start_code);
            create_button.connect_clicked(move |_| start_code());
        }
        cancel_button.connect_clicked(move |_| cancel_code());

        let page = Self {
            root,
            offer_box: offer_card,
            empty_box: empty_card,
            error_banner,
            notice_banner,
            qr_area,
            qr_uri,
            qr_symbol,
            instruction_label,
            code_label,
            countdown_label,
            manual_offer_value,
            manual_empty_value,
            copy_offer_button,
            copy_empty_button,
            new_code_button,
            cancel_button,
            create_button,
        };
        page.render_controls(false, false, false);
        page
    }

    /// Render one consistent view model.
    pub fn render(&self, view: &PairingViewModel) {
        let live = view.has_live_offer();
        let has_address = view.has_manual_address();

        self.offer_box.set_visible(live);
        self.empty_box.set_visible(!live);

        match view.failure_text() {
            Some(message) if !message.is_empty() => {
                self.error_banner.render(Some(&message), None);
            }
            _ => self.error_banner.render(None, None),
        }

        // The decision is shown once the request is gone, not beside a live
        // offer or an open consent dialog.
        let notice = view
            .decision_notice_text()
            .filter(|_| !live && !view.has_pending());
        match notice {
            Some(message) if !message.is_empty() => {
                self.notice_banner.render(Some(&message), None);
            }
            _ => self.notice_banner.render(None, None),
        }

        self.manual_offer_value.set_text(&view.manual_address());
        self.manual_empty_value.set_text(&view.manual_address());
        self.copy_offer_button.set_sensitive(live && has_address);
        self.copy_empty_button.set_sensitive(has_address);

        self.render_controls(live, view.has_pending(), view.has_offer());
        self.update_accessible_label(view);

        if live {
            self.code_label.set_text(view.code_display());
            self.render_countdown(view);
            self.update_qr(view.uri());
        } else if !view.has_offer() {
            *self.qr_uri.borrow_mut() = String::new();
            *self.qr_symbol.borrow_mut() = None;
            self.qr_area.queue_draw();
        }
    }

    /// Repaint only the countdown between full state projections.
    pub fn render_countdown(&self, view: &PairingViewModel) {
        if !view.has_offer() {
            self.countdown_label.set_text("");
            return;
        }
        if view.is_expired() {
            self.countdown_label
                .set_text(&tr("The code expired. Create a new one."));
        } else {
            let seconds = view.seconds_remaining().to_string();
            self.countdown_label
                .set_text(&tr_format("Expires in {0} s", &[&seconds]));
        }
    }

    fn render_controls(&self, live: bool, pending: bool, has_offer: bool) {
        self.new_code_button.set_sensitive(live);
        self.cancel_button.set_sensitive(has_offer || pending);
        self.create_button.set_sensitive(!live);
        self.instruction_label.set_visible(live);
    }

    fn update_qr(&self, uri: &str) {
        if uri.is_empty() {
            return;
        }
        if self.qr_uri.borrow().as_str() == uri && self.qr_symbol.borrow().is_some() {
            return;
        }
        let symbol = qr::encode(uri);
        *self.qr_symbol.borrow_mut() = symbol;
        *self.qr_uri.borrow_mut() = uri.to_owned();
        self.qr_area.queue_draw();
    }

    fn update_accessible_label(&self, view: &PairingViewModel) {
        let address = view.manual_address();
        let code = view.code_display();
        let label = if address.is_empty() && code.is_empty() {
            tr("Pairing QR code.")
        } else {
            tr_format(
                "Pairing QR code. Manual address {0}, six-digit code {1}.",
                &[&address, code],
            )
        };
        self.qr_area
            .update_property(&[gtk::accessible::Property::Label(&label)]);
    }
}

/// One "Address" row with a selectable monospace value and a copy action.
fn manual_row(caption: &str) -> (gtk::Box, gtk::Label, gtk::Button) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_valign(gtk::Align::Center);

    let caption = gtk::Label::new(Some(caption));
    caption.add_css_class("dim-label");
    row.append(&caption);

    let value = gtk::Label::new(None);
    value.add_css_class("monospace");
    value.set_selectable(true);
    value.set_wrap(true);
    value.set_wrap_mode(pango::WrapMode::Char);
    value.set_xalign(0.0);
    value.set_hexpand(true);
    row.append(&value);

    let copy = gtk::Button::with_label(&tr("Copy address"));
    copy.add_css_class("flat");
    copy.set_valign(gtk::Align::Center);
    row.append(&copy);

    let copied = gtk::Label::new(Some(&tr("Copied")));
    copied.add_css_class("dim-label");
    copied.set_visible(false);
    row.append(&copied);

    {
        let value = value.clone();
        copy.connect_clicked(move |_| copy_address(&value, &copied));
    }

    (row, value, copy)
}

fn copy_address(source: &gtk::Label, copied: &gtk::Label) {
    let address = source.text();
    if address.is_empty() {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    display.clipboard().set_text(address.as_str());
    copied.set_visible(true);
    let copied = copied.clone();
    glib::timeout_add_seconds_local_once(2, move || copied.set_visible(false));
}

/// Draw the encoded symbol as one white card and one black vector path.
fn draw_symbol(
    area: &gtk::DrawingArea,
    context: &gtk::cairo::Context,
    width: i32,
    height: i32,
    symbol: Option<&QrSymbol>,
) {
    let Some(symbol) = symbol else {
        return;
    };
    let scale_factor = area.scale_factor().max(1);
    let layout = qr::layout(width, height, scale_factor, symbol.total_modules());
    if layout.is_empty() {
        return;
    }

    // Cairo works in logical pixels; scale the context so all arithmetic is
    // in whole device pixels and module edges never land between them.
    let scale = f64::from(scale_factor);
    context.save().expect("cairo save");
    context.scale(1.0 / scale, 1.0 / scale);
    context.set_antialias(gtk::cairo::Antialias::None);

    context.set_source_rgb(1.0, 1.0, 1.0);
    context.rectangle(layout.origin_x, layout.origin_y, layout.side, layout.side);
    context.fill().expect("cairo fill the white card");

    context.set_source_rgb(0.0, 0.0, 0.0);
    let quiet = qr::QUIET_ZONE as f64;
    for y in 0..symbol.modules {
        for x in 0..symbol.modules {
            if symbol.dark[y * symbol.modules + x] {
                context.rectangle(
                    layout.origin_x + (x as f64 + quiet) * layout.module,
                    layout.origin_y + (y as f64 + quiet) * layout.module,
                    layout.module,
                    layout.module,
                );
            }
        }
    }
    context.fill().expect("cairo fill the dark modules");
    context.restore().expect("cairo restore");
}
