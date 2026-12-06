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
    /// The backend types arbitrary Unicode itself (Windows `SendInput`, X11
    /// keysym remapping), so no desktop portal grant is involved.
    Native,
    /// A wlroots compositor's data-control clipboard is usable; no portal
    /// grant is involved.
    Clipboard,
}

impl TextState {
    /// The compact label shared by the CLI and the window.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::NeedsGrant => "needs grant",
            Self::Granted => "granted",
            Self::RestoreFailed => "restore failed",
            Self::Native => "native",
            Self::Clipboard => "clipboard",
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
    /// The exact value advertised as `hello_ok.text_full` and pushed to live
    /// Sessions as `text_full`.
    pub text_full: bool,
    /// A restore token is stored and a restore can be offered. The window
    /// labels its single action "Restore full text…" instead of "Grant".
    pub can_restore: bool,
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
    /// The wlroots data-control clipboard stopped being usable.
    ClipboardLost(String),
}

/// An input to the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// No desktop portal is reachable (or this backend never uses one).
    NoPortal(String),
    /// The backend types arbitrary Unicode without a portal grant.
    Native,
    /// The wlroots data-control clipboard is usable.
    ClipboardReady,
    /// The wlroots clipboard disappeared mid-Session.
    ClipboardLost(String),
    /// A one-time grant is needed; no restore token is available.
    NeedsGrant,
    /// A stored token exists; the user can restore it from the window.
    RestoreAvailable,
    /// The user asked for the stored restore; the portal call is in flight.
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
    /// Startup: the portal has not been probed yet.
    Probing,
    NoPortal(String),
    NeedsGrant,
    /// A stored token is ready; nothing is opened until the user clicks.
    RestoreAvailable,
    Restoring,
    Granted,
    Native,
    Clipboard,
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
    /// Before the portal has been probed: no grant is offered yet.
    pub fn new() -> Self {
        Self {
            phase: Phase::Probing,
            locked: false,
        }
    }

    /// Apply one event.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::NoPortal(reason) => self.phase = Phase::NoPortal(reason),
            Event::Native => self.phase = Phase::Native,
            Event::ClipboardReady => self.phase = Phase::Clipboard,
            Event::ClipboardLost(reason) => {
                self.phase = Phase::Fallback(FallbackReason::ClipboardLost(reason));
            }
            Event::NeedsGrant => self.phase = Phase::NeedsGrant,
            Event::RestoreAvailable => self.phase = Phase::RestoreAvailable,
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

    /// Whether the Host can type arbitrary Unicode right now.
    pub fn text_full(&self) -> bool {
        match self.phase {
            Phase::Native => true,
            // Both routes type into the unlocked session only; the lock
            // screen suspends them and unlock resumes the same route.
            Phase::Clipboard | Phase::Granted => !self.locked,
            _ => false,
        }
    }

    /// Whether a portal grant exists, even while the lock screen suspends it.
    ///
    /// A new grant request must not replace a grant that resumes on unlock.
    pub fn has_grant(&self) -> bool {
        matches!(self.phase, Phase::Granted)
    }

    /// Whether the wlroots clipboard route was lost and may be re-probed.
    ///
    /// A locked clipboard route is suspended, not lost, so unlock resumes it
    /// without a probe.
    pub fn is_clipboard_lost(&self) -> bool {
        matches!(
            self.phase,
            Phase::Fallback(FallbackReason::ClipboardLost(_))
        )
    }

    /// The state shown by the window and `wandpad status`.
    pub fn state(&self) -> TextState {
        match &self.phase {
            Phase::Granted if !self.locked => TextState::Granted,
            Phase::Granted => TextState::Unavailable,
            Phase::Native => TextState::Native,
            Phase::Clipboard if !self.locked => TextState::Clipboard,
            Phase::Clipboard => TextState::Unavailable,
            // Probing is not a grant and cannot offer one yet.
            Phase::Probing | Phase::NoPortal(_) => TextState::Unavailable,
            Phase::NeedsGrant | Phase::RestoreAvailable | Phase::Restoring => TextState::NeedsGrant,
            Phase::Fallback(FallbackReason::RestoreFailed(_) | FallbackReason::SessionLost(_)) => {
                TextState::RestoreFailed
            }
            Phase::Fallback(FallbackReason::PortalLost(_)) => TextState::Unavailable,
            Phase::Fallback(FallbackReason::ClipboardLost(_)) => TextState::Unavailable,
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
            Phase::Native => None,
            Phase::Clipboard if self.locked => {
                Some("the screen is locked; using layout keycodes until it is unlocked".to_owned())
            }
            Phase::Clipboard => None,
            Phase::Probing => Some("checking for the desktop portal".to_owned()),
            Phase::NoPortal(reason) => Some(format!(
                "full text is unavailable: {reason}; only layout keycodes can be typed"
            )),
            Phase::NeedsGrant => Some(
                "full text needs a one-time grant; only layout keycodes can be typed".to_owned(),
            ),
            Phase::RestoreAvailable => {
                Some("full text is limited; restore the stored grant from this window".to_owned())
            }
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
            Phase::Fallback(FallbackReason::ClipboardLost(reason)) => Some(format!(
                "the wlroots clipboard is no longer usable ({reason}); \
                 only layout keycodes can be typed"
            )),
        }
    }

    /// A consistent snapshot for the status surfaces.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state(),
            notice: self.notice(),
            text_full: self.text_full(),
            can_restore: matches!(self.phase, Phase::RestoreAvailable),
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
    fn a_native_backend_has_full_text_without_a_grant() {
        let policy = applied(&[Event::Native]);

        assert_eq!(policy.state(), TextState::Native);
        assert!(policy.text_full());
        assert_eq!(policy.notice(), None);
        assert!(!policy.snapshot().can_restore);
        assert!(
            !policy.state().offers_regrant(),
            "a native backend must not offer a portal grant"
        );
        assert!(!policy.has_grant());
    }

    #[test]
    fn a_fresh_policy_is_probing_and_does_not_offer_a_grant() {
        let policy = GrantPolicy::new();

        assert_eq!(
            policy.state(),
            TextState::Unavailable,
            "before the portal probe finishes there is nothing useful to grant"
        );
        assert!(!policy.text_full());
        assert!(!policy.state().offers_regrant());
        assert!(policy.notice().unwrap().contains("checking"));
    }

    #[test]
    fn a_probed_portal_needs_a_one_time_grant() {
        let policy = applied(&[Event::NeedsGrant]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full());
        assert!(policy.state().offers_regrant());
        assert!(policy.notice().unwrap().contains("grant"));
    }

    #[test]
    fn a_stored_token_is_offered_but_not_opened_automatically() {
        let policy = applied(&[Event::RestoreAvailable]);

        assert_eq!(policy.state(), TextState::NeedsGrant);
        assert!(!policy.text_full(), "offering a restore is not a grant");
        assert!(policy.snapshot().can_restore);
        assert!(policy.state().offers_regrant());
        assert!(policy.notice().unwrap().contains("restore"));

        // A grant that is already live has no restore offer left.
        let mut granted = applied(&[Event::RestoreAvailable, Event::Granted]);
        assert!(!granted.snapshot().can_restore);
        granted.apply(Event::Locked);
        assert!(!granted.snapshot().can_restore);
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
        assert_eq!(TextState::Native.label(), "native");
        assert_eq!(TextState::Clipboard.label(), "clipboard");
    }

    #[test]
    fn a_wlroots_clipboard_has_full_text_without_a_grant() {
        let policy = applied(&[Event::ClipboardReady]);

        assert_eq!(policy.state(), TextState::Clipboard);
        assert!(policy.text_full());
        assert_eq!(policy.notice(), None);
        assert!(!policy.snapshot().can_restore);
        assert!(!policy.state().offers_regrant());
        assert!(!policy.has_grant());
    }

    #[test]
    fn a_lost_wlroots_clipboard_falls_back_and_does_not_offer_a_grant() {
        let policy = applied(&[
            Event::ClipboardReady,
            Event::ClipboardLost("the compositor restarted".to_owned()),
        ]);

        assert_eq!(policy.state(), TextState::Unavailable);
        assert!(!policy.text_full());
        assert!(!policy.state().offers_regrant());
        let notice = policy.notice().unwrap();
        assert!(notice.contains("clipboard"), "{notice}");
        assert!(notice.contains("compositor restarted"), "{notice}");
    }

    #[test]
    fn the_clipboard_transition_fires_text_full_once() {
        let mut policy = applied(&[Event::ClipboardReady]);
        let mut seen = vec![policy.text_full()];

        policy.apply(Event::ClipboardLost("gone".to_owned()));
        seen.push(policy.text_full());

        assert_eq!(seen, vec![true, false]);
    }

    #[test]
    fn a_lost_clipboard_recovers_when_data_control_works_again() {
        let mut policy = applied(&[
            Event::ClipboardReady,
            Event::ClipboardLost("the compositor restarted".to_owned()),
        ]);
        assert!(policy.is_clipboard_lost());
        assert!(!policy.text_full());

        policy.apply(Event::ClipboardReady);

        assert_eq!(
            policy.state(),
            TextState::Clipboard,
            "a re-probe that succeeds returns to the clipboard route"
        );
        assert!(policy.text_full());
        assert_eq!(policy.notice(), None);
        assert!(!policy.is_clipboard_lost());
    }

    #[test]
    fn the_lock_screen_suspends_the_clipboard_and_unlock_resumes_it() {
        let mut policy = applied(&[Event::ClipboardReady]);
        assert!(policy.text_full());

        policy.apply(Event::Locked);

        assert!(!policy.text_full());
        assert_eq!(policy.state(), TextState::Unavailable);
        assert!(policy.notice().unwrap().contains("locked"));
        assert!(
            !policy.is_clipboard_lost(),
            "a locked clipboard is suspended, not lost"
        );

        policy.apply(Event::Unlocked);

        assert!(policy.text_full());
        assert_eq!(policy.state(), TextState::Clipboard);
    }

    #[test]
    fn only_needs_grant_and_restore_failed_offer_the_regrant_action() {
        assert!(TextState::NeedsGrant.offers_regrant());
        assert!(TextState::RestoreFailed.offers_regrant());
        assert!(!TextState::Granted.offers_regrant());
        assert!(!TextState::Unavailable.offers_regrant());
    }
}
