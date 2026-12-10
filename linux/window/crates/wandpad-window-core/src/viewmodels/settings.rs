//! The Settings page's projection of the core's accepted configuration.
//!
//! The window owns no settings state. Every displayed value comes from the
//! core's `snapshot`, `set_ack` or `config_changed`; an edit is only an
//! intention to send one field-level [`ConfigField`] and never changes what the
//! page displays. A refused edit leaves the last accepted value in place and
//! shows the core's typed error.
//!
//! Autostart is the one field that reads the core's autostart section rather
//! than the config echo: a failed login-entry write rolls the section back, and
//! the switch must follow the system, not the request.

use crate::notices::format_notice;
use crate::protocol::{
    AutostartStateName, ConfigField, ConfigView, Notice, PortSource, ServerMessage, TextStateView,
};
use crate::state::HostState;
use crate::viewmodels::text;

/// The layouts this build offers, exactly as the Host spells them. A current
/// layout outside this list is appended rather than hidden.
pub const HOST_LAYOUTS: [&str; 7] = ["us", "uk", "de", "fr", "es", "ru", "se"];

/// The Settings page's values and edit intentions.
#[derive(Debug, Clone, Default)]
pub struct SettingsViewModel {
    state: HostState,
    sensitivity_draft: Option<f64>,
}

impl SettingsViewModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// The projection behind the page.
    pub fn state(&self) -> &HostState {
        &self.state
    }

    /// Replace the projection from a complete state.
    pub fn apply_state(&mut self, state: HostState) {
        self.state = state;
    }

    /// Forget the accepted configuration of a core that stopped.
    pub fn reset(&mut self) {
        self.state = HostState::new();
        self.sensitivity_draft = None;
    }

    /// Apply one wire message; returns `false` when it was stale or irrelevant.
    pub fn apply_message(&mut self, message: &ServerMessage) -> bool {
        let applied = self.state.apply(message);
        if applied
            && matches!(
                message,
                ServerMessage::Snapshot { .. } | ServerMessage::SetAck { .. }
            )
        {
            self.sensitivity_draft = None;
        }
        applied
    }

    pub fn has_snapshot(&self) -> bool {
        self.state.has_snapshot()
    }

    fn accepted(&self) -> Option<&ConfigView> {
        self.state.config()
    }

    // -- Accepted values -----------------------------------------------------

    /// The saved port the core will use after a restart.
    pub fn port(&self) -> u16 {
        self.accepted().map_or(0, |config| config.port)
    }

    pub fn sensitivity(&self) -> f64 {
        self.accepted().map_or(0.0, |config| config.sensitivity)
    }

    pub fn host_layout(&self) -> &str {
        self.accepted()
            .map_or("", |config| config.host_layout.as_str())
    }

    pub fn start_minimized(&self) -> bool {
        self.accepted().is_some_and(|config| config.start_minimized)
    }

    /// The saved autostart choice, with the system-applied section taking
    /// precedence so a failed apply shows the rollback the core accepted.
    pub fn autostart_enabled(&self) -> bool {
        self.state
            .autostart()
            .map(|autostart| autostart.enabled)
            .or_else(|| self.accepted().map(|config| config.autostart))
            .unwrap_or(false)
    }

    /// The layouts to show: the fixed set plus the current value if it is one
    /// this build does not know. The unknown value is appended, never blanked.
    pub fn host_layouts(&self) -> Vec<String> {
        let mut layouts: Vec<String> = HOST_LAYOUTS.iter().map(|name| (*name).to_owned()).collect();
        let current = self.host_layout();
        if !current.is_empty() && !layouts.iter().any(|layout| layout == current) {
            layouts.push(current.to_owned());
        }
        layouts
    }

    // -- Listener ------------------------------------------------------------

    /// The port the listener is using right now.
    pub fn live_port(&self) -> u16 {
        self.state
            .listener()
            .map(|listener| listener.port)
            .unwrap_or_else(|| self.port())
    }

    /// The port the listener will use after a restart.
    pub fn configured_port(&self) -> u16 {
        self.state
            .listener()
            .map(|listener| listener.configured_port)
            .unwrap_or_else(|| self.port())
    }

    pub fn is_listening(&self) -> bool {
        self.state
            .listener()
            .is_some_and(|listener| listener.listening)
    }

    pub fn restart_required(&self) -> bool {
        self.state
            .listener()
            .is_some_and(|listener| listener.restart_required)
    }

    pub fn port_source(&self) -> Option<PortSource> {
        self.state.listener().map(|listener| listener.port_source)
    }

    /// This run used `--port`, so the saved value is not what is listening.
    pub fn uses_port_override(&self) -> bool {
        self.port_source() == Some(PortSource::Override)
    }

    pub fn override_port(&self) -> Option<u16> {
        self.state
            .listener()
            .and_then(|listener| listener.override_port)
    }

    // -- Autostart progress --------------------------------------------------

    pub fn autostart_state(&self) -> AutostartStateName {
        self.state
            .autostart()
            .map_or(AutostartStateName::Idle, |autostart| autostart.state)
    }

    pub fn autostart_applying(&self) -> bool {
        self.autostart_state() == AutostartStateName::Applying
    }

    pub fn autostart_settled(&self) -> bool {
        self.autostart_state() == AutostartStateName::Settled
    }

    pub fn autostart_failure_message(&self) -> Option<&str> {
        self.state
            .autostart()
            .filter(|autostart| autostart.state == AutostartStateName::Failed)
            .and_then(|autostart| autostart.message.as_deref())
    }

    pub fn has_autostart_failure(&self) -> bool {
        self.autostart_failure_message().is_some()
    }

    // -- Errors --------------------------------------------------------------

    pub fn config_error(&self) -> Option<&Notice> {
        self.state.config_error()
    }

    pub fn command_error(&self) -> Option<&Notice> {
        self.state.command_error()
    }

    /// The most recent typed error: a failed file write outranks a refused
    /// command, because it silently changes what a restart will use.
    pub fn error(&self) -> Option<&Notice> {
        self.state
            .config_error()
            .or_else(|| self.state.command_error())
    }

    pub fn error_code(&self) -> Option<&str> {
        self.error().map(|notice| notice.code.as_str())
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error().map(|notice| notice.message.as_str())
    }

    /// The field the core blamed, when it named one.
    pub fn error_field(&self) -> Option<&str> {
        self.state.config_error_field()
    }

    /// The displayable error sentence, formatted from the typed code.
    pub fn error_text(&self) -> Option<String> {
        self.error().map(format_notice)
    }

    // -- Edit intentions -----------------------------------------------------
    //
    // These return the exact field-level `set` to send, or `None` when the
    // window cannot express the value or the core already holds it. They never
    // change a displayed value.

    pub fn edit_port(&self, port: u16) -> Option<ConfigField> {
        if port == 0 || port == self.port() {
            return None;
        }
        Some(ConfigField::Port(port))
    }

    pub fn edit_sensitivity(&self, sensitivity: f64) -> Option<ConfigField> {
        if !sensitivity.is_finite() || sensitivity <= 0.0 {
            return None;
        }
        if (sensitivity - self.sensitivity()).abs() <= f64::EPSILON {
            return None;
        }
        Some(ConfigField::Sensitivity(sensitivity))
    }

    pub fn edit_host_layout(&self, layout: &str) -> Option<ConfigField> {
        if layout.is_empty() || layout == self.host_layout() {
            return None;
        }
        Some(ConfigField::HostLayout(layout.to_owned()))
    }

    pub fn edit_autostart(&self, enabled: bool) -> Option<ConfigField> {
        if enabled == self.autostart_enabled() {
            return None;
        }
        Some(ConfigField::Autostart(enabled))
    }

    pub fn edit_start_minimized(&self, minimized: bool) -> Option<ConfigField> {
        if minimized == self.start_minimized() {
            return None;
        }
        Some(ConfigField::StartMinimized(minimized))
    }

    /// Remember a slider position without sending anything.
    pub fn draft_sensitivity(&mut self, sensitivity: f64) {
        if sensitivity.is_finite() {
            self.sensitivity_draft = Some(sensitivity);
        }
    }

    pub fn has_sensitivity_draft(&self) -> bool {
        self.sensitivity_draft.is_some()
    }

    /// Send the settled slider value exactly once. `None` when no drag is
    /// pending or the value is the one the core already holds.
    pub fn commit_sensitivity(&mut self) -> Option<ConfigField> {
        let sensitivity = self.sensitivity_draft.take()?;
        self.edit_sensitivity(sensitivity)
    }

    // -- Full text -----------------------------------------------------------

    pub fn text(&self) -> Option<&TextStateView> {
        self.state.text()
    }

    pub fn text_label(&self) -> &str {
        text::label(self.state.text()).unwrap_or("")
    }

    pub fn text_state_code(&self) -> &str {
        self.state.text().map_or("", |text| text.state.as_str())
    }

    pub fn text_full(&self) -> bool {
        text::is_full(self.state.text())
    }

    pub fn can_restore(&self) -> bool {
        self.state.text().is_some_and(|text| text.can_restore)
    }

    pub fn text_notice_text(&self) -> Option<String> {
        text::notice_text(self.state.text())
    }

    pub fn show_text_action(&self) -> bool {
        text::offers_action(self.state.text())
    }

    pub fn text_action_label(&self) -> Option<&'static str> {
        text::action_label(self.state.text())
    }

    pub fn text_explanation(&self) -> Option<&'static str> {
        text::explanation(self.state.text())
    }

    pub fn show_full_text_notice(&self) -> bool {
        text::show_banner(self.state.text())
    }

    pub fn text_banner_text(&self) -> Option<String> {
        text::banner_text(self.state.text())
    }
}
