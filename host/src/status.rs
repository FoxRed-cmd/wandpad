//! Live Host state shared by the listener, the window and the CLI status.
//!
//! `docs/spec.md` §8 asks the window to show the port, whether the listener is
//! running and the active Session state. The same snapshot is what
//! `wandpad status` prints, so both surfaces stay consistent.

use std::sync::{Arc, Mutex};

/// One immutable view of the Host at a point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostStatus {
    /// The port the WebSocket listener is bound to.
    pub port: u16,
    /// Whether the listener is accepting connections.
    pub listening: bool,
    /// How many Sessions are connected right now.
    pub active_sessions: usize,
    /// Whether the Host can type arbitrary Unicode (placeholder until the
    /// portal/back-end slices land).
    pub text_full: bool,
}

impl HostStatus {
    /// The one-line state printed by `wandpad status`.
    pub fn summary(&self) -> String {
        let sessions = match self.active_sessions {
            0 => "no active Session".to_owned(),
            1 => "1 active Session".to_owned(),
            count => format!("{count} active Sessions"),
        };
        format!(
            "running on port {}; {sessions}; full text {}",
            self.port,
            if self.text_full {
                "available"
            } else {
                "unavailable"
            }
        )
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
        Self {
            inner: Arc::new(Mutex::new(HostStatus {
                port,
                listening: false,
                active_sessions: 0,
                text_full,
            })),
        }
    }

    /// Record that the listener bound successfully.
    pub fn set_listening(&self, port: u16) {
        let mut status = self.lock();
        status.port = port;
        status.listening = true;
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
            }
        );
        assert_eq!(
            status.summary(),
            "running on port 18000; 1 active Session; full text unavailable"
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
            "running on port 17321; 2 active Sessions; full text available"
        );
    }

    #[test]
    fn clones_share_the_same_state() {
        let status = StatusHandle::new(17321, false);
        let clone = status.clone();
        clone.session_started();

        assert_eq!(status.snapshot().active_sessions, 1);
    }
}
