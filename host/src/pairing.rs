//! Pairing: one-time offers, approval, persisted secrets, HMAC auth and
//! revocation.
//!
//! The types here are deliberately transport-free. The Host window starts an
//! offer, a network connection submits the token or the 6-digit code, and the
//! user approves or denies it. Approval generates the 32-byte pairing secret
//! and writes the pairing beside the Host identity with owner-only
//! permissions; the secret is never logged.
//!
//! Reconnect authentication is `HMAC-SHA256(secret, nonce)`. Verification uses
//! the constant-time comparison in the `hmac` crate, and failed attempts are
//! rate-limited per client address with exponential backoff. There is no
//! permanent lockout: a counter resets after a successful proof or a quiet
//! period, so an attacker cannot deny the real owner forever.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use rand_core::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use tokio::sync::{Notify, broadcast};

use crate::input::Capabilities;
use crate::proto::{Capability, PairResult};

/// How long a QR/code offer stays valid (`docs/spec.md` §4).
pub const TOKEN_TTL: Duration = Duration::from_secs(120);
/// Decimal digits in the manual 6-digit code.
pub const CODE_DIGITS: usize = 6;
/// Bytes in a pairing secret.
pub const SECRET_BYTES: usize = 32;
/// Wrong code/token submissions one offer accepts before it expires.
const MAX_OFFER_ATTEMPTS: u32 = 5;
/// After this many failures the per-address backoff starts.
const BACKOFF_AFTER: u32 = 3;
/// The longest backoff a failing address waits between attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// A quiet address forgets its failures after this long.
const FAILURE_MEMORY: Duration = Duration::from_secs(10 * 60);
/// File holding persisted pairings, beside the Host identity.
pub const PAIRINGS_FILE: &str = "pairings.toml";

/// What the QR code and the manual instructions advertise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostAdvertisement {
    /// LAN address (or host name) the Client should connect to.
    pub host: String,
    /// The TCP port actually bound.
    pub port: u16,
    /// The Host identity fingerprint as colon-separated uppercase hex.
    pub fingerprint: String,
    /// The name shown to the Client and in the Host window.
    pub name: String,
}

impl HostAdvertisement {
    /// The `wandpad://pair?...` URI encoded into the QR code.
    pub fn offer_uri(&self, token: &str) -> String {
        let fingerprint = self.fingerprint.replace(':', "");
        format!(
            "wandpad://pair?host={}&port={}&fp={}&token={}&name={}",
            self.host,
            self.port,
            fingerprint,
            token,
            percent_encode(&self.name),
        )
    }
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// One live offer: a one-time token, its bound 6-digit code and the expiry.
#[derive(Debug, Clone, PartialEq)]
pub struct PairingOffer {
    /// The long random token carried by the QR code.
    pub token: String,
    /// The six decimal digits for the manual path.
    pub code: String,
    /// The complete `wandpad://pair?...` URI.
    pub uri: String,
    /// Address advertised in the QR.
    pub host: String,
    /// Port advertised in the QR.
    pub port: u16,
    /// When the offer stops being accepted.
    pub expires_at: Instant,
}

impl PairingOffer {
    /// Whole seconds left for the window's countdown (never negative).
    pub fn remaining_secs(&self, now: Instant) -> u64 {
        self.expires_at.saturating_duration_since(now).as_secs()
    }

    /// The code grouped for reading aloud on screen.
    pub fn code_display(&self) -> String {
        format!("{} {}", &self.code[..3], &self.code[3..])
    }
}

/// A Client waiting for the user's Allow/Deny.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairing {
    /// Opaque request id used by Approve/Deny.
    pub id: String,
    /// The name the Client asked to be shown as.
    pub client_name: String,
    /// Where the request came from, for the window.
    pub remote: IpAddr,
}

/// The result of submitting a token or code.
#[derive(Debug, Clone, PartialEq)]
pub enum PairSubmission {
    /// The request is waiting for the user; the connection waits too.
    Pending { id: String, expires_at: Instant },
    /// Nothing was pending; the reason is shown to the Client.
    Rejected(String),
}

/// The decision a waiting connection observes.
#[derive(Debug, Clone, PartialEq)]
pub enum PairDecision {
    Approved(PairResult),
    Denied(String),
}

/// The result of an HMAC proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthOutcome {
    /// The secret matched.
    Allowed {
        pairing_id: String,
        client_name: String,
        capabilities: Vec<Capability>,
    },
    /// The proof was missing, wrong or rate-limited.
    Denied {
        reason: String,
        retry_after: Option<Duration>,
    },
}

/// A pairing as the window lists it; never includes the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingInfo {
    pub pairing_id: String,
    pub client_name: String,
    pub capabilities: Vec<Capability>,
}

/// A stable code for why the Host ended a pending request.
///
/// The window translates these codes; the sentence sent to the phone is the
/// English fallback. They are part of the local-channel contract.
pub mod reason {
    /// A new offer replaced the request.
    pub const SUPERSEDED: &str = "superseded";
    /// The Host cancelled the offer.
    pub const CANCELLED: &str = "cancelled";
    /// The 120-second offer expired.
    pub const EXPIRED: &str = "expired";
    /// The pairing store could not be written.
    pub const STORE_FAILED: &str = "store_failed";
    /// The person at the Host pressed Deny.
    pub const DENIED_BY_USER: &str = "denied_by_user";
    /// The request was approved.
    pub const APPROVED: &str = "approved";
    /// The Client disconnected before a decision.
    pub const CLIENT_LEFT: &str = "client_left";
    /// A caller supplied free-form text rather than a known code.
    pub const DENIED: &str = "denied";
}

/// The canonical code and English sentence for a known reason code.
pub fn known_reason(code: &str) -> Option<(&'static str, &'static str)> {
    match code {
        reason::SUPERSEDED => Some((reason::SUPERSEDED, "the Host started a new pairing offer")),
        reason::CANCELLED => Some((reason::CANCELLED, "the Host cancelled the pairing request")),
        reason::EXPIRED => Some((reason::EXPIRED, "the pairing offer expired")),
        reason::STORE_FAILED => {
            Some((reason::STORE_FAILED, "the Host could not store the pairing"))
        }
        reason::DENIED_BY_USER => Some((
            reason::DENIED_BY_USER,
            "the Host denied the pairing request",
        )),
        reason::CLIENT_LEFT => Some((reason::CLIENT_LEFT, "the Client disconnected")),
        _ => None,
    }
}

/// The English sentence a Client shows for a known reason code.
pub fn reason_sentence(code: &str) -> Option<&'static str> {
    known_reason(code).map(|(_, sentence)| sentence)
}

/// A pairing state change a subscriber may push without polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingEvent {
    /// The offer appeared, expired, was cancelled, or was consumed.
    OfferChanged,
    /// A Client submitted a token/code and is waiting for Allow/Deny.
    PendingRequested { id: String, client_name: String },
    /// The pending request was approved, denied, expired, or withdrawn.
    PendingDecided {
        id: String,
        client_name: String,
        approved: bool,
        /// A stable code such as `denied_by_user` or `expired`.
        reason_code: String,
        reason: Option<String>,
    },
    /// The saved Pairing list or its capabilities changed.
    PairingsChanged,
}

/// One persisted trust relationship.
#[derive(Clone, Serialize, Deserialize)]
struct StoredPairing {
    pairing_id: String,
    client_name: String,
    /// Lower-case hex; the 32 raw bytes are the HMAC key.
    secret: String,
    #[serde(default)]
    capabilities: Vec<Capability>,
}

impl fmt::Debug for StoredPairing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StoredPairing")
            .field("pairing_id", &self.pairing_id)
            .field("client_name", &self.client_name)
            .field("secret", &"<redacted>")
            .field("capabilities", &self.capabilities)
            .finish()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PairingFile {
    #[serde(default)]
    pairings: Vec<StoredPairing>,
}

#[derive(Debug)]
struct PendingRequest {
    id: String,
    client_name: String,
    remote: IpAddr,
}

#[derive(Debug)]
struct Attempts {
    failures: u32,
    last: Instant,
    blocked_until: Option<Instant>,
}

#[derive(Debug)]
struct State {
    advertisement: HostAdvertisement,
    /// True when the Host was started with an explicit address override, so
    /// starting an offer must not replace it with a discovered one.
    advertisement_pinned: bool,
    offer: Option<PairingOffer>,
    /// Wrong submissions against the current offer; five expire it.
    offer_attempts: u32,
    pending: Option<PendingRequest>,
    pairings: Vec<StoredPairing>,
    decisions: HashMap<String, PairDecision>,
    attempts: HashMap<IpAddr, Attempts>,
    /// Pairings removed in memory but not yet persisted after a failed save.
    unpersisted_revocations: Vec<String>,
}

/// The Host's pairing store and live offer state.
pub struct PairingManager {
    state: Mutex<State>,
    path: Option<PathBuf>,
    decided: Notify,
    revocations: broadcast::Sender<String>,
    changes: broadcast::Sender<PairingEvent>,
}

impl fmt::Debug for PairingManager {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        formatter
            .debug_struct("PairingManager")
            .field("path", &self.path)
            .field("offer_open", &state.offer.is_some())
            .field("pending", &state.pending.is_some())
            .field("pairings", &state.pairings.len())
            .finish()
    }
}

impl PairingManager {
    /// Load pairings from `path`, or start empty when the file does not exist.
    pub fn load(path: PathBuf, advertisement: HostAdvertisement) -> Result<Self, PairingError> {
        let pairings = match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str::<PairingFile>(&text)
                    .map_err(|error| {
                        PairingError::new(format!(
                            "{} is not a valid pairing store: {error}",
                            path.display()
                        ))
                    })?
                    .pairings
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(PairingError::new(format!(
                    "could not read the pairing store {}: {error}",
                    path.display()
                )));
            }
        };
        for pairing in &pairings {
            verify_stored(pairing)?;
        }
        Ok(Self::with_state(Some(path), advertisement, pairings))
    }

    /// A manager that only lives in memory, for the Host window and tests.
    pub fn in_memory(advertisement: HostAdvertisement) -> Self {
        Self::with_state(None, advertisement, Vec::new())
    }

    fn with_state(
        path: Option<PathBuf>,
        advertisement: HostAdvertisement,
        pairings: Vec<StoredPairing>,
    ) -> Self {
        let (revocations, _) = broadcast::channel(16);
        let (changes, _) = broadcast::channel(32);
        Self {
            state: Mutex::new(State {
                advertisement,
                advertisement_pinned: false,
                offer: None,
                offer_attempts: 0,
                pending: None,
                pairings,
                decisions: HashMap::new(),
                attempts: HashMap::new(),
                unpersisted_revocations: Vec::new(),
            }),
            path,
            decided: Notify::new(),
            revocations,
            changes,
        }
    }

    /// Observe offer, pending-request and saved-Pairing changes.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<PairingEvent> {
        self.changes.subscribe()
    }

    /// Update the address/name advertised by the next offer.
    pub fn configure(&self, advertisement: HostAdvertisement) {
        self.lock().advertisement = advertisement;
    }

    /// Keep this advertisement even when an offer starts.
    ///
    /// The Host sets this only when the user supplied an explicit
    /// `--advertise`/config override; otherwise each offer refreshes the
    /// discovered LAN address so a login autostart can advertise the network
    /// that came up after the core started.
    pub fn pin_advertisement(&self) {
        self.lock().advertisement_pinned = true;
    }

    /// Resolve the advertised host again unless an override pins it.
    ///
    /// A login autostart can start before the network is up. The Host calls
    /// this immediately before an offer starts, so the QR never keeps the
    /// loopback fallback from that early startup.
    pub fn refresh_advertisement(&self) {
        let mut state = self.lock();
        if !state.advertisement_pinned {
            state.advertisement.host = discover_lan_address();
        }
    }

    /// A listener that receives a pairing id after a successful revoke.
    pub fn subscribe_revocations(&self) -> broadcast::Receiver<String> {
        self.revocations.subscribe()
    }

    /// Start (or replace) a 120-second offer and return its QR/code data.
    pub fn start_pairing(&self, now: Instant) -> PairingOffer {
        let mut state = self.lock();
        state.decisions.clear();
        let denied = state.pending.take().map(|pending| {
            state.decisions.insert(
                pending.id.clone(),
                PairDecision::Denied("the Host started a new pairing offer".to_owned()),
            );
            (pending.id, pending.client_name)
        });
        state.offer_attempts = 0;
        let token = random_hex(16);
        let code = random_code();
        let advertisement = state.advertisement.clone();
        let offer = PairingOffer {
            uri: advertisement.offer_uri(&token),
            token,
            code,
            host: advertisement.host,
            port: advertisement.port,
            expires_at: now + TOKEN_TTL,
        };
        state.offer = Some(offer.clone());
        drop(state);
        self.decided.notify_waiters();
        if let Some((id, client_name)) = denied {
            self.publish(PairingEvent::PendingDecided {
                id,
                client_name,
                approved: false,
                reason_code: reason::SUPERSEDED.to_owned(),
                reason: Some("the Host started a new pairing offer".to_owned()),
            });
        }
        self.publish(PairingEvent::OfferChanged);
        offer
    }

    /// The live offer, or `None` once it expired (and was cleared).
    pub fn current_pairing(&self, now: Instant) -> Option<PairingOffer> {
        let mut state = self.lock();
        self.prune_locked(&mut state, now);
        state.offer.clone()
    }

    /// Clear an expired offer and publish the change, without a read.
    ///
    /// The local channel calls this from its one expiry timer; the network path
    /// keeps pruning lazily through [`PairingManager::current_pairing`].
    pub fn expire_due(&self, now: Instant) {
        let mut state = self.lock();
        self.prune_locked(&mut state, now);
    }

    /// Drop the current offer and deny any waiting request.
    pub fn cancel_pairing(&self) {
        let mut state = self.lock();
        state.offer = None;
        let denied = state.pending.take().map(|pending| {
            state.decisions.insert(
                pending.id.clone(),
                PairDecision::Denied("the Host cancelled the pairing request".to_owned()),
            );
            (pending.id, pending.client_name)
        });
        drop(state);
        if let Some((id, client_name)) = denied {
            self.decided.notify_waiters();
            self.publish(PairingEvent::PendingDecided {
                id,
                client_name,
                approved: false,
                reason_code: reason::CANCELLED.to_owned(),
                reason: Some("the Host cancelled the pairing request".to_owned()),
            });
        }
        self.publish(PairingEvent::OfferChanged);
    }

    /// Accept a QR token or the 6-digit code and queue it for approval.
    pub fn submit_pair(
        &self,
        token: &str,
        client_name: &str,
        remote: IpAddr,
        now: Instant,
    ) -> PairSubmission {
        let mut state = self.lock();
        self.prune_locked(&mut state, now);
        let Some(offer) = state.offer.as_ref() else {
            return PairSubmission::Rejected("the pairing offer expired".to_owned());
        };
        if state.pending.is_some() {
            return PairSubmission::Rejected(
                "another pairing request is waiting for approval".to_owned(),
            );
        }
        let submitted = token.trim();
        let matches =
            constant_time_eq(submitted, &offer.token) || constant_time_eq(submitted, &offer.code);
        let expires_at = offer.expires_at;
        if !matches {
            // A 6-digit code has only 20 bits; a per-offer budget makes guessing
            // impractical without a permanent lockout. The next offer resets it.
            state.offer_attempts += 1;
            if state.offer_attempts >= MAX_OFFER_ATTEMPTS {
                state.offer = None;
                drop(state);
                // The window must see the offer disappear immediately; waiting
                // for the original 120-second deadline would show a dead code.
                self.publish(PairingEvent::OfferChanged);
                return PairSubmission::Rejected(
                    "too many incorrect codes; the offer expired".to_owned(),
                );
            }
            return PairSubmission::Rejected("invalid code or token".to_owned());
        }
        let name = client_name.trim();
        if name.is_empty() {
            return PairSubmission::Rejected("the Client sent no name".to_owned());
        }
        if name.chars().count() > 64 {
            return PairSubmission::Rejected("the Client name is too long".to_owned());
        }
        state.offer_attempts = 0;
        let id = random_hex(16);
        state.pending = Some(PendingRequest {
            id: id.clone(),
            client_name: name.to_owned(),
            remote,
        });
        drop(state);
        self.decided.notify_waiters();
        self.publish(PairingEvent::PendingRequested {
            id: id.clone(),
            client_name: name.to_owned(),
        });
        PairSubmission::Pending { id, expires_at }
    }

    /// The request currently asking for Allow/Deny, if any.
    pub fn pending(&self) -> Option<PendingPairing> {
        self.lock().pending.as_ref().map(|pending| PendingPairing {
            id: pending.id.clone(),
            client_name: pending.client_name.clone(),
            remote: pending.remote,
        })
    }

    /// Approve a request, persist the pairing and return its wire result.
    pub fn approve(
        &self,
        pending_id: &str,
        capabilities: Vec<Capability>,
        now: Instant,
    ) -> Result<PairResult, PairingError> {
        let mut state = self.lock();
        self.prune_locked(&mut state, now);
        let Some(pending) = state.pending.as_ref() else {
            return Err(PairingError::with_code(
                PairingErrorCode::NotWaiting,
                "the pairing request is no longer waiting",
            ));
        };
        if pending.id != pending_id {
            return Err(PairingError::with_code(
                PairingErrorCode::NotWaiting,
                "the pairing request is no longer waiting",
            ));
        }
        let client_name = pending.client_name.clone();
        if state.offer.is_none() {
            state.pending = None;
            state.decisions.insert(
                pending_id.to_owned(),
                PairDecision::Denied("the pairing offer expired".to_owned()),
            );
            drop(state);
            self.decided.notify_waiters();
            self.publish(PairingEvent::PendingDecided {
                id: pending_id.to_owned(),
                client_name,
                approved: false,
                reason_code: reason::EXPIRED.to_owned(),
                reason: Some("the pairing offer expired".to_owned()),
            });
            self.publish(PairingEvent::OfferChanged);
            return Err(PairingError::with_code(
                PairingErrorCode::OfferExpired,
                "the pairing offer expired",
            ));
        }

        let secret = random_hex(SECRET_BYTES);
        let stored = StoredPairing {
            pairing_id: random_hex(16),
            client_name: client_name.clone(),
            secret,
            capabilities: dedupe(capabilities),
        };
        state.pairings.push(stored.clone());
        if let Err(error) = self.save(&state) {
            state.pairings.pop();
            state.pending = None;
            state.offer = None;
            state.decisions.insert(
                pending_id.to_owned(),
                PairDecision::Denied("the Host could not store the pairing".to_owned()),
            );
            drop(state);
            self.decided.notify_waiters();
            self.publish(PairingEvent::PendingDecided {
                id: pending_id.to_owned(),
                client_name,
                approved: false,
                reason_code: reason::STORE_FAILED.to_owned(),
                reason: Some("the Host could not store the pairing".to_owned()),
            });
            self.publish(PairingEvent::OfferChanged);
            return Err(PairingError::with_code(
                PairingErrorCode::StoreFailed,
                error.message(),
            ));
        }

        let result = PairResult {
            ok: true,
            pairing_id: Some(stored.pairing_id.clone()),
            secret: Some(stored.secret.clone()),
            capabilities: Some(stored.capabilities.clone()),
            reason: None,
        };
        state.pending = None;
        // The offer is one-time; consume it.
        state.offer = None;
        state.decisions.insert(
            pending_id.to_owned(),
            PairDecision::Approved(result.clone()),
        );
        drop(state);
        self.decided.notify_waiters();
        self.publish(PairingEvent::PendingDecided {
            id: pending_id.to_owned(),
            client_name,
            approved: true,
            reason_code: reason::APPROVED.to_owned(),
            reason: None,
        });
        self.publish(PairingEvent::OfferChanged);
        self.publish(PairingEvent::PairingsChanged);
        Ok(result)
    }

    /// Deny a request; nothing is stored and the offer is consumed.
    pub fn deny(&self, pending_id: &str, reason: &str) -> bool {
        self.deny_coded(pending_id, reason::DENIED_BY_USER, reason)
    }

    /// Deny a request with a stable reason code for the window and the phone.
    pub fn deny_coded(&self, pending_id: &str, reason_code: &str, reason: &str) -> bool {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return false;
        };
        if pending.id != pending_id {
            state.pending = Some(pending);
            return false;
        }
        let client_name = pending.client_name.clone();
        let reason = reason.trim();
        let reason = if reason.is_empty() {
            reason_sentence(reason_code).unwrap_or("the Host denied the pairing request")
        } else {
            reason
        };
        state.offer = None;
        state.decisions.insert(
            pending_id.to_owned(),
            PairDecision::Denied(reason.to_owned()),
        );
        drop(state);
        self.decided.notify_waiters();
        self.publish(PairingEvent::PendingDecided {
            id: pending_id.to_owned(),
            client_name,
            approved: false,
            reason_code: reason_code.to_owned(),
            reason: Some(reason.to_owned()),
        });
        self.publish(PairingEvent::OfferChanged);
        true
    }

    /// Expire a waiting request without storing anything.
    pub fn expire_pending(&self, pending_id: &str, reason_code: &str, reason: &str) {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return;
        };
        if pending.id != pending_id {
            state.pending = Some(pending);
            return;
        }
        let client_name = pending.client_name.clone();
        state.offer = None;
        state.decisions.insert(
            pending_id.to_owned(),
            PairDecision::Denied(reason.to_owned()),
        );
        drop(state);
        self.decided.notify_waiters();
        self.publish(PairingEvent::PendingDecided {
            id: pending_id.to_owned(),
            client_name,
            approved: false,
            reason_code: reason_code.to_owned(),
            reason: Some(reason.to_owned()),
        });
        self.publish(PairingEvent::OfferChanged);
    }

    /// Abandon a waiting request because its connection dropped.
    ///
    /// The 120-second offer stays valid so a Client that reconnects can submit
    /// the same code or token again; only the pending request is cleared.
    pub fn client_left(&self, pending_id: &str) {
        let mut state = self.lock();
        let Some(pending) = state.pending.take() else {
            return;
        };
        if pending.id != pending_id {
            state.pending = Some(pending);
            return;
        }
        let client_name = pending.client_name.clone();
        state.decisions.insert(
            pending_id.to_owned(),
            PairDecision::Denied("the Client disconnected".to_owned()),
        );
        drop(state);
        self.decided.notify_waiters();
        self.publish(PairingEvent::PendingDecided {
            id: pending_id.to_owned(),
            client_name,
            approved: false,
            reason_code: reason::CLIENT_LEFT.to_owned(),
            reason: Some("the Client disconnected".to_owned()),
        });
    }

    /// Wait for the window to decide. The caller applies its own deadline.
    pub async fn wait_for_decision(&self, pending_id: &str) -> PairDecision {
        loop {
            let decision = {
                let mut state = self.lock();
                // Remove the decision so a replayed request id cannot observe
                // it again.
                state.decisions.remove(pending_id)
            };
            if let Some(decision) = decision {
                return decision;
            }
            self.decided.notified().await;
        }
    }

    /// Verify `HMAC-SHA256(secret, nonce)` for one pairing.
    pub fn authenticate(
        &self,
        pairing_id: &str,
        mac: &str,
        nonce: &str,
        remote: IpAddr,
        now: Instant,
    ) -> AuthOutcome {
        let mut state = self.lock();
        if let Some(wait) = blocked_for(&mut state.attempts, remote, now) {
            return AuthOutcome::Denied {
                reason: format!(
                    "too many failed attempts; retry in {} s",
                    wait.as_secs().max(1)
                ),
                retry_after: Some(wait),
            };
        }

        let Some(pairing) = state
            .pairings
            .iter()
            .find(|pairing| constant_time_eq(&pairing.pairing_id, pairing_id))
        else {
            let wait = record_failure(&mut state.attempts, remote, now);
            return AuthOutcome::Denied {
                reason: "unknown pairing".to_owned(),
                retry_after: wait,
            };
        };

        let valid = match hex::decode(pairing.secret.trim()) {
            Ok(secret) => match Hmac::<Sha256>::new_from_slice(&secret) {
                Ok(mut hmac) => {
                    hmac.update(nonce.as_bytes());
                    hex::decode(mac.trim()).is_ok_and(|tag| hmac.verify_slice(&tag).is_ok())
                }
                Err(_) => false,
            },
            Err(_) => false,
        };

        if !valid {
            let wait = record_failure(&mut state.attempts, remote, now);
            return AuthOutcome::Denied {
                reason: "authentication failed".to_owned(),
                retry_after: wait,
            };
        }

        let pairing_id = pairing.pairing_id.clone();
        let client_name = pairing.client_name.clone();
        let capabilities = pairing.capabilities.clone();
        state.attempts.remove(&remote);
        AuthOutcome::Allowed {
            pairing_id,
            client_name,
            capabilities,
        }
    }

    /// Forget a pairing and tell connected Sessions to stop.
    ///
    /// The removal is persisted before anyone is disconnected. When the write
    /// fails the pairing is already gone from memory (so the old secret stays
    /// blocked for this run) and the error is returned; a retry writes again.
    pub fn revoke(&self, pairing_id: &str) -> Result<bool, PairingError> {
        let mut state = self.lock();
        let before = state.pairings.len();
        state
            .pairings
            .retain(|pairing| pairing.pairing_id != pairing_id);
        let removed = state.pairings.len() != before;
        if !removed
            && !state
                .unpersisted_revocations
                .iter()
                .any(|id| id == pairing_id)
        {
            return Ok(false);
        }
        if removed
            && !state
                .unpersisted_revocations
                .iter()
                .any(|id| id == pairing_id)
        {
            state.unpersisted_revocations.push(pairing_id.to_owned());
        }
        self.save(&state)?;
        state.unpersisted_revocations.retain(|id| id != pairing_id);
        drop(state);
        let _ = self.revocations.send(pairing_id.to_owned());
        self.publish(PairingEvent::PairingsChanged);
        Ok(true)
    }

    /// Every persisted pairing, safe to show in the window.
    pub fn pairings(&self) -> Vec<PairingInfo> {
        self.lock()
            .pairings
            .iter()
            .map(|pairing| PairingInfo {
                pairing_id: pairing.pairing_id.clone(),
                client_name: pairing.client_name.clone(),
                capabilities: pairing.capabilities.clone(),
            })
            .collect()
    }

    /// The advertised address for the manual path.
    pub fn advertisement(&self) -> HostAdvertisement {
        self.lock().advertisement.clone()
    }

    fn save(&self, state: &State) -> Result<(), PairingError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = PairingFile {
            pairings: state.pairings.clone(),
        };
        let text = toml::to_string_pretty(&file)
            .map_err(|error| PairingError::new(format!("could not encode pairings: {error}")))?;
        crate::store::write_private_atomic(path, text.as_bytes()).map_err(|error| {
            PairingError::new(format!(
                "could not write the pairing store {}: {error}",
                path.display()
            ))
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("pairing state lock")
    }

    fn publish(&self, event: PairingEvent) {
        let _ = self.changes.send(event);
    }

    /// Drop an expired offer and its pending request, publishing both.
    fn prune_locked(&self, state: &mut State, now: Instant) {
        let (removed, pending) = prune_offer(state, now);
        if !removed {
            return;
        }
        if let Some((id, client_name)) = pending {
            // The decision is resolved under the lock so a waiting connection
            // cannot miss an expiry that was already applied.
            self.decided.notify_waiters();
            self.publish(PairingEvent::PendingDecided {
                id,
                client_name,
                approved: false,
                reason_code: reason::EXPIRED.to_owned(),
                reason: Some("the pairing offer expired".to_owned()),
            });
        }
        self.publish(PairingEvent::OfferChanged);
    }
}

/// Clear an expired offer; return whether it was removed and the denied
/// pending request, if any.
fn prune_offer(state: &mut State, now: Instant) -> (bool, Option<(String, String)>) {
    let expired = state
        .offer
        .as_ref()
        .is_some_and(|offer| now >= offer.expires_at);
    if !expired {
        return (false, None);
    }
    state.offer = None;
    let Some(pending) = state.pending.take() else {
        return (true, None);
    };
    state.decisions.insert(
        pending.id.clone(),
        PairDecision::Denied("the pairing offer expired".to_owned()),
    );
    (true, Some((pending.id, pending.client_name)))
}

fn verify_stored(pairing: &StoredPairing) -> Result<(), PairingError> {
    let secret = hex::decode(pairing.secret.trim()).map_err(|_| {
        PairingError::new("a stored pairing has a malformed secret; refusing to start")
    })?;
    if secret.len() != SECRET_BYTES {
        return Err(PairingError::new(
            "a stored pairing secret has the wrong length; refusing to start",
        ));
    }
    Ok(())
}

fn dedupe(capabilities: Vec<Capability>) -> Vec<Capability> {
    let mut unique = Vec::with_capacity(capabilities.len());
    for capability in capabilities {
        if !unique.contains(&capability) {
            unique.push(capability);
        }
    }
    unique
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand_core::OsRng.fill_bytes(&mut buffer);
    hex::encode(buffer)
}

fn random_code() -> String {
    let value = rand_core::OsRng.next_u32() % 1_000_000;
    format!("{value:06}")
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    left.len() == right.len() && bool::from(left.ct_eq(right))
}

/// A fresh nonce for one connection's `challenge`.
pub fn fresh_nonce() -> String {
    random_hex(32)
}

/// Which input Commands a persisted pairing may send.
pub fn to_input_capabilities(capabilities: &[Capability]) -> Capabilities {
    Capabilities {
        mouse: capabilities.contains(&Capability::Mouse),
        keyboard: capabilities.contains(&Capability::Keyboard),
        media: capabilities.contains(&Capability::Media),
    }
}

/// The wire Capabilities for what the chosen backend can inject.
pub fn from_input_capabilities(capabilities: Capabilities) -> Vec<Capability> {
    let mut advertised = Vec::with_capacity(3);
    if capabilities.mouse {
        advertised.push(Capability::Mouse);
    }
    if capabilities.keyboard {
        advertised.push(Capability::Keyboard);
    }
    if capabilities.media {
        advertised.push(Capability::Media);
    }
    advertised
}

/// Capabilities a Pairing requested that the backend can actually inject.
///
/// A stored Pairing may be older than the current backend (a mouse-only Host
/// must never be asked for keys or media), so every grant is narrowed here.
pub fn intersect_capabilities(granted: &[Capability], backend: &[Capability]) -> Vec<Capability> {
    dedupe(
        granted
            .iter()
            .copied()
            .filter(|capability| backend.contains(capability))
            .collect(),
    )
}

fn blocked_for(
    attempts: &mut HashMap<IpAddr, Attempts>,
    remote: IpAddr,
    now: Instant,
) -> Option<Duration> {
    let record = attempts.get_mut(&remote)?;
    if now.saturating_duration_since(record.last) >= FAILURE_MEMORY {
        attempts.remove(&remote);
        return None;
    }
    match record.blocked_until {
        Some(until) if until > now => Some(until.saturating_duration_since(now)),
        Some(_) => {
            // The backoff elapsed; allow another try but keep the count so
            // repeated failures grow the next delay.
            record.blocked_until = None;
            None
        }
        None => None,
    }
}

fn record_failure(
    attempts: &mut HashMap<IpAddr, Attempts>,
    remote: IpAddr,
    now: Instant,
) -> Option<Duration> {
    let record = attempts.entry(remote).or_insert(Attempts {
        failures: 0,
        last: now,
        blocked_until: None,
    });
    if now.saturating_duration_since(record.last) >= FAILURE_MEMORY {
        record.failures = 0;
    }
    record.failures = record.failures.saturating_add(1);
    record.last = now;
    if record.failures < BACKOFF_AFTER {
        record.blocked_until = None;
        return None;
    }
    let exponent = (record.failures - BACKOFF_AFTER).min(16);
    let wait = Duration::from_secs(1u64 << exponent).min(MAX_BACKOFF);
    record.blocked_until = Some(now + wait);
    Some(wait)
}

/// One IPv4 address and the interface name it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InterfaceAddress {
    name: String,
    address: Ipv4Addr,
}

/// A best-effort LAN address for the QR and the manual-path instructions.
///
/// The default route is the first choice, but a VPN or container can own it
/// (`tun0`, `wg0`, `happ-xray`, `docker0`, …). In that case the source address
/// of the route is rejected and a physical interface on the machine is used
/// instead. Loopback and link-local addresses are never advertised. An
/// explicit `--advertise`/config override bypasses this function entirely.
pub fn discover_lan_address() -> String {
    select_lan_address(route_address(), &ipv4_interface_addresses())
        .map(|address| address.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_owned())
}

/// The source address the OS would use for a default route.
///
/// Connecting a UDP socket sends no packets; it only selects the interface
/// the OS would use.
fn route_address() -> Option<IpAddr> {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("192.0.2.1:9")?;
            socket.local_addr()
        })
        .ok()
        .map(|address| address.ip())
}

/// Pick one address from the route and the interface table.
///
/// The route wins only when its source address is usable and belongs to a
/// non-virtual interface. Otherwise the best physical interface wins. The
/// function is pure so the ranking is tested without touching the network.
fn select_lan_address(route: Option<IpAddr>, interfaces: &[InterfaceAddress]) -> Option<Ipv4Addr> {
    let route_v4 = route.and_then(usable_v4);
    let route_is_virtual = route_v4.is_some_and(|route| {
        interfaces
            .iter()
            .find(|interface| interface.address == route)
            .is_some_and(|interface| is_virtual_interface(&interface.name))
    });
    if let Some(route) = route_v4
        && !route_is_virtual
    {
        return Some(route);
    }

    let mut candidates: Vec<&InterfaceAddress> = interfaces
        .iter()
        .filter(|interface| usable_v4(IpAddr::V4(interface.address)).is_some())
        .filter(|interface| !is_virtual_interface(&interface.name))
        .collect();
    candidates.sort_by_key(|interface| {
        (
            physical_rank(&interface.name),
            !interface.address.is_private(),
            interface.address,
        )
    });
    candidates.first().map(|interface| interface.address)
}

fn usable_v4(address: IpAddr) -> Option<Ipv4Addr> {
    let IpAddr::V4(address) = address else {
        return None;
    };
    (!address.is_unspecified()
        && !address.is_loopback()
        && !address.is_link_local()
        && !address.is_broadcast()
        && !address.is_multicast()
        && !address.is_documentation())
    .then_some(address)
}

/// Whether an interface is a tunnel, VPN, container or bridge rather than a
/// physical LAN link.
fn is_virtual_interface(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    const VIRTUAL: &[&str] = &[
        "br-",
        "clash",
        "docker",
        "dummy",
        "gre",
        "ham",
        "happ",
        "ifb",
        "ipsec",
        "mihomo",
        "nordlynx",
        "ppp",
        "proton",
        "sing",
        "sit",
        "tailscale",
        "tap",
        "tun",
        "utun",
        "vboxnet",
        "veth",
        "virbr",
        "vmnet",
        "warp",
        "wg",
        "xray",
        "zt",
    ];
    name == "lo" || VIRTUAL.iter().any(|prefix| name.starts_with(prefix))
}

/// Prefer Ethernet, then Wi-Fi, then any other non-virtual interface.
fn physical_rank(name: &str) -> u8 {
    let name = name.to_ascii_lowercase();
    if name.starts_with("en") || name.starts_with("eth") {
        0
    } else if name.starts_with("wl") {
        1
    } else {
        2
    }
}

/// Enumerate IPv4 addresses of interfaces that are up.
#[cfg(target_os = "linux")]
fn ipv4_interface_addresses() -> Vec<InterfaceAddress> {
    use std::ffi::CStr;

    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `list` is a valid out-pointer; getifaddrs initialises it on
    // success and leaves it untouched on failure.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Vec::new();
    }

    let mut addresses = Vec::new();
    let mut cursor = list;
    while !cursor.is_null() {
        // SAFETY: `cursor` points into the list returned by getifaddrs until
        // freeifaddrs is called below.
        let entry = unsafe { &*cursor };
        let flags = entry.ifa_flags;
        let is_up = flags & libc::IFF_UP as u32 != 0;
        let is_loopback = flags & libc::IFF_LOOPBACK as u32 != 0;
        if is_up && !is_loopback && !entry.ifa_addr.is_null() {
            // SAFETY: `ifa_addr` is a sockaddr owned by the list entry; the
            // family check below makes the sockaddr_in cast valid.
            let family = unsafe { (*entry.ifa_addr).sa_family as i32 };
            if family == libc::AF_INET {
                // SAFETY: the family is AF_INET, so this is a sockaddr_in.
                let address = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
                let name = unsafe { CStr::from_ptr(entry.ifa_name) }
                    .to_string_lossy()
                    .into_owned();
                addresses.push(InterfaceAddress {
                    name,
                    address: Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)),
                });
            }
        }
        cursor = entry.ifa_next;
    }
    // SAFETY: `list` is the head returned by getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(list) };
    addresses
}

/// Platform-specific enumeration is only needed on Linux; Windows and other
/// targets use the default-route address directly.
#[cfg(not(target_os = "linux"))]
fn ipv4_interface_addresses() -> Vec<InterfaceAddress> {
    Vec::new()
}

/// A stable machine-readable category for a pairing failure.
///
/// The local channel maps these to its own codes so the window can render its
/// own wording; [`PairingError::message`] is always the English fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingErrorCode {
    /// The 120-second offer expired before the decision.
    OfferExpired,
    /// The request is no longer waiting: stale, already decided or withdrawn.
    NotWaiting,
    /// The pairing store could not be written.
    StoreFailed,
    /// Any other pairing failure, such as a malformed store at startup.
    Other,
}

impl PairingErrorCode {
    /// The stable string code used by the local channel.
    pub const fn code(self) -> &'static str {
        match self {
            Self::OfferExpired => "pairing_offer_expired",
            Self::NotWaiting => "pairing_not_waiting",
            Self::StoreFailed => "pairing_store_failed",
            Self::Other => "pairing_failed",
        }
    }
}

/// A pairing problem; the message is safe to show to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingError {
    code: PairingErrorCode,
    message: String,
}

impl PairingError {
    fn new(message: impl Into<String>) -> Self {
        Self::with_code(PairingErrorCode::Other, message)
    }

    fn with_code(code: PairingErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The stable category for this failure.
    pub fn code(&self) -> PairingErrorCode {
        self.code
    }

    /// The human-readable reason.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PairingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PairingError {}

#[cfg(test)]
mod tests {
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::test_support::hmac_hex;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("wandpad-pairing-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the test directory");
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join(PAIRINGS_FILE)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn advertisement() -> HostAdvertisement {
        HostAdvertisement {
            host: "192.168.1.10".to_owned(),
            port: 17321,
            fingerprint: "AA:BB:CC".to_owned(),
            name: "desk".to_owned(),
        }
    }

    fn manager() -> PairingManager {
        PairingManager::in_memory(advertisement())
    }

    fn remote() -> IpAddr {
        "192.168.1.50".parse().expect("test address")
    }

    fn interface(name: &str, address: &str) -> InterfaceAddress {
        InterfaceAddress {
            name: name.to_owned(),
            address: address.parse().expect("test interface address"),
        }
    }

    fn ip(address: &str) -> IpAddr {
        address.parse().expect("test address")
    }

    #[test]
    fn a_vpn_route_does_not_beat_a_physical_lan_interface() {
        let interfaces = [
            interface("happ-xray", "172.19.0.1"),
            interface("enp37s0", "192.168.3.33"),
            interface("lo", "127.0.0.1"),
        ];

        assert_eq!(
            select_lan_address(Some(ip("172.19.0.1")), &interfaces),
            Some("192.168.3.33".parse().expect("address"))
        );
    }

    #[test]
    fn a_physical_default_route_wins() {
        let interfaces = [
            interface("enp37s0", "192.168.3.33"),
            interface("wlan0", "10.0.0.8"),
        ];

        assert_eq!(
            select_lan_address(Some(ip("192.168.3.33")), &interfaces),
            Some("192.168.3.33".parse().expect("address"))
        );
    }

    #[test]
    fn virtual_and_link_local_addresses_are_skipped() {
        let interfaces = [
            interface("docker0", "172.17.0.1"),
            interface("virbr0", "192.168.122.1"),
            interface("enp37s0", "169.254.10.20"),
            interface("wlan0", "10.0.0.8"),
        ];

        assert_eq!(
            select_lan_address(None, &interfaces),
            Some("10.0.0.8".parse().expect("address"))
        );
    }

    #[test]
    fn a_usable_route_without_an_interface_entry_is_kept() {
        assert_eq!(
            select_lan_address(Some(ip("192.168.3.33")), &[]),
            Some("192.168.3.33".parse().expect("address"))
        );
    }

    #[test]
    fn a_loopback_or_linked_route_falls_back_to_a_physical_interface() {
        let interfaces = [interface("enp37s0", "192.168.3.33")];

        assert_eq!(
            select_lan_address(Some(ip("127.0.0.1")), &interfaces),
            Some("192.168.3.33".parse().expect("address"))
        );
        assert_eq!(
            select_lan_address(Some(ip("169.254.10.20")), &interfaces),
            Some("192.168.3.33".parse().expect("address"))
        );
    }

    #[test]
    fn nothing_usable_means_no_address() {
        let interfaces = [
            interface("lo", "127.0.0.1"),
            interface("docker0", "172.17.0.1"),
            interface("enp37s0", "169.254.10.20"),
        ];

        assert_eq!(select_lan_address(None, &interfaces), None);
        assert_eq!(select_lan_address(Some(ip("127.0.0.1")), &interfaces), None);
    }

    #[test]
    fn an_explicit_advertisement_survives_a_refresh() {
        let manager = manager();
        manager.pin_advertisement();

        manager.refresh_advertisement();

        assert_eq!(manager.advertisement().host, "192.168.1.10");
    }

    fn pair_once(
        manager: &PairingManager,
        now: Instant,
        capabilities: Vec<Capability>,
    ) -> PairResult {
        let offer = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&offer.code, "Pixel", remote(), now)
        else {
            panic!("the code was accepted");
        };
        manager
            .approve(&id, capabilities, now)
            .expect("the pairing is approved")
    }

    #[test]
    fn an_offer_has_a_long_token_a_six_digit_code_and_the_qr_fields() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);

        assert_eq!(offer.token.len(), 32, "16 random bytes as hex");
        assert_eq!(offer.code.len(), 6);
        assert!(
            offer
                .code
                .chars()
                .all(|character| character.is_ascii_digit())
        );
        assert_eq!(offer.remaining_secs(now), 120);
        assert_eq!(offer.code_display().len(), 7);
        assert!(offer.uri.starts_with("wandpad://pair?"));
        assert!(offer.uri.contains("host=192.168.1.10"));
        assert!(offer.uri.contains("port=17321"));
        assert!(offer.uri.contains("fp=AABBCC"));
        assert!(offer.uri.contains(&format!("token={}", offer.token)));
        assert!(offer.uri.contains("name=desk"));
    }

    #[test]
    fn an_expired_offer_is_rejected_and_cleared() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);

        assert!(manager.current_pairing(now + TOKEN_TTL).is_none());
        let submission = manager.submit_pair(&offer.code, "Pixel", remote(), now + TOKEN_TTL);
        assert!(
            matches!(submission, PairSubmission::Rejected(reason) if reason.contains("expired"))
        );
    }

    #[test]
    fn only_the_matching_token_or_code_is_accepted() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);

        assert!(matches!(
            manager.submit_pair("000000", "Pixel", remote(), now),
            PairSubmission::Rejected(_)
        ));
        assert!(manager.pending().is_none());
        assert!(matches!(
            manager.submit_pair(&offer.token, "Pixel", remote(), now),
            PairSubmission::Pending { .. }
        ));
    }

    #[test]
    fn one_request_at_a_time_is_reported_clearly() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);
        assert!(matches!(
            manager.submit_pair(&offer.code, "Pixel", remote(), now),
            PairSubmission::Pending { .. }
        ));

        let second = manager.submit_pair(&offer.code, "Other", remote(), now);
        assert!(
            matches!(&second, PairSubmission::Rejected(reason) if reason.contains("waiting")),
            "{second:?}"
        );
    }

    #[test]
    fn deny_stores_nothing_and_consumes_the_offer() {
        let dir = TempDir::new();
        let manager = PairingManager::load(dir.file(), advertisement()).expect("load");
        let now = Instant::now();
        let offer = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&offer.code, "Pixel", remote(), now)
        else {
            panic!("pending");
        };

        assert!(manager.deny(&id, "not now"));
        assert!(manager.pairings().is_empty());
        assert!(!dir.file().exists());
        assert!(manager.current_pairing(now).is_none());
        assert!(matches!(
            manager.submit_pair(&offer.code, "Pixel", remote(), now),
            PairSubmission::Rejected(_)
        ));
    }

    #[test]
    fn allow_stores_the_secret_with_owner_only_permissions_and_returns_it() {
        let dir = TempDir::new();
        let manager = PairingManager::load(dir.file(), advertisement()).expect("load");
        let now = Instant::now();
        let result = pair_once(&manager, now, vec![Capability::Mouse, Capability::Keyboard]);

        assert!(result.ok);
        let secret = result.secret.expect("the secret is returned once");
        assert_eq!(secret.len(), SECRET_BYTES * 2);
        assert_eq!(
            result.capabilities,
            Some(vec![Capability::Mouse, Capability::Keyboard])
        );
        assert!(dir.file().is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.file())
                .expect("stat the store")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "pairing store mode was {mode:o}");
        }

        // The file must not expose the secret through a Debug dump either.
        let loaded = PairingManager::load(dir.file(), advertisement()).expect("reload");
        assert_eq!(loaded.pairings().len(), 1);
        let pairings = loaded.pairings();
        assert_eq!(pairings[0].client_name, "Pixel");
        assert!(!format!("{pairings:?}").contains(&secret));
    }

    #[test]
    fn a_persisted_pairing_authenticates_after_a_restart() {
        let dir = TempDir::new();
        let now = Instant::now();
        let first = PairingManager::load(dir.file(), advertisement()).expect("load");
        let result = pair_once(&first, now, vec![Capability::Mouse]);
        let pairing_id = result.pairing_id.clone().expect("id");
        let secret = result.secret.clone().expect("secret");
        drop(first);

        let restarted = PairingManager::load(dir.file(), advertisement()).expect("reload");
        let nonce = fresh_nonce();
        let mac = hmac_hex(&secret, &nonce);
        assert_eq!(
            restarted.authenticate(&pairing_id, &mac, &nonce, remote(), now),
            AuthOutcome::Allowed {
                pairing_id,
                client_name: "Pixel".to_owned(),
                capabilities: vec![Capability::Mouse],
            }
        );
    }

    #[test]
    fn a_wrong_mac_is_rejected_and_a_used_secret_still_works_on_a_new_nonce() {
        let manager = manager();
        let now = Instant::now();
        let result = pair_once(&manager, now, vec![Capability::Mouse]);
        let pairing_id = result.pairing_id.expect("id");
        let secret = result.secret.expect("secret");

        let nonce = fresh_nonce();
        let wrong = hmac_hex(&secret, "some other nonce");
        assert!(matches!(
            manager.authenticate(&pairing_id, &wrong, &nonce, remote(), now),
            AuthOutcome::Denied { .. }
        ));

        let mac = hmac_hex(&secret, &nonce);
        assert!(matches!(
            manager.authenticate(&pairing_id, &mac, &nonce, remote(), now),
            AuthOutcome::Allowed { .. }
        ));
    }

    #[test]
    fn an_unknown_pairing_id_is_rejected_without_revealing_secrets() {
        let manager = manager();
        let now = Instant::now();

        let outcome = manager.authenticate("unknown", "00", "nonce", remote(), now);
        match outcome {
            AuthOutcome::Denied { reason, .. } => assert_eq!(reason, "unknown pairing"),
            other => panic!("expected denial, got {other:?}"),
        }
    }

    #[test]
    fn repeated_failures_back_off_but_never_lock_out_forever() {
        let manager = manager();
        let now = Instant::now();
        let result = pair_once(&manager, now, vec![Capability::Mouse]);
        let pairing_id = result.pairing_id.expect("id");

        // Two plain failures, then the third starts a backoff.
        for _ in 0..2 {
            assert!(matches!(
                manager.authenticate(&pairing_id, "00", "nonce", remote(), now),
                AuthOutcome::Denied {
                    retry_after: None,
                    ..
                }
            ));
        }
        match manager.authenticate(&pairing_id, "00", "nonce", remote(), now) {
            AuthOutcome::Denied {
                retry_after: Some(wait),
                ..
            } => assert_eq!(wait, Duration::from_secs(1)),
            other => panic!("expected a backoff, got {other:?}"),
        }
        // While blocked even a correct proof is refused.
        let secret = result.secret.expect("secret");
        let nonce = fresh_nonce();
        let mac = hmac_hex(&secret, &nonce);
        assert!(matches!(
            manager.authenticate(&pairing_id, &mac, &nonce, remote(), now),
            AuthOutcome::Denied {
                retry_after: Some(_),
                ..
            }
        ));

        // After the window, a correct proof is allowed again: no lockout.
        assert!(matches!(
            manager.authenticate(
                &pairing_id,
                &mac,
                &nonce,
                remote(),
                now + Duration::from_secs(1)
            ),
            AuthOutcome::Allowed { .. }
        ));
    }

    #[test]
    fn revocation_removes_the_pairing_and_notifies_listeners() {
        let dir = TempDir::new();
        let manager = PairingManager::load(dir.file(), advertisement()).expect("load");
        let now = Instant::now();
        let result = pair_once(&manager, now, vec![Capability::Mouse]);
        let pairing_id = result.pairing_id.expect("id");
        let secret = result.secret.expect("secret");
        let mut revocations = manager.subscribe_revocations();

        assert!(manager.revoke(&pairing_id).expect("revoke"));
        assert!(manager.pairings().is_empty());
        assert_eq!(
            revocations.try_recv().expect("a revocation notice"),
            pairing_id
        );

        let nonce = fresh_nonce();
        let mac = hmac_hex(&secret, &nonce);
        assert!(matches!(
            manager.authenticate(&pairing_id, &mac, &nonce, remote(), now),
            AuthOutcome::Denied { .. }
        ));

        let reloaded = PairingManager::load(dir.file(), advertisement()).expect("reload");
        assert!(reloaded.pairings().is_empty(), "revocation is persisted");
    }

    #[test]
    fn another_offer_denies_the_previous_pending_request() {
        let manager = manager();
        let now = Instant::now();
        let first = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&first.code, "Pixel", remote(), now)
        else {
            panic!("pending");
        };

        manager.start_pairing(now);
        let decision = manager.lock().decisions.get(&id).cloned();
        assert!(matches!(decision, Some(PairDecision::Denied(_))));
    }

    fn wrong_code(offer: &PairingOffer) -> &'static str {
        if offer.code == "000000" {
            "111111"
        } else {
            "000000"
        }
    }

    #[test]
    fn five_wrong_codes_expire_the_offer() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);

        for attempt in 1..MAX_OFFER_ATTEMPTS {
            assert!(
                matches!(
                    manager.submit_pair(wrong_code(&offer), "Pixel", remote(), now),
                    PairSubmission::Rejected(_)
                ),
                "attempt {attempt} is rejected but keeps the offer"
            );
            assert!(manager.current_pairing(now).is_some());
        }
        assert!(matches!(
            manager.submit_pair(wrong_code(&offer), "Pixel", remote(), now),
            PairSubmission::Rejected(_)
        ));
        assert!(
            manager.current_pairing(now).is_none(),
            "the fifth wrong code expires the offer"
        );
        assert!(matches!(
            manager.submit_pair(&offer.code, "Pixel", remote(), now),
            PairSubmission::Rejected(_)
        ));
    }

    #[test]
    fn a_correct_code_after_four_wrong_ones_still_pairs() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);

        for _ in 0..4 {
            assert!(matches!(
                manager.submit_pair(wrong_code(&offer), "Pixel", remote(), now),
                PairSubmission::Rejected(_)
            ));
        }

        assert!(matches!(
            manager.submit_pair(&offer.code, "Pixel", remote(), now),
            PairSubmission::Pending { .. }
        ));
    }

    #[test]
    fn a_new_offer_resets_the_attempt_budget() {
        let manager = manager();
        let now = Instant::now();
        let first = manager.start_pairing(now);
        for _ in 0..4 {
            manager.submit_pair(wrong_code(&first), "Pixel", remote(), now);
        }

        let second = manager.start_pairing(now);

        assert!(matches!(
            manager.submit_pair(&second.code, "Pixel", remote(), now),
            PairSubmission::Pending { .. }
        ));
    }

    #[test]
    fn an_approval_after_sixty_seconds_still_succeeds() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&offer.code, "Pixel", remote(), now)
        else {
            panic!("pending");
        };

        let result = manager
            .approve(&id, vec![Capability::Mouse], now + Duration::from_secs(60))
            .expect("the 120-second offer is still valid after 60 s");

        assert!(result.ok);
    }

    #[test]
    fn a_client_that_drops_while_waiting_can_retry_the_same_offer() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&offer.code, "Pixel", remote(), now)
        else {
            panic!("pending");
        };

        manager.client_left(&id);

        assert!(
            manager.current_pairing(now).is_some(),
            "a dropped connection must not consume the offer"
        );
        assert!(manager.pending().is_none());
        assert!(matches!(
            manager.submit_pair(&offer.code, "Pixel", remote(), now),
            PairSubmission::Pending { .. }
        ));
    }

    #[test]
    fn a_denial_carries_a_stable_reason_code_and_the_phone_sentence() {
        let manager = manager();
        let now = Instant::now();
        let offer = manager.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            manager.submit_pair(&offer.code, "Pixel", remote(), now)
        else {
            panic!("pending");
        };
        let mut events = manager.subscribe_changes();

        assert!(manager.deny_coded(&id, reason::DENIED_BY_USER, ""));

        let decided = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                PairingEvent::PendingDecided {
                    reason_code,
                    reason,
                    ..
                } => Some((reason_code, reason)),
                _ => None,
            })
            .expect("a decision is published");
        assert_eq!(decided.0, reason::DENIED_BY_USER);
        assert_eq!(
            decided.1.as_deref(),
            Some("the Host denied the pairing request")
        );
    }

    #[test]
    fn every_known_reason_code_maps_to_its_existing_sentence() {
        assert_eq!(
            known_reason(reason::EXPIRED),
            Some((reason::EXPIRED, "the pairing offer expired"))
        );
        assert_eq!(
            known_reason(reason::CANCELLED),
            Some((reason::CANCELLED, "the Host cancelled the pairing request"))
        );
        assert_eq!(
            known_reason(reason::DENIED_BY_USER),
            Some((
                reason::DENIED_BY_USER,
                "the Host denied the pairing request"
            ))
        );
        assert!(known_reason("future_reason").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_revocation_save_keeps_the_pairing_blocked_and_can_be_retried() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let manager = PairingManager::load(dir.file(), advertisement()).expect("load");
        let now = Instant::now();
        let result = pair_once(&manager, now, vec![Capability::Mouse]);
        let pairing_id = result.pairing_id.clone().expect("id");
        let secret = result.secret.expect("secret");

        // Make the directory read-only so the atomic replace cannot create a
        // temporary file.
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o500))
            .expect("make the store directory read-only");
        let failure = manager.revoke(&pairing_id);
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o700))
            .expect("restore the store directory");

        assert!(failure.is_err(), "a failed save is not reported as success");
        assert!(
            manager.pairings().is_empty(),
            "the secret is blocked in memory"
        );
        let nonce = fresh_nonce();
        let mac = hmac_hex(&secret, &nonce);
        assert!(matches!(
            manager.authenticate(&pairing_id, &mac, &nonce, remote(), now),
            AuthOutcome::Denied { .. }
        ));

        // The pairing is still in the file, so the retry writes the removal.
        assert!(manager.revoke(&pairing_id).expect("retry"));
        let reloaded = PairingManager::load(dir.file(), advertisement()).expect("reload");
        assert!(
            reloaded.pairings().is_empty(),
            "the retry persists the removal"
        );
    }
}
