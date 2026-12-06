//! One Session per Host, confirmed takeover and takeover rate limiting over a
//! real TLS WebSocket with the fake Input backend.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::input::Command;
use wandpad::proto::{self, BusyReason, EvictionReason, Message};
use wandpad::session::SessionConfig;

use crate::common::{RunningHost, Ws};

mod common;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const DEADLINE: Duration = Duration::from_secs(10);

fn config() -> SessionConfig {
    SessionConfig {
        host_name: "desk".to_owned(),
        version: "0.1.0".to_owned(),
        ..SessionConfig::default()
    }
}

async fn send(socket: &mut Ws, frame: &str) {
    socket
        .send(WsMessage::Text(frame.to_owned().into()))
        .await
        .expect("send a WebSocket text frame");
}

async fn next_message(socket: &mut Ws) -> Option<Message> {
    loop {
        match timeout(DEADLINE, socket.next())
            .await
            .expect("the Host answers before the deadline")
        {
            Some(Ok(WsMessage::Text(text))) => {
                return Some(proto::decode(&text).expect("a valid protocol frame"));
            }
            Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(WsMessage::Close(_))) | None => return None,
            Some(Ok(other)) => panic!("unexpected WebSocket message: {other:?}"),
            Some(Err(error)) => panic!("WebSocket error: {error}"),
        }
    }
}

/// `hello` → `challenge` → `auth`, returning the Host's final handshake frame
/// (`auth_ok`, `auth_fail` or `busy`).
async fn login(socket: &mut Ws, pairing_id: &str, secret: &str) -> Message {
    send(socket, HELLO).await;
    let hello_ok = next_message(socket).await.expect("hello_ok");
    assert!(matches!(hello_ok, Message::HelloOk(_)), "got {hello_ok:?}");
    let challenge = next_message(socket).await.expect("challenge");
    let Message::Challenge(challenge) = challenge else {
        panic!("expected challenge, got {challenge:?}");
    };
    let mac = common::mac_hex(secret, &challenge.nonce);
    send(
        socket,
        &format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#),
    )
    .await;
    next_message(socket).await.expect("an auth response")
}

fn busy_reason(message: Message) -> String {
    let Message::Busy(busy) = message else {
        panic!("expected busy, got {message:?}");
    };
    busy.reason
}

fn auth_ok(message: Message) -> proto::AuthOk {
    let Message::AuthOk(ok) = message else {
        panic!("expected auth_ok, got {message:?}");
    };
    ok
}

#[tokio::test]
async fn a_second_authenticated_client_is_told_busy_and_the_first_keeps_working() {
    let host = RunningHost::start("takeover-busy", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);
    assert_eq!(host.status.snapshot().active_sessions, 1);

    let mut b = host.connect().await;
    let reason = busy_reason(login(&mut b, &b_id, &b_secret).await);
    assert!(reason.contains("Phone A"), "reason was: {reason}");

    send(&mut a, r#"{"t":"move","dx":2.0,"dy":0.0}"#).await;
    assert!(
        !host.wait_for_commands(1).await.is_empty(),
        "the active Session keeps working while another Client waits"
    );

    send(&mut b, r#"{"t":"ping","id":1,"ts":0}"#).await;
    assert!(
        matches!(next_message(&mut b).await, Some(Message::Pong(_))),
        "a busy Client keeps its socket for a takeover request"
    );

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn an_allowed_takeover_evicts_with_a_reason_and_admits_the_new_client() {
    let host = RunningHost::start("takeover-allow", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    let mut b = host.connect().await;
    busy_reason(login(&mut b, &b_id, &b_secret).await);
    send(&mut b, r#"{"t":"takeover","request":true}"#).await;
    let waiting = busy_reason(next_message(&mut b).await.expect("a waiting notice"));
    assert!(waiting.contains("waiting"), "{waiting}");

    let request = host.wait_for_takeover().await;
    assert_eq!(request.client_name, "Phone B");
    assert_eq!(request.active_client, "Phone A");

    let decision = host.arbiter.allow(&request.id).expect("allow");
    let wandpad::arbiter::TakeoverDecision::Allowed { reason, .. } = decision else {
        panic!("expected an allowance");
    };
    assert_eq!(reason, "taken over by Phone B");

    let evicted = next_message(&mut a).await.expect("the old Session is told");
    let Message::Evicted(evicted) = evicted else {
        panic!("expected evicted, got {evicted:?}");
    };
    assert_eq!(evicted.reason, "taken over by Phone B");

    auth_ok(
        next_message(&mut b)
            .await
            .expect("the requester is admitted"),
    );

    send(&mut b, r#"{"t":"move","dx":5.0,"dy":0.0}"#).await;
    assert!(
        !host.wait_for_commands(1).await.is_empty(),
        "the new Session owns the Host"
    );

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn a_denied_takeover_leaves_the_first_session_untouched() {
    let host = RunningHost::start("takeover-deny", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    let mut b = host.connect().await;
    busy_reason(login(&mut b, &b_id, &b_secret).await);
    send(&mut b, r#"{"t":"takeover","request":true}"#).await;
    busy_reason(next_message(&mut b).await.expect("a waiting notice"));

    let request = host.wait_for_takeover().await;
    assert!(host.arbiter.deny(&request.id, "not now"));

    let denied = busy_reason(next_message(&mut b).await.expect("the denial"));
    assert!(denied.contains("not now"), "{denied}");

    // The old Session was not evicted and still injects.
    send(&mut a, r#"{"t":"ping","id":9,"ts":0}"#).await;
    assert!(
        matches!(next_message(&mut a).await, Some(Message::Pong(_))),
        "the old Session is still alive after a denial"
    );
    send(&mut a, r#"{"t":"move","dx":1.0,"dy":0.0}"#).await;
    assert!(!host.wait_for_commands(1).await.is_empty());

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn takeover_still_requires_a_valid_hmac() {
    let host = RunningHost::start("takeover-hmac", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, _b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    let mut b = host.connect().await;
    let response = login(&mut b, &b_id, &"00".repeat(32)).await;
    let Message::AuthFail(fail) = response else {
        panic!("a wrong secret must fail, got {response:?}");
    };
    assert!(fail.reason.contains("authentication failed"), "{fail:?}");
    assert!(
        host.arbiter.pending().is_none(),
        "no takeover prompt appears"
    );

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn takeover_requests_are_rate_limited_per_pairing() {
    let host = RunningHost::start("takeover-rate", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    for _ in 0..wandpad::arbiter::MAX_TAKEOVER_REQUESTS {
        let mut b = host.connect().await;
        busy_reason(login(&mut b, &b_id, &b_secret).await);
        send(&mut b, r#"{"t":"takeover","request":true}"#).await;
        busy_reason(next_message(&mut b).await.expect("a waiting notice"));
        let request = host.wait_for_takeover().await;
        assert!(host.arbiter.deny(&request.id, "no"));
        busy_reason(next_message(&mut b).await.expect("the denial"));
    }

    let mut b = host.connect().await;
    busy_reason(login(&mut b, &b_id, &b_secret).await);
    send(&mut b, r#"{"t":"takeover","request":true}"#).await;
    let limited = busy_reason(next_message(&mut b).await.expect("a rate-limit notice"));
    assert!(limited.contains("too many"), "{limited}");
    assert!(
        host.arbiter.pending().is_none(),
        "a rate-limited request never reaches the window"
    );

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn a_reconnect_from_the_same_pairing_supersedes_its_stale_session() {
    let host = RunningHost::start("takeover-reconnect", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    // The phone that was live on `a` loses Wi-Fi only on its radio: the Host
    // still sees the old socket, but the phone reconnects with the same
    // Pairing before the 4 s silence timeout.
    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    let mut a_again = host.connect().await;
    auth_ok(login(&mut a_again, &a_id, &a_secret).await);

    let evicted = next_message(&mut a)
        .await
        .expect("the stale socket is told");
    let Message::Evicted(evicted) = evicted else {
        panic!("expected evicted, got {evicted:?}");
    };
    assert_eq!(evicted.reason_code, EvictionReason::Reconnected);
    assert!(evicted.reason.contains("reconnected"), "{}", evicted.reason);

    send(&mut a_again, r#"{"t":"move","dx":3.0,"dy":0.0}"#).await;
    assert!(
        !host.wait_for_commands(1).await.is_empty(),
        "the returning Session owns the Host"
    );

    // A different Pairing is still a second Client, not the same one.
    let mut b = host.connect().await;
    let Message::Busy(busy) = login(&mut b, &b_id, &b_secret).await else {
        panic!("expected busy for the different Pairing");
    };
    assert_eq!(busy.reason_code, BusyReason::InUse);
    assert!(busy.reason.contains("Phone A"), "{}", busy.reason);

    drop(a);
    drop(a_again);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn an_evicted_session_discards_its_pre_allow_backlog() {
    let host = RunningHost::start("takeover-discard", config()).await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);

    // Stop the worker on the first Command so the next one stays queued.
    host.hold();
    send(&mut a, r#"{"t":"key","code":30,"down":true}"#).await;
    sleep(Duration::from_millis(100)).await;
    send(&mut a, r#"{"t":"key","code":31,"down":true}"#).await;

    let mut b = host.connect().await;
    busy_reason(login(&mut b, &b_id, &b_secret).await);
    send(&mut b, r#"{"t":"takeover","request":true}"#).await;
    busy_reason(next_message(&mut b).await.expect("a waiting notice"));
    let request = host.wait_for_takeover().await;
    host.arbiter.allow(&request.id).expect("allow");

    // The old socket is told, then its worker is stopped and its queue
    // discarded while the requester waits for `release`.
    let Message::Evicted(_) = next_message(&mut a).await.expect("evicted") else {
        panic!("expected evicted");
    };
    sleep(Duration::from_millis(100)).await;
    host.resume();

    auth_ok(
        next_message(&mut b)
            .await
            .expect("the requester is admitted after the old worker stops"),
    );

    let commands = host.commands();
    assert!(
        commands.contains(&Command::Key {
            code: 30,
            down: true
        }),
        "the in-flight pre-Allow Command still finished: {commands:?}"
    );
    assert!(
        !commands.contains(&Command::Key {
            code: 31,
            down: true
        }),
        "a queued pre-Allow Command must be discarded at the switch: {commands:?}"
    );

    drop(a);
    drop(b);
    host.stop().await;
}

#[tokio::test]
async fn a_busy_client_cannot_send_an_oversized_frame() {
    let host = RunningHost::start(
        "takeover-size",
        SessionConfig {
            max_message_bytes: 256,
            ..config()
        },
    )
    .await;
    let (a_id, a_secret) = common::issue_pairing_named(&host.pairing, "Phone A");
    let (b_id, b_secret) = common::issue_pairing_named(&host.pairing, "Phone B");

    let mut a = host.connect().await;
    auth_ok(login(&mut a, &a_id, &a_secret).await);
    let mut b = host.connect().await;
    busy_reason(login(&mut b, &b_id, &b_secret).await);

    let oversized = format!(
        r#"{{"t":"ping","id":1,"ts":0,"pad":"{}"}}"#,
        "x".repeat(400)
    );
    send(&mut b, &oversized).await;

    let Message::Error(error) = next_message(&mut b).await.expect("an error") else {
        panic!("expected an error for the oversized frame");
    };
    assert_eq!(error.code, proto::error_code::FRAME_TOO_LARGE);
    assert_eq!(
        next_message(&mut b).await,
        None,
        "the oversized frame closes the waiting socket"
    );

    drop(a);
    drop(b);
    host.stop().await;
}
