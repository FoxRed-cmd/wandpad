//! Live Host state shared by the listener, the window and the CLI status.
//!
//! `docs/spec.md` §8 asks the window to show the port, whether the listener is
//! running and the active Session state. The same snapshot is what
//! `wandpad status` prints, so both surfaces stay consistent.

use std::sync::{Arc, Mutex};

use crate::identity::Fingerprint;
use crate::text::TextState;

/// One immutable view of the Host at a point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostStatus {
    /// The port the WebSocket listener is bound to.
    pub port: u16,
    /// Whether the listener is accepting connections.
    pub listening: bool,
    /// How many Sessions are connected right now.
    pub active_sessions: usize,
    /// Whether the Host can type arbitrary Unicode right now.
    pub text_full: bool,
    /// The reason behind `text_full`: unavailable, needs grant, granted or
    /// restore failed.
    pub text_state: TextState,
    /// A short explanation for the window banner when full text is limited.
    pub text_notice: Option<String>,
    /// The stable Host identity the Client pins. `None` before the identity is
    /// loaded.
    pub identity_fingerprint: Option<Fingerprint>,
}

impl HostStatus {
    /// The one-line state printed by `wandpad status`.
    pub fn summary(&self) -> String {
        let mut summary = format!(
            "running on port {}; {}; full text {}",
            self.port,
            session_summary(self.active_sessions),
            self.text_state.label()
        );
        if let Some(fingerprint) = &self.identity_fingerprint {
            use std::fmt::Write as _;
            let _ = write!(summary, "; host identity {fingerprint}");
        }
        summary
    }
}

/// The single wording for a Session count, shared by the CLI and the window.
pub fn session_summary(active_sessions: usize) -> String {
    match active_sessions {
        0 => "no active Session".to_owned(),
        1 => "1 active Session".to_owned(),
        count => format!("{count} active Sessions"),
    }
}

/// A cloneable handle to the shared [`HostStatus`].
#[derive(Debug, Clone)]
pub struct StatusHandle {
    inner: Arc<Mutex<HostStatus>>,
}

impl StatusHandle {
    /// A handle that is not listening yet.
    pub fn new(port: u16, text_full: bool) -> Self {
        let text_state = if text_full {
            TextState::Granted
        } else {
            TextState::Unavailable
        };
        Self {
            inner: Arc::new(Mutex::new(HostStatus {
                port,
                listening: false,
                active_sessions: 0,
                text_full,
                text_state,
                text_notice: None,
                identity_fingerprint: None,
            })),
        }
    }

    /// Record the full-text state and its explanation.
    ///
    /// `text_full` is derived here, so the protocol, the window and the CLI
    /// cannot disagree about how much text the Host can type.
    pub fn set_text(&self, state: TextState, notice: Option<String>) {
        let mut status = self.lock();
        status.text_state = state;
        status.text_full = state == TextState::Granted;
        status.text_notice = notice;
    }

    /// Record the stable Host identity shown to the user and pinned by Clients.
    pub fn set_identity_fingerprint(&self, fingerprint: Fingerprint) {
        self.lock().identity_fingerprint = Some(fingerprint);
    }

    /// Record that the listener bound successfully.
    pub fn set_listening(&self, port: u16) {
        let mut status = self.lock();
        status.port = port;
        status.listening = true;
    }

    /// Record that the listener stopped (or never started).
    pub fn set_stopped(&self) {
        self.lock().listening = false;
    }

    /// Record that a Session connected.
    pub fn session_started(&self) {
        let mut status = self.lock();
        status.active_sessions += 1;
    }

    /// Record that a Session ended.
    pub fn session_ended(&self) {
        let mut status = self.lock();
        status.active_sessions = status.active_sessions.saturating_sub(1);
    }

    /// A consistent copy of the current state.
    pub fn snapshot(&self) -> HostStatus {
        self.lock().clone()
    }

    /// The one-line state printed by `wandpad status`.
    pub fn summary(&self) -> String {
        self.snapshot().summary()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HostStatus> {
        self.inner.lock().expect("host status lock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_handle_is_idle_and_not_listening() {
        let status = StatusHandle::new(17321, false);

        assert_eq!(
            status.snapshot(),
            HostStatus {
                port: 17321,
                listening: false,
                active_sessions: 0,
                text_full: false,
                text_state: TextState::Unavailable,
                text_notice: None,
                identity_fingerprint: None,
            }
        );
    }

    #[test]
    fn listening_and_sessions_are_reflected_in_the_summary() {
        let status = StatusHandle::new(17321, false);
        status.set_listening(18000);
        status.session_started();

        assert_eq!(
            status.snapshot(),
            HostStatus {
                port: 18000,
                listening: true,
                active_sessions: 1,
                text_full: false,
                text_state: TextState::Unavailable,
                text_notice: None,
                identity_fingerprint: None,
            }
        );
        assert_eq!(
            status.summary(),
            "running on port 18000; 1 active Session; full text unavailable"
        );
    }

    #[test]
    fn the_identity_fingerprint_is_part_of_the_status_summary() {
        let status = StatusHandle::new(17321, false);
        let fingerprint = Fingerprint::from_bytes([0xAB; 32]);
        status.set_identity_fingerprint(fingerprint);

        assert_eq!(
            status.summary(),
            format!(
                "running on port 17321; no active Session; full text unavailable; host identity {fingerprint}"
            )
        );
    }

    #[test]
    fn session_count_never_underflows() {
        let status = StatusHandle::new(17321, false);
        status.session_ended();

        assert_eq!(status.snapshot().active_sessions, 0);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text unavailable"
        );
    }

    #[test]
    fn several_sessions_are_pluralized_and_full_text_is_reported() {
        let status = StatusHandle::new(17321, true);
        status.session_started();
        status.session_started();

        assert_eq!(
            status.summary(),
            "running on port 17321; 2 active Sessions; full text granted"
        );
    }

    #[test]
    fn text_full_follows_the_shared_text_state() {
        let status = StatusHandle::new(17321, false);

        status.set_text(TextState::NeedsGrant, Some("needs a grant".to_owned()));
        assert!(!status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::NeedsGrant);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text needs grant"
        );

        status.set_text(TextState::Granted, None);
        assert!(status.snapshot().text_full);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text granted"
        );

        status.set_text(
            TextState::RestoreFailed,
            Some("the token expired".to_owned()),
        );
        assert!(!status.snapshot().text_full);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text restore failed"
        );
        assert_eq!(
            status.snapshot().text_notice.as_deref(),
            Some("the token expired")
        );
    }

    #[test]
    fn clones_share_the_same_state() {
        let status = StatusHandle::new(17321, false);
        let clone = status.clone();
        clone.session_started();

        assert_eq!(status.snapshot().active_sessions, 1);
    }

    #[test]
    fn the_session_wording_is_owned_by_one_helper() {
        assert_eq!(session_summary(0), "no active Session");
        assert_eq!(session_summary(1), "1 active Session");
        assert_eq!(session_summary(2), "2 active Sessions");
    }

    #[test]
    fn a_stopped_listener_is_not_reported_as_running() {
        let status = StatusHandle::new(17321, false);
        status.set_listening(18000);

        status.set_stopped();

        assert!(!status.snapshot().listening);
        assert_eq!(status.snapshot().port, 18000);
    }
}
