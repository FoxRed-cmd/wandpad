//! End-to-end pairing and HMAC auth over the real TLS WebSocket listener.
//!
//! These tests exercise the same code path as the Host window: generate an
//! offer, submit the token from a client, approve in-process, store the secret,
//! then reconnect with `challenge` → `auth` and prove the Session works.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::input::FakeBackend;
use wandpad::net::Server;
use wandpad::pairing::{PairSubmission, PairingManager};
use wandpad::proto::{self, Capability, Message};
use wandpad::session::SessionConfig;
use wandpad::status::StatusHandle;

use crate::common::{
    TempDir, Ws, authenticate, generate_identity, issue_pairing, mac_hex, pairing_manager,
};

mod common;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const DEADLINE: Duration = Duration::from_secs(10);
const STEP: Duration = Duration::from_millis(5);

struct TestHost {
    url: String,
    client_config: Arc<rustls::ClientConfig>,
    pairing: Arc<PairingManager>,
    backend: Arc<FakeBackend>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    _directory: TempDir,
}

impl TestHost {
    async fn start() -> Self {
        let directory = TempDir::new("pairing-harness");
        let identity = generate_identity(directory.path());
        let client_config = common::client_config(identity.certificate().clone());
        let backend = Arc::new(FakeBackend::new());
        let status = StatusHandle::new(0, true);
        let pairing = pairing_manager(directory.path());
        let server = Server::bind_with_status(
            ("127.0.0.1", 0),
            backend.clone(),
            SessionConfig {
                host_name: "desk".to_owned(),
                version: "0.1.0".to_owned(),
                text_full: true,
                ..SessionConfig::default()
            },
            status,
            identity,
            Arc::clone(&pairing),
        )
        .await
        .expect("bind the pairing Host");
        let address = server.local_addr().expect("bound address");
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
                .expect("serve the pairing Host");
        });
        Self {
            url: format!("wss://{address}/"),
            client_config,
            pairing,
            backend,
            shutdown: Some(shutdown),
            task: Some(task),
            _directory: directory,
        }
    }

    async fn connect(&self) -> Ws {
        common::connect(&self.url, self.client_config.clone())
            .await
            .expect("connect to the pairing Host")
    }

    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.task.take() {
            timeout(DEADLINE, task)
                .await
                .expect("the server stops")
                .expect("the server task does not panic");
        }
    }

    async fn wait_for_pending(&self) {
        timeout(DEADLINE, async {
            loop {
                if self.pairing.pending().is_some() {
                    return;
                }
                sleep(STEP).await;
            }
        })
        .await
        .expect("the pairing request reaches the window");
    }

    async fn wait_for_commands(&self, expected: usize) {
        timeout(DEADLINE, async {
            loop {
                if self.backend.commands().len() >= expected {
                    return;
                }
                sleep(STEP).await;
            }
        })
        .await
        .expect("the Command reaches the fake backend");
    }
}

impl Drop for TestHost {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn send(socket: &mut Ws, frame: &str) {
    socket
        .send(WsMessage::Text(frame.to_owned().into()))
        .await
        .expect("send a frame");
}

async fn next_message(socket: &mut Ws) -> Option<Message> {
    loop {
        match timeout(DEADLINE, socket.next())
            .await
            .expect("a frame before the deadline")
        {
            Some(Ok(WsMessage::Text(text))) => {
                return Some(proto::decode(&text).expect("valid protocol frame"));
            }
            Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(WsMessage::Close(_))) | None => return None,
            Some(Ok(other)) => panic!("unexpected WebSocket frame: {other:?}"),
            Some(Err(error)) => panic!("WebSocket error: {error}"),
        }
    }
}

async fn expect_close(socket: &mut Ws) {
    loop {
        match timeout(DEADLINE, socket.next())
            .await
            .expect("the Host closes")
        {
            Some(Ok(WsMessage::Close(_))) | None => return,
            Some(Ok(WsMessage::Text(_) | WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(other)) => panic!("unexpected frame while closing: {other:?}"),
            Some(Err(_)) => return,
        }
    }
}

#[tokio::test]
async fn pair_then_reconnect_authenticates_and_controls_the_host() {
    let host = TestHost::start().await;
    let now = Instant::now();
    let offer = host.pairing.start_pairing(now);

    let mut socket = host.connect().await;
    send(&mut socket, HELLO).await;
    let Some(Message::Challenge(_)) = next_message(&mut socket).await else {
        panic!("hello is answered with a challenge");
    };
    send(
        &mut socket,
        &format!(
            r#"{{"t":"pair","token":"{}","client_name":"Pixel 9"}}"#,
            offer.token
        ),
    )
    .await;
    host.wait_for_pending().await;
    let pending = host.pairing.pending().expect("pending");
    host.pairing
        .approve(
            &pending.id,
            vec![Capability::Mouse, Capability::Keyboard, Capability::Media],
            Instant::now(),
        )
        .expect("approve");

    let Some(Message::PairResult(result)) = next_message(&mut socket).await else {
        panic!("pair_result");
    };
    assert!(result.ok);
    let pairing_id = result.pairing_id.expect("pairing id");
    let secret = result.secret.expect("secret");
    assert_eq!(secret.len(), 64);
    assert_eq!(host.pairing.pairings().len(), 1);
    assert_eq!(host.pairing.pairings()[0].client_name, "Pixel 9");

    // The pairing connection ends after pair_result; the Client reconnects.
    expect_close(&mut socket).await;

    let mut socket = host.connect().await;
    authenticate(&mut socket, &pairing_id, &secret).await;
    send(&mut socket, r#"{"t":"move","dx":4.0,"dy":1.0}"#).await;
    host.wait_for_commands(1).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_wrong_secret_gets_auth_fail_and_never_starts_a_session() {
    let host = TestHost::start().await;
    let (pairing_id, _secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let Some(Message::Challenge(challenge)) = next_message(&mut socket).await else {
        panic!("challenge");
    };
    send(
        &mut socket,
        &format!(
            r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{}"}}"#,
            "00".repeat(32)
        ),
    )
    .await;
    let Some(Message::AuthFail(fail)) = next_message(&mut socket).await else {
        panic!("auth_fail");
    };
    assert_eq!(fail.reason, "authentication failed");
    assert!(!challenge.nonce.is_empty());
    expect_close(&mut socket).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_replayed_auth_frame_is_rejected_after_the_session_starts() {
    let host = TestHost::start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let Some(Message::Challenge(challenge)) = next_message(&mut socket).await else {
        panic!("challenge");
    };
    let mac = mac_hex(&secret, &challenge.nonce);
    let frame = format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#);
    send(&mut socket, &frame).await;
    assert!(matches!(
        next_message(&mut socket).await,
        Some(Message::AuthOk(_))
    ));

    // Replaying the same proof inside the active Session is not a second
    // authentication; it is an unexpected message and closes the Session.
    send(&mut socket, &frame).await;
    let Some(Message::Error(error)) = next_message(&mut socket).await else {
        panic!("the replay is rejected");
    };
    assert_eq!(error.code, "unexpected_message");
    expect_close(&mut socket).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn denial_returns_a_reason_and_stores_nothing() {
    let host = TestHost::start().await;
    let now = Instant::now();
    let offer = host.pairing.start_pairing(now);

    let mut socket = host.connect().await;
    send(&mut socket, HELLO).await;
    assert!(matches!(
        next_message(&mut socket).await,
        Some(Message::Challenge(_))
    ));
    send(
        &mut socket,
        &format!(
            r#"{{"t":"pair","token":"{}","client_name":"Pixel"}}"#,
            offer.code
        ),
    )
    .await;
    host.wait_for_pending().await;
    let pending = host.pairing.pending().expect("pending");
    assert!(host.pairing.deny(&pending.id, "not now"));

    let Some(Message::PairResult(result)) = next_message(&mut socket).await else {
        panic!("pair_result");
    };
    assert!(!result.ok);
    assert_eq!(result.reason.as_deref(), Some("not now"));
    assert!(host.pairing.pairings().is_empty());
    expect_close(&mut socket).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn revocation_disconnects_the_live_session_and_blocks_the_old_secret() {
    let host = TestHost::start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;
    authenticate(&mut socket, &pairing_id, &secret).await;

    assert!(host.pairing.revoke(&pairing_id).expect("revoke"));
    expect_close(&mut socket).await;
    drop(socket);

    let mut socket = host.connect().await;
    authenticate_expecting_failure(&mut socket, &pairing_id, &secret).await;
    host.stop().await;
}

/// Send hello/challenge/auth with a revoked secret; expect auth_fail.
async fn authenticate_expecting_failure(socket: &mut Ws, pairing_id: &str, secret: &str) {
    send(socket, HELLO).await;
    let Some(Message::Challenge(challenge)) = next_message(socket).await else {
        panic!("challenge");
    };
    let mac = mac_hex(secret, &challenge.nonce);
    send(
        socket,
        &format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#),
    )
    .await;
    let Some(Message::AuthFail(fail)) = next_message(socket).await else {
        panic!("auth_fail");
    };
    assert_eq!(fail.reason, "unknown pairing");
}

#[tokio::test]
async fn a_second_paired_client_is_told_the_host_is_busy() {
    let host = TestHost::start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);

    let mut first = host.connect().await;
    authenticate(&mut first, &pairing_id, &secret).await;

    let mut second = host.connect().await;
    send(&mut second, HELLO).await;
    let Some(Message::Challenge(challenge)) = next_message(&mut second).await else {
        panic!("challenge");
    };
    let mac = mac_hex(&secret, &challenge.nonce);
    send(
        &mut second,
        &format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#),
    )
    .await;
    let Some(Message::Busy(busy)) = next_message(&mut second).await else {
        panic!("busy");
    };
    assert!(busy.reason.contains("active Session"));
    expect_close(&mut second).await;

    drop(first);
    host.stop().await;
}

#[tokio::test]
async fn a_withdrawn_offer_or_second_pair_request_cannot_race_the_window() {
    let host = TestHost::start().await;
    let now = Instant::now();
    let offer = host.pairing.start_pairing(now);
    let PairSubmission::Pending { id, .. } =
        host.pairing
            .submit_pair(&offer.token, "first", "127.0.0.1".parse().unwrap(), now)
    else {
        panic!("pending");
    };

    // Generating a new offer denies the old pending request.
    host.pairing.start_pairing(now);
    let decision = tokio::time::timeout(DEADLINE, host.pairing.wait_for_decision(&id))
        .await
        .expect("decision");
    assert!(matches!(
        decision,
        wandpad::pairing::PairDecision::Denied(_)
    ));
    assert!(host.pairing.pairings().is_empty());
    host.stop().await;
}
