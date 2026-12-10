//! The takeover consent projection.
//!
//! This mirrors the Windows `TakeoverViewModel`: it names the pending request,
//! turns Allow and Deny into actions that carry the core's request id, and
//! keeps the last decision so a repeated state cannot announce it twice. The
//! core still owns the 30-second deadline, the one-request rule and the rate
//! limit; the window only displays the deltas.
//!
//! Allow evicts the current Session (the core does that); Deny leaves it
//! untouched. A refused command is kept as a typed [`Notice`] so the shell can
//! show the core's sentence without parsing it.

use crate::bridge::CommandResult;
use crate::notices::format_notice;
use crate::protocol::{Notice, TakeoverDecision, TakeoverPendingView};
use crate::state::HostState;
use crate::viewmodels::command_failure;

/// What the person chose in the consent dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverAction {
    /// Let the requester take over; the core evicts the current Session.
    Allow { id: String },
    /// Refuse the request; the current Session stays untouched.
    Deny { id: String, reason: Option<String> },
}

impl TakeoverAction {
    /// The request id the action answers.
    pub fn id(&self) -> &str {
        match self {
            Self::Allow { id } | Self::Deny { id, .. } => id,
        }
    }
}

/// A decision the core announced, deduplicated by request id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeoverDecisionNotice {
    pub id: String,
    pub allowed: bool,
    /// The core's reason, or a plain fallback when it supplied none.
    pub text: String,
}

impl TakeoverDecisionNotice {
    fn from_decision(decision: &TakeoverDecision) -> Self {
        let text = match decision.reason.as_deref() {
            Some(reason) if !reason.trim().is_empty() => reason.to_owned(),
            _ if decision.allowed => "The takeover request was allowed.".to_owned(),
            _ => "The takeover request was denied.".to_owned(),
        };
        Self {
            id: decision.id.clone(),
            allowed: decision.allowed,
            text,
        }
    }
}

/// Everything the takeover consent flow shows.
#[derive(Debug, Clone, Default)]
pub struct TakeoverViewModel {
    pending: Option<TakeoverPendingView>,
    decision: Option<TakeoverDecision>,
    last_decision_id: Option<String>,
    last_decision_notice: Option<TakeoverDecisionNotice>,
    new_decision_notice: Option<TakeoverDecisionNotice>,
    failure: Option<Notice>,
}

impl TakeoverViewModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take the core's whole state; the pending request is authoritative.
    pub fn apply_state(&mut self, state: &HostState) {
        self.pending = state.takeover_pending().cloned();

        if let Some(decision) = state.last_takeover_decision() {
            // The core repeats its last decision with every refresh; only an id
            // the window has not announced yet becomes a new notice.
            if self.last_decision_id.as_deref() != Some(decision.id.as_str()) {
                self.last_decision_id = Some(decision.id.clone());
                self.decision = Some(decision.clone());
                let notice = TakeoverDecisionNotice::from_decision(decision);
                self.last_decision_notice = Some(notice.clone());
                self.new_decision_notice = Some(notice);
            }
        }
    }

    /// Forget the pending request, decisions and failure of a stopped core.
    pub fn reset(&mut self) {
        self.pending = None;
        self.decision = None;
        self.last_decision_id = None;
        self.last_decision_notice = None;
        self.new_decision_notice = None;
        self.failure = None;
    }

    /// The request currently waiting for an answer.
    pub fn pending(&self) -> Option<&TakeoverPendingView> {
        self.pending.as_ref()
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn pending_id(&self) -> Option<&str> {
        self.pending.as_ref().map(|pending| pending.id.as_str())
    }

    /// The last decision the core announced.
    pub fn decision(&self) -> Option<&TakeoverDecision> {
        self.decision.as_ref()
    }

    pub fn has_decision(&self) -> bool {
        self.decision.is_some()
    }

    /// The last decision notice, whether or not it was already taken.
    pub fn last_decision_notice(&self) -> Option<&TakeoverDecisionNotice> {
        self.last_decision_notice.as_ref()
    }

    /// Take the new decision notice exactly once.
    ///
    /// Repeated identical state (the core echoes its last decision on every
    /// refresh) does not produce a second notice.
    pub fn take_decision_notice(&mut self) -> Option<TakeoverDecisionNotice> {
        self.new_decision_notice.take()
    }

    /// Allow the pending request. `None` when there is nothing to answer.
    pub fn allow(&self) -> Option<TakeoverAction> {
        self.pending_id()
            .map(|id| TakeoverAction::Allow { id: id.to_owned() })
    }

    /// Deny the pending request without changing the active Session.
    pub fn deny(&self, reason: Option<&str>) -> Option<TakeoverAction> {
        self.pending_id().map(|id| TakeoverAction::Deny {
            id: id.to_owned(),
            reason: reason.map(str::to_owned),
        })
    }

    /// Keep the outcome of the Allow/Deny command the shell sent.
    pub fn record_result(&mut self, result: CommandResult) {
        self.failure = command_failure(&result, "takeover_failed");
    }

    /// A refused Allow/Deny, as a stable code plus the core's sentence.
    pub fn failure(&self) -> Option<&Notice> {
        self.failure.as_ref()
    }

    pub fn has_failure(&self) -> bool {
        self.failure.is_some()
    }

    /// The displayable failure, with the window's template for known codes.
    pub fn failure_text(&self) -> Option<String> {
        self.failure.as_ref().map(format_notice)
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }
}
