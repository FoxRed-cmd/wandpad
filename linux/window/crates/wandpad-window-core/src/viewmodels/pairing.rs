//! The Pair page's projection of the core's offer, pending request and decisions.
//!
//! This mirrors the Windows `PairingViewModel`: the window never starts,
//! cancels, approves or denies anything by itself, and never holds a pairing
//! secret. It asks the core through [`PairingCommands`] and displays the
//! sections and deltas the core broadcasts. The countdown is derived from the
//! core's absolute `expiresAtUnixMs` on every [`PairingViewModel::tick`]; the
//! window never decrements a local timer.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::bridge::{CommandResult, CommandTicket};
use crate::notices::{format_notice, format_template, pairing_reason_template};
use crate::protocol::{
    AdvertisementView, Notice, PairingDecision, PairingOfferView, PendingPairingView,
};
use crate::state::HostState;

/// The reason a denied request sends when the person leaves the entry blank.
pub const DEFAULT_DENY_REASON: &str = "denied_by_user";

/// How long one pairing action waits for the core's reply.
///
/// The window never blocks: each action returns a [`CommandTicket`] the main
/// loop polls.
pub trait PairingCommands: Send + Sync {
    /// Create (or replace) the one-time offer.
    fn start_pairing(&self) -> Option<CommandTicket>;

    /// Cancel the live offer and deny a waiting request.
    fn cancel_pairing(&self) -> Option<CommandTicket>;

    /// Approve the request with this id.
    fn approve_pairing(&self, id: &str) -> Option<CommandTicket>;

    /// Deny the request with this id and the reason the phone receives.
    fn deny_pairing_with(&self, id: &str, reason: Option<&str>) -> Option<CommandTicket>;
}

/// One pairing decision, kept after the core clears the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingNotice {
    /// The core's stable reason code.
    pub code: String,
    /// The core's English reason, used when this window has no template.
    pub message: String,
    /// The phone the decision named.
    pub client_name: String,
}

impl PairingNotice {
    /// The wording for this decision: the window template when the code is
    /// known, otherwise the core's own sentence.
    pub fn text(&self) -> String {
        pairing_reason_template(&self.code)
            .and_then(|template| format_template(template, &[self.client_name.as_str()]))
            .unwrap_or_else(|| self.message.clone())
    }

    fn from_decision(decision: &PairingDecision) -> Self {
        let message = if decision.approved {
            format_template(
                pairing_reason_template("approved").unwrap_or("{0} is paired."),
                &[decision.client_name.as_str()],
            )
            .unwrap_or_else(|| format!("{} is paired", decision.client_name))
        } else {
            decision
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    format!("The pairing request from “{}” ended.", decision.client_name)
                })
        };
        Self {
            code: decision.reason_code.clone(),
            message,
            client_name: decision.client_name.clone(),
        }
    }
}

/// Everything the Pair page shows.
pub struct PairingViewModel {
    commands: Option<Arc<dyn PairingCommands>>,
    advertisement: Option<AdvertisementView>,
    offer: Option<PairingOfferView>,
    pending: Option<PendingPairingView>,
    decision: Option<PairingNotice>,
    last_decision_key: Option<String>,
    failure: Option<Notice>,
    now_unix_ms: u64,
}

impl Default for PairingViewModel {
    fn default() -> Self {
        Self::new()
    }
}

impl PairingViewModel {
    /// A projection with no command channel (used before the Host connects).
    pub fn new() -> Self {
        Self {
            commands: None,
            advertisement: None,
            offer: None,
            pending: None,
            decision: None,
            last_decision_key: None,
            failure: None,
            now_unix_ms: system_now_unix_ms(),
        }
    }

    /// A projection whose actions travel through `commands`.
    pub fn with_commands(commands: Arc<dyn PairingCommands>) -> Self {
        let mut view = Self::new();
        view.commands = Some(commands);
        view
    }

    /// Install or replace the command channel.
    pub fn set_commands(&mut self, commands: Arc<dyn PairingCommands>) {
        self.commands = Some(commands);
    }

    /// Take the core's whole state; every section is authoritative.
    ///
    /// The decision notice is kept until the same request is decided again
    /// with a different outcome: a repeated state projection is not a new
    /// decision.
    pub fn apply_state(&mut self, state: &HostState) {
        self.advertisement = state.advertisement().cloned();
        self.offer = state.pairing_offer().cloned();
        self.pending = state.pairing_pending().cloned();
        self.now_unix_ms = system_now_unix_ms();

        if let Some(decision) = state.last_pairing_decision() {
            let key = decision_key(decision);
            if self.last_decision_key.as_deref() != Some(key.as_str()) {
                self.last_decision_key = Some(key);
                self.decision = Some(PairingNotice::from_decision(decision));
            }
        }
    }

    /// Forget the offer, request, decision and failure of a core that stopped.
    ///
    /// The command channel is kept: it is the startup reconnection handle, not
    /// core state.
    pub fn reset(&mut self) {
        self.advertisement = None;
        self.offer = None;
        self.pending = None;
        self.decision = None;
        self.last_decision_key = None;
        self.failure = None;
        self.now_unix_ms = system_now_unix_ms();
    }

    /// Move the countdown from the system clock and return whole seconds left.
    ///
    /// Partial seconds round up and the value stops at zero. The now value is
    /// not decremented locally, so a suspended machine or a clock change
    /// cannot make the window lie about the core's expiry.
    pub fn tick(&mut self, now_unix_ms: u64) -> u64 {
        self.now_unix_ms = now_unix_ms;
        self.seconds_remaining()
    }

    pub fn advertisement(&self) -> Option<&AdvertisementView> {
        self.advertisement.as_ref()
    }

    pub fn offer(&self) -> Option<&PairingOfferView> {
        self.offer.as_ref()
    }

    pub fn has_offer(&self) -> bool {
        self.offer.is_some()
    }

    /// An offer the window may still show as active.
    pub fn has_live_offer(&self) -> bool {
        self.has_offer() && !self.is_expired()
    }

    /// True once the countdown reached zero, without waiting for the delta.
    pub fn is_expired(&self) -> bool {
        self.offer
            .as_ref()
            .is_some_and(|offer| self.now_unix_ms >= offer.expires_at_unix_ms)
    }

    pub fn uri(&self) -> &str {
        self.offer.as_ref().map_or("", |offer| offer.uri.as_str())
    }

    pub fn code(&self) -> &str {
        self.offer.as_ref().map_or("", |offer| offer.code.as_str())
    }

    pub fn code_display(&self) -> &str {
        self.offer
            .as_ref()
            .map_or("", |offer| offer.code_display.as_str())
    }

    /// The address from the offer, with the advertised address as fallback.
    pub fn host(&self) -> &str {
        self.offer
            .as_ref()
            .map(|offer| offer.host.as_str())
            .filter(|host| !host.is_empty())
            .or_else(|| {
                self.advertisement
                    .as_ref()
                    .map(|advertisement| advertisement.host.as_str())
            })
            .unwrap_or("")
    }

    /// The port from the offer, with the advertised port as fallback.
    pub fn port(&self) -> u16 {
        self.offer
            .as_ref()
            .map(|offer| offer.port)
            .filter(|port| *port > 0)
            .or_else(|| {
                self.advertisement
                    .as_ref()
                    .map(|advertisement| advertisement.port)
            })
            .unwrap_or(0)
    }

    /// The address and port the phone types on the manual path.
    pub fn manual_address(&self) -> String {
        if self.has_manual_address() {
            format!("{}:{}", self.host(), self.port())
        } else {
            String::new()
        }
    }

    pub fn has_manual_address(&self) -> bool {
        !self.host().is_empty() && self.port() > 0
    }

    pub fn expires_at_unix_ms(&self) -> u64 {
        self.offer
            .as_ref()
            .map_or(0, |offer| offer.expires_at_unix_ms)
    }

    /// Whole seconds left, from the last [`PairingViewModel::tick`].
    pub fn seconds_remaining(&self) -> u64 {
        let Some(offer) = self.offer.as_ref() else {
            return 0;
        };
        let Some(remaining) = offer.expires_at_unix_ms.checked_sub(self.now_unix_ms) else {
            return 0;
        };
        remaining.div_ceil(1000)
    }

    pub fn pending(&self) -> Option<&PendingPairingView> {
        self.pending.as_ref()
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The last decision, kept after the core clears the request.
    pub fn decision(&self) -> Option<&PairingNotice> {
        self.decision.as_ref()
    }

    pub fn has_decision(&self) -> bool {
        self.decision.is_some()
    }

    /// The decision's user-visible wording, if a decision was made.
    pub fn decision_notice_text(&self) -> Option<String> {
        self.decision.as_ref().map(PairingNotice::text)
    }

    /// A refused command, as a stable code plus the core's sentence.
    pub fn failure(&self) -> Option<&Notice> {
        self.failure.as_ref()
    }

    pub fn has_failure(&self) -> bool {
        self.failure.is_some()
    }

    /// The failure's user-visible wording.
    pub fn failure_text(&self) -> Option<String> {
        self.failure.as_ref().map(format_notice)
    }

    pub fn clear_failure(&mut self) -> bool {
        self.failure.take().is_some()
    }

    /// Ask the core for a new one-time offer.
    pub fn new_code(&self) -> Option<CommandTicket> {
        self.commands.as_ref()?.start_pairing()
    }

    /// Ask the core to end the current offer.
    pub fn cancel(&self) -> Option<CommandTicket> {
        self.commands.as_ref()?.cancel_pairing()
    }

    /// Approve the request with this id; the core grants its own capabilities.
    pub fn approve(&self, id: &str) -> Option<CommandTicket> {
        self.commands.as_ref()?.approve_pairing(id)
    }

    /// Deny the request with this id and the reason the phone receives.
    ///
    /// An absent or blank reason becomes [`DEFAULT_DENY_REASON`], which is the
    /// code the core also uses when no reason travels.
    pub fn deny(&self, id: &str, reason: Option<&str>) -> Option<CommandTicket> {
        let reason = reason
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .unwrap_or(DEFAULT_DENY_REASON);
        self.commands.as_ref()?.deny_pairing_with(id, Some(reason))
    }

    /// Record the outcome of one command ticket.
    ///
    /// Returns `true` when the displayed failure changed.
    pub fn apply_command_result(&mut self, result: &CommandResult) -> bool {
        let next = match result {
            CommandResult::Ok => None,
            CommandResult::Refused { code, message } => {
                Some(Notice::plain(code.clone(), message.clone()))
            }
            CommandResult::Stopped => Some(Notice::plain(
                "host_stopped",
                "The Host stopped before it answered.",
            )),
            CommandResult::Timeout => Some(Notice::plain(
                "pairing_failed",
                "The Host did not answer in time.",
            )),
            CommandResult::NotAvailable => Some(Notice::plain(
                "host_not_running",
                "Start Wandpad to pair a phone.",
            )),
        };
        let changed = self.failure != next;
        self.failure = next;
        changed
    }
}

/// The current wall clock in Unix milliseconds.
pub fn system_now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn decision_key(decision: &PairingDecision) -> String {
    format!(
        "{}|{}|{}|{}",
        decision.id,
        decision.approved,
        decision.reason_code,
        decision.reason.as_deref().unwrap_or("")
    )
}
