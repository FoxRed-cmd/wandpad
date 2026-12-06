//! The per-connection handshake: `hello` → `challenge` → `pair` or `auth`.
//!
//! [`ConnectionAuth`] is transport-free like [`crate::session::Session`]. It
//! never trusts a connection on first use: `hello` is answered with a fresh
//! nonce, and a Session only starts after a stored pairing secret proves
//! itself. Pairing requests are routed to the window and wait for its
//! decision.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Instant;

use crate::input::Capabilities;
use crate::pairing::{self, PairDecision, PairSubmission, PairingManager};
use crate::proto::{self, AuthFail, AuthOk, Challenge, Error, Message, PairResult, Rejection};
use crate::session::SessionConfig;

/// What the transport must do after one handshake frame.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthStep {
    /// Nothing to send yet.
    Continue,
    /// Send these messages in order, then keep waiting for the proof.
    ///
    /// `hello_ok` is informational (host name, version, backend capabilities);
    /// it is not authentication. The following `challenge` starts the proof.
    Greeting {
        /// The `hello_ok` to send first.
        hello_ok: Message,
        /// The `challenge` to send second.
        challenge: Message,
    },
    /// A pairing request is waiting for Allow/Deny in the Host window.
    AwaitPairing {
        /// The request id the window acts on.
        id: String,
        /// The offer's expiry; the transport stops waiting then.
        expires_at: Instant,
    },
    /// The secret matched. Send `reply` (`auth_ok`) then hand the socket to a
    /// [`crate::session::Session`] with `granted`.
    Authenticated {
        /// The pairing that proved itself, used for targeted revocation.
        pairing_id: String,
        /// The name the Host window shows for this Pairing.
        client_name: String,
        /// What this pairing may send.
        granted: Capabilities,
        /// The `auth_ok` to send.
        reply: Message,
    },
    /// Send this final message and close normally (`pair_result`/`auth_fail`).
    Finish(Message),
    /// Send the error, then close as a protocol error.
    Reject(Rejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    AwaitingHello,
    AwaitingProof,
}

/// The handshake state of one connection.
#[derive(Debug)]
pub struct ConnectionAuth {
    config: SessionConfig,
    pairing: Arc<PairingManager>,
    remote: IpAddr,
    phase: Phase,
    nonce: Option<String>,
    last_seen: Instant,
}

impl ConnectionAuth {
    /// A connection that has not sent `hello` yet.
    pub fn new(
        config: SessionConfig,
        pairing: Arc<PairingManager>,
        remote: IpAddr,
        now: Instant,
    ) -> Self {
        Self {
            config,
            pairing,
            remote,
            phase: Phase::AwaitingHello,
            nonce: None,
            last_seen: now,
        }
    }

    /// Feed one text frame received at `now`.
    pub fn on_text(&mut self, frame: &str, now: Instant) -> AuthStep {
        if frame.len() > self.config.max_message_bytes {
            return AuthStep::Reject(rejection(
                proto::error_code::FRAME_TOO_LARGE,
                format!(
                    "frame is {} bytes; the limit is {}",
                    frame.len(),
                    self.config.max_message_bytes
                ),
            ));
        }

        let message = match proto::decode(frame) {
            Ok(message) => message,
            Err(error) => return AuthStep::Reject(Rejection::from(error)),
        };

        match self.phase {
            Phase::AwaitingHello => self.on_hello(message, now),
            Phase::AwaitingProof => self.on_proof(message, now),
        }
    }

    fn on_hello(&mut self, message: Message, now: Instant) -> AuthStep {
        let Message::Hello(hello) = message else {
            return AuthStep::Reject(rejection(
                proto::error_code::EXPECTED_HELLO,
                "the first frame must be a hello",
            ));
        };
        if let Err(mismatch) = proto::negotiate_version(hello.proto) {
            return AuthStep::Reject(Rejection::from(mismatch));
        }

        let nonce = pairing::fresh_nonce();
        self.nonce = Some(nonce.clone());
        self.phase = Phase::AwaitingProof;
        self.last_seen = now;
        AuthStep::Greeting {
            hello_ok: Message::HelloOk(proto::HelloOk {
                host_name: self.config.host_name.clone(),
                version: self.config.version.clone(),
                text_full: self.config.text_full.get(),
                capabilities: Some(pairing::from_input_capabilities(self.config.capabilities)),
            }),
            challenge: Message::Challenge(Challenge {
                host_name: self.config.host_name.clone(),
                version: self.config.version.clone(),
                nonce,
                text_full: self.config.text_full.get(),
            }),
        }
    }

    fn on_proof(&mut self, message: Message, now: Instant) -> AuthStep {
        match message {
            Message::Pair(pair) => {
                let decision =
                    self.pairing
                        .submit_pair(&pair.token, &pair.client_name, self.remote, now);
                match decision {
                    PairSubmission::Pending { id, expires_at } => {
                        AuthStep::AwaitPairing { id, expires_at }
                    }
                    PairSubmission::Rejected(reason) => {
                        AuthStep::Finish(Message::PairResult(PairResult {
                            ok: false,
                            pairing_id: None,
                            secret: None,
                            capabilities: None,
                            reason: Some(reason),
                        }))
                    }
                }
            }
            Message::Auth(auth) => {
                let nonce = self.nonce.clone().unwrap_or_default();
                let outcome = self.pairing.authenticate(
                    &auth.pairing_id,
                    &auth.mac,
                    &nonce,
                    self.remote,
                    now,
                );
                match outcome {
                    pairing::AuthOutcome::Allowed {
                        pairing_id,
                        client_name,
                        capabilities,
                    } => {
                        self.last_seen = now;
                        let backend = pairing::from_input_capabilities(self.config.capabilities);
                        let granted = pairing::intersect_capabilities(&capabilities, &backend);
                        AuthStep::Authenticated {
                            pairing_id,
                            client_name,
                            granted: pairing::to_input_capabilities(&granted),
                            reply: Message::AuthOk(AuthOk {
                                capabilities: granted,
                                host_name: self.config.host_name.clone(),
                                text_full: self.config.text_full.get(),
                            }),
                        }
                    }
                    pairing::AuthOutcome::Denied { reason, .. } => {
                        AuthStep::Finish(Message::AuthFail(AuthFail { reason }))
                    }
                }
            }
            other => AuthStep::Reject(rejection(
                proto::error_code::EXPECTED_AUTH,
                format!("expected auth or pair, got {}", other.type_name()),
            )),
        }
    }

    /// Binary frames are outside the JSON text protocol.
    pub fn on_binary(&mut self) -> AuthStep {
        AuthStep::Reject(rejection(
            proto::error_code::BAD_MESSAGE,
            "binary frames are not part of protocol 1",
        ))
    }

    /// True when the handshake has been silent for at least the timeout.
    pub fn timed_out(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_seen) >= self.config.silence_timeout
    }

    /// Treat this connection as alive while it waits for a Host-window
    /// decision after authentication (the busy/takeover path).
    pub fn keep_alive(&mut self, now: Instant) {
        self.last_seen = now;
    }

    /// Apply the window's decision to a connection that is waiting.
    ///
    /// An approval is narrowed to what the chosen backend can inject before it
    /// reaches the Client, so a mouse-only Host never grants keys or media.
    pub fn decision_step(&self, decision: PairDecision) -> AuthStep {
        match decision {
            PairDecision::Approved(mut result) => {
                let backend = pairing::from_input_capabilities(self.config.capabilities);
                result.capabilities = result
                    .capabilities
                    .map(|granted| pairing::intersect_capabilities(&granted, &backend));
                AuthStep::Finish(Message::PairResult(result))
            }
            PairDecision::Denied(reason) => AuthStep::Finish(Message::PairResult(PairResult {
                ok: false,
                pairing_id: None,
                secret: None,
                capabilities: None,
                reason: Some(reason),
            })),
        }
    }
}

fn rejection(code: &str, message: impl Into<String>) -> Rejection {
    Rejection {
        error: Error {
            code: code.to_owned(),
            message: message.into(),
        },
        close: proto::CloseDecision::AfterError,
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::pairing::{HostAdvertisement, PairingManager};
    use crate::test_support::hmac_hex;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("wandpad-auth-test-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn config() -> SessionConfig {
        SessionConfig {
            host_name: "desk".to_owned(),
            version: "0.1.0".to_owned(),
            text_full: crate::status::TextFull::from(true),
            ..SessionConfig::default()
        }
    }

    fn advertisement() -> HostAdvertisement {
        HostAdvertisement {
            host: "192.168.1.10".to_owned(),
            port: 17321,
            fingerprint: "AA:BB".to_owned(),
            name: "desk".to_owned(),
        }
    }

    const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");

    fn hello(auth: &mut ConnectionAuth, now: Instant) -> String {
        let AuthStep::Greeting {
            hello_ok: Message::HelloOk(hello_ok),
            challenge: Message::Challenge(challenge),
        } = auth.on_text(HELLO, now)
        else {
            panic!("hello is answered with hello_ok then a challenge");
        };
        assert_eq!(hello_ok.host_name, "desk");
        challenge.nonce
    }

    #[test]
    fn hello_is_answered_with_hello_ok_then_a_fresh_challenge() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let mut auth = ConnectionAuth::new(config(), pairing, "192.168.1.50".parse().unwrap(), now);

        let AuthStep::Greeting {
            hello_ok: Message::HelloOk(hello_ok),
            challenge: Message::Challenge(challenge),
        } = auth.on_text(HELLO, now)
        else {
            panic!("hello_ok then challenge");
        };
        assert_eq!(hello_ok.host_name, "desk");
        assert_eq!(hello_ok.version, "0.1.0");
        assert!(hello_ok.text_full);
        assert_eq!(
            hello_ok.capabilities,
            Some(vec![
                proto::Capability::Mouse,
                proto::Capability::Keyboard,
                proto::Capability::Media
            ]),
            "hello_ok advertises the actual backend, not the Default guess"
        );
        assert_eq!(challenge.nonce.len(), 64);
    }

    #[test]
    fn every_greeting_reads_the_live_text_full_value() {
        use crate::status::StatusHandle;
        use crate::text::TextState;

        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let status = StatusHandle::new(0);
        let now = Instant::now();

        status.set_text(TextState::NeedsGrant, None, false);
        let mut auth = ConnectionAuth::new(
            SessionConfig {
                text_full: status.text_full(),
                ..config()
            },
            Arc::clone(&pairing),
            "192.168.1.50".parse().unwrap(),
            now,
        );
        let AuthStep::Greeting {
            hello_ok: Message::HelloOk(hello_ok),
            challenge: Message::Challenge(challenge),
        } = auth.on_text(HELLO, now)
        else {
            panic!("hello_ok then challenge");
        };
        assert!(!hello_ok.text_full, "hello_ok must read the live value");
        assert!(!challenge.text_full, "challenge must read the live value");
        let nonce = challenge.nonce;

        // An auth_ok emitted while the value is still false must not repeat a
        // stale handshake copy either.
        let session = pairing.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            pairing.submit_pair(&session.code, "Pixel", "192.168.1.50".parse().unwrap(), now)
        else {
            panic!("pending");
        };
        let result = pairing
            .approve(&id, vec![proto::Capability::Keyboard], now)
            .expect("approved");
        let id = result.pairing_id.expect("id");
        let secret = result.secret.expect("secret");
        let mac = hmac_hex(&secret, &nonce);
        let AuthStep::Authenticated { reply, .. } = auth.on_text(
            &format!(r#"{{"t":"auth","pairing_id":"{id}","mac":"{mac}"}}"#),
            now,
        ) else {
            panic!("expected auth_ok");
        };
        let Message::AuthOk(ok) = reply else {
            panic!("auth_ok");
        };
        assert!(!ok.text_full, "auth_ok must read the live value");

        status.set_text(TextState::Granted, None, true);
        let mut auth = ConnectionAuth::new(
            SessionConfig {
                text_full: status.text_full(),
                ..config()
            },
            pairing,
            "192.168.1.50".parse().unwrap(),
            now,
        );
        let AuthStep::Greeting {
            hello_ok: Message::HelloOk(hello_ok),
            challenge: Message::Challenge(challenge),
        } = auth.on_text(HELLO, now)
        else {
            panic!("hello_ok then challenge");
        };
        assert!(hello_ok.text_full, "a later connection sees the grant");
        assert!(challenge.text_full);
    }

    #[test]
    fn a_wrong_secret_finishes_with_auth_fail() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let session = pairing.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            pairing.submit_pair(&session.code, "Pixel", "192.168.1.50".parse().unwrap(), now)
        else {
            panic!("pending");
        };
        let result = pairing
            .approve(&id, vec![proto::Capability::Mouse], now)
            .expect("approved");
        let id = result.pairing_id.expect("id");

        let mut auth = ConnectionAuth::new(config(), pairing, "192.168.1.50".parse().unwrap(), now);
        hello(&mut auth, now);
        let AuthStep::Finish(Message::AuthFail(fail)) = auth.on_text(
            &format!(r#"{{"t":"auth","pairing_id":"{id}","mac":"00"}}"#),
            now,
        ) else {
            panic!("a wrong MAC is an auth_fail");
        };
        assert_eq!(fail.reason, "authentication failed");
    }

    #[test]
    fn a_correct_secret_starts_the_session_with_stored_capabilities() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let session = pairing.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            pairing.submit_pair(&session.code, "Pixel", "192.168.1.50".parse().unwrap(), now)
        else {
            panic!("pending");
        };
        let result = pairing
            .approve(&id, vec![proto::Capability::Keyboard], now)
            .expect("approved");
        let id = result.pairing_id.expect("id");
        let secret = result.secret.expect("secret");

        let mut auth = ConnectionAuth::new(config(), pairing, "192.168.1.50".parse().unwrap(), now);
        let nonce = hello(&mut auth, now);
        let mac = hmac_hex(&secret, &nonce);
        let step = auth.on_text(
            &format!(r#"{{"t":"auth","pairing_id":"{id}","mac":"{mac}"}}"#),
            now,
        );

        let AuthStep::Authenticated { granted, reply, .. } = step else {
            panic!("expected auth_ok, got {step:?}");
        };
        assert!(granted.keyboard && !granted.mouse && !granted.media);
        let Message::AuthOk(ok) = reply else {
            panic!("auth_ok");
        };
        assert_eq!(ok.capabilities, vec![proto::Capability::Keyboard]);
        assert_eq!(ok.host_name, "desk");
    }

    #[test]
    fn a_pair_request_waits_for_the_window_then_finishes_with_pair_result() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let session = pairing.start_pairing(now);
        let mut auth = ConnectionAuth::new(
            config(),
            Arc::clone(&pairing),
            "192.168.1.50".parse().unwrap(),
            now,
        );
        hello(&mut auth, now);

        let step = auth.on_text(
            &format!(
                r#"{{"t":"pair","token":"{}","client_name":"Pixel"}}"#,
                session.token
            ),
            now,
        );
        let AuthStep::AwaitPairing { id, .. } = step else {
            panic!("awaits approval, got {step:?}");
        };
        pairing
            .approve(&id, vec![proto::Capability::Mouse], now)
            .expect("approved");
        let decision = futures_block_on(pairing.wait_for_decision(&id));
        let AuthStep::Finish(Message::PairResult(result)) = auth.decision_step(decision) else {
            panic!("pair_result");
        };
        assert!(result.ok);
        assert!(result.secret.is_some());
    }

    #[test]
    fn pair_result_capabilities_are_intersected_with_the_backend() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let offer = pairing.start_pairing(now);
        let mut auth = ConnectionAuth::new(
            SessionConfig {
                capabilities: Capabilities::MOUSE_ONLY,
                ..config()
            },
            Arc::clone(&pairing),
            "192.168.1.50".parse().unwrap(),
            now,
        );
        hello(&mut auth, now);

        let AuthStep::AwaitPairing { id, .. } = auth.on_text(
            &format!(
                r#"{{"t":"pair","token":"{}","client_name":"Pixel"}}"#,
                offer.token
            ),
            now,
        ) else {
            panic!("awaits approval");
        };
        let approved = pairing
            .approve(
                &id,
                vec![
                    proto::Capability::Mouse,
                    proto::Capability::Keyboard,
                    proto::Capability::Media,
                ],
                now,
            )
            .expect("approved");

        let AuthStep::Finish(Message::PairResult(result)) =
            auth.decision_step(PairDecision::Approved(approved))
        else {
            panic!("pair_result");
        };
        assert_eq!(
            result.capabilities,
            Some(vec![proto::Capability::Mouse]),
            "a mouse-only backend cannot grant keyboard or media"
        );
    }

    #[test]
    fn auth_ok_capabilities_are_intersected_with_the_backend() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        let offer = pairing.start_pairing(now);
        let PairSubmission::Pending { id, .. } =
            pairing.submit_pair(&offer.code, "Pixel", "192.168.1.50".parse().unwrap(), now)
        else {
            panic!("pending");
        };
        let result = pairing
            .approve(
                &id,
                vec![
                    proto::Capability::Mouse,
                    proto::Capability::Keyboard,
                    proto::Capability::Media,
                ],
                now,
            )
            .expect("approved");
        let id = result.pairing_id.expect("id");
        let secret = result.secret.expect("secret");

        let mut auth = ConnectionAuth::new(
            SessionConfig {
                capabilities: Capabilities::MOUSE_ONLY,
                ..config()
            },
            pairing,
            "192.168.1.50".parse().unwrap(),
            now,
        );
        let nonce = hello(&mut auth, now);
        let mac = hmac_hex(&secret, &nonce);
        let AuthStep::Authenticated { granted, reply, .. } = auth.on_text(
            &format!(r#"{{"t":"auth","pairing_id":"{id}","mac":"{mac}"}}"#),
            now,
        ) else {
            panic!("auth_ok");
        };

        assert!(granted.mouse && !granted.keyboard && !granted.media);
        let Message::AuthOk(ok) = reply else {
            panic!("auth_ok");
        };
        assert_eq!(ok.capabilities, vec![proto::Capability::Mouse]);
    }

    fn futures_block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(future)
    }

    #[test]
    fn a_pair_request_with_a_wrong_code_finishes_without_storing() {
        let directory = TempDir::new();
        let pairing = Arc::new(
            PairingManager::load(directory.0.join("pairings.toml"), advertisement())
                .expect("pairing store"),
        );
        let now = Instant::now();
        pairing.start_pairing(now);
        let mut auth = ConnectionAuth::new(
            config(),
            Arc::clone(&pairing),
            "192.168.1.50".parse().unwrap(),
            now,
        );
        hello(&mut auth, now);

        let step = auth.on_text(
            r#"{"t":"pair","token":"000000","client_name":"Pixel"}"#,
            now,
        );

        let AuthStep::Finish(Message::PairResult(result)) = step else {
            panic!("pair_result denial");
        };
        assert!(!result.ok);
        assert!(result.reason.is_some());
        assert!(pairing.pairings().is_empty());
    }
}
