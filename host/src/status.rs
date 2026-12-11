//! Live Host state shared by the listener, the window and the CLI status.
//!
//! `docs/spec.md` §8 asks the window to show the port, whether the listener is
//! running and the active Session state. The same snapshot is what
//! `wandpad status` prints, so both surfaces stay consistent.
//!
//! `text_full` is a live value, not a copy: the grant policy is the only
//! decider, and the protocol advertises whatever [`TextFull`] holds at the
//! moment a frame is sent. A `watch` channel wakes the live Sessions when the
//! value flips so they can tell the Client.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{broadcast, watch};

use crate::identity::Fingerprint;
use crate::text::TextState;

/// A Session lifecycle moment other surfaces may react to.
///
/// The window writes it through [`StatusHandle::session_started_with`]; the
/// notifier listens on [`StatusHandle::subscribe_events`]. The event carries
/// only the client name, never input or secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// A Client authenticated and started its first Session.
    Started { client_name: String },
    /// The same Pairing reconnected and superseded its stale Session.
    Reconnected { client_name: String },
    /// A Client replaced the previous Session after the Host allowed it.
    Takeover { client_name: String },
    /// Another Client asked to take over while the window was not showing.
    ///
    /// The publisher only emits this when the window was not visible (hidden
    /// or minimized). The notifier re-checks visibility at send time, because
    /// the core also raises the window and the popup would then duplicate the
    /// Allow/Deny dialog.
    TakeoverRequested { client_name: String },
    /// A Session ended for any reason. Published when the connection worker
    /// drops its [`ActiveSession`], so a window does not have to poll the
    /// count to notice.
    Ended { client_name: String },
}

impl SessionEvent {
    /// The Client name every lifecycle event carries.
    pub fn client_name(&self) -> &str {
        match self {
            Self::Started { client_name }
            | Self::Reconnected { client_name }
            | Self::Takeover { client_name }
            | Self::TakeoverRequested { client_name }
            | Self::Ended { client_name } => client_name,
        }
    }
}

/// A non-lifecycle piece of [`HostStatus`] that changed.
///
/// Deliberately coarse: a subscriber re-reads the snapshot instead of trying to
/// reconstruct partial state. The local channel uses it to push section deltas
/// without polling, and the notification path keeps using [`SessionEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusChange {
    /// The listener bound, stopped, or its port changed.
    Listener,
    /// The full-text state, notice, or `text_full` value changed.
    Text,
    /// The Host identity fingerprint became known.
    Identity,
    /// The Session count changed in a way without a [`SessionEvent`].
    Session,
}

/// One immutable view of the Host at a point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostStatus {
    /// The port the WebSocket listener is bound to.
    pub port: u16,
    /// Whether the listener is accepting connections.
    pub listening: bool,
    /// How many Sessions are connected right now.
    pub active_sessions: usize,
    /// Whether the Host can type arbitrary Unicode right now, read from the
    /// one live [`TextFull`] value.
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
    /// The one-line core state; the local channel appends the advertised
    /// address for `wandpad status`.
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

/// A cloneable view of the Host's one live `text_full` value.
///
/// The text controller writes it from the grant policy's snapshot; the
/// protocol reads it at send time and subscribes for mid-Session updates. No
/// other surface keeps its own copy, so the window, the CLI, `hello_ok` and a
/// running Session cannot disagree about how much text the Host can type.
#[derive(Debug, Clone)]
pub struct TextFull {
    value: Arc<AtomicBool>,
    updates: Arc<watch::Sender<bool>>,
}

impl TextFull {
    /// A value that starts at `text_full`.
    pub fn new(text_full: bool) -> Self {
        let (updates, _) = watch::channel(text_full);
        Self {
            value: Arc::new(AtomicBool::new(text_full)),
            updates: Arc::new(updates),
        }
    }

    /// Whether full text is available right now.
    pub fn get(&self) -> bool {
        self.value.load(Ordering::SeqCst)
    }

    /// Wake whenever [`TextFull::get`] changes.
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.updates.subscribe()
    }

    fn set(&self, text_full: bool) {
        if self.value.swap(text_full, Ordering::SeqCst) != text_full {
            self.updates.send_replace(text_full);
        }
    }
}

impl From<bool> for TextFull {
    fn from(text_full: bool) -> Self {
        Self::new(text_full)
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
    text_full: TextFull,
    events: broadcast::Sender<SessionEvent>,
    changes: broadcast::Sender<StatusChange>,
    /// True only while the window is shown and not minimized.
    ///
    /// The window process reports it when it shows, minimizes, hides or closes;
    /// the net layer and the notifier read it to decide whether a notification
    /// is the only way to reach the user.
    window_visible: Arc<AtomicBool>,
}

impl StatusHandle {
    /// A handle that is not listening yet and knows nothing about full text.
    pub fn new(port: u16) -> Self {
        let (events, _) = broadcast::channel(16);
        let (changes, _) = broadcast::channel(16);
        Self {
            inner: Arc::new(Mutex::new(HostStatus {
                port,
                listening: false,
                active_sessions: 0,
                text_full: false,
                text_state: TextState::Unavailable,
                text_notice: None,
                identity_fingerprint: None,
            })),
            text_full: TextFull::new(false),
            events,
            changes,
            window_visible: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The live `text_full` value, for the protocol and the text controller.
    pub fn text_full(&self) -> TextFull {
        self.text_full.clone()
    }

    /// Record the full-text state, its explanation and the policy's
    /// authoritative `text_full`.
    ///
    /// `text_full` comes from the grant policy's [`crate::text::Snapshot`]; it
    /// is stored here only so the window and the CLI read one consistent
    /// snapshot. No surface derives it again.
    pub fn set_text(&self, state: TextState, notice: Option<String>, text_full: bool) {
        // Publish the state and the live value under one lock so a snapshot
        // can never pair the new state with the previous `text_full`.
        {
            let mut status = self.lock();
            self.text_full.set(text_full);
            status.text_state = state;
            status.text_notice = notice;
        }
        self.publish_change(StatusChange::Text);
    }

    /// Record the stable Host identity shown to the user and pinned by Clients.
    pub fn set_identity_fingerprint(&self, fingerprint: Fingerprint) {
        self.lock().identity_fingerprint = Some(fingerprint);
        self.publish_change(StatusChange::Identity);
    }

    /// Record that the listener bound successfully.
    pub fn set_listening(&self, port: u16) {
        let mut status = self.lock();
        status.port = port;
        status.listening = true;
        drop(status);
        self.publish_change(StatusChange::Listener);
    }

    /// Record that the listener stopped (or never started).
    pub fn set_stopped(&self) {
        self.lock().listening = false;
        self.publish_change(StatusChange::Listener);
    }

    /// Record that a Session connected.
    pub fn session_started(&self) {
        let mut status = self.lock();
        status.active_sessions += 1;
        drop(status);
        self.publish_change(StatusChange::Session);
    }

    /// Record that a Session began and publish the lifecycle event.
    ///
    /// The count and the event move together, so a notifier can never report a
    /// Session that the status does not know about.
    pub fn session_started_with(&self, event: SessionEvent) {
        self.session_started();
        self.publish_event(event);
    }

    /// Publish a lifecycle event without touching the Session count.
    ///
    /// Used for a takeover request, which is a question rather than a Session.
    pub fn publish_event(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }

    /// Record that a Session ended.
    pub fn session_ended(&self) {
        let mut status = self.lock();
        status.active_sessions = status.active_sessions.saturating_sub(1);
        drop(status);
        self.publish_change(StatusChange::Session);
    }

    /// Record that a Session ended and publish its lifecycle event.
    ///
    /// The count and the event move together, so a subscriber can never report
    /// a Session that the status does not know about.
    pub fn session_ended_with(&self, event: SessionEvent) {
        self.session_ended();
        self.publish_event(event);
    }

    /// Whether at least one Client currently owns the Host.
    pub fn is_active(&self) -> bool {
        self.lock().active_sessions > 0
    }

    /// Record whether the window is shown and not minimized.
    pub fn set_window_visible(&self, visible: bool) {
        self.window_visible.store(visible, Ordering::SeqCst);
    }

    /// Whether the window is shown and not minimized right now.
    pub fn window_visible(&self) -> bool {
        self.window_visible.load(Ordering::SeqCst)
    }

    /// Observe Session start and takeover events.
    pub fn subscribe_events(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    /// Observe listener, text, identity and count changes.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<StatusChange> {
        self.changes.subscribe()
    }

    fn publish_change(&self, change: StatusChange) {
        let _ = self.changes.send(change);
    }

    /// A consistent copy of the current state.
    pub fn snapshot(&self) -> HostStatus {
        let mut status = self.lock().clone();
        status.text_full = self.text_full.get();
        status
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

    const P: u16 = 17321;

    #[test]
    fn a_new_handle_is_idle_and_not_listening() {
        let status = StatusHandle::new(P);

        assert_eq!(
            status.snapshot(),
            HostStatus {
                port: P,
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
        let status = StatusHandle::new(P);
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
        let status = StatusHandle::new(P);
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
        let status = StatusHandle::new(P);
        status.session_ended();

        assert_eq!(status.snapshot().active_sessions, 0);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text unavailable"
        );
    }

    #[test]
    fn several_sessions_are_pluralized_and_full_text_is_reported() {
        let status = StatusHandle::new(P);
        status.set_text(TextState::Granted, None, true);
        status.session_started();
        status.session_started();

        assert_eq!(
            status.summary(),
            "running on port 17321; 2 active Sessions; full text granted"
        );
    }

    #[test]
    fn text_full_follows_the_policy_value_that_was_recorded() {
        let status = StatusHandle::new(P);

        status.set_text(
            TextState::NeedsGrant,
            Some("needs a grant".to_owned()),
            false,
        );
        assert!(!status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::NeedsGrant);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text needs grant"
        );

        status.set_text(TextState::Granted, None, true);
        assert!(status.snapshot().text_full);
        assert_eq!(
            status.summary(),
            "running on port 17321; no active Session; full text granted"
        );

        status.set_text(
            TextState::RestoreFailed,
            Some("the token expired".to_owned()),
            false,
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
    fn the_live_value_and_the_snapshot_cannot_disagree() {
        let status = StatusHandle::new(P);
        let live = status.text_full();

        status.set_text(TextState::Granted, None, true);
        assert!(live.get());
        assert!(status.snapshot().text_full);

        status.set_text(TextState::NeedsGrant, None, false);
        assert!(!live.get());
        assert!(!status.snapshot().text_full);
    }

    #[test]
    fn subscribers_are_woken_only_when_the_value_flips() {
        let status = StatusHandle::new(P);
        let mut updates = status.text_full().subscribe();

        assert!(updates.has_changed().is_ok_and(|changed| !changed));

        status.set_text(TextState::NeedsGrant, None, false);
        assert!(
            !updates.has_changed().expect("the channel stays open"),
            "recording the same value must not wake a Session"
        );

        status.set_text(TextState::Granted, None, true);
        assert!(updates.has_changed().expect("the channel stays open"));
        assert!(*updates.borrow_and_update());
    }

    #[test]
    fn clones_share_the_same_state() {
        let status = StatusHandle::new(P);
        let clone = status.clone();
        clone.session_started();

        assert_eq!(status.snapshot().active_sessions, 1);
    }

    #[test]
    fn session_start_reconnect_and_takeover_publish_lifecycle_events() {
        let status = StatusHandle::new(P);
        let mut events = status.subscribe_events();

        status.session_started_with(SessionEvent::Started {
            client_name: "Phone A".to_owned(),
        });
        status.session_started_with(SessionEvent::Reconnected {
            client_name: "Phone A".to_owned(),
        });
        status.session_started_with(SessionEvent::Takeover {
            client_name: "Phone B".to_owned(),
        });
        status.publish_event(SessionEvent::TakeoverRequested {
            client_name: "Phone C".to_owned(),
        });

        assert_eq!(
            events.try_recv().expect("the start event"),
            SessionEvent::Started {
                client_name: "Phone A".to_owned()
            }
        );
        assert_eq!(
            events.try_recv().expect("the reconnect event"),
            SessionEvent::Reconnected {
                client_name: "Phone A".to_owned()
            }
        );
        assert_eq!(
            events.try_recv().expect("the takeover event"),
            SessionEvent::Takeover {
                client_name: "Phone B".to_owned()
            }
        );
        assert_eq!(
            events.try_recv().expect("the takeover request event"),
            SessionEvent::TakeoverRequested {
                client_name: "Phone C".to_owned()
            }
        );
        assert_eq!(status.snapshot().active_sessions, 3);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn active_and_window_visibility_are_shared_booleans() {
        let status = StatusHandle::new(P);
        let clone = status.clone();

        assert!(!status.is_active());
        assert!(!status.window_visible());

        clone.session_started();
        clone.set_window_visible(true);

        assert!(status.is_active());
        assert!(status.window_visible());

        clone.set_window_visible(false);
        assert!(!status.window_visible());
    }

    #[test]
    fn a_session_end_publishes_an_ended_event_and_a_change() {
        let status = StatusHandle::new(P);
        let mut events = status.subscribe_events();
        let mut changes = status.subscribe_changes();

        status.session_started_with(SessionEvent::Started {
            client_name: "Phone A".to_owned(),
        });
        let _ = events.try_recv();
        let _ = changes.try_recv();

        status.session_ended_with(SessionEvent::Ended {
            client_name: "Phone A".to_owned(),
        });

        assert_eq!(
            events.try_recv().expect("the ended event"),
            SessionEvent::Ended {
                client_name: "Phone A".to_owned()
            }
        );
        assert_eq!(
            changes.try_recv().expect("the count change"),
            StatusChange::Session
        );
        assert_eq!(status.snapshot().active_sessions, 0);
    }

    #[test]
    fn the_session_wording_is_owned_by_one_helper() {
        assert_eq!(session_summary(0), "no active Session");
        assert_eq!(session_summary(1), "1 active Session");
        assert_eq!(session_summary(2), "2 active Sessions");
    }

    #[test]
    fn a_stopped_listener_is_not_reported_as_running() {
        let status = StatusHandle::new(P);
        status.set_listening(18000);

        status.set_stopped();

        assert!(!status.snapshot().listening);
        assert_eq!(status.snapshot().port, 18000);
    }
}
