//! Who owns the one live Session, and confirmed takeover.
//!
//! The Host allows exactly one authenticated Session at a time. A second
//! paired Client is told the Host is busy; it may ask to take over, but only
//! the person at the Host window can allow that. Allowing ends the current
//! Session with an [`Eviction`] carrying a human-readable reason, and only
//! then admits the requester. Denying leaves the old Session untouched.
//!
//! This module is transport-free on purpose: the WebSocket server in
//! [`crate::net`] drives the handshake and the state, and the Host window
//! resolves pending requests over the local channel. Nothing here touches a
//! socket.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, watch};

/// How far back takeover attempts count for the per-Pairing rate limit.
pub const TAKEOVER_WINDOW: Duration = Duration::from_secs(60);
/// Requests one Pairing may make inside [`TAKEOVER_WINDOW`].
pub const MAX_TAKEOVER_REQUESTS: usize = 3;
/// How long the Host window has to answer one request.
pub const TAKEOVER_DECISION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a Client may sit on `busy` and then ask for a takeover.
pub const BUSY_WAIT: Duration = Duration::from_secs(60);

/// A Session that currently owns the Host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSession {
    /// Unique for this process; a reconnecting Client gets a new value.
    pub id: u64,
    /// The persisted Pairing behind this Session.
    pub pairing_id: String,
    /// The Client name the Host window shows.
    pub client_name: String,
}

/// What a freshly authenticated connection may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// It owns the Host and must be released when its socket ends.
    ///
    /// `superseded` names a stale Session of the same Pairing that was evicted
    /// by this reconnect; the caller waits for it to stop before it starts the
    /// new worker, so the old queue cannot inject after the switch.
    Admitted {
        session_id: u64,
        superseded: Option<u64>,
    },
    /// Another Session is active; the Client is told why and may ask to take
    /// over.
    Busy { reason: String },
}

/// Why a Session was evicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvictionCode {
    /// Another Client took over after the Host window allowed it.
    Takeover,
    /// The same Pairing reconnected and superseded its stale Session.
    Reconnected,
}

/// The outcome of one `takeover{request:true}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestOutcome {
    /// The Host window is now asking the user.
    Pending {
        request_id: String,
        expires_at: Instant,
    },
    /// The request was refused before the window saw it (rate limit or a
    /// different request already waiting).
    Denied { reason: String },
}

/// A request waiting for Allow/Deny in the Host window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeoverRequest {
    /// Opaque id used by Allow/Deny.
    pub id: String,
    /// The Pairing asking for the Host.
    pub pairing_id: String,
    /// The name shown in the window.
    pub client_name: String,
    /// Where the request came from, for the window.
    pub remote: IpAddr,
    /// Who currently owns the Host, so the window can say who would be lost.
    pub active_client: String,
}

/// What the waiting connection observes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverDecision {
    /// The old Session must end with `reason` and this Session may start.
    Allowed {
        session_id: u64,
        reason: String,
        /// The Session that must stop before the requester may inject.
        evicted_session_id: u64,
    },
    /// The old Session stays; the requester is told `reason`.
    Denied { reason: String },
}

/// A targeted "your Session is over" notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eviction {
    /// The Session that must end.
    pub session_id: u64,
    /// Why, shown to the evicted Client and in the Host log.
    pub reason: String,
    /// A stable code for the Client and tests.
    pub code: EvictionCode,
}

/// A takeover state change a subscriber may push without polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverEvent {
    /// The active Session changed (started, ended, or was replaced).
    ActiveChanged,
    /// A client asked to take over and the window should ask the user.
    Requested {
        id: String,
        client_name: String,
        active_client: String,
    },
    /// The request was allowed, denied, expired, or withdrawn.
    Decided {
        id: String,
        client_name: String,
        allowed: bool,
        reason: Option<String>,
    },
}

#[derive(Debug)]
struct PendingTakeover {
    request: TakeoverRequest,
    expires_at: Instant,
}

#[derive(Debug, Default)]
struct Attempts {
    at: Vec<Instant>,
}

#[derive(Debug, Default)]
struct State {
    next_session: u64,
    active: Option<ActiveSession>,
    pending: Option<PendingTakeover>,
    decisions: HashMap<String, TakeoverDecision>,
    /// Sessions whose teardown has completed. A takeover waits for the
    /// evicted Session to appear here before the new owner starts.
    stopped: HashSet<u64>,
    attempts: HashMap<String, Attempts>,
}

/// The Host's one-Session policy and takeover arbitration.
pub struct Arbiter {
    state: Mutex<State>,
    /// A version counter, not a one-shot notification: a decision posted while
    /// no waiter is registered is still observed on the next `changed()`.
    decided: watch::Sender<u64>,
    evictions: broadcast::Sender<Eviction>,
    changes: broadcast::Sender<TakeoverEvent>,
}

impl Default for Arbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Arbiter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        formatter
            .debug_struct("Arbiter")
            .field("active", &state.active)
            .field("pending", &state.pending.as_ref().map(|p| &p.request))
            .finish()
    }
}

impl Arbiter {
    /// An arbiter with no Session and no pending request.
    pub fn new() -> Self {
        let (evictions, _) = broadcast::channel(16);
        let (changes, _) = broadcast::channel(32);
        let (decided, _) = watch::channel(0u64);
        Self {
            state: Mutex::new(State::default()),
            decided,
            evictions,
            changes,
        }
    }

    /// Observe active-Session and takeover-request changes.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<TakeoverEvent> {
        self.changes.subscribe()
    }

    fn publish(&self, event: TakeoverEvent) {
        let _ = self.changes.send(event);
    }

    /// Admit a connection that already proved its Pairing secret.
    ///
    /// A reconnect from the same Pairing is the same Client coming back: its
    /// stale Session (still alive until the silence timeout) is superseded
    /// instead of being reported as a second Client. A different Pairing stays
    /// on the busy/takeover path.
    pub fn admit(&self, pairing_id: &str, client_name: &str) -> Admission {
        let mut state = self.lock();
        let mut superseded = None;
        let mut eviction = None;
        let mut denied_pending = None;
        if let Some(active) = state.active.clone() {
            if active.pairing_id != pairing_id {
                return Admission::Busy {
                    reason: format!(
                        "the Host already has an active Session from {}",
                        active.client_name
                    ),
                };
            }
            superseded = Some(active.id);
            eviction = Some(Eviction {
                session_id: active.id,
                reason: format!("reconnected from the same Pairing ({client_name})"),
                code: EvictionCode::Reconnected,
            });
        }
        state.next_session += 1;
        let session_id = state.next_session;
        state.active = Some(ActiveSession {
            id: session_id,
            pairing_id: pairing_id.to_owned(),
            client_name: client_name.to_owned(),
        });
        if superseded.is_some()
            && let Some(pending) = state.pending.take()
        {
            // A takeover request aimed at the stale Session is no longer a
            // meaningful question once its own Pairing came back.
            denied_pending = Some((
                pending.request.id.clone(),
                pending.request.client_name.clone(),
            ));
            self.settle(
                &mut state,
                &pending.request.id,
                TakeoverDecision::Denied {
                    reason: "the Host reconnected with the same Pairing".to_owned(),
                },
            );
        }
        drop(state);
        if let Some(eviction) = eviction {
            let _ = self.evictions.send(eviction);
        }
        if let Some((id, client_name)) = denied_pending {
            self.publish(TakeoverEvent::Decided {
                id,
                client_name,
                allowed: false,
                reason: Some("the Host reconnected with the same Pairing".to_owned()),
            });
        }
        self.publish(TakeoverEvent::ActiveChanged);
        Admission::Admitted {
            session_id,
            superseded,
        }
    }

    /// The Session that currently owns the Host, if any.
    pub fn active(&self) -> Option<ActiveSession> {
        self.lock().active.clone()
    }

    /// Whether `session_id` still owns the Host.
    pub fn is_active(&self, session_id: u64) -> bool {
        self.lock()
            .active
            .as_ref()
            .is_some_and(|active| active.id == session_id)
    }

    /// Ask the window to allow `client_name` to replace the active Session.
    pub fn request_takeover(
        &self,
        pairing_id: &str,
        client_name: &str,
        remote: IpAddr,
        now: Instant,
    ) -> RequestOutcome {
        let mut state = self.lock();
        let Some(active) = state.active.clone() else {
            return RequestOutcome::Denied {
                reason: "the Host is no longer busy".to_owned(),
            };
        };

        // A repeated request from the same Pairing is the same pending
        // question; it must not spam the window or consume the budget.
        if let Some(pending) = &state.pending {
            if pending.request.pairing_id == pairing_id {
                return RequestOutcome::Pending {
                    request_id: pending.request.id.clone(),
                    expires_at: pending.expires_at,
                };
            }
            return RequestOutcome::Denied {
                reason: "another takeover request is already waiting in the Host window".to_owned(),
            };
        }

        let attempts = state.attempts.entry(pairing_id.to_owned()).or_default();
        attempts
            .at
            .retain(|at| now.saturating_duration_since(*at) < TAKEOVER_WINDOW);
        if attempts.at.len() >= MAX_TAKEOVER_REQUESTS {
            return RequestOutcome::Denied {
                reason: "too many takeover requests; wait a minute and try again".to_owned(),
            };
        }
        attempts.at.push(now);

        let request = TakeoverRequest {
            id: crate::pairing::fresh_nonce(),
            pairing_id: pairing_id.to_owned(),
            client_name: client_name.to_owned(),
            remote,
            active_client: active.client_name,
        };
        let expires_at = now + TAKEOVER_DECISION_TIMEOUT;
        state.pending = Some(PendingTakeover {
            request: request.clone(),
            expires_at,
        });
        drop(state);
        self.wake();
        self.publish(TakeoverEvent::Requested {
            id: request.id.clone(),
            client_name: request.client_name.clone(),
            active_client: request.active_client.clone(),
        });
        RequestOutcome::Pending {
            request_id: request.id,
            expires_at,
        }
    }

    /// The request currently shown in the Host window.
    pub fn pending(&self) -> Option<TakeoverRequest> {
        self.lock()
            .pending
            .as_ref()
            .map(|pending| pending.request.clone())
    }

    /// Allow a waiting request: the old Session is evicted and the requester
    /// becomes the active Session once it consumes the decision.
    pub fn allow(&self, request_id: &str) -> Result<TakeoverDecision, String> {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return Err("the takeover request is no longer waiting".to_owned());
        };
        if pending.request.id != request_id {
            state.pending = Some(pending);
            return Err("the takeover request is no longer waiting".to_owned());
        }
        let Some(old) = state.active.clone() else {
            let decision = TakeoverDecision::Denied {
                reason: "the Host is no longer busy".to_owned(),
            };
            let (id, client_name) = (
                pending.request.id.clone(),
                pending.request.client_name.clone(),
            );
            self.settle(&mut state, request_id, decision.clone());
            drop(state);
            self.publish(TakeoverEvent::Decided {
                id,
                client_name,
                allowed: false,
                reason: Some("the Host is no longer busy".to_owned()),
            });
            self.publish(TakeoverEvent::ActiveChanged);
            return Ok(decision);
        };

        let reason = format!("taken over by {}", pending.request.client_name);
        let (request_id_owned, requester) = (
            pending.request.id.clone(),
            pending.request.client_name.clone(),
        );
        state.next_session += 1;
        let session_id = state.next_session;
        state.active = Some(ActiveSession {
            id: session_id,
            pairing_id: pending.request.pairing_id,
            client_name: pending.request.client_name,
        });
        let decision = TakeoverDecision::Allowed {
            session_id,
            reason: reason.clone(),
            evicted_session_id: old.id,
        };
        self.settle(&mut state, request_id, decision.clone());
        drop(state);
        let reason_for_event = reason.clone();
        let _ = self.evictions.send(Eviction {
            session_id: old.id,
            reason,
            code: EvictionCode::Takeover,
        });
        self.publish(TakeoverEvent::Decided {
            id: request_id_owned,
            client_name: requester,
            allowed: true,
            reason: Some(reason_for_event),
        });
        self.publish(TakeoverEvent::ActiveChanged);
        Ok(decision)
    }

    /// Deny a waiting request; the active Session is untouched.
    pub fn deny(&self, request_id: &str, reason: &str) -> bool {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return false;
        };
        if pending.request.id != request_id {
            state.pending = Some(pending);
            return false;
        }
        let reason = if reason.trim().is_empty() {
            "the Host denied the takeover request"
        } else {
            reason.trim()
        };
        let (id, client_name) = (
            pending.request.id.clone(),
            pending.request.client_name.clone(),
        );
        self.settle(
            &mut state,
            request_id,
            TakeoverDecision::Denied {
                reason: reason.to_owned(),
            },
        );
        drop(state);
        self.publish(TakeoverEvent::Decided {
            id,
            client_name,
            allowed: false,
            reason: Some(reason.to_owned()),
        });
        true
    }

    /// Deny a request because its decision deadline passed.
    pub fn expire_pending(&self, request_id: &str, reason: &str) {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return;
        };
        if pending.request.id != request_id {
            state.pending = Some(pending);
            return;
        }
        let (id, client_name) = (
            pending.request.id.clone(),
            pending.request.client_name.clone(),
        );
        self.settle(
            &mut state,
            request_id,
            TakeoverDecision::Denied {
                reason: reason.to_owned(),
            },
        );
        drop(state);
        self.publish(TakeoverEvent::Decided {
            id,
            client_name,
            allowed: false,
            reason: Some(reason.to_owned()),
        });
    }

    /// Expire the pending request if its 30-second deadline has passed.
    ///
    /// The local channel owns one timer, so this is the same expiry the network
    /// heartbeat applies, just without a poll.
    pub fn expire_due(&self, now: Instant) -> bool {
        let mut state = self.lock();
        let expired = state
            .pending
            .as_ref()
            .is_some_and(|pending| now >= pending.expires_at);
        if !expired {
            return false;
        }
        let Some(pending) = state.pending.take() else {
            return false;
        };
        let reason = "the takeover request expired".to_owned();
        self.settle(
            &mut state,
            &pending.request.id,
            TakeoverDecision::Denied {
                reason: reason.clone(),
            },
        );
        drop(state);
        self.publish(TakeoverEvent::Decided {
            id: pending.request.id,
            client_name: pending.request.client_name,
            allowed: false,
            reason: Some(reason),
        });
        true
    }

    /// The pending request and its decision deadline, for a countdown.
    pub fn pending_deadline(&self) -> Option<(TakeoverRequest, Instant)> {
        self.lock()
            .pending
            .as_ref()
            .map(|pending| (pending.request.clone(), pending.expires_at))
    }

    /// Wait for Allow/Deny. The caller applies its own deadline.
    ///
    /// The watch subscription is created before the decisions map is checked,
    /// so a decision posted in that gap bumps the version the receiver will
    /// observe; it cannot be stranded by a call to `notify_waiters` that found
    /// no registered waiter.
    pub async fn wait_for_decision(&self, request_id: &str) -> TakeoverDecision {
        let mut changed = self.decided.subscribe();
        loop {
            if let Some(decision) = self.lock().decisions.remove(request_id) {
                return decision;
            }
            if changed.changed().await.is_err() {
                return TakeoverDecision::Denied {
                    reason: "the Host is shutting down".to_owned(),
                };
            }
        }
    }

    /// Wait until the Session with `session_id` has fully torn down.
    ///
    /// Used before a takeover admits the new owner: the evicted connection
    /// discards its pending Commands and releases held input, then calls
    /// [`Arbiter::release`], which publishes the id here.
    pub async fn wait_until_stopped(&self, session_id: u64) {
        let mut changed = self.decided.subscribe();
        loop {
            if self.lock().stopped.contains(&session_id) {
                return;
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    }

    /// The active Session ended. A pending request loses its target and is
    /// denied rather than silently admitted.
    pub fn release(&self, session_id: u64) {
        let mut state = self.lock();
        state.stopped.insert(session_id);
        if !state
            .active
            .as_ref()
            .is_some_and(|active| active.id == session_id)
        {
            drop(state);
            self.wake();
            return;
        }
        state.active = None;
        let pending = state.pending.take();
        let denied = pending.as_ref().map(|pending| {
            let reason = "the Host is no longer busy".to_owned();
            self.settle(
                &mut state,
                &pending.request.id,
                TakeoverDecision::Denied {
                    reason: reason.clone(),
                },
            );
            (
                pending.request.id.clone(),
                pending.request.client_name.clone(),
                reason,
            )
        });
        drop(state);
        self.wake();
        if let Some((id, client_name, reason)) = denied {
            self.publish(TakeoverEvent::Decided {
                id,
                client_name,
                allowed: false,
                reason: Some(reason),
            });
        }
        self.publish(TakeoverEvent::ActiveChanged);
    }

    /// The requester vanished without consuming its decision.
    ///
    /// If the window had already allowed the request, the granted Session is
    /// released here; otherwise the waiting prompt is withdrawn. Either way no
    /// grant is left owning the Host with no connection behind it.
    pub fn cancel_wait(&self, request_id: &str) {
        let mut state = self.lock();
        let withdrawn = state
            .pending
            .as_ref()
            .filter(|pending| pending.request.id == request_id)
            .map(|pending| {
                (
                    pending.request.id.clone(),
                    pending.request.client_name.clone(),
                )
            });
        if withdrawn.is_some() {
            state.pending = None;
        }
        let mut active_changed = false;
        if let Some(TakeoverDecision::Allowed { session_id, .. }) =
            state.decisions.remove(request_id)
            && state
                .active
                .as_ref()
                .is_some_and(|active| active.id == session_id)
        {
            state.active = None;
            active_changed = true;
            state.stopped.insert(session_id);
            if let Some(pending) = state.pending.take() {
                self.settle(
                    &mut state,
                    &pending.request.id,
                    TakeoverDecision::Denied {
                        reason: "the Host is no longer busy".to_owned(),
                    },
                );
            }
        }
        drop(state);
        self.wake();
        if let Some((id, client_name)) = withdrawn {
            self.publish(TakeoverEvent::Decided {
                id,
                client_name,
                allowed: false,
                reason: Some("the requester disconnected".to_owned()),
            });
        }
        if active_changed {
            self.publish(TakeoverEvent::ActiveChanged);
        }
    }

    /// Subscribe to targeted eviction notices.
    pub fn subscribe_evictions(&self) -> broadcast::Receiver<Eviction> {
        self.evictions.subscribe()
    }

    /// Record one request's decision and wake every waiter.
    ///
    /// Callers hold the state lock so the decision and the wake cannot be
    /// reordered with the request lifecycle.
    fn settle(&self, state: &mut State, request_id: &str, decision: TakeoverDecision) {
        state.decisions.insert(request_id.to_owned(), decision);
        self.wake();
    }

    fn wake(&self) {
        self.decided
            .send_modify(|version| *version = version.wrapping_add(1));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("arbiter state lock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote() -> IpAddr {
        "192.168.1.50".parse().expect("test address")
    }

    fn admitted(arbiter: &Arbiter, pairing: &str, name: &str) -> u64 {
        match arbiter.admit(pairing, name) {
            Admission::Admitted { session_id, .. } => session_id,
            other => panic!("expected admission, got {other:?}"),
        }
    }

    fn request(arbiter: &Arbiter, now: Instant) -> (String, Instant) {
        match arbiter.request_takeover("pair-2", "Phone B", remote(), now) {
            RequestOutcome::Pending {
                request_id,
                expires_at,
            } => (request_id, expires_at),
            other => panic!("expected a pending request, got {other:?}"),
        }
    }

    #[test]
    fn the_first_authenticated_client_owns_the_host() {
        let arbiter = Arbiter::new();

        let session = admitted(&arbiter, "pair-1", "Phone A");

        assert_eq!(
            arbiter.active(),
            Some(ActiveSession {
                id: session,
                pairing_id: "pair-1".to_owned(),
                client_name: "Phone A".to_owned(),
            })
        );
        assert!(arbiter.is_active(session));
    }

    #[test]
    fn a_second_client_is_told_who_is_using_the_host() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");

        match arbiter.admit("pair-2", "Phone B") {
            Admission::Busy { reason } => {
                assert!(reason.contains("Phone A"), "{reason}");
            }
            other => panic!("expected busy, got {other:?}"),
        }
    }

    #[test]
    fn a_reconnect_from_the_same_pairing_supersedes_its_stale_session() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let mut evictions = arbiter.subscribe_evictions();

        let Admission::Admitted {
            session_id,
            superseded,
        } = arbiter.admit("pair-1", "Phone A")
        else {
            panic!("the same Pairing reconnects");
        };

        assert_ne!(session_id, old);
        assert_eq!(superseded, Some(old));
        assert!(arbiter.is_active(session_id));
        assert!(!arbiter.is_active(old));
        let eviction = evictions.try_recv().expect("the stale Session is told");
        assert_eq!(eviction.session_id, old);
        assert_eq!(eviction.code, EvictionCode::Reconnected);

        // A different Pairing still takes the busy/takeover path.
        assert!(matches!(
            arbiter.admit("pair-2", "Phone B"),
            Admission::Busy { .. }
        ));
    }

    #[test]
    fn allowing_a_takeover_evicts_the_old_session_and_admits_the_new_one() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let mut evictions = arbiter.subscribe_evictions();
        let now = Instant::now();
        let (request_id, _) = request(&arbiter, now);

        let decision = arbiter.allow(&request_id).expect("allow");

        let TakeoverDecision::Allowed {
            session_id,
            reason,
            evicted_session_id,
        } = decision
        else {
            panic!("expected an allowance");
        };
        assert_eq!(reason, "taken over by Phone B");
        assert_eq!(evicted_session_id, old);
        assert_ne!(session_id, old);
        assert_eq!(
            arbiter.active().map(|active| active.client_name),
            Some("Phone B".to_owned()),
            "the requester now owns the Host"
        );
        assert!(!arbiter.is_active(old), "the old Session lost the Host");
        let eviction = evictions.try_recv().expect("a targeted eviction");
        assert_eq!(
            eviction,
            Eviction {
                session_id: old,
                reason: "taken over by Phone B".to_owned(),
                code: EvictionCode::Takeover,
            }
        );
    }

    #[test]
    fn denying_a_takeover_leaves_the_old_session_untouched() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let mut evictions = arbiter.subscribe_evictions();
        let (request_id, _) = request(&arbiter, Instant::now());

        assert!(arbiter.deny(&request_id, "not now"));

        assert!(arbiter.is_active(old));
        assert_eq!(
            arbiter.active().map(|active| active.client_name),
            Some("Phone A".to_owned())
        );
        assert!(
            evictions.try_recv().is_err(),
            "a denied takeover must not evict anyone"
        );
    }

    #[test]
    fn the_requester_observes_the_window_decision_once() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        arbiter.deny(&request_id, "the owner said no");

        let decision = futures_block_on(arbiter.wait_for_decision(&request_id));
        assert_eq!(
            decision,
            TakeoverDecision::Denied {
                reason: "the owner said no".to_owned()
            }
        );
        assert!(
            arbiter.lock().decisions.is_empty(),
            "a decision is consumed once"
        );
    }

    #[test]
    fn takeover_requests_are_rate_limited_per_pairing() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let now = Instant::now();

        for attempt in 0..MAX_TAKEOVER_REQUESTS {
            let (id, _) = request(&arbiter, now);
            assert!(arbiter.deny(&id, "no"), "request {attempt}");
        }

        match arbiter.request_takeover("pair-2", "Phone B", remote(), now) {
            RequestOutcome::Denied { reason } => {
                assert!(reason.contains("too many"), "{reason}");
            }
            other => panic!("expected the rate limit, got {other:?}"),
        }
    }

    #[test]
    fn the_attempt_budget_recovers_after_the_window() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let now = Instant::now();
        for _ in 0..MAX_TAKEOVER_REQUESTS {
            let (id, _) = request(&arbiter, now);
            arbiter.deny(&id, "no");
        }

        match arbiter.request_takeover("pair-2", "Phone B", remote(), now + TAKEOVER_WINDOW) {
            RequestOutcome::Pending { .. } => {}
            other => panic!("expected a fresh budget, got {other:?}"),
        }
    }

    #[test]
    fn a_repeated_request_from_the_same_pairing_keeps_one_prompt() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let now = Instant::now();
        let (first, _) = request(&arbiter, now);

        match arbiter.request_takeover("pair-2", "Phone B", remote(), now) {
            RequestOutcome::Pending { request_id, .. } => assert_eq!(request_id, first),
            other => panic!("expected the same prompt, got {other:?}"),
        }
        assert_eq!(
            arbiter.pending().map(|pending| pending.client_name),
            Some("Phone B".to_owned())
        );
    }

    #[test]
    fn one_pending_request_at_a_time_is_reported_clearly() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let now = Instant::now();
        request(&arbiter, now);

        match arbiter.request_takeover("pair-3", "Phone C", remote(), now) {
            RequestOutcome::Denied { reason } => assert!(reason.contains("already waiting")),
            other => panic!("expected a denial, got {other:?}"),
        }
    }

    #[test]
    fn releasing_the_active_session_denies_a_pending_request() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());

        arbiter.release(old);

        assert!(arbiter.active().is_none());
        let decision = futures_block_on(arbiter.wait_for_decision(&request_id));
        assert_eq!(
            decision,
            TakeoverDecision::Denied {
                reason: "the Host is no longer busy".to_owned()
            },
            "a request must never be silently admitted"
        );
    }

    #[test]
    fn releasing_an_old_session_after_a_takeover_keeps_the_new_owner() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        let TakeoverDecision::Allowed { session_id, .. } =
            arbiter.allow(&request_id).expect("allow")
        else {
            panic!("expected an allowance");
        };

        arbiter.release(old);

        assert!(arbiter.is_active(session_id));
    }

    #[test]
    fn allowing_a_request_whose_target_ended_is_a_denial() {
        let arbiter = Arbiter::new();
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        arbiter.release(old);

        // release already denied it; the window's late Allow finds nothing.
        assert!(arbiter.allow(&request_id).is_err());
    }

    #[test]
    fn an_expired_request_is_denied_and_clears_the_window() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, expires_at) = request(&arbiter, Instant::now());

        arbiter.expire_pending(&request_id, "the Host did not answer in time");

        assert!(arbiter.pending().is_none());
        assert!(expires_at > Instant::now());
        assert_eq!(
            futures_block_on(arbiter.wait_for_decision(&request_id)),
            TakeoverDecision::Denied {
                reason: "the Host did not answer in time".to_owned()
            }
        );
    }

    #[test]
    fn no_takeover_can_be_requested_when_nobody_is_active() {
        let arbiter = Arbiter::new();

        match arbiter.request_takeover("pair-2", "Phone B", remote(), Instant::now()) {
            RequestOutcome::Denied { reason } => assert!(reason.contains("no longer busy")),
            other => panic!("expected a denial, got {other:?}"),
        }
    }

    #[test]
    fn a_granted_requester_that_vanishes_releases_the_host() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        let TakeoverDecision::Allowed { session_id, .. } =
            arbiter.allow(&request_id).expect("allow")
        else {
            panic!("expected an allowance");
        };
        assert!(arbiter.is_active(session_id));

        // The requester's socket closed before it consumed the decision.
        arbiter.cancel_wait(&request_id);

        assert!(
            arbiter.active().is_none(),
            "a granted-but-unconsumed Session must not own the Host"
        );
        assert!(
            matches!(
                arbiter.admit("pair-3", "Phone C"),
                Admission::Admitted { .. }
            ),
            "the Host is free for the next Client"
        );
    }

    #[test]
    fn a_decision_posted_before_the_waiter_awaits_is_observed() {
        let arbiter = Arbiter::new();
        admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        // Posted while no waiter is registered at all.
        arbiter.deny(&request_id, "the owner said no");

        let decision = futures_block_on(arbiter.wait_for_decision(&request_id));

        assert_eq!(
            decision,
            TakeoverDecision::Denied {
                reason: "the owner said no".to_owned()
            }
        );
    }

    #[tokio::test]
    async fn a_waiter_is_woken_by_a_decision_posted_after_it_starts() {
        use std::sync::Arc;

        let arbiter = Arc::new(Arbiter::new());
        admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        let waiter = {
            let arbiter = Arc::clone(&arbiter);
            let request_id = request_id.clone();
            tokio::spawn(async move { arbiter.wait_for_decision(&request_id).await })
        };
        tokio::task::yield_now().await;

        arbiter.deny(&request_id, "not now");

        let decision = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("the waiter is woken")
            .expect("the waiter task does not panic");
        assert_eq!(
            decision,
            TakeoverDecision::Denied {
                reason: "not now".to_owned()
            }
        );
    }

    #[tokio::test]
    async fn a_takeover_waits_for_the_evicted_session_to_stop() {
        use std::sync::Arc;

        let arbiter = Arc::new(Arbiter::new());
        let old = admitted(&arbiter, "pair-1", "Phone A");
        let (request_id, _) = request(&arbiter, Instant::now());
        let TakeoverDecision::Allowed {
            evicted_session_id, ..
        } = arbiter.allow(&request_id).expect("allow")
        else {
            panic!("expected an allowance");
        };
        assert_eq!(evicted_session_id, old);
        let waiter = {
            let arbiter = Arc::clone(&arbiter);
            tokio::spawn(async move { arbiter.wait_until_stopped(old).await })
        };
        tokio::task::yield_now().await;

        arbiter.release(old);

        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("release wakes the takeover waiter")
            .expect("the waiter task does not panic");
    }

    fn futures_block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(future)
    }
}
