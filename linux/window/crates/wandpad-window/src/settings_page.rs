//! The Settings page: a thin renderer over [`SettingsViewModel`].
//!
//! Every value comes from the core's accepted configuration. A control sends
//! exactly one field-level `set` and then puts itself back to the accepted
//! value; the core's `set_ack`/`config_changed` echo is what moves it. Nothing
//! here writes `config.toml` or keeps a second copy of a setting.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use wandpad_window_core::protocol::AutostartStateName;
use wandpad_window_core::startup::StartupCommands;
use wandpad_window_core::state::HostState;
use wandpad_window_core::viewmodels::settings::SettingsViewModel;

use crate::i18n::tr;

/// The Settings page's widgets and its shared, core-fed projection.
#[derive(Clone)]
pub struct SettingsPage {
    pub root: adw::PreferencesPage,
    view: Rc<RefCell<SettingsViewModel>>,
    widgets: Rc<Widgets>,
}

struct Widgets {
    rendering: Cell<bool>,
    commit_generation: Cell<u32>,
    port: gtk::SpinButton,
    port_detail: adw::ActionRow,
    sensitivity: gtk::Scale,
    sensitivity_value: gtk::Label,
    layout: adw::ComboRow,
    layouts: RefCell<Vec<String>>,
    autostart: gtk::Switch,
    autostart_spinner: gtk::Spinner,
    autostart_detail: adw::ActionRow,
    start_minimized: gtk::Switch,
    error_group: adw::PreferencesGroup,
    error_row: adw::ActionRow,
    autostart_error_row: adw::ActionRow,
    text_row: adw::ActionRow,
    text_action: gtk::Button,
}

impl SettingsPage {
    /// Build the page. `commands` is the current connection's command channel;
    /// it may be absent in a self-test or before the Host is reachable.
    pub fn new(commands: Option<StartupCommands>) -> Self {
        let root = adw::PreferencesPage::new();
        let view = Rc::new(RefCell::new(SettingsViewModel::new()));

        let port_group = adw::PreferencesGroup::new();
        port_group.set_title(&tr("Host"));
        port_group.set_description(Some(&tr(
            "The listener port is applied by the Host; a change takes effect after a restart.",
        )));

        let port_row = adw::ActionRow::new();
        port_row.set_title(&tr("Listener port"));
        let port = gtk::SpinButton::with_range(1.0, 65535.0, 1.0);
        port.set_digits(0);
        port.set_numeric(true);
        port.set_width_chars(7);
        port.set_valign(gtk::Align::Center);
        port.set_tooltip_text(Some(&tr(
            "The saved TCP port the Host uses after a restart",
        )));
        port_row.add_suffix(&port);
        port_group.add(&port_row);

        let port_detail = adw::ActionRow::new();
        port_detail.set_title(&tr("Live listener"));
        port_detail.set_subtitle_lines(4);
        port_group.add(&port_detail);
        root.add(&port_group);

        let input_group = adw::PreferencesGroup::new();
        input_group.set_title(&tr("Input"));

        let sensitivity_row = adw::ActionRow::new();
        sensitivity_row.set_title(&tr("Pointer sensitivity"));
        let sensitivity = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.1, 3.0, 0.05);
        sensitivity.set_draw_value(false);
        sensitivity.set_size_request(220, -1);
        sensitivity.set_valign(gtk::Align::Center);
        sensitivity.set_tooltip_text(Some(&tr(
            "How far the pointer moves for one unit of phone movement",
        )));
        sensitivity.set_hexpand(true);
        let sensitivity_value = gtk::Label::new(None);
        sensitivity_value.add_css_class("dim-label");
        sensitivity_value.set_valign(gtk::Align::Center);
        sensitivity_value.set_width_chars(16);
        sensitivity_value.set_xalign(1.0);
        let sensitivity_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        sensitivity_box.set_hexpand(true);
        sensitivity_box.set_valign(gtk::Align::Center);
        sensitivity_box.append(&sensitivity);
        sensitivity_box.append(&sensitivity_value);
        sensitivity_row.add_suffix(&sensitivity_box);
        input_group.add(&sensitivity_row);

        let layout = adw::ComboRow::new();
        layout.set_title(&tr("Host layout"));
        layout.set_subtitle(&tr(
            "Keycodes the Host sends for phones that cannot type full text.",
        ));
        let initial = gtk::StringList::new(&Vec::<&str>::new());
        layout.set_model(Some(&initial));
        input_group.add(&layout);
        root.add(&input_group);

        let startup_group = adw::PreferencesGroup::new();
        startup_group.set_title(&tr("Startup"));

        let autostart_row = adw::ActionRow::new();
        autostart_row.set_title(&tr("Start with the login session"));
        autostart_row.set_subtitle_lines(3);
        let autostart = gtk::Switch::new();
        autostart.set_valign(gtk::Align::Center);
        autostart.set_tooltip_text(Some(&tr(
            "Add or remove the login entry; the Host applies it in the background",
        )));
        let autostart_spinner = gtk::Spinner::new();
        autostart_spinner.set_valign(gtk::Align::Center);
        autostart_spinner.set_visible(false);
        let autostart_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        autostart_box.set_valign(gtk::Align::Center);
        autostart_box.append(&autostart_spinner);
        autostart_box.append(&autostart);
        autostart_row.add_suffix(&autostart_box);
        startup_group.add(&autostart_row);

        let autostart_detail = adw::ActionRow::new();
        autostart_detail.set_title(&tr("Autostart"));
        autostart_detail.set_subtitle_lines(3);
        startup_group.add(&autostart_detail);

        let start_minimized_row = adw::ActionRow::new();
        start_minimized_row.set_title(&tr("Window at login"));
        start_minimized_row.set_subtitle(&tr(
            "Open only the tray at login; the Host keeps listening.",
        ));
        start_minimized_row.set_subtitle_lines(2);
        let start_minimized = gtk::Switch::new();
        start_minimized.set_valign(gtk::Align::Center);
        start_minimized
            .set_tooltip_text(Some(&tr("Start the window minimized at the next launch")));
        start_minimized_row.add_suffix(&start_minimized);
        startup_group.add(&start_minimized_row);
        root.add(&startup_group);

        let text_group = adw::PreferencesGroup::new();
        text_group.set_title(&tr("Full text"));
        let text_row = adw::ActionRow::new();
        text_row.set_title(&tr("Full-text input"));
        text_row.set_subtitle_lines(6);
        let text_action = gtk::Button::with_label(&tr("Grant"));
        text_action.add_css_class("suggested-action");
        text_action.set_valign(gtk::Align::Center);
        text_action.set_visible(false);
        text_row.add_suffix(&text_action);
        text_group.add(&text_row);
        root.add(&text_group);

        let error_group = adw::PreferencesGroup::new();
        error_group.set_title(&tr("Problems"));
        error_group.set_visible(false);
        let error_row = adw::ActionRow::new();
        error_row.set_title(&tr("Setting not saved"));
        error_row.set_subtitle_lines(4);
        error_group.add(&error_row);
        let autostart_error_row = adw::ActionRow::new();
        autostart_error_row.set_title(&tr("Autostart was not changed"));
        autostart_error_row.set_subtitle_lines(4);
        autostart_error_row.set_visible(false);
        error_group.add(&autostart_error_row);
        root.add(&error_group);

        let widgets = Rc::new(Widgets {
            rendering: Cell::new(false),
            commit_generation: Cell::new(0),
            port,
            port_detail,
            sensitivity,
            sensitivity_value,
            layout,
            layouts: RefCell::new(Vec::new()),
            autostart,
            autostart_spinner,
            autostart_detail,
            start_minimized,
            error_group,
            error_row,
            autostart_error_row,
            text_row,
            text_action,
        });

        let page = Self {
            root,
            view: Rc::clone(&view),
            widgets,
        };
        page.connect_handlers(commands);
        page.render();
        page
    }

    /// Take the core's complete projection and redraw.
    pub fn apply_state(&self, state: HostState) {
        self.view.borrow_mut().apply_state(state);
        self.render();
    }

    /// Forget the stopped core's accepted values and redraw the empty page.
    pub fn clear(&self) {
        self.view.borrow_mut().reset();
        self.render();
    }

    /// Redraw every control from the accepted state.
    pub fn render(&self) {
        render_widgets(&self.widgets, &self.view.borrow());
    }

    fn connect_handlers(&self, commands: Option<StartupCommands>) {
        let widgets = Rc::clone(&self.widgets);
        let view = Rc::clone(&self.view);

        // Port: commit on Enter or when focus leaves, never while typing.
        {
            let submit: Rc<dyn Fn()> = {
                let widgets = Rc::clone(&widgets);
                let view = Rc::clone(&view);
                let commands = commands.clone();
                Rc::new(move || submit_port(&widgets, &view, commands.as_ref()))
            };
            let port = widgets.port.clone();
            let submit_for_enter = Rc::clone(&submit);
            let enter = gtk::EventControllerKey::new();
            enter.connect_key_pressed(move |_, key, _, _| {
                if key == gtk::gdk::Key::Return || key == gtk::gdk::Key::KP_Enter {
                    submit_for_enter();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            port.add_controller(enter);
            let submit_for_focus = Rc::clone(&submit);
            let focus = gtk::EventControllerFocus::new();
            focus.connect_leave(move |_| submit_for_focus());
            port.add_controller(focus);
        }

        // Sensitivity: draft every move; send once the value stops changing.
        //
        // GTK 4.6 has no drag-end signal on `GtkScale`, so a short quiet period
        // is the drag end: moving resets the timer, releasing lets it fire.
        // The commit increments the generation so a stale timer does nothing.
        {
            let widgets = Rc::clone(&widgets);
            let view = Rc::clone(&view);
            let commands = commands.clone();

            let schedule = {
                let widgets = Rc::clone(&widgets);
                let view = Rc::clone(&view);
                let commands = commands.clone();
                move || {
                    if widgets.rendering.get() {
                        return;
                    }
                    let generation = widgets.commit_generation.get().wrapping_add(1);
                    widgets.commit_generation.set(generation);
                    view.borrow_mut()
                        .draft_sensitivity(widgets.sensitivity.value());
                    let widgets = Rc::clone(&widgets);
                    let view = Rc::clone(&view);
                    let commands = commands.clone();
                    glib::timeout_add_local_once(Duration::from_millis(150), move || {
                        if widgets.commit_generation.get() == generation {
                            submit_sensitivity(&widgets, &view, commands.as_ref());
                        }
                    });
                }
            };
            widgets
                .sensitivity
                .connect_value_changed(move |_| schedule());

            let focus = gtk::EventControllerFocus::new();
            {
                let widgets = Rc::clone(&widgets);
                let view = Rc::clone(&view);
                let commands = commands.clone();
                focus.connect_leave(move |_| {
                    if view.borrow().has_sensitivity_draft() {
                        submit_sensitivity(&widgets, &view, commands.as_ref());
                    }
                });
            }
            widgets.sensitivity.add_controller(focus);
        }

        // Host layout: a selection is exactly one set.
        {
            let widgets = Rc::clone(&widgets);
            let view = Rc::clone(&view);
            let commands = commands.clone();
            let combo = widgets.layout.clone();
            combo.connect_notify_local(Some("selected"), move |row, _| {
                if widgets.rendering.get() {
                    return;
                }
                let index = row.selected() as usize;
                let layout = widgets.layouts.borrow().get(index).cloned();
                let Some(layout) = layout else { return };
                if let Some(field) = view.borrow().edit_host_layout(&layout)
                    && let Some(commands) = &commands
                {
                    let _ = commands.set(field);
                }
                render_widgets(&widgets, &view.borrow());
            });
        }

        // Autostart: never show a request the core has not accepted.
        {
            let widgets = Rc::clone(&widgets);
            let view = Rc::clone(&view);
            let commands = commands.clone();
            let switch = widgets.autostart.clone();
            switch.connect_state_set(move |_, desired| {
                if widgets.rendering.get() {
                    return glib::Propagation::Proceed;
                }
                if let Some(field) = view.borrow().edit_autostart(desired)
                    && let Some(commands) = &commands
                {
                    let _ = commands.set(field);
                }
                render_widgets(&widgets, &view.borrow());
                glib::Propagation::Stop
            });
        }

        // Start-minimized: the same one-set, echo-only rule.
        {
            let widgets = Rc::clone(&widgets);
            let view = Rc::clone(&view);
            let commands = commands.clone();
            let switch = widgets.start_minimized.clone();
            switch.connect_state_set(move |_, desired| {
                if widgets.rendering.get() {
                    return glib::Propagation::Proceed;
                }
                if let Some(field) = view.borrow().edit_start_minimized(desired)
                    && let Some(commands) = &commands
                {
                    let _ = commands.set(field);
                }
                render_widgets(&widgets, &view.borrow());
                glib::Propagation::Stop
            });
        }

        // The full-text action is the same `text_open` as the banner.
        {
            let commands = commands.clone();
            widgets.text_action.connect_clicked(move |_| {
                if let Some(commands) = &commands {
                    let _ = commands.text_open();
                }
            });
        }
    }
}

fn submit_port(
    widgets: &Widgets,
    view: &Rc<RefCell<SettingsViewModel>>,
    commands: Option<&StartupCommands>,
) {
    let value = widgets.port.value();
    if value.is_finite() && (1.0..=65535.0).contains(&value) {
        let port = value.round() as u16;
        if let Some(field) = view.borrow().edit_port(port)
            && let Some(commands) = commands
        {
            let _ = commands.set(field);
        }
    }
    render_widgets(widgets, &view.borrow());
}

fn submit_sensitivity(
    widgets: &Widgets,
    view: &Rc<RefCell<SettingsViewModel>>,
    commands: Option<&StartupCommands>,
) {
    // Cancel any timer scheduled by the last value change.
    widgets
        .commit_generation
        .set(widgets.commit_generation.get().wrapping_add(1));
    if let Some(field) = view.borrow_mut().commit_sensitivity()
        && let Some(commands) = commands
    {
        let _ = commands.set(field);
    }
    render_widgets(widgets, &view.borrow());
}

fn render_widgets(widgets: &Widgets, view: &SettingsViewModel) {
    if widgets.rendering.replace(true) {
        return;
    }

    widgets.port.set_value(f64::from(view.port()));
    let mut port_detail = if view.is_listening() {
        format!("{}: {}", tr("Live listener"), view.live_port())
    } else {
        format!(
            "{} {}",
            tr("The listener is not running; the live port is"),
            view.live_port()
        )
    };
    if view.restart_required() {
        port_detail.push_str(&format!(
            "\n{} {}",
            tr("A changed port takes effect after you restart the Host. The saved port is"),
            view.configured_port()
        ));
    }
    if view.uses_port_override() {
        port_detail.push_str(&format!(
            "\n{} {}; {}",
            tr("This run uses --port"),
            view.override_port().unwrap_or(0),
            tr("the change is not written to config.")
        ));
    }
    widgets.port_detail.set_subtitle(&port_detail);

    if !view.has_sensitivity_draft()
        && (widgets.sensitivity.value() - view.sensitivity()).abs() > f64::EPSILON
    {
        widgets.sensitivity.set_value(view.sensitivity());
    }
    widgets.sensitivity_value.set_text(&format!(
        "{}: {:.2}",
        tr("Sensitivity"),
        view.sensitivity()
    ));

    let layouts = view.host_layouts();
    if *widgets.layouts.borrow() != layouts {
        let names: Vec<&str> = layouts.iter().map(String::as_str).collect();
        let model = gtk::StringList::new(&names);
        widgets.layout.set_model(Some(&model));
        *widgets.layouts.borrow_mut() = layouts.clone();
    }
    if let Some(index) = layouts
        .iter()
        .position(|layout| layout == view.host_layout())
    {
        widgets.layout.set_selected(index as u32);
    }

    widgets.autostart.set_active(view.autostart_enabled());
    widgets.autostart.set_sensitive(!view.autostart_applying());
    widgets
        .autostart_spinner
        .set_visible(view.autostart_applying());
    if view.autostart_applying() {
        widgets.autostart_spinner.start();
    } else {
        widgets.autostart_spinner.stop();
    }
    let autostart_detail = match view.autostart_state() {
        AutostartStateName::Applying => tr("Applying the login entry…"),
        AutostartStateName::Failed => format!(
            "{} {}",
            tr("Could not change autostart:"),
            view.autostart_failure_message().unwrap_or("unknown error")
        ),
        AutostartStateName::Settled if view.autostart_enabled() => {
            tr("Autostart is on and takes effect at the next login.")
        }
        AutostartStateName::Settled => tr("Autostart is off."),
        AutostartStateName::Idle if view.autostart_enabled() => {
            tr("Autostart is on and takes effect at the next login.")
        }
        AutostartStateName::Idle => tr("Autostart is off."),
    };
    widgets.autostart_detail.set_subtitle(&autostart_detail);
    match view.autostart_failure_message() {
        Some(message) => {
            widgets
                .autostart_error_row
                .set_subtitle(&format!("{} {message}", tr("Could not change autostart:")));
            widgets.autostart_error_row.set_visible(true);
        }
        None => widgets.autostart_error_row.set_visible(false),
    }

    widgets.start_minimized.set_active(view.start_minimized());

    let mut text_detail = view.text_label().to_owned();
    if let Some(notice) = view.text_notice_text() {
        text_detail.push('\n');
        text_detail.push_str(&notice);
    }
    if let Some(explanation) = view.text_explanation() {
        text_detail.push('\n');
        text_detail.push_str(&tr(explanation));
    }
    widgets.text_row.set_subtitle(&text_detail);
    match view.text_action_label() {
        Some(label) => {
            widgets.text_action.set_label(&tr(label));
            widgets.text_action.set_visible(true);
        }
        None => widgets.text_action.set_visible(false),
    }

    match view.error_text() {
        Some(error) => {
            let subtitle = match view.error_field() {
                Some(field) => format!("{field}: {error}"),
                None => error,
            };
            widgets.error_row.set_subtitle(&subtitle);
            widgets.error_row.set_visible(true);
            widgets.error_group.set_visible(true);
        }
        None => {
            widgets.error_row.set_visible(false);
            widgets
                .error_group
                .set_visible(view.has_autostart_failure());
        }
    }

    widgets.rendering.set(false);
}
