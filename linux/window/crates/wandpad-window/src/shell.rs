//! The Adwaita shell: window, header bar, view stack, banners and wiring.
//!
//! The shell is the only place that touches widgets. It owns no Host state:
//! every value comes from [`StatusViewModel`] and every action is forwarded to
//! the background connection or a local GTK control.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use wandpad_window_core::cli::WindowArgs;
use wandpad_window_core::dialog::{ABOUT_KEY, DialogCoordinator, DialogKind};
use wandpad_window_core::placement::{MIN_HEIGHT, MIN_WIDTH, PlacementStore, WindowSize};
use wandpad_window_core::protocol::WindowPage;
use wandpad_window_core::startup::StartupCommands;
use wandpad_window_core::viewmodels::status::StatusViewModel;

use crate::backend::{self, Backend, UiEvent};
use crate::banner::{self, Banner};
use crate::i18n::tr;
use crate::settings_page::SettingsPage;
use crate::status_page::StatusPage;

/// The application id shared with the desktop entry and the X11 WM class.
pub const APPLICATION_ID: &str = "dev.wandpad.Host";

/// How often the main loop drains the background thread's event receiver.
const EVENT_POLL: Duration = Duration::from_millis(50);

/// How long Quit waits for the core's reply before the window closes anyway.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

struct UiState {
    status: StatusViewModel,
    coordinator: DialogCoordinator,
    dialog_open: bool,
}

/// Build the window and connect it to the background Host supervisor.
pub fn build(app: &adw::Application, args: &WindowArgs) {
    let placement = PlacementStore::for_current_user();
    let restored = WindowSize::restore(placement.load());

    let backend = if args.self_test {
        None
    } else {
        Some(backend::spawn())
    };
    let commands = backend.as_ref().map(|backend| backend.commands.clone());
    let start = backend.as_ref().map(|backend| backend.start.clone());
    let cancel = backend.as_ref().map(|backend| Arc::clone(&backend.cancel));
    let visible = Arc::new(AtomicBool::new(false));

    let start_for_page = start.clone();
    let status_page = StatusPage::new(move || {
        if let Some(start) = &start_for_page {
            let _ = start.send(());
        }
    });

    let text_commands = commands.clone();
    let full_text_banner = banner::full_text_banner(Box::new(move || {
        if let Some(commands) = &text_commands {
            let _ = commands.text_open();
        }
    }));
    let config_banner = banner::config_banner();

    let settings_page = SettingsPage::new(commands.clone());
    let stack = adw::ViewStack::new();
    stack.set_vexpand(true);
    add_page(
        &stack,
        &status_page.root,
        WindowPage::Status,
        &tr("Status"),
        "go-home-symbolic",
    );
    add_page(
        &stack,
        &placeholder_page(
            &tr("Pair"),
            &tr("Pair a phone from this page. It is not available in this build yet."),
            "list-add-symbolic",
        ),
        WindowPage::Pair,
        &tr("Pair"),
        "list-add-symbolic",
    );
    add_page(
        &stack,
        &placeholder_page(
            &tr("Clients"),
            &tr("Paired phones will appear here. This page is not available in this build yet."),
            "system-users-symbolic",
        ),
        WindowPage::Clients,
        &tr("Clients"),
        "system-users-symbolic",
    );
    add_page(
        &stack,
        &settings_page.root,
        WindowPage::Settings,
        &tr("Settings"),
        "emblem-system-symbolic",
    );
    stack.set_visible_child_name(args.page.as_str());

    let view_switcher_title = adw::ViewSwitcherTitle::new();
    view_switcher_title.set_stack(Some(&stack));
    view_switcher_title.set_title(&tr("Wandpad"));
    view_switcher_title.set_subtitle(&tr("Host"));
    let view_switcher_bar = adw::ViewSwitcherBar::new();
    view_switcher_bar.set_stack(Some(&stack));
    view_switcher_title
        .bind_property("title-visible", &view_switcher_bar, "reveal")
        .sync_create()
        .build();

    let header = adw::HeaderBar::new();
    header.set_centering_policy(adw::CenteringPolicy::Strict);
    header.set_title_widget(Some(&view_switcher_title));

    let disconnect_button = gtk::Button::builder()
        .icon_name("network-offline-symbolic")
        .tooltip_text(tr("There is no active Session to disconnect"))
        .build();
    disconnect_button.add_css_class("flat");
    disconnect_button.set_sensitive(false);
    header.pack_end(&disconnect_button);

    let menu = gtk::gio::Menu::new();
    menu.append(Some(tr("About Wandpad").as_str()), Some("app.about"));
    menu.append(Some(tr("Quit").as_str()), Some("app.quit"));
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(tr("Main Menu"))
        .menu_model(&menu)
        .build();
    menu_button.add_css_class("flat");
    header.pack_end(&menu_button);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header);
    let full_text_widget = full_text_banner.widget();
    full_text_widget.set_margin_top(8);
    full_text_widget.set_margin_start(12);
    full_text_widget.set_margin_end(12);
    content.append(full_text_widget);
    let config_widget = config_banner.widget();
    config_widget.set_margin_top(8);
    config_widget.set_margin_start(12);
    config_widget.set_margin_end(12);
    content.append(config_widget);
    content.append(&stack);
    content.append(&view_switcher_bar);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Wandpad"))
        .default_width(restored.width)
        .default_height(restored.height)
        .content(&content)
        .build();
    window.set_size_request(MIN_WIDTH, MIN_HEIGHT);

    let shell = Shell {
        app: app.clone(),
        window,
        stack,
        status_page,
        settings_page,
        full_text_banner,
        config_banner,
        disconnect_button,
        commands,
        cancel,
        visible,
        state: Rc::new(RefCell::new(UiState {
            status: StatusViewModel::new(),
            coordinator: DialogCoordinator::new(),
            dialog_open: false,
        })),
        placement,
        closing: Rc::new(Cell::new(false)),
    };

    shell.install_signals();
    shell.install_actions(app);
    shell.render();

    if let Some(Backend { events, .. }) = backend {
        shell.start_event_pump(events);
    }

    shell.show(!args.no_focus);
    if args.self_test {
        let app = app.clone();
        glib::timeout_add_local_once(Duration::from_millis(500), move || app.quit());
    }
}

#[derive(Clone)]
struct Shell {
    app: adw::Application,
    window: adw::ApplicationWindow,
    stack: adw::ViewStack,
    status_page: StatusPage,
    settings_page: SettingsPage,
    full_text_banner: Banner,
    config_banner: Banner,
    disconnect_button: gtk::Button,
    commands: Option<StartupCommands>,
    cancel: Option<Arc<AtomicBool>>,
    visible: Arc<AtomicBool>,
    state: Rc<RefCell<UiState>>,
    placement: PlacementStore,
    closing: Rc<Cell<bool>>,
}

impl Shell {
    fn install_signals(&self) {
        {
            let shell = self.clone();
            self.window.connect_close_request(move |_| {
                shell.prepare_to_close();
                let app = shell.app.clone();
                glib::idle_add_local_once(move || app.quit());
                glib::Propagation::Proceed
            });
        }
        {
            let visible = Arc::clone(&self.visible);
            let commands = self.commands.clone();
            self.window.connect_map(move |_| {
                visible.store(true, Ordering::SeqCst);
                if let Some(commands) = &commands {
                    commands.report_visibility(true);
                }
            });
        }
        {
            let visible = Arc::clone(&self.visible);
            let commands = self.commands.clone();
            self.window.connect_unmap(move |_| {
                visible.store(false, Ordering::SeqCst);
                if let Some(commands) = &commands {
                    commands.report_visibility(false);
                }
            });
        }
        {
            let shell = self.clone();
            self.disconnect_button
                .connect_clicked(move |_| shell.disconnect());
        }
    }

    fn install_actions(&self, app: &adw::Application) {
        let about = gtk::gio::SimpleAction::new("about", None);
        let shell = self.clone();
        about.connect_activate(move |_, _| shell.request_about());
        app.add_action(&about);

        let quit = gtk::gio::SimpleAction::new("quit", None);
        let shell = self.clone();
        quit.connect_activate(move |_, _| shell.quit());
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<primary>q"]);
    }

    fn start_event_pump(&self, events: Receiver<UiEvent>) {
        let shell = self.clone();
        glib::timeout_add_local(EVENT_POLL, move || {
            loop {
                match events.try_recv() {
                    Ok(event) => shell.handle_event(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break,
                }
            }
            glib::ControlFlow::Continue
        });
    }

    fn handle_event(&self, event: UiEvent) {
        match event {
            UiEvent::Connection(status) => {
                let connected = status.is_connected();
                self.state.borrow_mut().status.apply_connection(status);
                if connected {
                    self.report_visibility();
                }
            }
            UiEvent::State(state) => {
                let projection = {
                    let mut ui = self.state.borrow_mut();
                    ui.status.apply_state(*state);
                    ui.status.state().clone()
                };
                // The Settings page receives the same complete projection; it
                // never keeps a value the core did not accept.
                self.settings_page.apply_state(projection.clone());
                self.state.borrow_mut().coordinator.apply_state(&projection);
            }
            UiEvent::WindowShow { focus } => self.show(focus),
            UiEvent::WindowNavigate(page) => {
                self.stack.set_visible_child_name(page.as_str());
            }
        }
        self.render();
        self.pump_dialogs();
    }

    fn render(&self) {
        let ui = self.state.borrow();
        let view = &ui.status;

        self.status_page.render(view);
        self.settings_page.render();

        if view.show_full_text_notice() {
            let text = view
                .text_banner_text()
                .unwrap_or_else(|| format!("Full text: {}", view.text_label()));
            self.full_text_banner
                .render(Some(&text), view.text_action_label());
        } else {
            self.full_text_banner.render(None, None);
        }

        match view.config_warning_text() {
            Some(warning) => {
                let message = format!("{}: {warning}", tr("Configuration"));
                self.config_banner.render(Some(&message), None);
            }
            None => self.config_banner.render(None, None),
        }

        let has_session = view.has_active_client() || view.session_count() > 0;
        self.disconnect_button.set_sensitive(has_session);
        let tooltip = if has_session {
            tr("Disconnect the active Session")
        } else {
            tr("There is no active Session to disconnect")
        };
        self.disconnect_button.set_tooltip_text(Some(&tooltip));
    }

    fn show(&self, focus: bool) {
        if focus {
            self.window.present();
        } else {
            self.window.set_visible(true);
        }
    }

    fn report_visibility(&self) {
        if let Some(commands) = &self.commands {
            commands.report_visibility(self.visible.load(Ordering::SeqCst));
        }
    }

    fn disconnect(&self) {
        if let Some(commands) = &self.commands {
            let _ = commands.disconnect();
        }
    }

    fn request_about(&self) {
        let queued = self.state.borrow_mut().coordinator.request_about();
        if queued {
            self.pump_dialogs();
        }
    }

    fn pump_dialogs(&self) {
        let next = {
            let mut ui = self.state.borrow_mut();
            if ui.dialog_open {
                return;
            }
            let next = ui.coordinator.queue_mut().dequeue().cloned();
            match next {
                Some(request) if request.kind == DialogKind::About => {
                    ui.dialog_open = true;
                    Some(request)
                }
                Some(request) => {
                    // Only About is part of this ticket. Clear any other queued
                    // kind so it cannot block the lane; later tickets render it.
                    ui.coordinator.queue_mut().complete(&request.key);
                    None
                }
                None => None,
            }
        };

        if let Some(request) = next
            && request.kind == DialogKind::About
        {
            self.show_about();
        }
    }

    fn show_about(&self) {
        let core_version = {
            let ui = self.state.borrow();
            ui.status.host_version().unwrap_or("unknown").to_owned()
        };
        let comments = format!(
            "Host window version {}\nHost core version: {core_version}",
            env!("CARGO_PKG_VERSION")
        );

        let dialog = gtk::AboutDialog::new();
        dialog.set_program_name(Some("Wandpad"));
        dialog.set_version(Some(env!("CARGO_PKG_VERSION")));
        dialog.set_comments(Some(&comments));
        dialog.set_license_type(gtk::License::MitX11);
        dialog.set_modal(true);
        dialog.set_transient_for(Some(&self.window));

        let shell = self.clone();
        dialog.connect_close_request(move |_| {
            {
                let mut ui = shell.state.borrow_mut();
                ui.dialog_open = false;
                ui.coordinator.queue_mut().complete(ABOUT_KEY);
            }
            let shell = shell.clone();
            glib::idle_add_local_once(move || shell.pump_dialogs());
            glib::Propagation::Proceed
        });
        dialog.present();
    }

    fn quit(&self) {
        let Some(commands) = &self.commands else {
            self.app.quit();
            return;
        };
        let Some(ticket) = commands.quit(QUIT_TIMEOUT) else {
            self.app.quit();
            return;
        };

        let done = Arc::new(AtomicBool::new(false));
        let done_for_thread = Arc::clone(&done);
        let spawned = thread::Builder::new()
            .name("wandpad-window-quit".to_owned())
            .spawn(move || {
                let _ = ticket.wait(QUIT_TIMEOUT);
                done_for_thread.store(true, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.app.quit();
            return;
        }

        // Poll the background wait from the main loop so Quit never blocks the
        // UI and still exits even when the core does not answer.
        let app = self.app.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            if done.load(Ordering::SeqCst) {
                app.quit();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn prepare_to_close(&self) {
        if self.closing.replace(true) {
            return;
        }
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(commands) = &self.commands {
            commands.report_visibility(false);
        }
        self.save_size();
    }

    fn save_size(&self) {
        let width = self.window.default_width();
        let height = self.window.default_height();
        if width > 0 && height > 0 {
            self.placement
                .save(WindowSize::restore(Some(WindowSize { width, height })));
        }
    }
}

fn add_page(
    stack: &adw::ViewStack,
    child: &impl IsA<gtk::Widget>,
    page: WindowPage,
    title: &str,
    icon_name: &str,
) {
    let added = stack.add_titled(child, Some(page.as_str()), title);
    added.set_icon_name(Some(icon_name));
}

fn placeholder_page(title: &str, description: &str, icon_name: &str) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_title(title);
    page.set_description(Some(description));
    page.set_icon_name(Some(icon_name));
    page.set_vexpand(true);
    page
}
