//! The Adwaita shell: window, header bar, view stack, banners and wiring.
//!
//! The shell is the only place that touches widgets. It owns no Host state:
//! every value comes from the GTK-free view models and every action is forwarded
//! to the background connection or a local GTK control.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use wandpad_window_core::bridge::{CommandResult, CommandTicket};
use wandpad_window_core::cli::WindowArgs;
use wandpad_window_core::dialog::{ABOUT_KEY, DialogCoordinator, DialogPayload};
use wandpad_window_core::placement::{MIN_HEIGHT, MIN_WIDTH, PlacementStore, WindowSize};
use wandpad_window_core::protocol::{
    PairingView, PendingPairingView, TakeoverPendingView, WindowPage,
};
use wandpad_window_core::startup::StartupCommands;
use wandpad_window_core::viewmodels::clients::ClientsViewModel;
use wandpad_window_core::viewmodels::pairing::{
    PairingCommands, PairingViewModel, system_now_unix_ms,
};
use wandpad_window_core::viewmodels::status::StatusViewModel;
use wandpad_window_core::viewmodels::takeover::{TakeoverAction, TakeoverViewModel};
use wandpad_window_core::visibility::window_visible;

use crate::backend::{self, Backend, UiEvent};
use crate::banner::{self, Banner};
use crate::clients_page::ClientsPage;
use crate::dialogs::{self, PairingConsentDecision};
use crate::i18n::tr;
use crate::pair_page::PairPage;
use crate::settings_page::SettingsPage;
use crate::status_page::StatusPage;

/// The application id shared with the desktop entry and the X11 WM class.
pub const APPLICATION_ID: &str = "dev.wandpad.Host";
/// The hicolor icon name installed by both packages and named by the desktop entry.
pub const ICON_NAME: &str = "wandpad";

/// How often the main loop drains the background thread's event receiver.
const EVENT_POLL: Duration = Duration::from_millis(50);

/// How long Quit waits for the core's reply before the window closes anyway.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

struct UiState {
    status: StatusViewModel,
    pairing: PairingViewModel,
    takeover: TakeoverViewModel,
    clients: ClientsViewModel,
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

    // Pairing actions never block the main loop: each command returns a
    // ticket that the periodic pump polls for its reply.
    let pairing_tickets: Rc<RefCell<Vec<CommandTicket>>> = Rc::new(RefCell::new(Vec::new()));
    let pair_page = {
        let start_commands = commands.clone();
        let cancel_commands = commands.clone();
        let start_tickets = Rc::clone(&pairing_tickets);
        let cancel_tickets = Rc::clone(&pairing_tickets);
        PairPage::new(
            move || {
                if let Some(commands) = &start_commands
                    && let Some(ticket) = commands.start_pairing()
                {
                    start_tickets.borrow_mut().push(ticket);
                }
            },
            move || {
                if let Some(commands) = &cancel_commands
                    && let Some(ticket) = commands.cancel_pairing()
                {
                    cancel_tickets.borrow_mut().push(ticket);
                }
            },
        )
    };
    let mut pairing_view = PairingViewModel::new();
    if let Some(commands) = &commands {
        pairing_view.set_commands(Arc::new(commands.clone()) as Arc<dyn PairingCommands>);
    }

    // The Clients page asks the shell to queue a revoke confirmation; the shell
    // does not exist until the window is built, so the page receives a slot
    // that is filled immediately afterwards.
    let self_slot: Rc<RefCell<Option<Shell>>> = Rc::new(RefCell::new(None));
    let clients_page = {
        let slot = Rc::clone(&self_slot);
        ClientsPage::new(move |id| {
            if let Some(shell) = slot.borrow().as_ref() {
                shell.request_revoke(&id);
            }
        })
    };

    let text_commands = commands.clone();
    let full_text_banner = banner::full_text_banner(Box::new(move || {
        if let Some(commands) = &text_commands {
            let _ = commands.text_open();
        }
    }));
    let config_banner = banner::config_banner();
    let takeover_banner = Banner::new("dialog-error-symbolic", None);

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
        &pair_page.root,
        WindowPage::Pair,
        &tr("Pair"),
        "list-add-symbolic",
    );
    add_page(
        &stack,
        &clients_page.root,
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
    for banner in [&full_text_banner, &config_banner, &takeover_banner] {
        banner.set_outer_margins(12, 16, 16);
        content.append(banner.widget());
    }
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
        pair_page,
        clients_page,
        full_text_banner,
        config_banner,
        takeover_banner,
        disconnect_button,
        commands,
        cancel,
        visible,
        mapped: Rc::new(Cell::new(false)),
        state_watched: Rc::new(Cell::new(false)),
        pairing_tickets,
        countdown: Rc::new(RefCell::new(None)),
        pairing_dialog: Rc::new(RefCell::new(None)),
        open_dialog: Rc::new(RefCell::new(None)),
        self_slot: Rc::clone(&self_slot),
        state: Rc::new(RefCell::new(UiState {
            status: StatusViewModel::new(),
            pairing: pairing_view,
            takeover: TakeoverViewModel::new(),
            clients: ClientsViewModel::new(),
            coordinator: DialogCoordinator::new(),
            dialog_open: false,
        })),
        placement,
        closing: Rc::new(Cell::new(false)),
    };
    *self_slot.borrow_mut() = Some(shell.clone());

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

/// One open pairing dialog plus its "request vanished" guard.
type OpenPairingDialog = (gtk::MessageDialog, Rc<Cell<bool>>);

#[derive(Clone)]
struct Shell {
    app: adw::Application,
    window: adw::ApplicationWindow,
    stack: adw::ViewStack,
    status_page: StatusPage,
    settings_page: SettingsPage,
    pair_page: PairPage,
    clients_page: ClientsPage,
    full_text_banner: Banner,
    config_banner: Banner,
    takeover_banner: Banner,
    disconnect_button: gtk::Button,
    commands: Option<StartupCommands>,
    cancel: Option<Arc<AtomicBool>>,
    visible: Arc<AtomicBool>,
    mapped: Rc<Cell<bool>>,
    state_watched: Rc<Cell<bool>>,
    pairing_tickets: Rc<RefCell<Vec<CommandTicket>>>,
    countdown: Rc<RefCell<Option<glib::SourceId>>>,
    pairing_dialog: Rc<RefCell<Option<OpenPairingDialog>>>,
    open_dialog: Rc<RefCell<Option<gtk::Window>>>,
    self_slot: Rc<RefCell<Option<Shell>>>,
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
            let shell = self.clone();
            self.window.connect_map(move |_| {
                shell.mapped.set(true);
                shell.watch_toplevel_state();
                shell.update_visibility();
            });
        }
        {
            let shell = self.clone();
            self.window.connect_unmap(move |_| {
                shell.mapped.set(false);
                shell.update_visibility();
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
            shell.poll_pairing_commands();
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
                if status.offers_close() {
                    // The core is gone for good. Nothing from its last feed is
                    // still true: clear the pages and the dialog lane before
                    // showing the unavailable card.
                    self.clear_projection();
                    self.reconcile_pairing_dialog();
                    self.sync_open_dialog();
                }
                self.state.borrow_mut().status.apply_connection(status);
                if connected {
                    self.report_visibility();
                }
            }
            UiEvent::State(state) => {
                let projection = {
                    let mut ui = self.state.borrow_mut();
                    ui.status.apply_state(*state);
                    let projection = ui.status.state().clone();
                    ui.pairing.apply_state(&projection);
                    ui.takeover.apply_state(&projection);
                    ui.clients.apply_state(&projection);
                    ui.coordinator.apply_state(&projection);
                    projection
                };
                // The Settings page receives the same complete projection; it
                // never keeps a value the core did not accept.
                self.settings_page.apply_state(projection);
                // A request can expire or be decided elsewhere while its
                // dialog is open; close it rather than leave stale consent on
                // screen. The close never sends a decision for a request the
                // lane no longer has.
                self.reconcile_pairing_dialog();
                self.sync_open_dialog();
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
        self.pair_page.render(&ui.pairing);
        self.clients_page.render(&ui.clients);

        if view.show_full_text_notice() {
            let text = view
                .text_banner_text()
                .unwrap_or_else(|| format!("Full text: {}", view.text_label()));
            self.full_text_banner
                .render(Some(&text), view.text_action_label());
        } else {
            self.full_text_banner.render(None, None);
        }

        match ui.takeover.failure_text() {
            Some(text) => self.takeover_banner.render(Some(&text), None),
            None => self.takeover_banner.render(None, None),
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
        drop(ui);
        self.sync_countdown();
    }

    /// Drop every projection that belonged to a core that has stopped.
    fn clear_projection(&self) {
        {
            let mut ui = self.state.borrow_mut();
            ui.status.reset();
            ui.pairing.reset();
            ui.takeover.reset();
            ui.clients.reset();
            ui.coordinator.reset();
        }
        self.settings_page.clear();
    }

    fn show(&self, focus: bool) {
        if focus {
            self.window.present();
        } else {
            // The core's takeover prompt wants a raise without activation.
            // `unminimize` restores a minimized window and `set_visible` maps a
            // hidden one; neither activates it. On Wayland a client cannot
            // raise or focus itself anyway: the compositor makes the final
            // call. This is intentionally best effort.
            self.window.unminimize();
            self.window.set_visible(true);
        }
    }

    fn report_visibility(&self) {
        if let Some(commands) = &self.commands {
            commands.report_visibility(self.visible.load(Ordering::SeqCst));
        }
    }

    /// Attach one `notify::state` listener to the surface, once it exists.
    fn watch_toplevel_state(&self) {
        if self.state_watched.replace(true) {
            return;
        }
        let Some(toplevel) = self.toplevel() else {
            self.state_watched.set(false);
            return;
        };
        let shell = self.clone();
        toplevel.connect_state_notify(move |_| shell.update_visibility());
    }

    fn toplevel(&self) -> Option<gtk::gdk::Toplevel> {
        self.window
            .surface()
            .and_then(|surface| surface.dynamic_cast::<gtk::gdk::Toplevel>().ok())
    }

    /// The truth table is `mapped && !minimized`; Wayland may not expose
    /// `MINIMIZED`, in which case the mapped report is the honest best effort.
    fn update_visibility(&self) {
        let minimized = self.toplevel().is_some_and(|toplevel| {
            toplevel
                .state()
                .contains(gtk::gdk::ToplevelState::MINIMIZED)
        });
        let visible = window_visible(self.mapped.get(), minimized);
        if self.visible.swap(visible, Ordering::SeqCst) != visible
            && let Some(commands) = &self.commands
        {
            commands.report_visibility(visible);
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

    fn request_revoke(&self, id: &str) {
        let queued = {
            let mut ui = self.state.borrow_mut();
            let Some(pairing) = ui
                .clients
                .pairings()
                .iter()
                .find(|pairing| pairing.id == id)
                .cloned()
            else {
                return;
            };
            if !ui.clients.request_revoke(id) {
                return;
            }
            ui.coordinator.request_revoke(pairing)
        };
        if queued {
            self.pump_dialogs();
        }
    }

    /// Drain the one dialog lane. Every consent and confirmation kind shares it,
    /// so a second request waits instead of stacking on the current dialog.
    fn pump_dialogs(&self) {
        let next = {
            let mut ui = self.state.borrow_mut();
            if ui.dialog_open {
                return;
            }
            let next = ui.coordinator.queue_mut().dequeue().cloned();
            if next.is_some() {
                ui.dialog_open = true;
            }
            next
        };
        let Some(request) = next else {
            return;
        };

        match &request.payload {
            DialogPayload::About => self.show_about(),
            DialogPayload::Pairing(pending) => {
                self.show_pairing_consent(&request.key, pending);
            }
            DialogPayload::Takeover(pending) => {
                self.show_takeover(&request.key, pending);
            }
            DialogPayload::Revoke(pairing) => {
                self.show_revoke(&request.key, pairing);
            }
        }
    }

    fn show_pairing_consent(&self, key: &str, pending: &PendingPairingView) {
        let id = pending.id.clone();
        let key = key.to_owned();
        // A request that disappears from core state closes without sending a
        // decision: the core already answered it.
        let dismissed = Rc::new(Cell::new(false));

        let shell = self.clone();
        let dismissed_for_decision = Rc::clone(&dismissed);
        let dialog = dialogs::present_pairing_consent(&self.window, pending, move |decision| {
            if dismissed_for_decision.get() {
                return;
            }
            shell.finish_pairing_consent(&key, &id, decision);
        });
        *self.pairing_dialog.borrow_mut() = Some((dialog.clone(), dismissed));
        dialog.present();
    }

    fn finish_pairing_consent(&self, key: &str, id: &str, decision: PairingConsentDecision) {
        let ticket = {
            let mut ui = self.state.borrow_mut();
            ui.dialog_open = false;
            ui.coordinator.queue_mut().complete(key);
            match decision {
                PairingConsentDecision::Allow => ui.pairing.approve(id),
                PairingConsentDecision::Deny { reason } => ui.pairing.deny(id, Some(&reason)),
            }
        };
        if let Some(ticket) = ticket {
            self.pairing_tickets.borrow_mut().push(ticket);
        }
        self.release_pairing_dialog();
        self.render();

        // Opening the next queued dialog from inside this dialog's signal
        // handler would stack emissions; wait for the main loop.
        let shell = self.clone();
        glib::idle_add_local_once(move || shell.pump_dialogs());
    }

    /// Close a consent dialog whose request vanished from core state without
    /// sending Allow or Deny for an id the core no longer knows.
    fn reconcile_pairing_dialog(&self) {
        let stale = {
            let ui = self.state.borrow();
            ui.dialog_open && ui.coordinator.queue().current().is_none()
        };
        if !stale {
            return;
        }
        // No pairing dialog handle means the open dialog belongs to another
        // kind (takeover or revoke); `sync_open_dialog` owns that one. Clearing
        // the shared lane here would make it skip its own close and let the
        // next dialog stack over a live one.
        let stored = self.pairing_dialog.borrow_mut().take();
        let Some((dialog, dismissed)) = stored else {
            return;
        };
        dismissed.set(true);
        // The close-request guard answers with Deny, but the shell's
        // `dismissed` flag drops that decision instead of sending it to a
        // request the Host core already cleared. The response then closes the
        // dialog.
        dialog.close();
        {
            let mut ui = self.state.borrow_mut();
            ui.dialog_open = false;
        }
        self.render();
        let shell = self.clone();
        glib::idle_add_local_once(move || shell.pump_dialogs());
    }

    fn release_pairing_dialog(&self) {
        let stored = self.pairing_dialog.borrow_mut().take();
        if let Some((dialog, _)) = stored {
            // Drop after the response emission has fully returned.
            glib::idle_add_local_once(move || drop(dialog));
        }
    }

    /// Start or stop the countdown source as the offer appears and disappears.
    fn sync_countdown(&self) {
        let live = {
            let ui = self.state.borrow();
            ui.pairing.has_live_offer()
        };
        if !live {
            if let Some(source) = self.countdown.borrow_mut().take() {
                source.remove();
            }
            return;
        }
        if self.countdown.borrow().is_some() {
            return;
        }

        let shell = self.clone();
        let source = glib::timeout_add_local(Duration::from_millis(250), move || {
            if shell.countdown_tick() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        *self.countdown.borrow_mut() = Some(source);
    }

    /// Recompute the countdown from the system clock, never from a local tick.
    fn countdown_tick(&self) -> bool {
        let now = system_now_unix_ms();
        let live = {
            let mut ui = self.state.borrow_mut();
            ui.pairing.tick(now);
            ui.pairing.has_live_offer()
        };
        if live {
            let ui = self.state.borrow();
            self.pair_page.render_countdown(&ui.pairing);
            return true;
        }

        // The core's absolute expiry passed: show the empty state immediately
        // instead of waiting for the clearing delta.
        self.countdown.borrow_mut().take();
        self.render();
        false
    }

    /// Poll pairing command tickets so the main loop never blocks on a reply.
    fn poll_pairing_commands(&self) {
        let results: Vec<CommandResult> = {
            let mut tickets = self.pairing_tickets.borrow_mut();
            let mut finished = Vec::new();
            tickets.retain(|ticket| match ticket.try_result() {
                Some(result) => {
                    finished.push(result);
                    false
                }
                None => true,
            });
            finished
        };
        if results.is_empty() {
            return;
        }

        let changed = {
            let mut ui = self.state.borrow_mut();
            let mut changed = false;
            for result in &results {
                changed = ui.pairing.apply_command_result(result) || changed;
            }
            changed
        };
        if changed {
            self.render();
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
        // Embed the packaged icon so the About logo also appears when running
        // the binary from a checkout, where the hicolor theme has no `wandpad`.
        let logo = glib::Bytes::from_static(include_bytes!(
            "../../../../../packaging/linux/wandpad-256.png"
        ));
        match gtk::gdk::Texture::from_bytes(&logo) {
            Ok(logo) => dialog.set_logo(Some(&logo)),
            Err(_) => dialog.set_logo_icon_name(Some(ICON_NAME)),
        }
        dialog.set_modal(true);
        dialog.set_transient_for(Some(&self.window));

        let shell = self.clone();
        dialog.connect_close_request(move |_| {
            {
                let mut ui = shell.state.borrow_mut();
                ui.dialog_open = false;
                ui.coordinator.queue_mut().complete(ABOUT_KEY);
            }
            shell.open_dialog.borrow_mut().take();
            let shell = shell.clone();
            glib::idle_add_local_once(move || shell.pump_dialogs());
            glib::Propagation::Proceed
        });
        *self.open_dialog.borrow_mut() = Some(dialog.clone().upcast());
        dialog.present();
    }

    fn show_takeover(&self, key: &str, pending: &TakeoverPendingView) {
        let key = key.to_owned();
        let shell = self.clone();
        let dialog = dialogs::takeover(&self.window, pending, move |allow| {
            shell.finish_takeover(&key, allow);
        });
        *self.open_dialog.borrow_mut() = Some(dialog.upcast());
    }

    fn show_revoke(&self, key: &str, pairing: &PairingView) {
        let key = key.to_owned();
        let id = pairing.id.clone();
        let shell = self.clone();
        let dialog = dialogs::revoke(&self.window, pairing, move |remove| {
            shell.finish_revoke(&key, &id, remove);
        });
        *self.open_dialog.borrow_mut() = Some(dialog.upcast());
    }

    fn finish_takeover(&self, key: &str, allow: bool) {
        let action = {
            let mut ui = self.state.borrow_mut();
            let still_current = ui
                .coordinator
                .queue()
                .current()
                .map(|request| request.key.as_str())
                == Some(key);
            if still_current {
                ui.coordinator.queue_mut().complete(key);
            }
            ui.dialog_open = false;
            if still_current {
                if allow {
                    ui.takeover.allow()
                } else {
                    ui.takeover.deny(None)
                }
            } else {
                None
            }
        };
        self.open_dialog.borrow_mut().take();
        if let Some(action) = action {
            self.send_takeover_action(action);
        }
        self.pump_dialogs_from_idle();
    }

    fn finish_revoke(&self, key: &str, id: &str, remove: bool) {
        let action = {
            let mut ui = self.state.borrow_mut();
            let still_current = ui
                .coordinator
                .queue()
                .current()
                .map(|request| request.key.as_str())
                == Some(key);
            if still_current {
                ui.coordinator.queue_mut().complete(key);
            }
            ui.dialog_open = false;
            if !still_current {
                None
            } else if remove {
                if ui.clients.request_revoke(id) {
                    ui.clients.confirm_revoke()
                } else {
                    ui.clients.cancel_revoke();
                    None
                }
            } else {
                ui.clients.cancel_revoke();
                None
            }
        };
        self.open_dialog.borrow_mut().take();
        if let Some(id) = action {
            self.send_revoke(id);
        }
        self.pump_dialogs_from_idle();
    }

    fn send_takeover_action(&self, action: TakeoverAction) {
        if let Some(commands) = &self.commands {
            let ticket = match &action {
                TakeoverAction::Allow { id } => commands.allow_takeover(id),
                TakeoverAction::Deny { id, reason } => {
                    commands.deny_takeover_with(id, reason.as_deref())
                }
            };
            match ticket {
                Some(ticket) => self.track_takeover_result(ticket),
                None => self
                    .state
                    .borrow_mut()
                    .takeover
                    .record_result(CommandResult::NotAvailable),
            }
        } else {
            self.state
                .borrow_mut()
                .takeover
                .record_result(CommandResult::NotAvailable);
        }
        self.render();
    }

    fn send_revoke(&self, id: String) {
        if let Some(commands) = &self.commands {
            match commands.revoke_pairing(&id) {
                Some(ticket) => self.track_revoke_result(ticket),
                None => self
                    .state
                    .borrow_mut()
                    .clients
                    .record_result(CommandResult::NotAvailable),
            }
        } else {
            self.state
                .borrow_mut()
                .clients
                .record_result(CommandResult::NotAvailable);
        }
        self.render();
    }

    fn track_takeover_result(&self, ticket: CommandTicket) {
        let shell = self.clone();
        glib::timeout_add_local(EVENT_POLL, move || {
            if let Some(result) = ticket.try_result() {
                shell.state.borrow_mut().takeover.record_result(result);
                shell.render();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn track_revoke_result(&self, ticket: CommandTicket) {
        let shell = self.clone();
        glib::timeout_add_local(EVENT_POLL, move || {
            if let Some(result) = ticket.try_result() {
                shell.state.borrow_mut().clients.record_result(result);
                shell.render();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn pump_dialogs_from_idle(&self) {
        let shell = self.clone();
        glib::idle_add_local_once(move || shell.pump_dialogs());
    }

    /// Close a takeover, revoke or About dialog whose request disappeared from
    /// core state. The pairing dialog has its own guard in
    /// [`Shell::reconcile_pairing_dialog`].
    fn sync_open_dialog(&self) {
        let stale = {
            let ui = self.state.borrow();
            ui.dialog_open && ui.coordinator.queue().current().is_none()
        };
        if !stale {
            return;
        }
        let Some(dialog) = self.open_dialog.borrow_mut().take() else {
            return;
        };
        self.state.borrow_mut().dialog_open = false;
        // The response handler sees that the request is no longer current and
        // sends nothing; the core already answered it.
        dialog.close();
    }

    fn quit(&self) {
        // Quit is a close too: remember the resized window and tell the core
        // this window is no longer visible before the process exits.
        self.prepare_to_close();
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
        // Break the page callback's strong reference to this shell so the
        // window's widgets can be dropped when the process exits.
        self.self_slot.borrow_mut().take();
    }

    fn save_size(&self) {
        // The construction defaults are not the user's size: read the current
        // logical allocation instead. `PlacementStore::save` clamps it.
        let width = self.window.width();
        let height = self.window.height();
        if width > 0 && height > 0 {
            self.placement.save(WindowSize { width, height });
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
