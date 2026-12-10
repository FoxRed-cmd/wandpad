//! The Status page's projection of core state.
//!
//! This mirrors the Windows `StatusViewModel`: it exposes codes and data, not
//! widgets or prose that the core did not supply. The GTK layer renders these
//! values and falls back to the core's English notices for unknown codes.

use crate::notices::format_notice;
use crate::protocol::{
    AutostartView, ListenerState, Notice, PortSource, ServerMessage, SessionState, TextStateView,
};
use crate::state::{HostConnectionState, HostConnectionStatus, HostState};

/// Everything the Status page shows.
#[derive(Debug, Clone)]
pub struct StatusViewModel {
    state: HostState,
    connection: HostConnectionStatus,
}

impl Default for StatusViewModel {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusViewModel {
    pub fn new() -> Self {
        Self {
            state: HostState::new(),
            connection: HostConnectionStatus::connecting(),
        }
    }

    /// The projection behind the page.
    pub fn state(&self) -> &HostState {
        &self.state
    }

    /// The connection the shell is rendering.
    pub fn connection(&self) -> &HostConnectionStatus {
        &self.connection
    }

    /// Replace the projection from a complete state.
    pub fn apply_state(&mut self, state: HostState) {
        self.state = state;
    }

    /// Replace the connection state.
    pub fn apply_connection(&mut self, connection: HostConnectionStatus) {
        self.connection = connection;
    }

    /// Apply one wire message to the projection; returns `false` when stale.
    pub fn apply_message(&mut self, message: &ServerMessage) -> bool {
        self.state.apply(message)
    }

    pub fn has_snapshot(&self) -> bool {
        self.state.has_snapshot()
    }

    pub fn host_version(&self) -> Option<&str> {
        self.state.version()
    }

    pub fn listener(&self) -> Option<&ListenerState> {
        self.state.listener()
    }

    pub fn port(&self) -> u16 {
        self.state.listener().map_or(0, |listener| listener.port)
    }

    pub fn configured_port(&self) -> u16 {
        self.state
            .listener()
            .map_or(0, |listener| listener.configured_port)
    }

    pub fn is_listening(&self) -> bool {
        self.state
            .listener()
            .is_some_and(|listener| listener.listening)
    }

    pub fn listener_port_source(&self) -> Option<PortSource> {
        self.state.listener().map(|listener| listener.port_source)
    }

    /// Whether the live port came from `--port` rather than the saved config.
    pub fn uses_port_override(&self) -> bool {
        self.listener_port_source() == Some(PortSource::Override)
    }

    pub fn override_port(&self) -> Option<u16> {
        self.state
            .listener()
            .and_then(|listener| listener.override_port)
    }

    pub fn restart_required(&self) -> bool {
        self.state
            .listener()
            .is_some_and(|listener| listener.restart_required)
    }

    pub fn fingerprint(&self) -> Option<&str> {
        self.state.fingerprint()
    }

    pub fn has_fingerprint(&self) -> bool {
        self.state
            .fingerprint()
            .is_some_and(|fingerprint| !fingerprint.is_empty())
    }

    pub fn session(&self) -> Option<&SessionState> {
        self.state.session()
    }

    pub fn session_count(&self) -> u32 {
        self.state.session().map_or(0, |session| session.count)
    }

    pub fn session_summary(&self) -> &str {
        self.state
            .session()
            .map_or("", |session| session.summary.as_str())
    }

    pub fn active_client(&self) -> Option<&str> {
        self.state
            .session()
            .and_then(|session| session.active_client.as_deref())
    }

    pub fn has_active_client(&self) -> bool {
        self.active_client()
            .is_some_and(|client| !client.is_empty())
    }

    pub fn text(&self) -> Option<&TextStateView> {
        self.state.text()
    }

    pub fn text_label(&self) -> &str {
        self.state.text().map_or("", |text| text.label.as_str())
    }

    pub fn text_state_code(&self) -> &str {
        self.state.text().map_or("", |text| text.state.as_str())
    }

    pub fn text_full(&self) -> bool {
        self.state.text().is_some_and(|text| text.text_full)
    }

    pub fn text_notice(&self) -> Option<&Notice> {
        self.state.text().and_then(|text| text.notice.as_ref())
    }

    pub fn can_restore(&self) -> bool {
        self.state.text().is_some_and(|text| text.can_restore)
    }

    /// Whether the core offers a one-click Grant/Restore.
    pub fn show_text_action(&self) -> bool {
        matches!(self.text_state_code(), "needs_grant" | "restore_failed") || self.can_restore()
    }

    /// The single banner action's label, or `None` when no action is offered.
    pub fn text_action_label(&self) -> Option<&'static str> {
        if !self.show_text_action() {
            return None;
        }
        Some(if self.can_restore() {
            "Restore"
        } else {
            "Grant"
        })
    }

    /// The banner body: the core's notice when there is one, else its label.
    pub fn text_banner_text(&self) -> Option<String> {
        let text = self.state.text()?;
        if let Some(notice) = &text.notice {
            return Some(format_notice(notice));
        }
        if text.text_full {
            return None;
        }
        Some(format!("Full text: {}", text.label))
    }

    /// The full-text banner belongs on every page whenever text is limited or
    /// the core has something to explain.
    pub fn show_full_text_notice(&self) -> bool {
        self.state
            .text()
            .is_some_and(|text| !text.text_full || text.notice.is_some())
    }

    pub fn autostart(&self) -> Option<&AutostartView> {
        self.state.autostart()
    }

    pub fn autostart_failure_message(&self) -> Option<&str> {
        self.state
            .autostart()
            .filter(|autostart| autostart.state == crate::protocol::AutostartStateName::Failed)
            .and_then(|autostart| autostart.message.as_deref())
    }

    pub fn has_autostart_failure(&self) -> bool {
        self.autostart_failure_message().is_some()
    }

    pub fn config_warning(&self) -> Option<&Notice> {
        self.state.config_warning()
    }

    pub fn has_config_warning(&self) -> bool {
        self.state.config_warning().is_some()
    }

    pub fn config_warning_text(&self) -> Option<String> {
        self.state.config_warning().map(format_notice)
    }

    pub fn config_error(&self) -> Option<&Notice> {
        self.state.config_error()
    }

    pub fn has_config_error(&self) -> bool {
        self.state.config_error().is_some()
    }

    pub fn config_error_text(&self) -> Option<String> {
        self.state.config_error().map(format_notice)
    }

    pub fn is_connecting(&self) -> bool {
        self.connection.state == HostConnectionState::Connecting
    }

    pub fn is_starting_core(&self) -> bool {
        self.connection.state == HostConnectionState::StartingCore
    }

    pub fn is_connected(&self) -> bool {
        self.connection.state == HostConnectionState::Connected
    }

    pub fn is_host_stopped(&self) -> bool {
        self.connection.state == HostConnectionState::Stopped
    }

    pub fn is_connection_refused(&self) -> bool {
        self.connection.state == HostConnectionState::Refused
    }

    pub fn is_start_failed(&self) -> bool {
        self.connection.state == HostConnectionState::StartFailed
    }

    /// The Host cannot be reached: stopped, refused this window, or failed to
    /// start. Connecting and StartingCore are transient and stay on the page.
    pub fn is_host_unavailable(&self) -> bool {
        self.is_host_stopped() || self.is_connection_refused() || self.is_start_failed()
    }

    pub fn is_connection_problem(&self) -> bool {
        self.is_connecting()
            || self.is_starting_core()
            || self.is_host_stopped()
            || self.is_connection_refused()
            || self.is_start_failed()
    }

    pub fn offers_close(&self) -> bool {
        self.connection.offers_close()
    }

    pub fn connection_code(&self) -> Option<&str> {
        self.connection.code.as_deref()
    }

    pub fn connection_message(&self) -> Option<&str> {
        self.connection.message.as_deref()
    }

    pub fn core_path(&self) -> Option<&str> {
        self.connection.core_path.as_deref()
    }
}
