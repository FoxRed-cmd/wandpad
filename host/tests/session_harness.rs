//! End-to-end Session tests: a real TLS WebSocket client against an
//! in-process Host with the fake Input backend. Linux and Windows CI run the
//! same code.

use std::process::Command as ProcessCommand;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::input::{Capabilities, Command, InputBackend, InputError, InputResult};
use wandpad::proto::{self, MediaAction, Message, MouseButton};
use wandpad::session::SessionConfig;
use wandpad::single_instance::{Control, IpcServer, TEST_SOCKET_NAME_ENV, socket_name};
use wandpad::status::TextFull;
use wandpad::text::TextState;

use crate::common::{RunningHost, Ws};

mod common;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const STEP: Duration = Duration::from_millis(5);
/// Generous: Windows CI can be slow to schedule the Host and the client.
const DEADLINE: Duration = Duration::from_secs(10);

fn config() -> SessionConfig {
    SessionConfig {
        host_name: "desk".to_owned(),
        version: "0.1.0".to_owned(),
        text_full: TextFull::from(true),
        ..SessionConfig::default()
    }
}

async fn send(socket: &mut Ws, frame: &str) {
    socket
        .send(WsMessage::Text(frame.to_owned().into()))
        .await
        .expect("send a WebSocket text frame");
}

/// The next text frame, or `None` once the connection is closed.
async fn next_text(socket: &mut Ws) -> Option<String> {
    loop {
        match socket.next().await {
            Some(Ok(WsMessage::Text(text))) => return Some(text.to_string()),
            Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(WsMessage::Close(_))) | None => return None,
            Some(Ok(other)) => panic!("unexpected WebSocket message: {other:?}"),
            Some(Err(error)) => panic!("WebSocket error: {error}"),
        }
    }
}

async fn next_message(socket: &mut Ws) -> Option<Message> {
    next_text(socket).await.map(|frame| {
        proto::decode(&frame)
            .unwrap_or_else(|error| panic!("Host sent invalid frame {frame}: {error}"))
    })
}

async fn expect_error_then_close(socket: &mut Ws) -> proto::Error {
    let message = timeout(DEADLINE, next_message(socket))
        .await
        .expect("the Host answers before the deadline")
        .expect("the Host sends an error before closing");
    let Message::Error(error) = message else {
        panic!("expected an error, got {message:?}");
    };
    assert_eq!(
        timeout(DEADLINE, next_text(socket))
            .await
            .expect("the Host closes after the error"),
        None
    );
    error
}

/// Wait for the connection to close and return the close code, if any.
async fn expect_close(socket: &mut Ws) -> Option<u16> {
    loop {
        match timeout(DEADLINE, socket.next())
            .await
            .expect("the Host closes before the deadline")
        {
            Some(Ok(WsMessage::Close(frame))) => return frame.map(|frame| u16::from(frame.code)),
            Some(Ok(WsMessage::Text(_) | WsMessage::Ping(_) | WsMessage::Pong(_))) => continue,
            Some(Ok(WsMessage::Binary(_) | WsMessage::Frame(_))) => {
                panic!("the Host sent an unexpected binary frame")
            }
            Some(Err(error)) => panic!("WebSocket error while closing: {error}"),
            None => return None,
        }
    }
}

fn releases(commands: &[Command]) -> Vec<Command> {
    commands
        .iter()
        .filter(|command| {
            matches!(
                command,
                Command::Key { down: false, .. } | Command::Button { down: false, .. }
            )
        })
        .cloned()
        .collect()
}

#[tokio::test]
async fn hello_is_answered_with_hello_ok_then_a_challenge_not_trust_on_first_use() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("hello is answered")
        .expect("the connection stays open");
    let Message::HelloOk(hello_ok) = message else {
        panic!("expected hello_ok first, got {message:?}");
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
        "hello_ok advertises the actual fake backend"
    );

    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the challenge follows")
        .expect("the connection stays open");
    let Message::Challenge(challenge) = message else {
        panic!("expected challenge, got {message:?}");
    };
    assert_eq!(challenge.host_name, "desk");
    assert_eq!(challenge.version, "0.1.0");
    assert!(challenge.text_full);
    assert_eq!(challenge.nonce.len(), 64);
    assert_eq!(
        host.status.snapshot().active_sessions,
        0,
        "neither hello_ok nor a challenge is an authenticated Session"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_socket_is_only_counted_as_a_session_after_auth() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;

    // The WebSocket is open, but no handshake has happened yet.
    assert_eq!(host.status.snapshot().active_sessions, 0);

    host.login(&mut socket).await;
    assert_eq!(
        host.status.snapshot().active_sessions,
        1,
        "a valid auth starts the Session"
    );

    drop(socket);
    timeout(DEADLINE, async {
        loop {
            if host.status.snapshot().active_sessions == 0 {
                return;
            }
            sleep(STEP).await;
        }
    })
    .await
    .expect("the Session count drops when the socket closes");

    host.stop().await;
}

#[tokio::test]
async fn hello_ok_and_challenge_advertise_the_live_full_text_state() {
    let host = RunningHost::start_paired("session-live-text", config()).await;
    host.status.set_text(TextState::NeedsGrant, None, false);
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let Message::HelloOk(hello_ok) = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("hello is answered")
        .expect("the connection stays open")
    else {
        panic!("expected hello_ok");
    };
    assert!(
        !hello_ok.text_full,
        "hello_ok must read the live value, not one sampled at accept"
    );
    let Message::Challenge(challenge) = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the challenge follows")
        .expect("the connection stays open")
    else {
        panic!("expected challenge");
    };
    assert!(!challenge.text_full);

    drop(socket);

    host.status.set_text(TextState::Granted, None, true);
    let mut socket = host.connect().await;
    send(&mut socket, HELLO).await;
    let Message::HelloOk(hello_ok) = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("hello is answered")
        .expect("the connection stays open")
    else {
        panic!("expected hello_ok");
    };
    assert!(hello_ok.text_full, "a live grant is advertised at once");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn an_attached_session_is_told_when_text_full_flips() {
    let host = RunningHost::start_paired("session-text-update", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    host.status.set_text(
        TextState::NeedsGrant,
        Some("the grant was lost".to_owned()),
        false,
    );
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("a flip reaches the Client")
        .expect("the connection stays open");
    assert_eq!(
        message,
        Message::TextFull(proto::TextFullUpdate { v: false }),
        "the Client must see the lost grant, not the handshake value"
    );

    host.status.set_text(TextState::Granted, None, true);
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the grant reaches the Client")
        .expect("the connection stays open");
    assert_eq!(
        message,
        Message::TextFull(proto::TextFullUpdate { v: true })
    );

    // Recording the same value again does not spam the Client.
    host.status.set_text(TextState::Granted, None, true);
    assert!(
        timeout(Duration::from_millis(100), next_message(&mut socket))
            .await
            .is_err(),
        "an unchanged value sends no frame"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_socket_without_hello_is_not_told_about_text_full() {
    let host = RunningHost::start_paired("session-text-before-hello", config()).await;
    let mut socket = host.connect().await;

    host.status.set_text(TextState::NeedsGrant, None, false);

    assert!(
        timeout(Duration::from_millis(100), next_message(&mut socket))
            .await
            .is_err(),
        "a socket is not a Session until auth starts it"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_session_that_does_not_start_with_hello_is_rejected() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;

    send(&mut socket, r#"{"t":"move","dx":1.0,"dy":2.0}"#).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "expected_hello");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_version_mismatch_closes_with_update_wandpad() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;

    send(&mut socket, &HELLO.replace("\"proto\": 1", "\"proto\": 2")).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "version_mismatch");
    assert!(
        error.message.contains("update Wandpad"),
        "error was: {}",
        error.message
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_scripted_session_records_the_ordered_command_stream() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    for frame in [
        r#"{"t":"move","dx":3.5,"dy":-1.25}"#,
        r#"{"t":"button","b":"left","down":true}"#,
        r#"{"t":"scroll","dx":0.0,"dy":12.5,"finish":false}"#,
        r#"{"t":"key","code":30,"down":true}"#,
        r#"{"t":"text","text":"Привет, Wandpad 👋"}"#,
        r#"{"t":"media","action":"play_pause"}"#,
    ] {
        send(&mut socket, frame).await;
    }

    let commands = host.wait_for_commands(6).await;
    assert_eq!(
        commands,
        vec![
            Command::Move { dx: 3.5, dy: -1.25 },
            Command::Button {
                button: MouseButton::Left,
                down: true
            },
            Command::Scroll {
                dx: 0.0,
                dy: 12.5,
                finish: false
            },
            Command::Key {
                code: 30,
                down: true
            },
            Command::Text {
                text: "Привет, Wandpad 👋".to_owned()
            },
            Command::Media {
                action: MediaAction::PlayPause
            },
        ]
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_session_without_the_media_capability_rejects_a_media_command_and_closes() {
    let mut host = RunningHost::start_mouse_only("session-harness", config()).await;
    let (pairing_id, secret) = common::issue_pairing(&host.pairing);
    host.pairing_id = pairing_id;
    host.secret = secret;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"media","action":"mute"}"#).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "capability_denied");
    assert!(
        error.message.contains("media") && error.message.contains("Capability"),
        "error was: {}",
        error.message
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn ping_is_answered_with_pong() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"ping","id":42,"ts":1767225600000}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("ping is answered")
        .expect("the connection stays open");
    assert_eq!(
        message,
        Message::Pong(proto::Pong {
            id: 42,
            ts: 1767225600000
        })
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn malformed_frames_close_with_an_error() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, "not json").await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "bad_message");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn unknown_message_types_close_with_an_error() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"hologram","beam":true}"#).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "unknown_type");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn oversized_frames_close_with_an_error() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            max_message_bytes: 256,
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    let oversized = format!(r#"{{"t":"text","text":"{}"}}"#, "x".repeat(500));
    send(&mut socket, &oversized).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "frame_too_large");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn frames_above_the_transport_cap_close_with_an_error() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            // The transport cap is max(8 * max_message_bytes, 64 KiB).
            max_message_bytes: 256,
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    let oversized = format!(r#"{{"t":"text","text":"{}"}}"#, "x".repeat(70_000));
    // The Host may close while the client is still writing; either way the
    // error frame must be observable before the close.
    let _ = socket
        .send(WsMessage::Text(oversized.into()))
        .await
        .map_err(|error| eprintln!("client send failed after the Host closed: {error}"));

    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "frame_too_large");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_session_without_hello_is_rejected_with_a_readable_error() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            heartbeat_interval: Duration::from_millis(25),
            silence_timeout: Duration::from_millis(300),
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;

    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "handshake_timeout");
    assert!(
        error.message.contains("hello"),
        "error was: {}",
        error.message
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_client_bye_is_an_orderly_close_and_releases_held_input() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    send(&mut socket, r#"{"t":"button","b":"left","down":true}"#).await;
    host.wait_for_commands(2).await;

    send(
        &mut socket,
        r#"{"t":"bye","code":"done","message":"leaving"}"#,
    )
    .await;
    assert_eq!(expect_close(&mut socket).await, Some(1000));

    let commands = host.wait_for_commands(4).await;
    let released = releases(&commands[2..]);
    assert_eq!(released.len(), 2, "released: {released:?}");
    assert!(released.contains(&Command::Key {
        code: 30,
        down: false
    }));
    assert!(released.contains(&Command::Button {
        button: MouseButton::Left,
        down: false
    }));

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn moves_without_pings_still_time_out() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            heartbeat_interval: Duration::from_millis(25),
            silence_timeout: Duration::from_millis(300),
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    // Keep streaming motion without ever sending ping/pong.
    let mut closed = false;
    for _ in 0..40 {
        if socket
            .send(WsMessage::Text(
                r#"{"t":"move","dx":1.0,"dy":0.0}"#.to_owned().into(),
            ))
            .await
            .is_err()
        {
            closed = true;
            break;
        }
        if let Ok(Some(Ok(WsMessage::Close(_))) | None) = timeout(STEP, socket.next()).await {
            closed = true;
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }

    assert!(closed, "a Client that only sends moves must time out");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_ping_keeps_the_session_alive() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            heartbeat_interval: Duration::from_millis(25),
            silence_timeout: Duration::from_secs(2),
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    for id in 0..6 {
        send(&mut socket, &format!(r#"{{"t":"ping","id":{id},"ts":0}}"#)).await;
        let message = timeout(DEADLINE, next_message(&mut socket))
            .await
            .expect("a ping is answered")
            .expect("the connection stays open");
        assert!(matches!(message, Message::Pong(_)), "got {message:?}");
        sleep(Duration::from_millis(100)).await;
    }

    drop(socket);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_under_pressure_coalesces_and_drops_only_motion() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            motion_capacity: 3,
            ..config()
        },
    )
    .await;
    // Hold injection so the reader can build a real backlog.
    host.hold();
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    let frames = [
        r#"{"t":"key","code":30,"down":true}"#,
        r#"{"t":"move","dx":1.0,"dy":0.0}"#,
        r#"{"t":"move","dx":2.0,"dy":0.0}"#,
        r#"{"t":"button","b":"left","down":true}"#,
        r#"{"t":"move","dx":4.0,"dy":0.0}"#,
        r#"{"t":"move","dx":5.0,"dy":0.0}"#,
        r#"{"t":"text","text":"hi"}"#,
        r#"{"t":"move","dx":6.0,"dy":0.0}"#,
        r#"{"t":"media","action":"play_pause"}"#,
        r#"{"t":"move","dx":7.0,"dy":0.0}"#,
        r#"{"t":"move","dx":8.0,"dy":0.0}"#,
        r#"{"t":"key","code":31,"down":true}"#,
    ];
    for (index, frame) in frames.iter().enumerate() {
        send(&mut socket, frame).await;
        if index == 0 {
            // Let the injection worker take the first control and block in the
            // held backend before the rest arrives. Otherwise whether the queue
            // ever exceeds its motion budget depends on the scheduler, which is
            // exactly the race this test is meant to remove. The backend holds
            // its lock while paused, so this is a plain delay, not a read.
            sleep(Duration::from_millis(50)).await;
        }
    }

    // Ordered barrier: every frame above has been enqueued once the pong
    // comes back, and injection is still held.
    send(&mut socket, r#"{"t":"ping","id":1,"ts":0}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the barrier ping is answered")
        .expect("the connection stays open");
    assert!(matches!(message, Message::Pong(_)), "got {message:?}");

    host.resume();
    send(
        &mut socket,
        r#"{"t":"bye","code":"done","message":"leaving"}"#,
    )
    .await;
    assert_eq!(expect_close(&mut socket).await, Some(1000));

    let commands = host.wait_for_commands(11).await;
    let expected = vec![
        Command::Key {
            code: 30,
            down: true,
        },
        Command::Button {
            button: MouseButton::Left,
            down: true,
        },
        Command::Move { dx: 9.0, dy: 0.0 },
        Command::Text {
            text: "hi".to_owned(),
        },
        Command::Move { dx: 6.0, dy: 0.0 },
        Command::Media {
            action: MediaAction::PlayPause,
        },
        Command::Move { dx: 15.0, dy: 0.0 },
        Command::Key {
            code: 31,
            down: true,
        },
    ];
    assert_eq!(
        &commands[..expected.len()],
        expected.as_slice(),
        "controls stay in order and retained motion coalesced"
    );

    let move_total: f64 = commands
        .iter()
        .filter_map(|command| match command {
            Command::Move { dx, .. } => Some(*dx),
            _ => None,
        })
        .sum();
    assert_eq!(move_total, 30.0, "only the oldest motion was dropped");

    for adjacent in commands.windows(2) {
        assert!(
            !(matches!(adjacent[0], Command::Move { .. })
                && matches!(adjacent[1], Command::Move { .. })),
            "adjacent motion must be coalesced: {commands:?}"
        );
    }

    let released = releases(&commands[expected.len()..]);
    assert_eq!(released.len(), 3, "every held input is released once");
    assert!(released.contains(&Command::Key {
        code: 30,
        down: false
    }));
    assert!(released.contains(&Command::Button {
        button: MouseButton::Left,
        down: false
    }));
    assert!(released.contains(&Command::Key {
        code: 31,
        down: false
    }));

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn heartbeat_silence_ends_the_session_and_releases_held_input() {
    let host = RunningHost::start_paired(
        "session-harness",
        SessionConfig {
            heartbeat_interval: Duration::from_millis(25),
            // Generous enough that hello -> key/button cannot race the timeout on
            // a loaded Windows runner.
            silence_timeout: Duration::from_secs(2),
            ..config()
        },
    )
    .await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    send(&mut socket, r#"{"t":"button","b":"left","down":true}"#).await;
    host.wait_for_commands(2).await;

    // Stay silent past the timeout; the Host closes and releases held input.
    assert_eq!(
        timeout(DEADLINE, next_text(&mut socket))
            .await
            .expect("the silent Session ends"),
        None
    );

    let commands = host.wait_for_commands(4).await;
    let released = releases(&commands[2..]);
    assert_eq!(released.len(), 2, "released: {released:?}");
    assert!(released.contains(&Command::Key {
        code: 30,
        down: false
    }));
    assert!(released.contains(&Command::Button {
        button: MouseButton::Left,
        down: false
    }));

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn disconnect_mid_hold_releases_keys_and_buttons() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    send(&mut socket, r#"{"t":"button","b":"right","down":true}"#).await;
    host.wait_for_commands(2).await;

    drop(socket);

    let commands = host.wait_for_commands(4).await;
    let released = releases(&commands[2..]);
    assert_eq!(released.len(), 2, "released: {released:?}");
    assert!(released.contains(&Command::Key {
        code: 30,
        down: false
    }));
    assert!(released.contains(&Command::Button {
        button: MouseButton::Right,
        down: false
    }));

    host.stop().await;
}

#[tokio::test]
async fn a_disconnect_releases_a_whole_modifier_chord() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    // Ctrl+Shift+C, all held as ordinary keys. None may survive the socket.
    for frame in [
        r#"{"t":"key","code":29,"down":true}"#,
        r#"{"t":"key","code":42,"down":true}"#,
        r#"{"t":"key","code":46,"down":true}"#,
    ] {
        send(&mut socket, frame).await;
    }
    host.wait_for_commands(3).await;

    drop(socket);

    let commands = host.wait_for_commands(6).await;
    let released = releases(&commands[3..]);
    assert_eq!(released.len(), 3, "released: {released:?}");
    for code in [29, 42, 46] {
        assert!(
            released.contains(&Command::Key { code, down: false }),
            "key {code} was not released: {released:?}"
        );
    }

    host.stop().await;
}

#[tokio::test]
async fn the_host_disconnect_button_ends_the_session_and_releases_input() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    host.wait_for_commands(1).await;

    host.disconnects.disconnect_all();

    assert_eq!(expect_close(&mut socket).await, Some(1000));
    let commands = host.wait_for_commands(2).await;
    assert_eq!(
        commands.last(),
        Some(&Command::Key {
            code: 30,
            down: false
        }),
        "held input is released before the Session ends"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn the_cli_disconnect_command_ends_the_session_and_releases_input() {
    let host = RunningHost::start_paired("session-harness", config()).await;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    host.wait_for_commands(1).await;

    let name = format!("{}-cli-disconnect-{}", socket_name(), std::process::id());
    let server = IpcServer::start_with_disconnect(
        &name,
        host.status.clone(),
        Control::new(),
        host.disconnects.clone(),
    )
    .expect("start the CLI channel");
    let child_name = name.clone();
    let output = tokio::task::spawn_blocking(move || {
        ProcessCommand::new(env!("CARGO_BIN_EXE_wandpad"))
            .arg("disconnect")
            .env(TEST_SOCKET_NAME_ENV, &child_name)
            .output()
    })
    .await
    .expect("run the CLI on a thread")
    .expect("run wandpad disconnect");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "disconnected"
    );
    assert_eq!(expect_close(&mut socket).await, Some(1000));
    let commands = host.wait_for_commands(2).await;
    assert_eq!(
        commands.last(),
        Some(&Command::Key {
            code: 30,
            down: false
        }),
        "held input is released before the Session ends"
    );

    drop(server);
    drop(socket);
    host.stop().await;
}

/// A backend that refuses every key, like X11 receiving a code its keymap
/// cannot map or Windows receiving an unknown evdev code.
#[derive(Debug)]
struct KeyRefusingBackend;

impl InputBackend for KeyRefusingBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
    }

    fn move_pointer(&self, _dx: f64, _dy: f64) -> InputResult {
        Ok(())
    }

    fn button(&self, _button: MouseButton, _down: bool) -> InputResult {
        Ok(())
    }

    fn scroll(&self, _dx: f64, _dy: f64, _finish: bool) -> InputResult {
        Ok(())
    }

    fn key(&self, code: u32, _down: bool) -> InputResult {
        Err(InputError::new(format!(
            "evdev key code {code} has no X11 mapping"
        )))
    }

    fn text(&self, _text: &str) -> InputResult {
        Ok(())
    }

    fn media(&self, _action: MediaAction) -> InputResult {
        Ok(())
    }
}

#[tokio::test]
async fn an_unsupported_key_reports_an_error_and_keeps_the_session_alive() {
    let mut host = RunningHost::start_with_input(
        "session-harness",
        config(),
        std::sync::Arc::new(KeyRefusingBackend),
    )
    .await;
    let (pairing_id, secret) = common::issue_pairing(&host.pairing);
    host.pairing_id = pairing_id;
    host.secret = secret;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":999,"down":true}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the failure is reported before the deadline")
        .expect("the connection stays open");
    let Message::Error(error) = message else {
        panic!("expected an error frame, got {message:?}");
    };
    assert_eq!(error.code, "injection_failed");
    assert!(
        error.message.contains("999"),
        "error named the failing code: {}",
        error.message
    );

    // The Session must survive a Command it could not inject.
    send(&mut socket, r#"{"t":"ping","id":7,"ts":0}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the Session still answers after an injection error")
        .expect("the connection stays open");
    assert_eq!(
        message,
        Message::Pong(proto::Pong { id: 7, ts: 0 }),
        "the Session survives"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn an_overlong_text_is_reported_without_ending_the_session() {
    let mut host = RunningHost::start_paired("session-harness", config()).await;
    let (pairing_id, secret) = common::issue_pairing(&host.pairing);
    host.pairing_id = pairing_id;
    host.secret = secret;
    let mut socket = host.connect().await;
    host.login(&mut socket).await;

    let too_long = proto::Message::Text(proto::Text {
        text: "x".repeat(wandpad::session::MAX_TEXT_CHARS + 1),
    });
    send(&mut socket, &too_long.encode()).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the rejection is reported before the deadline")
        .expect("the connection stays open");
    let Message::Error(error) = message else {
        panic!("expected an error frame, got {message:?}");
    };
    assert_eq!(error.code, "text_too_long");
    assert!(error.message.contains("1024"), "{}", error.message);

    // The Client can shorten the draft and send again on the same Session.
    send(&mut socket, r#"{"t":"ping","id":8,"ts":0}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the Session still answers after an overlong text")
        .expect("the connection stays open");
    assert_eq!(
        message,
        Message::Pong(proto::Pong { id: 8, ts: 0 }),
        "the Session survives text_too_long"
    );

    drop(socket);
    host.stop().await;
}
