//! The window's one serialized dialog lane.
//!
//! Pairing consent, takeover consent, the revoke confirmation and About all
//! share one lane: a second request waits instead of stacking, a duplicate key
//! cannot open twice, and a request that disappears from core state (the phone
//! gave up, the offer expired, the Pairing was revoked elsewhere) is removed
//! rather than shown stale.

use crate::protocol::{PairingView, PendingPairingView, TakeoverPendingView};
use crate::state::HostState;

/// What a queued dialog asks the person at the Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    PairingConsent,
    TakeoverConsent,
    RevokeConfirm,
    About,
}

/// The data a dialog names. The variant is the kind, so a pairing request can
/// never carry a takeover payload or an absent one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogPayload {
    Pairing(PendingPairingView),
    Takeover(TakeoverPendingView),
    Revoke(PairingView),
    About,
}

/// One dialog the shell should show, with the data it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogRequest {
    pub key: String,
    pub payload: DialogPayload,
}

impl DialogRequest {
    fn new(key: String, payload: DialogPayload) -> Self {
        Self { key, payload }
    }

    pub fn pairing(pending: PendingPairingView) -> Self {
        Self::new(pairing_key(&pending.id), DialogPayload::Pairing(pending))
    }

    pub fn takeover(pending: TakeoverPendingView) -> Self {
        Self::new(takeover_key(&pending.id), DialogPayload::Takeover(pending))
    }

    pub fn revoke(pairing: PairingView) -> Self {
        Self::new(revoke_key(&pairing.id), DialogPayload::Revoke(pairing))
    }

    pub fn about() -> Self {
        Self::new(ABOUT_KEY.to_owned(), DialogPayload::About)
    }

    /// What the request asks the person at the Host.
    pub fn kind(&self) -> DialogKind {
        match self.payload {
            DialogPayload::Pairing(_) => DialogKind::PairingConsent,
            DialogPayload::Takeover(_) => DialogKind::TakeoverConsent,
            DialogPayload::Revoke(_) => DialogKind::RevokeConfirm,
            DialogPayload::About => DialogKind::About,
        }
    }

    /// The lane key; the shell completes or drops the dialog by this key.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The pending pairing request, when this is a pairing consent.
    pub fn pairing_request(&self) -> Option<&PendingPairingView> {
        match &self.payload {
            DialogPayload::Pairing(pending) => Some(pending),
            _ => None,
        }
    }

    /// The pending takeover request, when this is a takeover consent.
    pub fn takeover_request(&self) -> Option<&TakeoverPendingView> {
        match &self.payload {
            DialogPayload::Takeover(pending) => Some(pending),
            _ => None,
        }
    }

    /// The saved Pairing, when this is a revoke confirmation.
    pub fn revoke_pairing(&self) -> Option<&PairingView> {
        match &self.payload {
            DialogPayload::Revoke(pairing) => Some(pairing),
            _ => None,
        }
    }
}

/// The key of a pairing-consent dialog.
pub fn pairing_key(id: &str) -> String {
    format!("pairing:{id}")
}

/// The key of a takeover-consent dialog.
pub fn takeover_key(id: &str) -> String {
    format!("takeover:{id}")
}

/// The key of a revoke-confirmation dialog.
pub fn revoke_key(id: &str) -> String {
    format!("revoke:{id}")
}

/// The key of the About dialog.
pub const ABOUT_KEY: &str = "about";

/// The shell's one dialog lane.
#[derive(Debug, Default)]
pub struct DialogQueue {
    pending: Vec<DialogRequest>,
    current: Option<DialogRequest>,
}

impl DialogQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// The dialog currently shown, if any.
    pub fn current(&self) -> Option<&DialogRequest> {
        self.current.as_ref()
    }

    /// Requests waiting behind the current dialog, in arrival order.
    pub fn pending(&self) -> &[DialogRequest] {
        &self.pending
    }

    /// Whether a key is current or still waiting.
    pub fn contains(&self, key: &str) -> bool {
        self.current
            .as_ref()
            .is_some_and(|request| request.key == key)
            || self.pending.iter().any(|request| request.key == key)
    }

    /// Queue a request unless its key is already current or waiting.
    pub fn enqueue(&mut self, request: DialogRequest) -> bool {
        if self.contains(&request.key) {
            return false;
        }
        self.pending.push(request);
        true
    }

    /// Start the next request when no dialog is open.
    ///
    /// Returns the current request (the one already open, or the one just
    /// started), or `None` when the lane is empty.
    pub fn dequeue(&mut self) -> Option<&DialogRequest> {
        if self.current.is_none() && !self.pending.is_empty() {
            self.current = Some(self.pending.remove(0));
        }
        self.current.as_ref()
    }

    /// Mark a request finished and free the lane for the next one.
    pub fn complete(&mut self, key: &str) -> bool {
        if self.current.as_ref().map(|request| request.key.as_str()) != Some(key) {
            return false;
        }
        self.current = None;
        true
    }

    /// Drop every queued and current request.
    ///
    /// Used when the core stops: the dialog lane belongs to that connection,
    /// so its requests must not reappear behind the unavailable card.
    pub fn clear(&mut self) {
        self.pending.clear();
        self.current = None;
    }

    /// Drop a request that no longer exists.
    ///
    /// A current dialog is cleared for the shell to hide; the queue only stops
    /// tracking it.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.pending.len();
        self.pending.retain(|request| request.key != key);
        let mut removed = self.pending.len() != before;
        if self
            .current
            .as_ref()
            .is_some_and(|request| request.key == key)
        {
            self.current = None;
            removed = true;
        }
        removed
    }
}

/// Turns core state into queued dialogs, independent of the page on screen.
#[derive(Debug, Default)]
pub struct DialogCoordinator {
    pairing_pending_id: Option<String>,
    takeover_pending_id: Option<String>,
    queue: DialogQueue,
}

impl DialogCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// The one dialog lane the shell drains.
    pub fn queue(&self) -> &DialogQueue {
        &self.queue
    }

    /// The mutable lane, for the shell to complete or remove a dialog.
    pub fn queue_mut(&mut self) -> &mut DialogQueue {
        &mut self.queue
    }

    /// Apply the core's current state and reconcile the dialog lane.
    pub fn apply_state(&mut self, state: &HostState) {
        self.sync_pairing(state.pairing_pending());
        self.sync_takeover(state.takeover_pending());
        self.sync_revoke(state.pairings());
    }

    /// Forget the lane when the core connection is gone.
    pub fn reset(&mut self) {
        self.pairing_pending_id = None;
        self.takeover_pending_id = None;
        self.queue.clear();
    }

    /// Queue About through the same lane so it cannot stack on a consent dialog.
    pub fn request_about(&mut self) -> bool {
        self.queue.enqueue(DialogRequest::about())
    }

    /// Queue the revoke confirmation for one saved Pairing.
    pub fn request_revoke(&mut self, pairing: PairingView) -> bool {
        self.queue.enqueue(DialogRequest::revoke(pairing))
    }

    fn sync_pairing(&mut self, pending: Option<&PendingPairingView>) {
        let key = pending.map(|pending| pairing_key(&pending.id));
        if key == self.pairing_pending_id {
            return;
        }
        if let Some(previous) = self.pairing_pending_id.take() {
            self.queue.remove(&previous);
        }
        self.pairing_pending_id = key.clone();
        if let Some(pending) = pending {
            self.queue.enqueue(DialogRequest::pairing(pending.clone()));
        }
    }

    fn sync_takeover(&mut self, pending: Option<&TakeoverPendingView>) {
        let key = pending.map(|pending| takeover_key(&pending.id));
        if key == self.takeover_pending_id {
            return;
        }
        if let Some(previous) = self.takeover_pending_id.take() {
            self.queue.remove(&previous);
        }
        self.takeover_pending_id = key.clone();
        if let Some(pending) = pending {
            self.queue.enqueue(DialogRequest::takeover(pending.clone()));
        }
    }

    /// Drop a revoke confirmation whose Pairing no longer exists in core state.
    fn sync_revoke(&mut self, pairings: &[PairingView]) {
        let stale: Vec<String> = self
            .queue
            .current
            .iter()
            .chain(self.queue.pending.iter())
            .filter_map(|request| match &request.payload {
                DialogPayload::Revoke(pairing)
                    if !pairings.iter().any(|entry| entry.id == pairing.id) =>
                {
                    Some(request.key.clone())
                }
                _ => None,
            })
            .collect();
        for key in stale {
            self.queue.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::HostSnapshot;

    fn pending(id: &str, name: &str) -> PendingPairingView {
        PendingPairingView {
            id: id.to_owned(),
            client_name: name.to_owned(),
            remote: "192.168.1.11".to_owned(),
        }
    }

    fn takeover(id: &str) -> TakeoverPendingView {
        TakeoverPendingView {
            id: id.to_owned(),
            requester: "Phone C".to_owned(),
            active_client: "Phone B".to_owned(),
            remote: "192.168.1.12".to_owned(),
            expires_in_secs: 29,
            expires_at_unix_ms: 1_765_000_030_000,
        }
    }

    fn pairing(id: &str, name: &str) -> PairingView {
        PairingView {
            id: id.to_owned(),
            name: name.to_owned(),
            capabilities: Vec::new(),
            connected: true,
        }
    }

    fn snapshot() -> HostSnapshot {
        let text = std::fs::read_to_string(fixture("snapshot.json")).unwrap();
        let message: crate::protocol::ServerMessage = serde_json::from_str(&text).unwrap();
        let crate::protocol::ServerMessage::Snapshot { state, .. } = message else {
            panic!("snapshot fixture is a snapshot")
        };
        *state
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../protocol/ipc/fixtures")
            .join(name)
    }

    fn state_with(
        pairing_pending: Option<PendingPairingView>,
        takeover_pending: Option<TakeoverPendingView>,
        pairings: Vec<PairingView>,
    ) -> HostState {
        let mut state = HostState::new();
        let mut snapshot = snapshot();
        snapshot.pairing_pending = pairing_pending;
        snapshot.takeover_pending = takeover_pending;
        snapshot.pairings = pairings;
        assert!(state.apply(&crate::protocol::ServerMessage::Snapshot {
            proto: 1,
            revision: 7,
            state: Box::new(snapshot),
        }));
        state
    }

    #[test]
    fn the_same_request_cannot_stack_twice() {
        let mut queue = DialogQueue::new();
        let request = DialogRequest::pairing(pending("request-1", "Phone B"));
        assert!(queue.enqueue(request));
        assert!(!queue.enqueue(DialogRequest::pairing(pending("request-1", "Phone B"))));
        assert_eq!(
            queue.dequeue().map(|request| request.kind()),
            Some(DialogKind::PairingConsent)
        );
        assert!(!queue.enqueue(DialogRequest::pairing(pending("request-1", "Phone B"))));
        assert!(queue.pending().is_empty());
    }

    #[test]
    fn a_second_request_waits_until_the_first_is_finished() {
        let mut queue = DialogQueue::new();
        queue.enqueue(DialogRequest::pairing(pending("request-1", "Phone B")));
        queue.enqueue(DialogRequest::pairing(pending("request-2", "Phone C")));
        assert_eq!(
            queue.dequeue().map(|request| request.key.clone()),
            Some("pairing:request-1".to_owned())
        );
        assert_eq!(
            queue.dequeue().map(|request| request.key.clone()),
            Some("pairing:request-1".to_owned())
        );
        assert!(queue.complete("pairing:request-1"));
        assert_eq!(
            queue.dequeue().map(|request| request.key.clone()),
            Some("pairing:request-2".to_owned())
        );
        assert!(queue.complete("pairing:request-2"));
        assert!(queue.dequeue().is_none());
    }

    #[test]
    fn a_request_that_disappears_is_removed_instead_of_shown_stale() {
        let mut queue = DialogQueue::new();
        queue.enqueue(DialogRequest::pairing(pending("request-1", "Phone B")));
        assert!(queue.remove("pairing:request-1"));
        assert!(!queue.contains("pairing:request-1"));
        assert!(queue.dequeue().is_none());
    }

    #[test]
    fn takeover_and_about_share_the_same_lane() {
        let mut queue = DialogQueue::new();
        queue.enqueue(DialogRequest::takeover(takeover("1")));
        queue.enqueue(DialogRequest::about());
        assert_eq!(
            queue.dequeue().map(|request| request.kind()),
            Some(DialogKind::TakeoverConsent)
        );
        queue.complete("takeover:1");
        assert_eq!(
            queue.dequeue().map(|request| request.kind()),
            Some(DialogKind::About)
        );
    }

    #[test]
    fn a_second_takeover_waits_behind_the_first_and_never_stacks() {
        let mut queue = DialogQueue::new();
        assert!(queue.enqueue(DialogRequest::takeover(takeover("1"))));
        assert!(queue.enqueue(DialogRequest::takeover(takeover("2"))));
        assert_eq!(
            queue.dequeue().map(|request| request.key.clone()),
            Some("takeover:1".to_owned())
        );
        assert_eq!(queue.pending().len(), 1);
        assert_eq!(queue.pending()[0].key, "takeover:2");
        assert!(queue.complete("takeover:1"));
        assert_eq!(
            queue.dequeue().map(|request| request.key.clone()),
            Some("takeover:2".to_owned())
        );
    }

    #[test]
    fn the_same_takeover_cannot_stack_twice() {
        let mut queue = DialogQueue::new();
        assert!(queue.enqueue(DialogRequest::takeover(takeover("1"))));
        assert!(!queue.enqueue(DialogRequest::takeover(takeover("1"))));
        queue.dequeue();
        assert!(!queue.enqueue(DialogRequest::takeover(takeover("1"))));
        assert!(queue.pending().is_empty());
    }

    #[test]
    fn the_same_revoke_cannot_stack_twice() {
        let mut queue = DialogQueue::new();
        assert!(queue.enqueue(DialogRequest::revoke(pairing("pair-1", "Phone A"))));
        assert!(!queue.enqueue(DialogRequest::revoke(pairing("pair-1", "Phone A"))));
        assert_eq!(queue.pending().len(), 1);
    }

    #[test]
    fn a_pending_request_is_queued_from_core_state_not_from_a_page() {
        let state = state_with(Some(pending("request-1", "Phone B")), None, Vec::new());
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state);

        let request = coordinator.queue_mut().dequeue().expect("queued");
        assert_eq!(request.kind(), DialogKind::PairingConsent);
        assert_eq!(request.pairing_request().unwrap().client_name, "Phone B");
        assert_eq!(request.pairing_request().unwrap().remote, "192.168.1.11");
    }

    #[test]
    fn repeating_the_same_state_does_not_open_a_second_dialog() {
        let state = state_with(Some(pending("request-1", "Phone B")), None, Vec::new());
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state);
        coordinator.apply_state(&state);
        coordinator.apply_state(&state);
        assert_eq!(coordinator.queue().pending().len(), 1);
    }

    #[test]
    fn a_request_that_clears_is_removed_from_the_lane() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            Vec::new(),
        ));
        coordinator.queue_mut().dequeue();
        coordinator.apply_state(&state_with(None, None, Vec::new()));
        assert!(coordinator.queue().current().is_none());
        assert!(coordinator.queue().pending().is_empty());
    }

    #[test]
    fn about_goes_through_the_same_lane() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            Vec::new(),
        ));
        assert!(coordinator.request_about());
        assert!(!coordinator.request_about(), "About cannot stack on itself");
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::PairingConsent)
        );
        coordinator.queue_mut().complete("pairing:request-1");
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::About)
        );
    }

    #[test]
    fn a_takeover_arriving_behind_a_pairing_waits_and_is_not_lost() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            Some(takeover("takeover-1")),
            Vec::new(),
        ));
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::PairingConsent)
        );
        assert_eq!(coordinator.queue().pending().len(), 1);
        assert_eq!(coordinator.queue().pending()[0].key, "takeover:takeover-1");

        coordinator.queue_mut().complete("pairing:request-1");
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::TakeoverConsent)
        );

        // Losing the underlying request drops it rather than showing stale text.
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            Vec::new(),
        ));
        assert!(coordinator.queue().current().is_none());
    }

    #[test]
    fn a_consent_arriving_while_a_revoke_is_queued_waits_and_is_not_lost() {
        let mut coordinator = DialogCoordinator::new();
        assert!(coordinator.request_revoke(pairing("pair-1", "Phone A")));
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            vec![pairing("pair-1", "Phone A")],
        ));
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::RevokeConfirm)
        );
        assert_eq!(coordinator.queue().pending().len(), 1);
        assert_eq!(coordinator.queue().pending()[0].key, "pairing:request-1");
        assert!(coordinator.queue_mut().complete("revoke:pair-1"));
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.kind()),
            Some(DialogKind::PairingConsent)
        );
    }

    #[test]
    fn a_revoke_for_a_pairing_that_is_gone_is_removed_from_the_lane() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.request_revoke(pairing("pair-1", "Phone A"));
        coordinator.queue_mut().dequeue();
        coordinator.apply_state(&state_with(None, None, Vec::new()));
        assert!(coordinator.queue().current().is_none());
        assert!(
            coordinator
                .queue()
                .pending()
                .iter()
                .all(|request| request.kind() != DialogKind::RevokeConfirm)
        );
    }

    #[test]
    fn a_pairing_request_frees_the_lane_once_the_core_decides() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            Vec::new(),
        ));

        let request = coordinator
            .queue_mut()
            .dequeue()
            .expect("the pairing request opens")
            .clone();
        assert_eq!(request.kind(), DialogKind::PairingConsent);
        assert_eq!(request.key, "pairing:request-1");
        assert_eq!(request.pairing_request().unwrap().id, "request-1");
        assert_eq!(request.pairing_request().unwrap().client_name, "Phone B");
        assert_eq!(request.pairing_request().unwrap().remote, "192.168.1.11");

        // The core's decision clears the request from state; the lane drops it
        // and is free for the next dialog.
        coordinator.apply_state(&state_with(None, None, Vec::new()));
        assert!(coordinator.queue().current().is_none());
        assert!(coordinator.queue().pending().is_empty());
        assert!(!coordinator.queue_mut().complete(&request.key));
    }

    #[test]
    fn a_second_pairing_request_waits_for_the_first_decision() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            None,
            Vec::new(),
        ));
        coordinator.queue_mut().dequeue();
        coordinator.apply_state(&state_with(
            Some(pending("request-2", "Phone C")),
            None,
            Vec::new(),
        ));

        // The replaced request is no longer current, and the new one waits
        // rather than stacking a second modal.
        assert!(coordinator.queue().current().is_none());
        assert_eq!(coordinator.queue().pending().len(), 1);
        assert_eq!(coordinator.queue().pending()[0].key, "pairing:request-2");
        assert_eq!(
            coordinator
                .queue_mut()
                .dequeue()
                .map(|request| request.key.clone()),
            Some("pairing:request-2".to_owned())
        );
        assert!(coordinator.queue_mut().complete("pairing:request-2"));
    }

    #[test]
    fn a_request_kind_comes_from_its_payload() {
        let pairing_request = DialogRequest::pairing(pending("request-1", "Phone B"));
        assert_eq!(pairing_request.kind(), DialogKind::PairingConsent);
        assert_eq!(pairing_request.key(), "pairing:request-1");
        assert_eq!(
            pairing_request
                .pairing_request()
                .map(|pending| pending.id.as_str()),
            Some("request-1")
        );
        assert!(pairing_request.takeover_request().is_none());
        assert!(pairing_request.revoke_pairing().is_none());

        let takeover = DialogRequest::takeover(takeover("takeover-1"));
        assert_eq!(takeover.kind(), DialogKind::TakeoverConsent);
        assert!(takeover.takeover_request().is_some());
        assert!(takeover.pairing_request().is_none());

        let revoke = DialogRequest::revoke(pairing("pair-1", "Phone A"));
        assert_eq!(revoke.kind(), DialogKind::RevokeConfirm);
        assert!(revoke.revoke_pairing().is_some());

        let about = DialogRequest::about();
        assert_eq!(about.kind(), DialogKind::About);
        assert_eq!(about.key(), ABOUT_KEY);
        assert!(about.pairing_request().is_none());
    }

    #[test]
    fn a_core_reset_clears_queued_and_current_requests() {
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&state_with(
            Some(pending("request-1", "Phone B")),
            Some(takeover("takeover-1")),
            Vec::new(),
        ));
        coordinator.queue_mut().dequeue();
        assert!(coordinator.queue().current().is_some());
        assert!(!coordinator.queue().pending().is_empty());

        coordinator.reset();

        assert!(coordinator.queue().current().is_none());
        assert!(coordinator.queue().pending().is_empty());
    }

    #[test]
    fn host_state_sections_are_not_required_for_dialog_work() {
        // Guards against the dialog lane quietly depending on a connected Host:
        // an empty projection has no pending request and clears everything.
        let mut coordinator = DialogCoordinator::new();
        coordinator.apply_state(&HostState::new());
        assert!(coordinator.queue().current().is_none());
        assert!(coordinator.queue().pending().is_empty());
        assert!(coordinator.request_about());
    }
}
