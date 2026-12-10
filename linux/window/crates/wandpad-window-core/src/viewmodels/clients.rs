//! The Clients page's projection of every saved Pairing.
//!
//! This mirrors the Windows `ClientsViewModel`: it exposes the display name,
//! id, capability labels and live `connected` state for each Pairing, and it
//! makes Revoke two-step. `request_revoke` only remembers which phone the
//! person asked about; nothing reaches the core until `confirm_revoke`, and
//! `cancel_revoke` changes nothing. A Pairing that disappears (revoked from
//! another window, or already gone) clears the pending confirmation instead of
//! asking about something that no longer exists.

use crate::bridge::CommandResult;
use crate::notices::{capability_label, format_notice};
use crate::protocol::{Notice, PairingView};
use crate::state::HostState;
use crate::viewmodels::command_failure;

/// One row the Clients page renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientEntry {
    /// The Pairing id, never its secret.
    pub id: String,
    /// The phone's display name.
    pub name: String,
    /// The live connection state from the core's deltas.
    pub connected: bool,
    /// Human capability labels (`pointer`, `keyboard`, `media`).
    pub capabilities: Vec<String>,
}

impl ClientEntry {
    fn from_pairing(pairing: &PairingView) -> Self {
        Self {
            id: pairing.id.clone(),
            name: pairing.name.clone(),
            connected: pairing.connected,
            capabilities: pairing
                .capabilities
                .iter()
                .map(|capability| {
                    capability_label(capability.as_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| capability.as_str().to_owned())
                })
                .collect(),
        }
    }

    /// The capability line, or an explicit "no capabilities" wording.
    pub fn capability_summary(&self) -> String {
        if self.capabilities.is_empty() {
            "No capabilities".to_owned()
        } else {
            self.capabilities.join(", ")
        }
    }

    /// The state word the page shows beside the name.
    pub fn state_label(&self) -> &'static str {
        if self.connected {
            "Connected"
        } else {
            "Paired"
        }
    }
}

/// The Clients page's view model.
#[derive(Debug, Clone, Default)]
pub struct ClientsViewModel {
    pairings: Vec<PairingView>,
    entries: Vec<ClientEntry>,
    pending_revoke: Option<PairingView>,
    failure: Option<Notice>,
}

impl ClientsViewModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take the Pairings section from a snapshot or a delta.
    pub fn apply_state(&mut self, state: &HostState) {
        self.pairings = state.pairings().to_vec();
        self.entries = self
            .pairings
            .iter()
            .map(ClientEntry::from_pairing)
            .collect();

        // The phone may have been revoked elsewhere while the confirmation was
        // open; never keep asking about a Pairing that no longer exists.
        if self
            .pending_revoke
            .as_ref()
            .is_some_and(|pending| !self.pairings.iter().any(|pairing| pairing.id == pending.id))
        {
            self.pending_revoke = None;
        }
    }

    /// Forget the Pairings, pending revoke and failure of a stopped core.
    pub fn reset(&mut self) {
        self.pairings.clear();
        self.entries.clear();
        self.pending_revoke = None;
        self.failure = None;
    }

    /// Every saved Pairing, exactly as the core sent it.
    pub fn pairings(&self) -> &[PairingView] {
        &self.pairings
    }

    /// The rows the page renders.
    pub fn entries(&self) -> &[ClientEntry] {
        &self.entries
    }

    pub fn has_pairings(&self) -> bool {
        !self.pairings.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.pairings.is_empty()
    }

    /// The empty state's heading.
    pub fn empty_state_title(&self) -> &'static str {
        "No paired Clients yet"
    }

    /// The empty state's explanation: a phone appears only after pairing.
    pub fn empty_state_text(&self) -> &'static str {
        "A phone appears here after it is paired from the Pair page."
    }

    /// Remember which Pairing the person asked to revoke. Sends nothing.
    pub fn request_revoke(&mut self, id: &str) -> bool {
        let Some(pairing) = self
            .pairings
            .iter()
            .find(|pairing| pairing.id == id)
            .cloned()
        else {
            return false;
        };
        self.pending_revoke = Some(pairing);
        true
    }

    /// The Pairing a confirmation is asking about.
    pub fn pending_revoke(&self) -> Option<&PairingView> {
        self.pending_revoke.as_ref()
    }

    pub fn pending_revoke_id(&self) -> Option<&str> {
        self.pending_revoke
            .as_ref()
            .map(|pairing| pairing.id.as_str())
    }

    pub fn has_pending_revoke(&self) -> bool {
        self.pending_revoke.is_some()
    }

    /// Dismiss the confirmation without sending anything.
    pub fn cancel_revoke(&mut self) {
        self.pending_revoke = None;
    }

    /// Take the confirmed Pairing id so the shell sends exactly one revoke.
    ///
    /// `None` means there was no confirmation or it was already consumed.
    pub fn confirm_revoke(&mut self) -> Option<String> {
        self.pending_revoke.take().map(|pairing| pairing.id)
    }

    /// Keep the outcome of the revoke command the shell sent.
    pub fn record_result(&mut self, result: CommandResult) {
        self.failure = command_failure(&result, "pairing_timeout");
    }

    /// A refused revoke, as a stable code plus the core's sentence.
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
