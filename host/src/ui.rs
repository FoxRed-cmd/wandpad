//! The native Host window: status, Pair (QR + code + Allow/Deny), Clients,
//! Settings, About.
//!
//! The window is deliberately a shell around the real Host modules. This
//! module owns the surface and the close-hides / Quit-stops behaviour from
//! `docs/spec.md` §3 and §8. The QR is painted directly as egui rectangles, so
//! there is no local web surface and no image file to leak.
//!
//! Rendering is not unit-tested (egui is immediate mode); the pure window
//! model, the shared show/quit state machine and the bundled font's Cyrillic
//! coverage are. Actually making the native window visible needs a desktop, so
//! the state-machine tests assert the request/consume contract instead.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::arbiter::Arbiter;
use crate::autostart;
use crate::config::Config;
use crate::input::Capabilities;
use crate::net::DisconnectHandle;
use crate::pairing::{self, PairingManager};
use crate::single_instance::Control;
use crate::status::{StatusHandle, session_summary};
use crate::text::{TextController, TextState};

/// Larger than the window needs, but Cyrillic-capable and OFL licensed.
const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
const FONT_NAME: &str = "liberation-sans";

const HOST_LAYOUTS: [&str; 7] = ["us", "uk", "de", "fr", "es", "ru", "se"];

/// The label of the Host window's one full-text action.
fn action_label(can_restore: bool) -> &'static str {
    if can_restore {
        "Restore full text…"
    } else {
        "Grant full text…"
    }
}
/// The explanation shown next to the explicit Grant/Restore action.
const GRANT_EXPLANATION: &str = "Wandpad can type any Unicode text — mixed Russian and \
English, accents, emoji — into the application that has focus. GNOME and KDE on \
Wayland require a one-time desktop grant for this. Nothing is requested until you \
click the button; the system dialog appears only then. The grant is stored and \
offered for a one-click restore the next time Wandpad starts, so booting the Host \
never opens a dialog.";

/// Why the wlroots clipboard route cannot type full text right now.
const CLIPBOARD_EXPLANATION: &str = "This wlroots compositor (Sway, Hyprland, …) types \
arbitrary Unicode through the clipboard and Ctrl+V; it needs no GNOME/KDE portal grant. \
The data-control clipboard is unavailable right now, so only layout-mapped keycodes are \
typed. The Host re-probes data-control in the background and returns to full text when \
it works again.";

/// Whether the window counts as visible to the notifier.
///
/// A minimised window is not visible: the user cannot see the banner or a
/// Session change, so it needs a notification just like a hidden window.
fn shown_and_unminimized(model_visible: bool, minimized: Option<bool>) -> bool {
    model_visible && !minimized.unwrap_or(false)
}

/// Whether full text is limited by the wlroots clipboard rather than a portal
/// grant.
///
/// The policy's clipboard notices name the desktop, so a lost clipboard and a
/// compositor without data-control both land here instead of pretending the
/// user could grant portal access.
fn clipboard_limited(state: TextState, notice: Option<&str>) -> bool {
    state == TextState::Clipboard || notice.is_some_and(|notice| notice.contains("wlroots"))
}

/// The pure part of the window: visible vs. quit.
///
/// Closing the window hides it; only Quit asks the process to stop. Keeping
/// this out of the egui code lets the behaviour be tested headlessly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellModel {
    visible: bool,
    quit_requested: bool,
}

impl ShellModel {
    /// A shell that starts visible unless `start_minimized` was saved.
    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            quit_requested: false,
        }
    }

    /// Whether the window should be shown.
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Whether the user asked to stop the Host.
    pub fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    /// The window's close button hides the Host; it does not stop it.
    pub fn hide(&mut self) {
        self.visible = false;
    }

    /// A second launch (or a tray item later) brings the window back.
    pub fn show(&mut self) {
        self.visible = true;
    }

    /// The explicit Quit action stops the process.
    pub fn quit(&mut self) {
        self.quit_requested = true;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Status,
    Pair,
    Clients,
    Settings,
}

/// Everything the window needs from `main`, before egui exists.
pub struct Startup {
    pub config: Config,
    pub config_path: PathBuf,
    pub config_warning: Option<String>,
    pub status: StatusHandle,
    pub disconnects: DisconnectHandle,
    pub control: Arc<Control>,
    /// Pairing offers, persisted Pairings and the live request.
    pub pairing: Arc<PairingManager>,
    /// The one-Session policy and pending takeover requests.
    pub arbiter: Arc<Arbiter>,
    /// What the chosen input backend can inject; the default grant.
    pub capabilities: Capabilities,
    /// The `--port` value for this run, if it differs from the saved config.
    pub port_override: Option<u16>,
    /// The full-text grant worker and its live state.
    pub text: TextController,
    /// Whether this launch starts with the window visible.
    pub start_visible: bool,
}

/// Open the Host window and run until it is explicitly quit.
pub fn run(startup: Startup) -> eframe::Result<()> {
    let visible = startup.start_visible;
    let control = Arc::clone(&startup.control);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Wandpad")
            .with_inner_size([820.0, 560.0])
            .with_min_inner_size([640.0, 420.0])
            .with_visible(visible),
        run_and_return: true,
        ..Default::default()
    };

    eframe::run_native(
        "Wandpad",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            // The IPC thread wakes this context so a hidden window still gets
            // a `logic` pass and can make itself visible again.
            let ctx = cc.egui_ctx.clone();
            control.attach_waker(move || ctx.request_repaint());
            Ok(Box::new(UiShell::new(startup, visible)))
        }),
    )
}

/// Persist only once an edit has settled, never on every frame of a drag.
fn should_persist(changed: bool, settled: bool) -> bool {
    changed && settled
}

/// The executable an autostart entry points at: this running Host, or the
/// stable AppImage artifact when `$APPIMAGE` is set.
fn autostart_executable() -> PathBuf {
    autostart::executable()
}

/// The one full-text action button, shared by the banner and Settings.
///
/// It never opens the portal by itself: the click is the user's consent, and
/// the worker restores a stored token before it would ask for a new grant.
fn full_text_action(ui: &mut egui::Ui, enabled: bool, can_restore: bool) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(action_label(can_restore)))
        .on_hover_text(GRANT_EXPLANATION)
}

/// Give egui a font with full Cyrillic coverage.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        FONT_NAME.to_owned(),
        Arc::new(egui::FontData::from_static(FONT_BYTES)),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, FONT_NAME.to_owned());
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .push(FONT_NAME.to_owned());
    ctx.set_fonts(fonts);
}

/// Paint a QR code as black/white modules; no image file or web surface.
fn draw_qr(ui: &mut egui::Ui, data: &str) -> bool {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            "The pairing URL is too long for a QR code.",
        );
        return false;
    };
    let colors = code.to_colors();
    let width = code.width();
    let side = (ui.available_width() - 8.0).clamp(160.0, 300.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);

    // The QR specification asks for a four-module quiet zone.
    let quiet = 4usize;
    let total = (width + quiet * 2) as f32;
    let unit = side / total;
    for (index, color) in colors.iter().enumerate() {
        if *color != qrcode::Color::Dark {
            continue;
        }
        let row = index / width;
        let column = index % width;
        let min =
            rect.min + egui::vec2((column + quiet) as f32 * unit, (row + quiet) as f32 * unit);
        painter.rect_filled(
            egui::Rect::from_min_size(min, egui::vec2(unit, unit)),
            0.0,
            egui::Color32::BLACK,
        );
    }
    true
}

struct UiShell {
    config: Config,
    /// The last settings successfully written, used to detect real changes.
    persisted_config: Config,
    config_path: PathBuf,
    config_warning: Option<String>,
    status: StatusHandle,
    disconnects: DisconnectHandle,
    control: Arc<Control>,
    model: ShellModel,
    page: Page,
    about_open: bool,
    focus_pending: bool,
    settings_error: Option<String>,
    autostart_error: Option<String>,
    pairing_error: Option<String>,
    takeover_error: Option<String>,
    pairing: Arc<PairingManager>,
    /// The one-Session policy and pending takeover requests.
    arbiter: Arc<Arbiter>,
    /// The desired value and the worker applying it, while autostart changes.
    autostart_pending: Option<(bool, std::sync::mpsc::Receiver<Result<(), String>>)>,
    capabilities: Capabilities,
    port_override: Option<u16>,
    text: TextController,
}

impl UiShell {
    fn new(startup: Startup, visible: bool) -> Self {
        Self {
            persisted_config: startup.config.clone(),
            config: startup.config,
            config_path: startup.config_path,
            config_warning: startup.config_warning,
            status: startup.status,
            disconnects: startup.disconnects,
            control: startup.control,
            model: ShellModel::new(visible),
            page: Page::Status,
            about_open: false,
            focus_pending: false,
            settings_error: None,
            autostart_error: None,
            pairing_error: None,
            takeover_error: None,
            pairing: startup.pairing,
            autostart_pending: None,
            arbiter: startup.arbiter,
            capabilities: startup.capabilities,
            port_override: startup.port_override,
            text: startup.text,
        }
    }

    fn settings_dirty(&self) -> bool {
        self.config != self.persisted_config
    }

    fn persist_settings(&mut self) {
        match self.config.save_to(&self.config_path) {
            Ok(()) => {
                self.persisted_config = self.config.clone();
                self.settings_error = None;
            }
            Err(error) => self.settings_error = Some(error.to_string()),
        }
    }

    /// Persist pending edits before the window hides or the process quits.
    fn flush_settings(&mut self) {
        if self.settings_dirty() {
            self.persist_settings();
        }
    }

    fn show(&self, ctx: &egui::Context) {
        // A minimized window is not "visible" for notification purposes until
        // the restore command has taken effect and the next pass confirms it.
        let minimized = ctx.input(|input| input.viewport().minimized.unwrap_or(false));
        self.status.set_window_visible(!minimized);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.request_repaint();
    }

    /// Mirror "shown and not minimized" into the shared status on every pass.
    fn sync_window_visible(&self, ctx: &egui::Context) {
        let minimized = ctx.input(|input| input.viewport().minimized);
        self.status
            .set_window_visible(shown_and_unminimized(self.model.visible(), minimized));
    }

    fn handle_control(&mut self) -> bool {
        let mut changed = false;
        if self.control.take_quit_request() {
            self.model.quit();
            changed = true;
        }
        if self.control.take_pair_request() {
            self.page = Page::Pair;
            self.model.show();
            changed = true;
        }
        if self.control.take_show_request() {
            self.model.show();
            eprintln!("wandpad: showing the window after a second launch");
            changed = true;
        }
        changed
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Wandpad");
            ui.separator();
            ui.selectable_value(&mut self.page, Page::Status, "Status");
            ui.selectable_value(&mut self.page, Page::Pair, "Pair");
            ui.selectable_value(&mut self.page, Page::Clients, "Clients");
            ui.selectable_value(&mut self.page, Page::Settings, "Settings");
        });
        if let Some(warning) = &self.config_warning {
            ui.colored_label(
                egui::Color32::YELLOW,
                format!("Config problem: {warning}. Using defaults where needed."),
            );
        }
        if let Some(error) = &self.settings_error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                format!("Could not save settings: {error}"),
            );
        }
        self.text_banner(ui);
        self.takeover_banner(ui);
        ui.separator();
    }

    /// A takeover is a security decision; it is visible on every page, not
    /// only while the user happens to be looking at Clients.
    fn takeover_banner(&mut self, ui: &mut egui::Ui) {
        let Some(request) = self.arbiter.pending() else {
            return;
        };
        ui.group(|ui| {
            ui.colored_label(
                egui::Color32::YELLOW,
                format!(
                    "{} wants to take over from {}",
                    request.client_name, request.active_client
                ),
            );
            ui.horizontal(|ui| {
                if ui.button("Allow takeover").clicked() {
                    match self.arbiter.allow(&request.id) {
                        Ok(_) => self.takeover_error = None,
                        Err(error) => self.takeover_error = Some(error),
                    }
                }
                if ui.button("Deny").clicked() {
                    self.arbiter
                        .deny(&request.id, "the Host denied the takeover request");
                    self.takeover_error = None;
                }
                ui.label(format!("Request from {}", request.remote));
            });
        });
        if let Some(error) = &self.takeover_error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
    }

    /// A banner, not a surprise dialog: full text is limited and the user can
    /// restore or grant from here when that would help.
    fn text_banner(&mut self, ui: &mut egui::Ui) {
        let status = self.status.snapshot();
        if status.text_full {
            return;
        }
        let notice = status.text_notice.clone().unwrap_or_else(|| {
            "full text is limited; only layout-mapped keycodes can be typed".to_owned()
        });
        let can_restore = self.text.snapshot().can_restore;
        let text = self.text.clone();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(egui::Color32::YELLOW, format!("Full text: {notice}."));
            if status.text_state.offers_regrant()
                && full_text_action(ui, true, can_restore).clicked()
            {
                text.request_open();
            }
        });
    }

    fn status_page(&mut self, ui: &mut egui::Ui) {
        let status = self.status.snapshot();
        ui.heading("Status");
        ui.add_space(4.0);
        egui::Grid::new("status-grid")
            .num_columns(2)
            .spacing([18.0, 8.0])
            .show(ui, |ui| {
                ui.label("Port");
                ui.monospace(status.port.to_string());
                ui.end_row();

                ui.label("WebSocket listener");
                if status.listening {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, "running (TLS 1.3)");
                } else {
                    ui.colored_label(egui::Color32::LIGHT_RED, "not running");
                }
                ui.end_row();

                ui.label("Host identity");
                match &status.identity_fingerprint {
                    Some(fingerprint) => {
                        let response = ui.add(
                            egui::Label::new(
                                egui::RichText::new(fingerprint.to_string()).monospace(),
                            )
                            .selectable(true),
                        );
                        response.on_hover_text(
                            "SHA-256 fingerprint of the Host certificate's public key. \
                             Enter it in the Client to pin this Host.",
                        );
                    }
                    None => {
                        ui.label("unavailable");
                    }
                }
                ui.end_row();

                ui.label("Session");
                if status.active_sessions == 0 {
                    ui.label(format!("idle ({})", session_summary(0)));
                } else if let Some(active) = self.arbiter.active() {
                    ui.label(format!(
                        "{} ({})",
                        active.client_name,
                        session_summary(status.active_sessions)
                    ));
                } else {
                    ui.label(session_summary(status.active_sessions));
                }
                ui.end_row();

                ui.label("Full text");
                ui.label(status.text_state.label());
                ui.end_row();
            });
    }

    fn pair_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Pair");
        ui.add_space(4.0);
        let now = Instant::now();

        if let Some(pending) = self.pairing.pending() {
            ui.group(|ui| {
                ui.strong(format!("{} wants to pair", pending.client_name));
                ui.label(format!("Request from {}", pending.remote));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Allow").clicked() {
                        let capabilities = pairing::from_input_capabilities(self.capabilities);
                        match self.pairing.approve(&pending.id, capabilities, now) {
                            Ok(_) => self.pairing_error = None,
                            Err(error) => self.pairing_error = Some(error.to_string()),
                        }
                    }
                    if ui.button("Deny").clicked() {
                        self.pairing
                            .deny(&pending.id, "the Host denied the pairing request");
                        self.pairing_error = None;
                    }
                });
                ui.label(
                    "Only allow a phone you are holding. Approval stores this Client's secret.",
                );
            });
            if let Some(error) = &self.pairing_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_space(8.0);
            ui.label("An offer expires after 120 seconds.");
            return;
        }

        if let Some(offer) = self.pairing.current_pairing(now) {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    draw_qr(ui, &offer.uri);
                });
                ui.vertical(|ui| {
                    ui.label("Scan this code with the Wandpad Client.");
                    ui.add_space(8.0);
                    ui.label("Or enter manually:");
                    ui.monospace(format!("{}:{}", offer.host, offer.port));
                    ui.add_space(4.0);
                    ui.monospace(egui::RichText::new(offer.code_display()).size(28.0));
                    let remaining = offer.remaining_secs(now);
                    ui.label(format!("Expires in {remaining} s"));
                    ui.add_space(8.0);
                    if ui.button("New code").clicked() {
                        self.pairing.start_pairing(now);
                        self.pairing_error = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.pairing.cancel_pairing();
                    }
                });
            });
            if let Some(error) = &self.pairing_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            return;
        }

        let advertisement = self.pairing.advertisement();
        ui.label(format!(
            "Manual path: connect to {}:{} on the Client.",
            advertisement.host, advertisement.port
        ));
        ui.add_space(8.0);
        ui.label("Create a one-time code, then scan it with the Client.");
        ui.add_space(8.0);
        if ui.button("Create 6-digit code").clicked() {
            self.pairing.start_pairing(now);
            self.pairing_error = None;
        }
        ui.add_space(12.0);
        ui.label(
            "The QR carries the Host address, port, fingerprint and a one-time token. \
             The 6-digit code is for the manual path when the camera is unavailable.",
        );
    }

    fn clients_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Paired Clients");
        ui.add_space(4.0);
        ui.label(
            "A second Client asking to take over is shown above on every page; \
             Allow ends the current Session with a reason.",
        );
        ui.add_space(4.0);

        let active = self.arbiter.active();
        let pairings = self.pairing.pairings();
        if pairings.is_empty() {
            ui.label("No paired Clients yet.");
            ui.label("A Client appears here after it is paired from the Pair page.");
            return;
        }
        for client in pairings {
            let connected = active
                .as_ref()
                .is_some_and(|active| active.pairing_id == client.pairing_id);
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(&client.client_name);
                    if connected {
                        ui.colored_label(egui::Color32::LIGHT_GREEN, "connected");
                    } else {
                        ui.small("paired");
                    }
                });
                ui.label(egui::RichText::new(&client.pairing_id).monospace().small());
                ui.horizontal(|ui| {
                    for capability in &client.capabilities {
                        ui.small(capability.label());
                    }
                });
                if ui.button("Revoke").clicked() {
                    match self.pairing.revoke(&client.pairing_id) {
                        Ok(true) => {
                            // The revocation broadcast ends only this Pairing's
                            // live Session with its own close reason.
                            self.pairing_error = None;
                        }
                        Ok(false) => {
                            self.pairing_error = Some("the pairing was already gone".to_owned());
                        }
                        Err(error) => self.pairing_error = Some(error.to_string()),
                    }
                }
            });
        }
        if let Some(error) = &self.pairing_error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        ui.add_space(4.0);
        let before = self.config.clone();
        let live = self.status.snapshot();
        let mut settled = false;

        ui.horizontal(|ui| {
            ui.label("Port");
            let response = ui.add(egui::DragValue::new(&mut self.config.port).range(1..=65535));
            settled |= response.drag_stopped() || response.lost_focus();
        });
        if let Some(port) = self.port_override {
            ui.label(format!(
                "This run uses --port {port}; the change is not written to config."
            ));
        }
        ui.label(format!(
            "Live listener: port {}. A changed port takes effect after restarting the Host.",
            live.port
        ));

        let sensitivity = ui.add(
            egui::Slider::new(&mut self.config.sensitivity, 0.1..=3.0).text("Pointer sensitivity"),
        );
        settled |= sensitivity.drag_stopped() || sensitivity.lost_focus();

        ui.horizontal(|ui| {
            ui.label("Host layout");
            let mut layouts: Vec<String> = HOST_LAYOUTS.iter().map(|s| (*s).to_owned()).collect();
            if !layouts.contains(&self.config.host_layout) {
                layouts.push(self.config.host_layout.clone());
            }
            egui::ComboBox::from_id_salt("host-layout")
                .selected_text(&self.config.host_layout)
                .show_ui(ui, |ui| {
                    for layout in layouts {
                        ui.selectable_value(&mut self.config.host_layout, layout.clone(), layout);
                    }
                });
        });
        // A layout click is a discrete commit, unlike a drag in progress.
        settled |= self.config.host_layout != before.host_layout;

        // Apply a finished worker before drawing the checkbox, so the control
        // never shows a state the system does not have.
        let completed = match &self.autostart_pending {
            Some((desired, receiver)) => match receiver.try_recv() {
                Ok(result) => Some((*desired, result)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((
                    *desired,
                    Err("the autostart worker stopped unexpectedly".to_owned()),
                )),
            },
            None => None,
        };
        if let Some((desired, result)) = completed {
            self.autostart_pending = None;
            match result {
                Ok(()) => {
                    self.config.autostart = desired;
                    self.autostart_error = None;
                    settled = true;
                }
                Err(error) => {
                    self.config.autostart = !desired;
                    self.autostart_error = Some(error);
                }
            }
        }

        let pending = self.autostart_pending.is_some();
        let mut desired = self.config.autostart;
        let response = ui.add_enabled(
            !pending,
            egui::Checkbox::new(&mut desired, "Start Wandpad with the login session"),
        );
        if response.changed() {
            // The checkbox is the consent; install or remove the real entry in
            // the background. Blocking `systemctl` must never freeze a frame.
            let (sender, receiver) = std::sync::mpsc::channel();
            let executable = autostart_executable();
            let spawned = std::thread::Builder::new()
                .name("wandpad-autostart".to_owned())
                .spawn(move || {
                    let _ = sender.send(autostart::set_enabled(desired, &executable));
                });
            match spawned {
                Ok(_) => {
                    self.autostart_pending = Some((desired, receiver));
                    self.autostart_error = None;
                }
                Err(error) => {
                    self.autostart_error = Some(format!("could not start the worker: {error}"));
                }
            }
        }
        if pending {
            ui.label("Applying the login entry…");
        } else if let Some(error) = &self.autostart_error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                format!("Could not change autostart: {error}"),
            );
        } else {
            ui.label("Starts minimized at login; takes effect on the next login.");
        }
        settled |= ui
            .checkbox(&mut self.config.start_minimized, "Start minimized")
            .changed();
        ui.label("Start-minimized takes effect on the next launch.");

        ui.separator();
        ui.heading("Full text");
        let status = self.status.snapshot();
        let text_state = status.text_state;
        let can_restore = self.text.snapshot().can_restore;
        ui.horizontal(|ui| {
            ui.label("State:");
            ui.strong(text_state.label());
        });
        if clipboard_limited(text_state, status.text_notice.as_deref()) {
            if text_state == TextState::Clipboard {
                ui.label(
                    "This wlroots compositor types arbitrary Unicode through the clipboard \
                     and Ctrl+V; no desktop portal grant is needed.",
                );
            } else {
                ui.label(CLIPBOARD_EXPLANATION);
                if let Some(notice) = &status.text_notice {
                    ui.label(notice);
                }
            }
        } else {
            match text_state {
                TextState::Native => {
                    ui.label(
                        "This backend types arbitrary Unicode directly; no desktop portal grant \
                         is needed.",
                    );
                }
                _ => {
                    ui.label(GRANT_EXPLANATION);
                    if full_text_action(ui, text_state.offers_regrant(), can_restore).clicked() {
                        self.text.request_open();
                    }
                    if text_state == TextState::Granted {
                        ui.label("A grant is active.");
                    } else if let Some(notice) = &status.text_notice {
                        ui.label(notice);
                    }
                }
            };
        }

        if should_persist(self.settings_dirty(), settled) {
            self.persist_settings();
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) -> bool {
        let mut quit = false;
        ui.separator();
        ui.horizontal(|ui| {
            let active = self.status.is_active();
            let disconnect = ui.add_enabled(active, egui::Button::new("Disconnect"));
            if !active {
                disconnect.on_disabled_hover_text("No Client is connected");
            } else if disconnect.clicked() {
                self.disconnects.disconnect_all();
            }
            if ui.button("About").clicked() {
                self.about_open = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Quit").clicked() {
                    quit = true;
                }
                ui.label("Closing the window hides the Host; it keeps listening.");
            });
        });
        quit
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        egui::Window::new("About Wandpad")
            .open(&mut self.about_open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading("Wandpad");
                ui.label(format!("Host {}", env!("CARGO_PKG_VERSION")));
                ui.label("Wireless pad, keyboard and media remote for a computer.");
                ui.label("MIT licensed.");
                ui.add_space(4.0);
                ui.label("Кириллица: Ёё Жж Щщ — bundled font coverage.");
            });
    }
}

impl eframe::App for UiShell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_window_visible(ctx);
        if self.handle_control() {
            if self.model.quit_requested() {
                ctx.request_repaint();
            } else {
                self.focus_pending = true;
                self.show(ctx);
            }
        }
        if self.model.visible() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync_window_visible(&ctx);

        if self.model.quit_requested() {
            self.flush_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            self.flush_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.model.hide();
            self.status.set_window_visible(false);
            return;
        }
        if self.focus_pending {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.focus_pending = false;
        }

        self.header(ui);
        let content_height = (ui.available_height() - 44.0).max(120.0);
        egui::ScrollArea::vertical()
            .max_height(content_height)
            .auto_shrink([false, false])
            .show(ui, |ui| match self.page {
                Page::Status => self.status_page(ui),
                Page::Pair => self.pair_page(ui),
                Page::Clients => self.clients_page(ui),
                Page::Settings => self.settings_page(ui),
            });

        if self.footer(ui) {
            self.model.quit();
            self.flush_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.about_window(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::Face;

    #[test]
    fn the_action_label_follows_the_restore_offer() {
        assert_eq!(action_label(true), "Restore full text…");
        assert_eq!(action_label(false), "Grant full text…");
    }

    #[test]
    fn a_wlroots_clipboard_limitation_never_offers_a_portal_grant() {
        assert!(clipboard_limited(TextState::Clipboard, None));
        assert!(clipboard_limited(
            TextState::Unavailable,
            Some("the wlroots clipboard is no longer usable (the compositor restarted)")
        ));
        assert!(clipboard_limited(
            TextState::Unavailable,
            Some(
                "full text is unavailable: the wlroots compositor has no data-control \
                 protocol; only layout keycodes are available; only layout keycodes can be typed"
            )
        ));
        assert!(!clipboard_limited(
            TextState::Unavailable,
            Some("full text is unavailable: the desktop portal is not running")
        ));
        assert!(!clipboard_limited(
            TextState::NeedsGrant,
            Some("full text needs a one-time grant")
        ));
    }

    #[test]
    fn the_state_vocabulary_is_owned_by_the_policy() {
        // The window must not invent its own wording; it shows the policy's
        // label plus the policy's notice.
        assert_eq!(TextState::Granted.label(), "granted");
        assert_eq!(TextState::NeedsGrant.label(), "needs grant");
        assert_eq!(TextState::RestoreFailed.label(), "restore failed");
        assert_eq!(TextState::Unavailable.label(), "unavailable");
        assert_eq!(TextState::Native.label(), "native");
        assert_eq!(TextState::Clipboard.label(), "clipboard");
    }

    #[test]
    fn closing_hides_the_host_without_stopping_it() {
        let mut model = ShellModel::new(true);

        model.hide();

        assert!(!model.visible());
        assert!(
            !model.quit_requested(),
            "closing the window must not stop the listener"
        );
    }

    #[test]
    fn showing_again_restores_the_window() {
        let mut model = ShellModel::new(true);
        model.hide();

        model.show();

        assert!(model.visible());
        assert!(!model.quit_requested());
    }

    #[test]
    fn quit_stops_the_process() {
        let mut model = ShellModel::new(true);

        model.quit();

        assert!(model.quit_requested());
    }

    #[test]
    fn a_minimized_start_is_not_visible() {
        let model = ShellModel::new(false);
        assert!(!model.visible());
        assert!(!model.quit_requested());
    }

    #[test]
    fn a_minimized_window_is_not_visible_to_the_notifier() {
        assert!(shown_and_unminimized(true, Some(false)));
        assert!(shown_and_unminimized(true, None));
        assert!(!shown_and_unminimized(true, Some(true)));
        assert!(!shown_and_unminimized(false, Some(false)));
    }

    #[test]
    fn a_tray_quit_request_stops_a_hidden_window() {
        // Mirrors `UiShell::logic`: the tray writes the same Control the
        // socket uses, and the window consumes it once.
        let control = Control::new();
        let mut model = ShellModel::new(false);
        control.request_quit();

        if control.take_quit_request() {
            model.quit();
        }

        assert!(model.quit_requested(), "tray Quit stops the process");
        assert!(!control.take_quit_request(), "the request is consumed once");
    }

    #[test]
    fn a_show_request_reopens_a_minimized_window() {
        // Mirrors what `UiShell::logic` does when eframe wakes it while hidden.
        let control = Control::new();
        let mut model = ShellModel::new(false);
        control.request_show();

        if control.take_show_request() {
            model.show();
        }

        assert!(model.visible(), "a second launch reopens the window");
        assert!(!control.take_show_request(), "the request is consumed once");
    }

    #[test]
    fn settings_persist_only_after_an_edit_settles() {
        assert!(!should_persist(false, false));
        assert!(
            !should_persist(true, false),
            "an in-progress drag must not write the config"
        );
        assert!(should_persist(true, true));
        assert!(!should_persist(false, true));
    }

    #[test]
    fn the_bundled_font_covers_cyrillic() {
        let face = Face::parse(FONT_BYTES, 0).expect("the bundled font parses");

        for character in ['А', 'Я', 'а', 'я', 'Ё', 'ё', 'Ж', 'щ'] {
            assert!(
                face.glyph_index(character).is_some(),
                "the bundled font has no glyph for {character}"
            );
        }
        assert!(face.glyph_index('A').is_some());
    }

    #[test]
    fn capabilities_have_short_labels_for_the_clients_list() {
        use crate::proto::Capability;

        assert_eq!(Capability::Mouse.label(), "mouse");
        assert_eq!(Capability::Keyboard.label(), "keyboard");
        assert_eq!(Capability::Media.label(), "media");
    }
}
