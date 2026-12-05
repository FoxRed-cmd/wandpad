//! The native Host window: status, Pair placeholder, Clients, Settings, About.
//!
//! The window is deliberately a shell. Pairing, tray, the real Input backends
//! and autostart wiring arrive in later slices; this module owns the surface
//! and the close-hides / Quit-stops behaviour from `docs/spec.md` §3 and §8.
//!
//! Rendering is not unit-tested (egui is immediate mode); the pure window
//! model, the shared show/quit state machine and the bundled font's Cyrillic
//! coverage are. Actually making the native window visible needs a desktop, so
//! the state-machine tests assert the request/consume contract instead.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

use crate::config::Config;
use crate::net::DisconnectHandle;
use crate::proto::Capability;
use crate::single_instance::Control;
use crate::status::{StatusHandle, session_summary};
use crate::text::{TextController, TextState};

/// Larger than the window needs, but Cyrillic-capable and OFL licensed.
const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
const FONT_NAME: &str = "liberation-sans";

const HOST_LAYOUTS: [&str; 7] = ["us", "uk", "de", "fr", "es", "ru", "se"];

/// The shared "Full text" state label.
///
/// `text_full` is the capability the Host reports over the protocol; the
/// backend-specific reason belongs in the backend's own docs, not in this
/// window.
fn full_text_label(state: TextState) -> &'static str {
    match state {
        TextState::Granted => "granted — any Unicode text can be typed",
        TextState::NeedsGrant => {
            "needs grant — only layout-mapped keycodes can be typed until you grant it"
        }
        TextState::RestoreFailed => "restore failed — using layout keycodes; grant again to retry",
        TextState::Unavailable => "unavailable — only layout-mapped keycodes can be typed",
    }
}

/// The explanation shown next to the explicit Grant action.
const GRANT_EXPLANATION: &str = "Wandpad can type any Unicode text — mixed Russian and \
English, accents, emoji — into the application that has focus. GNOME and KDE on \
Wayland require a one-time desktop permission for this. Nothing is requested until \
you click the button; the system dialog appears only then. The permission is stored \
and restored silently the next time Wandpad starts.";

/// A Pairing's display model. Empty until Pairing (#8) populates it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedClient {
    /// The name the Client chose while pairing.
    pub name: String,
    /// The granted capabilities.
    pub capabilities: Vec<Capability>,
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
    /// The `--port` value for this run, if it differs from the saved config.
    pub port_override: Option<u16>,
    /// The full-text grant worker and its live state.
    pub text: TextController,
}

/// Open the Host window and run until it is explicitly quit.
pub fn run(startup: Startup) -> eframe::Result<()> {
    let start_minimized = startup.config.start_minimized;
    let visible = !start_minimized;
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
    clients: Vec<PairedClient>,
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
            clients: Vec::new(),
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
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.request_repaint();
    }

    fn handle_control(&mut self) -> bool {
        if self.control.take_show_request() {
            self.model.show();
            eprintln!("wandpad: showing the window after a second launch");
            true
        } else {
            false
        }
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
        ui.separator();
    }

    /// A banner, not a surprise dialog: full text is limited and the user can
    /// re-grant from here when that would help.
    fn text_banner(&mut self, ui: &mut egui::Ui) {
        let status = self.status.snapshot();
        if status.text_state == TextState::Granted {
            return;
        }
        let notice = status.text_notice.clone().unwrap_or_else(|| {
            "full text is limited; only layout-mapped keycodes can be typed".to_owned()
        });
        let text = self.text.clone();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(egui::Color32::YELLOW, format!("Full text: {notice}."));
            if status.text_state.offers_regrant()
                && ui
                    .button("Grant full text…")
                    .on_hover_text(GRANT_EXPLANATION)
                    .clicked()
            {
                text.request_grant();
            }
        });
    }

    /// The explicit action. Only this window calls it; there is no HTTP
    /// surface and no automatic prompt.
    fn grant_button(&mut self, ui: &mut egui::Ui, state: TextState) {
        let text = self.text.clone();
        let button = ui
            .add_enabled(
                state.offers_regrant(),
                egui::Button::new("Grant full text…"),
            )
            .on_hover_text(GRANT_EXPLANATION);
        if button.clicked() {
            text.request_grant();
        }
        if state == TextState::Granted {
            ui.label("A grant is active.");
        }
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
                } else {
                    ui.label(session_summary(status.active_sessions));
                }
                ui.end_row();

                ui.label("Full text");
                ui.label(full_text_label(status.text_state));
                ui.end_row();
            });
    }

    fn pair_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Pair");
        ui.add_space(4.0);
        ui.label("Pairing is not available in this build yet.");
        ui.label("This page will show the QR code, the 6-digit code and Allow/Deny in #8.");
    }

    fn clients_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Paired Clients");
        ui.add_space(4.0);
        if self.clients.is_empty() {
            ui.label("No paired Clients yet.");
            ui.label("A Client appears here after it is paired from the Pair page.");
            return;
        }
        for client in &self.clients {
            ui.group(|ui| {
                ui.strong(&client.name);
                ui.horizontal(|ui| {
                    for capability in &client.capabilities {
                        ui.small(capability.label());
                    }
                });
            });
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

        settled |= ui
            .checkbox(
                &mut self.config.autostart,
                "Start Wandpad with the login session",
            )
            .changed();
        ui.label("Autostart wiring arrives in #17; the setting is remembered now.");
        settled |= ui
            .checkbox(&mut self.config.start_minimized, "Start minimized")
            .changed();
        ui.label("Start-minimized takes effect on the next launch.");

        ui.separator();
        ui.heading("Full text");
        ui.label(GRANT_EXPLANATION);
        let text_state = self.status.snapshot().text_state;
        ui.horizontal(|ui| {
            ui.label("State:");
            ui.strong(full_text_label(text_state));
        });
        self.grant_button(ui, text_state);
        if let Some(notice) = self.status.snapshot().text_notice
            && text_state != TextState::Granted
        {
            ui.label(notice);
        }

        if should_persist(self.settings_dirty(), settled) {
            self.persist_settings();
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) -> bool {
        let mut quit = false;
        ui.separator();
        ui.horizontal(|ui| {
            let active = self.status.snapshot().active_sessions;
            let disconnect = ui.add_enabled(active > 0, egui::Button::new("Disconnect"));
            if active == 0 {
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
        if self.handle_control() {
            self.focus_pending = true;
            self.show(ctx);
        }
        if self.model.visible() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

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
    fn the_full_text_label_stays_backend_neutral() {
        assert!(full_text_label(TextState::Granted).contains("any Unicode"));
        for state in [
            TextState::NeedsGrant,
            TextState::RestoreFailed,
            TextState::Unavailable,
        ] {
            let label = full_text_label(state);
            assert!(label.contains("layout"), "{state:?}: {label}");
            for backend_specific in ["uinput", "#11", "#14", "#15", "Wayland"] {
                assert!(
                    !label.contains(backend_specific),
                    "shared UI text must not name {backend_specific}: {label}"
                );
            }
        }
    }

    #[test]
    fn the_grant_explanation_is_explicit_and_one_time() {
        assert!(GRANT_EXPLANATION.contains("one-time"));
        assert!(GRANT_EXPLANATION.contains("Nothing is requested until"));
        assert!(GRANT_EXPLANATION.contains("restored silently"));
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
    fn paired_client_model_keeps_capabilities() {
        let client = PairedClient {
            name: "Phone".to_owned(),
            capabilities: vec![Capability::Mouse, Capability::Keyboard],
        };

        assert_eq!(client.capabilities[0].label(), "mouse");
        assert_eq!(client.capabilities[1].label(), "keyboard");
    }
}
