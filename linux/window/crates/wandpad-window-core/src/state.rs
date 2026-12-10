//! The window's projection of the Host core's state.
//!
//! This mirrors the Windows `HostState`: immutable sections are replaced
//! wholesale, a `snapshot` replaces everything, and every delta from one core
//! refresh shares that refresh's revision. A delta is applied when its revision
//! is greater than or equal to the last applied one and dropped only when it is
//! strictly older, because one refresh can emit several deltas with the same
//! revision. Nothing before the first snapshot is applied.

use crate::protocol::{
    AdvertisementView, AutostartView, ConfigView, HostSnapshot, ListenerState, Notice,
    PairingDecision, PairingOfferView, PairingView, PendingPairingView, ServerMessage,
    SessionEventKind, SessionState, TakeoverDecision, TakeoverPendingView, TextStateView,
};

/// Stable connection codes, matching the Windows `HostConnectionStatus`.
pub mod codes {
    pub const HOST_CONNECTING: &str = "host_connecting";
    pub const HOST_NOT_RUNNING: &str = "host_not_running";
    pub const HOST_STOPPED: &str = "host_stopped";
    pub const HOST_STARTING: &str = "host_starting";
    pub const HOST_START_FAILED: &str = "host_start_failed";
}

/// The connection's state, in a form the window can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostConnectionState {
    /// The window is looking for the Host.
    Connecting,
    /// The core was launched and the window is waiting for its channel.
    StartingCore,
    /// The handshake completed and the feed is live.
    Connected,
    /// The Host is not there: it was never running, or it stopped.
    Stopped,
    /// The Host refused this window, usually a protocol mismatch.
    Refused,
    /// The core executable could not be started or never answered.
    StartFailed,
}

/// The current connection state and how to describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConnectionStatus {
    pub state: HostConnectionState,
    /// A stable code the view layer maps to its own wording.
    pub code: Option<String>,
    /// The core's English text, when it supplied one.
    pub message: Option<String>,
    /// The expected core executable, for start states.
    pub core_path: Option<String>,
}

impl Default for HostConnectionStatus {
    fn default() -> Self {
        Self::connecting()
    }
}

impl HostConnectionStatus {
    pub fn connecting() -> Self {
        Self::named(HostConnectionState::Connecting, codes::HOST_CONNECTING)
    }

    pub fn connected() -> Self {
        Self {
            state: HostConnectionState::Connected,
            code: None,
            message: None,
            core_path: None,
        }
    }

    pub fn not_running() -> Self {
        Self::named(HostConnectionState::Stopped, codes::HOST_NOT_RUNNING)
    }

    pub fn stopped() -> Self {
        Self::named(HostConnectionState::Stopped, codes::HOST_STOPPED)
    }

    pub fn refused(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            state: HostConnectionState::Refused,
            code: Some(code.into()),
            message: Some(message.into()),
            core_path: None,
        }
    }

    pub fn starting_core(core_path: impl Into<String>) -> Self {
        Self {
            state: HostConnectionState::StartingCore,
            code: Some(codes::HOST_STARTING.to_owned()),
            message: None,
            core_path: Some(core_path.into()),
        }
    }

    pub fn start_failed(core_path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            state: HostConnectionState::StartFailed,
            code: Some(codes::HOST_START_FAILED.to_owned()),
            message: Some(message.into()),
            core_path: Some(core_path.into()),
        }
    }

    fn named(state: HostConnectionState, code: &str) -> Self {
        Self {
            state,
            code: Some(code.to_owned()),
            message: None,
            core_path: None,
        }
    }

    /// Whether the window should offer to close itself.
    pub fn offers_close(&self) -> bool {
        matches!(
            self.state,
            HostConnectionState::Stopped
                | HostConnectionState::Refused
                | HostConnectionState::StartFailed
        )
    }

    pub fn is_connected(&self) -> bool {
        self.state == HostConnectionState::Connected
    }
}

/// The window's copy of the core's state.
#[derive(Debug, Clone, PartialEq)]
pub struct HostState {
    has_snapshot: bool,
    revision: i64,
    version: Option<String>,
    listener: Option<ListenerState>,
    fingerprint: Option<String>,
    advertisement: Option<AdvertisementView>,
    session: Option<SessionState>,
    text: Option<TextStateView>,
    pairings: Vec<PairingView>,
    pairing_offer: Option<PairingOfferView>,
    pairing_pending: Option<PendingPairingView>,
    takeover_pending: Option<TakeoverPendingView>,
    autostart: Option<AutostartView>,
    config: Option<ConfigView>,
    config_warning: Option<Notice>,
    config_error: Option<Notice>,
    config_error_field: Option<String>,
    command_error: Option<Notice>,
    last_session_event: Option<SessionEventKind>,
    last_session_event_client: Option<String>,
    last_pairing_decision: Option<PairingDecision>,
    last_takeover_decision: Option<TakeoverDecision>,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            has_snapshot: false,
            revision: -1,
            version: None,
            listener: None,
            fingerprint: None,
            advertisement: None,
            session: None,
            text: None,
            pairings: Vec::new(),
            pairing_offer: None,
            pairing_pending: None,
            takeover_pending: None,
            autostart: None,
            config: None,
            config_warning: None,
            config_error: None,
            config_error_field: None,
            command_error: None,
            last_session_event: None,
            last_session_event_client: None,
            last_pairing_decision: None,
            last_takeover_decision: None,
        }
    }
}

impl HostState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_snapshot(&self) -> bool {
        self.has_snapshot
    }

    /// The last applied revision; `-1` before the first snapshot.
    pub fn revision(&self) -> i64 {
        self.revision
    }

    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn listener(&self) -> Option<&ListenerState> {
        self.listener.as_ref()
    }

    pub fn fingerprint(&self) -> Option<&str> {
        self.fingerprint.as_deref()
    }

    pub fn advertisement(&self) -> Option<&AdvertisementView> {
        self.advertisement.as_ref()
    }

    pub fn session(&self) -> Option<&SessionState> {
        self.session.as_ref()
    }

    pub fn text(&self) -> Option<&TextStateView> {
        self.text.as_ref()
    }

    pub fn pairings(&self) -> &[PairingView] {
        &self.pairings
    }

    pub fn pairing_offer(&self) -> Option<&PairingOfferView> {
        self.pairing_offer.as_ref()
    }

    pub fn pairing_pending(&self) -> Option<&PendingPairingView> {
        self.pairing_pending.as_ref()
    }

    pub fn takeover_pending(&self) -> Option<&TakeoverPendingView> {
        self.takeover_pending.as_ref()
    }

    pub fn autostart(&self) -> Option<&AutostartView> {
        self.autostart.as_ref()
    }

    pub fn config(&self) -> Option<&ConfigView> {
        self.config.as_ref()
    }

    pub fn config_warning(&self) -> Option<&Notice> {
        self.config_warning.as_ref()
    }

    pub fn config_error(&self) -> Option<&Notice> {
        self.config_error.as_ref()
    }

    /// The field the core blamed for a config write failure, when it named one.
    pub fn config_error_field(&self) -> Option<&str> {
        self.config_error_field.as_deref()
    }

    pub fn command_error(&self) -> Option<&Notice> {
        self.command_error.as_ref()
    }

    pub fn last_session_event(&self) -> Option<SessionEventKind> {
        self.last_session_event
    }

    pub fn last_session_event_client(&self) -> Option<&str> {
        self.last_session_event_client.as_deref()
    }

    pub fn last_pairing_decision(&self) -> Option<&PairingDecision> {
        self.last_pairing_decision.as_ref()
    }

    pub fn last_takeover_decision(&self) -> Option<&TakeoverDecision> {
        self.last_takeover_decision.as_ref()
    }

    /// Apply one message. Returns `false` when nothing changed: a stale delta,
    /// a delta before the snapshot, or a message the projection does not hold.
    pub fn apply(&mut self, message: &ServerMessage) -> bool {
        match message {
            ServerMessage::Snapshot {
                revision, state, ..
            } => {
                self.apply_snapshot(state);
                self.revision = floor(*revision);
                self.has_snapshot = true;
                true
            }

            // One refresh stamps every delta it changed with the same
            // revision, so equal is the rest of the current batch. Only a
            // strictly older revision is stale.
            _ if !self.has_snapshot => false,
            _ if message
                .revision()
                .is_some_and(|revision| floor(revision) < self.revision) =>
            {
                false
            }

            ServerMessage::ListenerChanged {
                revision, listener, ..
            } => {
                self.listener = Some(listener.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::SessionChanged {
                revision, session, ..
            } => {
                self.session = Some(session.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::SessionEvent {
                revision,
                event,
                client_name,
                session,
                ..
            } => {
                self.session = Some(session.clone());
                self.last_session_event = Some(*event);
                self.last_session_event_client = Some(client_name.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::TextChanged { revision, text, .. } => {
                self.text = Some(text.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::PairingsChanged {
                revision, pairings, ..
            } => {
                self.pairings = pairings.clone();
                self.revision = floor(*revision);
                true
            }
            ServerMessage::PairingOfferChanged {
                revision, offer, ..
            } => {
                self.pairing_offer = offer.clone();
                self.revision = floor(*revision);
                true
            }
            ServerMessage::PairingPendingChanged {
                revision, pending, ..
            } => {
                self.pairing_pending = pending.clone();
                self.revision = floor(*revision);
                true
            }
            ServerMessage::PairingDecided {
                revision,
                id,
                client_name,
                approved,
                reason_code,
                reason,
                ..
            } => {
                self.last_pairing_decision = Some(PairingDecision {
                    id: id.clone(),
                    client_name: client_name.clone(),
                    approved: *approved,
                    reason_code: reason_code.clone(),
                    reason: reason.clone(),
                });
                if self.pairing_pending.as_ref().is_some_and(|p| &p.id == id) {
                    self.pairing_pending = None;
                }
                self.revision = floor(*revision);
                true
            }
            ServerMessage::TakeoverPendingChanged {
                revision, pending, ..
            } => {
                self.takeover_pending = pending.clone();
                self.revision = floor(*revision);
                true
            }
            ServerMessage::TakeoverDecided {
                revision,
                id,
                client_name,
                allowed,
                reason,
                ..
            } => {
                self.last_takeover_decision = Some(TakeoverDecision {
                    id: id.clone(),
                    client_name: client_name.clone(),
                    allowed: *allowed,
                    reason: reason.clone(),
                });
                if self.takeover_pending.as_ref().is_some_and(|p| &p.id == id) {
                    self.takeover_pending = None;
                }
                self.revision = floor(*revision);
                true
            }
            ServerMessage::AutostartChanged {
                revision,
                autostart,
                ..
            } => {
                self.autostart = Some(autostart.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::ConfigChanged {
                revision, config, ..
            } => {
                self.config = Some(config.clone());
                self.revision = floor(*revision);
                true
            }
            ServerMessage::ConfigWarningChanged {
                revision, warning, ..
            } => {
                self.config_warning = warning.clone();
                self.revision = floor(*revision);
                true
            }

            ServerMessage::SetAck { config, .. } => {
                self.config = Some(config.clone());
                self.config_error = None;
                self.config_error_field = None;
                self.command_error = None;
                true
            }
            ServerMessage::ConfigError {
                field,
                code,
                message,
                ..
            } => {
                self.config_error = Some(Notice::plain(code.as_str(), message.clone()));
                self.config_error_field = field.clone();
                true
            }
            ServerMessage::Error { code, message, .. } => {
                self.command_error = Some(Notice::plain(code.as_str(), message.clone()));
                true
            }

            // Handshake, replies and window commands are not projection state.
            ServerMessage::HelloOk { .. }
            | ServerMessage::Reply { .. }
            | ServerMessage::WindowShow { .. }
            | ServerMessage::WindowNavigate { .. } => false,
        }
    }

    fn apply_snapshot(&mut self, snapshot: &HostSnapshot) {
        self.version = Some(snapshot.version.clone());
        self.listener = Some(snapshot.listener.clone());
        self.fingerprint = snapshot.fingerprint.clone();
        self.advertisement = Some(snapshot.advertisement.clone());
        self.session = Some(snapshot.session.clone());
        self.text = Some(snapshot.text.clone());
        self.pairings = snapshot.pairings.clone();
        self.pairing_offer = snapshot.pairing_offer.clone();
        self.pairing_pending = snapshot.pairing_pending.clone();
        self.takeover_pending = snapshot.takeover_pending.clone();
        self.autostart = Some(snapshot.autostart.clone());
        self.config = Some(snapshot.config.clone());
        self.config_warning = snapshot.config_warning.clone();
        self.config_error = None;
        self.config_error_field = None;
        self.command_error = None;
    }
}

/// Revisions arrive as `u64`; the projection keeps the Windows `long` floor of
/// `-1`, so a theoretical value above `i64::MAX` is clamped rather than wrapped.
fn floor(revision: u64) -> i64 {
    i64::try_from(revision).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ErrorCode;

    fn snapshot(revision: u64) -> ServerMessage {
        let text = std::fs::read_to_string(fixture("snapshot.json")).unwrap();
        let mut message: ServerMessage = serde_json::from_str(&text).unwrap();
        if let ServerMessage::Snapshot {
            revision: current, ..
        } = &mut message
        {
            *current = revision;
        }
        message
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../protocol/ipc/fixtures")
            .join(name)
    }

    fn delta(name: &str, revision: u64) -> ServerMessage {
        let text = std::fs::read_to_string(fixture(name)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut value = value;
        value["revision"] = serde_json::Value::from(revision);
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_new_state_starts_at_revision_minus_one_without_a_snapshot() {
        let state = HostState::new();
        assert_eq!(state.revision(), -1);
        assert!(!state.has_snapshot());
    }

    #[test]
    fn a_snapshot_replaces_every_section_and_sets_the_floor() {
        let mut state = HostState::new();
        assert!(state.apply(&snapshot(7)));
        assert!(state.has_snapshot());
        assert_eq!(state.revision(), 7);
        assert_eq!(state.version(), Some("0.1.0"));
        assert_eq!(state.listener().unwrap().port, 17321);
        assert_eq!(state.fingerprint(), Some("AA:BB:CC"));
        assert_eq!(state.pairings().len(), 1);
        assert!(state.pairing_offer().is_some());
        assert!(state.takeover_pending().is_some());
    }

    #[test]
    fn everything_before_the_first_snapshot_is_ignored() {
        let mut state = HostState::new();
        assert!(!state.apply(&delta("listener_changed.json", 99)));
        assert!(!state.apply(&ServerMessage::ConfigError {
            proto: 1,
            field: Some("port".to_owned()),
            code: ErrorCode::ConfigWriteFailed,
            message: "denied".to_owned(),
        }));
        assert_eq!(state.revision(), -1);
        assert!(!state.has_snapshot());
        assert!(state.listener().is_none());
        assert!(state.config_error().is_none());
    }

    #[test]
    fn equal_revisions_apply_and_older_ones_are_dropped() {
        let mut state = HostState::new();
        state.apply(&snapshot(7));

        assert!(state.apply(&delta("listener_changed.json", 8)));
        assert_eq!(state.revision(), 8);
        assert!(state.listener().unwrap().restart_required);

        // The rest of the same refresh batch still applies.
        assert!(state.apply(&delta("session_changed.json", 8)));
        assert!(state.apply(&delta("pairing_offer_changed.json", 8)));
        assert_eq!(state.revision(), 8);

        // A strictly older delta is stale.
        assert!(!state.apply(&delta("listener_changed.json", 7)));
        assert!(!state.apply(&delta("text_changed.json", 6)));
        assert_eq!(state.revision(), 8);
    }

    #[test]
    fn a_resync_snapshot_resets_the_floor() {
        let mut state = HostState::new();
        state.apply(&snapshot(7));
        state.apply(&snapshot(40));
        assert_eq!(state.revision(), 40);

        assert!(!state.apply(&delta("listener_changed.json", 20)));
        assert_eq!(state.revision(), 40);
    }

    #[test]
    fn decisions_clear_the_matching_pending_request() {
        let mut state = HostState::new();
        state.apply(&snapshot(7));
        assert_eq!(
            state.pairing_pending().map(|pending| pending.id.as_str()),
            Some("request-1")
        );
        assert!(state.apply(&delta("pairing_decided.json", 15)));
        assert!(state.pairing_pending().is_none());
        assert_eq!(
            state
                .last_pairing_decision()
                .map(|d| d.reason_code.as_str()),
            Some("approved")
        );

        assert!(state.takeover_pending().is_some());
        assert!(state.apply(&delta("takeover_decided.json", 17)));
        assert!(state.takeover_pending().is_none());
        assert_eq!(
            state.last_takeover_decision().map(|d| d.allowed),
            Some(false)
        );
    }

    #[test]
    fn set_ack_replaces_config_and_clears_errors() {
        let mut state = HostState::new();
        state.apply(&snapshot(7));
        state.apply(&ServerMessage::Error {
            proto: 1,
            code: ErrorCode::InvalidValue,
            message: "bad".to_owned(),
        });
        assert!(state.command_error().is_some());

        state.apply(&delta("set_ack.json", 0));
        assert_eq!(state.config().unwrap().port, 18000);
        assert!(state.command_error().is_none());
        assert!(state.config_error().is_none());
    }

    #[test]
    fn an_unsolicited_error_after_the_snapshot_becomes_the_command_error() {
        let mut state = HostState::new();
        state.apply(&snapshot(7));
        assert!(state.apply(&ServerMessage::Error {
            proto: 1,
            code: ErrorCode::BadRequest,
            message: "the Host is shutting down".to_owned(),
        }));
        assert_eq!(
            state.command_error().map(|notice| notice.code.as_str()),
            Some("bad_request")
        );
    }

    #[test]
    fn revision_floor_is_clamped_instead_of_wrapping() {
        assert_eq!(floor(7), 7);
        assert_eq!(floor(u64::MAX), i64::MAX);
    }

    #[test]
    fn connection_status_offers_close_only_for_terminal_states() {
        assert!(!HostConnectionStatus::connecting().offers_close());
        assert!(!HostConnectionStatus::connected().offers_close());
        assert!(!HostConnectionStatus::starting_core("/bin/wandpad").offers_close());
        assert!(HostConnectionStatus::not_running().offers_close());
        assert!(HostConnectionStatus::stopped().offers_close());
        assert!(HostConnectionStatus::refused("forbidden", "no").offers_close());
        assert!(HostConnectionStatus::start_failed("/bin/wandpad", "no").offers_close());
    }
}
