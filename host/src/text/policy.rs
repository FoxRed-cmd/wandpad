//! The pure **full text** grant policy.
//!
//! The Host's ability to type arbitrary Unicode depends on a RemoteDesktop
//! portal grant that can be denied, cancelled, lost, or blocked at the lock
//! screen. This module is the single decision point: events in, a
//! [`Snapshot`] out. Nothing here talks to D-Bus, so every transition —
//! startup with or without a restore token, denial, cancellation, session
//! loss and locking — is unit-tested on every platform.
//!
//! `text_full` is true only in [`Phase::Granted`] while the screen is
//! unlocked. Everything else falls back to the layout-keycode path and the
//! Client is told `text_full: false`; the Session keeps working.

/// The four states `wandpad status` and the Host window show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextState {
    /// No portal, or the portal was lost. Granting cannot help right now.
    Unavailable,
    /// A grant (or a re-grant after a lost one) is available but not done.
    NeedsGrant,
    /// A working portal keyboard grant is active.
    Granted,
    /// A restore token existed but the silent restore failed.
    RestoreFailed,
}

impl TextState {
    /// The compact label shared by the CLI and the window.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::NeedsGrant => "needs grant",
            Self::Granted => "granted",
            Self::RestoreFailed => "restore failed",
        }
    }

    /// Whether this state is the consequence of a previously stored grant
    /// that should now be re-requested.
    pub fn offers_regrant(self) -> bool {
        matches!(self, Self::NeedsGrant | Self::RestoreFailed)
    }
}

/// One immutable view of the full-text state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub state: TextState,
    /// A short user-facing reason, suitable for the window banner.
    pub notice: Option<String>,
    /// The exact value advertised as `hello_ok.text_full`.
    pub text_full: bool,
}

/// Why text is currently limited to layout keycodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackReason {
    /// The user dismissed the portal dialog.
    Cancelled,
    /// The portal or the desktop refused the grant.
    Denied,
    /// Opening the grant failed for another reason.
    GrantFailed(String),
    /// A token existed, but restoring it failed.
    RestoreFailed(String),
    /// The live portal session died after a successful grant.
    SessionLost(String),
    /// The portal service itself disappeared.
    PortalLost(String),
}

/// An input to the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// No desktop portal is reachable (or this backend never uses one).
    NoPortal(String),
    /// A one-time grant is needed; no restore token is available.
    NeedsGrant,
    /// A stored token exists and a silent restore is starting.
    RestoreStarted,
    /// The restore or grant completed and the portal accepted the keyboard.
    Granted,
    Denied,
    Cancelled,
    GrantFailed(String),
    RestoreFailed(String),
    SessionLost(String),
    PortalLost(String),
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    NoPortal(String),
    NeedsGrant,
    Restoring,
    Granted,
    Fallback(FallbackReason),
}

/// The tested state machine behind [`TextState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantPolicy {
    phase: Phase,
    locked: bool,
}

impl Default for GrantPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl GrantPolicy {
    /// Before anything is known: a grant is the useful next step.
    pub fn new() -> Self {
        Self {
            phase: Phase::NeedsGrant,
            locked: false,
        }
    }

    /// Apply one event.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::NoPortal(reason) => self.phase = Phase::NoPortal(reason),
            Event::NeedsGrant => self.phase = Phase::NeedsGrant,
            Event::RestoreStarted => self.phase = Phase::Restoring,
            Event::Granted => self.phase = Phase::Granted,
            Event::Denied => self.phase = Phase::Fallback(FallbackReason::Denied),
            Event::Cancelled => self.phase = Phase::Fallback(FallbackReason::Cancelled),
            Event::GrantFailed(reason) => {
                self.phase = Phase::Fallback(FallbackReason::GrantFailed(reason));
            }
            Event::RestoreFailed(reason) => {
                self.phase = Phase::Fallback(FallbackReason::RestoreFailed(reason));
            }
            Event::SessionLost(reason) => {
                self.phase = Phase::Fallback(FallbackReason::SessionLost(reason));
            }
            Event::PortalLost(reason) => {
                self.phase = Phase::Fallback(FallbackReason::PortalLost(reason))
            }
            Event::Locked => self.locked = true,
            Event::Unlocked => self.locked = false,
        }
    }

    /// Whether the portal can type arbitrary Unicode right now.
    pub fn text_full(&self) -> bool {
        matches!(self.phase, Phase::Granted) && !self.locked
    }

    /// The state shown by the window and `wandpad status`.
    pub fn state(&self) -> TextState {
        match &self.phase {
            Phase::Granted if !self.locked => TextState::Granted,
            Phase::Granted => TextState::Unavailable,
            Phase::NoPortal(_) => TextState::Unavailable,
            Phase::NeedsGrant | Phase::Restoring => TextState::NeedsGrant,
            Phase::Fallback(FallbackReason::RestoreFailed(_) | FallbackReason::SessionLost(_)) => {
                TextState::RestoreFailed
            }
            Phase::Fallback(FallbackReason::PortalLost(_)) => TextState::Unavailable,
            Phase::Fallback(
                FallbackReason::Denied | FallbackReason::Cancelled | FallbackReason::GrantFailed(_),
            ) => TextState::NeedsGrant,
        }
    }

    /// The user-facing explanation for the current state.
    pub fn notice(&self) -> Option<String> {
        match &self.phase {
            Phase::Granted if self.locked => {
                Some("the screen is locked; using layout keycodes until it is unlocked".to_owned())
            }
            Phase::Granted => None,
            Phase::NoPortal(reason) => Some(format!(
                "full text is unavailable: {reason}; only layout keycodes can be typed"
            )),
            Phase::NeedsGrant => Some(
                "full text needs a one-time grant; only layout keycodes can be typed".to_owned(),
            ),
            Phase::Restoring => Some(
                "restoring full text access; only layout keycodes until it succeeds".to_owned(),
            ),
            Phase::Fallback(FallbackReason::Denied) => {
                Some("the full text grant was denied; only layout keycodes can be typed".to_owned())
            }
            Phase::Fallback(FallbackReason::Cancelled) => Some(
                "the full text grant was cancelled; only layout keycodes can be typed".to_owned(),
            ),
            Phase::Fallback(FallbackReason::GrantFailed(reason)) => Some(format!(
                "the full text grant failed ({reason}); only layout keycodes can be typed"
            )),
            Phase::Fallback(FallbackReason::RestoreFailed(reason)) => Some(format!(
                "full text could not be restored ({reason}); grant it again from this window"
            )),
            Phase::Fallback(FallbackReason::SessionLost(reason)) => Some(format!(
                "the full text grant was lost ({reason}); grant it again from this window"
            )),
            Phase::Fallback(FallbackReason::PortalLost(reason)) => Some(format!(
                "the desktop portal was lost ({reason}); restart the portal and this Host"
            )),
        }
    }

    /// A consistent snapshot for the status surfaces.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state(),
            notice: self.notice(),
            text_full: self.text_full(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(events: &[Event]) -> GrantPolicy {
        let mut policy = GrantPolicy::new();
        for event in events {
            policy.apply(event.clone());
        }
        policy
    }

    #[test]
    fn a_fresh_policy_needs_a_grant_and_does_not_claim_full_text() {
        let policy = GrantPolicy::new();

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("grant"));
    }

    #[test]
    fn no_portal_is_unavailable_and_falls_back() {
        let policy = applied(&[Event::NoPortal("no session bus".to_owned())]);

        assert_eq!(policy.state(), TextState::Unavailable);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("no session bus"));
        assert!(!policy.state().offers_regrant());
    }

    #[test]
    fn a_token_starts_a_silent_restore_without_claiming_full_text_yet() {
        let policy = applied(&[Event::RestoreStarted]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full(), "a restore in flight is not a grant");
        assert!(policy.notice().unwrap().contains("restoring"));
    }

    #[test]
    fn a_successful_restore_grants_full_text() {
        let policy = applied(&[Event::RestoreStarted, Event::Granted]);

        assert_eq!(policy.state(), TextState::Granted);
        assert!(policy.text_full());
        assert_eq!(policy.notice(), None);
    }

    #[test]
    fn a_failed_restore_offers_a_regrant_and_falls_back() {
        let policy = applied(&[
            Event::RestoreStarted,
            Event::RestoreFailed("token expired".to_owned()),
        ]);

        assert_eq!(policy.state(), TextState::RestoreFailed);
        assert!(!policy.text_full());
        let notice = policy.notice().unwrap();
        assert!(notice.contains("token expired"), "{notice}");
        assert!(notice.contains("again"), "{notice}");
    }

    #[test]
    fn a_successful_grant_sets_full_text() {
        let policy = applied(&[Event::Denied, Event::Granted]);

        assert_eq!(policy.state(), TextState::Granted);
        assert!(policy.text_full());
    }

    #[test]
    fn denial_returns_to_needs_grant_and_falls_back() {
        let policy = applied(&[Event::Granted, Event::Denied]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("denied"));
    }

    #[test]
    fn cancellation_is_treated_like_denial() {
        let policy = applied(&[Event::Cancelled]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("cancelled"));
    }

    #[test]
    fn a_grant_failure_keeps_the_grant_action_available() {
        let policy = applied(&[Event::GrantFailed("portal error".to_owned())]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("portal error"));
    }

    #[test]
    fn a_lost_portal_session_falls_back_and_offers_a_regrant() {
        let policy = applied(&[
            Event::Granted,
            Event::SessionLost("the session was closed".to_owned()),
        ]);

        assert_eq!(policy.state(), TextState::RestoreFailed);
        assert!(!policy.text_full());
        let notice = policy.notice().unwrap();
        assert!(notice.contains("lost"), "{notice}");
        assert!(notice.contains("again"), "{notice}");
    }

    #[test]
    fn a_lost_portal_is_unavailable_until_restarted() {
        let policy = applied(&[Event::PortalLost("service stopped".to_owned())]);

        assert_eq!(policy.state(), TextState::Unavailable);
        assert!(!policy.text_full());
        assert!(policy.notice().unwrap().contains("service stopped"));
    }

    #[test]
    fn lock_screen_disables_full_text_until_unlock() {
        let mut policy = applied(&[Event::Granted]);
        assert!(policy.text_full());

        policy.apply(Event::Locked);

        assert!(
            !policy.text_full(),
            "the portal is unavailable while locked"
        );
        assert_eq!(policy.state(), TextState::Unavailable);
        assert!(policy.notice().unwrap().contains("locked"));

        policy.apply(Event::Unlocked);

        assert!(policy.text_full(), "the same grant resumes after unlock");
        assert_eq!(policy.state(), TextState::Granted);
    }

    #[test]
    fn locking_while_a_grant_is_pending_does_not_grant_it() {
        let mut policy = applied(&[Event::NeedsGrant, Event::Locked]);

        assert!(!policy.text_full());
        assert_eq!(policy.state(), TextState::NeedsGrant);

        policy.apply(Event::Granted);
        assert!(
            !policy.text_full(),
            "a grant completed while locked is not usable yet"
        );

        policy.apply(Event::Unlocked);
        assert!(policy.text_full());
    }

    #[test]
    fn text_full_only_changes_on_grant_and_lock_transitions() {
        let mut policy = GrantPolicy::new();
        let mut seen = vec![policy.text_full()];

        for event in [
            Event::RestoreStarted,
            Event::RestoreFailed("stale".to_owned()),
            Event::Granted,
            Event::Locked,
            Event::Unlocked,
            Event::SessionLost("closed".to_owned()),
            Event::Granted,
        ] {
            policy.apply(event);
            seen.push(policy.text_full());
        }

        assert_eq!(
            seen,
            vec![false, false, false, true, false, true, false, true]
        );
    }

    #[test]
    fn the_status_vocabulary_is_the_four_documented_states() {
        assert_eq!(TextState::Unavailable.label(), "unavailable");
        assert_eq!(TextState::NeedsGrant.label(), "needs grant");
        assert_eq!(TextState::Granted.label(), "granted");
        assert_eq!(TextState::RestoreFailed.label(), "restore failed");
    }

    #[test]
    fn only_needs_grant_and_restore_failed_offer_the_regrant_action() {
        assert!(TextState::NeedsGrant.offers_regrant());
        assert!(TextState::RestoreFailed.offers_regrant());
        assert!(!TextState::Granted.offers_regrant());
        assert!(!TextState::Unavailable.offers_regrant());
    }
}
