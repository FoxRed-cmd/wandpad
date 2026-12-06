//! End-to-end pairing and HMAC auth over the real TLS WebSocket listener.
//!
//! These tests exercise the same code path as the Host window: generate an
//! offer, submit the token from a client, approve in-process, store the secret,
//! then reconnect with `challenge` → `auth` and prove the Session works.

use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::pairing::PairSubmission;
use wandpad::proto::{self, Capability, Message};
use wandpad::session::SessionConfig;

use crate::common::{RunningHost, Ws, authenticate, issue_pairing, mac_hex};

mod common;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const DEADLINE: Duration = Duration::from_secs(10);
const STEP: Duration = Duration::from_millis(5);

async fn start() -> RunningHost {
    RunningHost::start(
        "pairing-harness",
        SessionConfig {
            host_name: "desk".to_owned(),
            version: "0.1.0".to_owned(),
            text_full: true.into(),
            ..SessionConfig::default()
        },
    )
    .await
}

async fn wait_for_commands(host: &RunningHost, expected: usize) {
    timeout(DEADLINE, async {
        loop {
            if host.commands().len() >= expected {
                return;
            }
            sleep(STEP).await;
        }
    })
    .await
    .expect("the Command reaches the fake backend");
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

/// Send `hello` and consume the `hello_ok` then `challenge` in order.
async fn greet(socket: &mut Ws) -> proto::Challenge {
    send(socket, HELLO).await;
    let Some(Message::HelloOk(hello_ok)) = next_message(socket).await else {
        panic!("hello is answered with hello_ok first");
    };
    assert_eq!(hello_ok.host_name, "desk");
    assert_eq!(hello_ok.version, "0.1.0");
    assert!(
        hello_ok.capabilities.is_some(),
        "hello_ok carries the backend capabilities"
    );
    let Some(Message::Challenge(challenge)) = next_message(socket).await else {
        panic!("challenge follows hello_ok");
    };
    challenge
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

/// The close-frame reason, which the Client uses to clear a revoked Pairing.
async fn expect_close_reason(socket: &mut Ws) -> Option<String> {
    loop {
        match timeout(DEADLINE, socket.next())
            .await
            .expect("the Host closes")
        {
            Some(Ok(WsMessage::Close(frame))) => {
                return frame.map(|frame| frame.reason.to_string());
            }
            Some(Ok(WsMessage::Text(_) | WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(other)) => panic!("unexpected frame while closing: {other:?}"),
            Some(Err(_)) => return None,
            None => return None,
        }
    }
}

#[tokio::test]
async fn pair_then_reconnect_authenticates_and_controls_the_host() {
    let host = start().await;
    let now = Instant::now();
    let offer = host.pairing.start_pairing(now);

    let mut socket = host.connect().await;
    greet(&mut socket).await;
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
    wait_for_commands(&host, 1).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_wrong_secret_gets_auth_fail_and_never_starts_a_session() {
    let host = start().await;
    let (pairing_id, _secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;

    let challenge = greet(&mut socket).await;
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
    let host = start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;

    let challenge = greet(&mut socket).await;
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
    let host = start().await;
    let now = Instant::now();
    let offer = host.pairing.start_pairing(now);

    let mut socket = host.connect().await;
    greet(&mut socket).await;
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
    let host = start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;
    authenticate(&mut socket, &pairing_id, &secret).await;

    assert!(host.pairing.revoke(&pairing_id).expect("revoke"));
    assert_eq!(
        expect_close_reason(&mut socket).await.as_deref(),
        Some("pairing revoked"),
        "the Client recognises this reason and clears its stored Pairing"
    );
    drop(socket);

    let mut socket = host.connect().await;
    authenticate_expecting_failure(&mut socket, &pairing_id, &secret).await;
    host.stop().await;
}

/// Send hello/challenge/auth with a revoked secret; expect auth_fail.
async fn authenticate_expecting_failure(socket: &mut Ws, pairing_id: &str, secret: &str) {
    let challenge = greet(socket).await;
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
    let host = start().await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let (second_id, second_secret) = common::issue_pairing_named(&host.pairing, "second-client");

    let mut first = host.connect().await;
    authenticate(&mut first, &pairing_id, &secret).await;

    let mut second = host.connect().await;
    let challenge = greet(&mut second).await;
    let mac = mac_hex(&second_secret, &challenge.nonce);
    send(
        &mut second,
        &format!(r#"{{"t":"auth","pairing_id":"{second_id}","mac":"{mac}"}}"#),
    )
    .await;
    let Some(Message::Busy(busy)) = next_message(&mut second).await else {
        panic!("busy");
    };
    assert_eq!(busy.reason_code, proto::BusyReason::InUse);
    assert!(busy.reason.contains("active Session"));
    // The socket stays open so the Client can ask for a confirmed takeover.
    send(&mut second, r#"{"t":"ping","id":1,"ts":0}"#).await;
    assert!(
        matches!(next_message(&mut second).await, Some(Message::Pong(_))),
        "a busy Client keeps its socket for a takeover request"
    );

    drop(second);
    drop(first);
    host.stop().await;
}

#[tokio::test]
async fn a_mouse_only_backend_never_grants_keyboard_or_media() {
    let host = RunningHost::start_mouse_only(
        "pairing-harness",
        SessionConfig {
            host_name: "desk".to_owned(),
            version: "0.1.0".to_owned(),
            text_full: true.into(),
            ..SessionConfig::default()
        },
    )
    .await;
    let (pairing_id, secret) = issue_pairing(&host.pairing);
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let Some(Message::HelloOk(hello_ok)) = next_message(&mut socket).await else {
        panic!("hello_ok");
    };
    assert_eq!(
        hello_ok.capabilities,
        Some(vec![Capability::Mouse]),
        "hello_ok already tells the Client the backend is mouse-only"
    );
    let Some(Message::Challenge(challenge)) = next_message(&mut socket).await else {
        panic!("challenge");
    };
    let mac = mac_hex(&secret, &challenge.nonce);
    send(
        &mut socket,
        &format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#),
    )
    .await;
    let Some(Message::AuthOk(ok)) = next_message(&mut socket).await else {
        panic!("auth_ok");
    };
    assert_eq!(
        ok.capabilities,
        vec![Capability::Mouse],
        "stored keyboard/media are narrowed to the backend"
    );

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    let Some(Message::Error(error)) = next_message(&mut socket).await else {
        panic!("capability denial");
    };
    assert_eq!(error.code, "capability_denied");
    expect_close(&mut socket).await;

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_withdrawn_offer_or_second_pair_request_cannot_race_the_window() {
    let host = start().await;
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
