//! End-to-end Session tests: a real WebSocket client against an in-process
//! Host with the fake Input backend. Linux and Windows CI run the same code.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::input::Command;
use wandpad::input::FakeBackend;
use wandpad::net::{DisconnectHandle, Server};
use wandpad::proto::{self, MediaAction, Message, MouseButton};
use wandpad::session::SessionConfig;
use wandpad::status::StatusHandle;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const STEP: Duration = Duration::from_millis(5);
/// Generous: Windows CI can be slow to schedule the Host and the client.
const DEADLINE: Duration = Duration::from_secs(10);

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct TestHost {
    url: String,
    backend: Arc<FakeBackend>,
    disconnects: DisconnectHandle,
    status: StatusHandle,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl TestHost {
    async fn start(config: SessionConfig) -> Self {
        let backend = Arc::new(FakeBackend::new());
        let status = StatusHandle::new(0, config.text_full);
        let server =
            Server::bind_with_status(("127.0.0.1", 0), backend.clone(), config, status.clone())
                .await
                .expect("bind the test Host");
        let address = server.local_addr().expect("read the bound address");
        assert!(
            status.snapshot().listening,
            "binding the listener makes it listening"
        );
        assert_eq!(
            status.snapshot().port,
            address.port(),
            "status reports the actually bound port"
        );
        let disconnects = server.disconnect_handle();
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
                .expect("serve the test Host");
        });

        Self {
            url: format!("ws://{address}/"),
            backend,
            disconnects,
            status,
            shutdown: Some(shutdown),
            task: Some(task),
        }
    }

    async fn connect(&self) -> Ws {
        let (socket, _) = tokio_tungstenite::connect_async(&self.url)
            .await
            .expect("connect to the test Host");
        socket
    }

    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.task.take() {
            timeout(DEADLINE, task)
                .await
                .expect("the server stops cleanly")
                .expect("the server task does not panic");
        }
        assert!(
            !self.status.snapshot().listening,
            "a stopped server no longer reports a running listener"
        );
    }

    async fn wait_for_commands(&self, expected: usize) -> Vec<Command> {
        timeout(DEADLINE, async {
            loop {
                let commands = self.backend.commands();
                if commands.len() >= expected {
                    return commands;
                }
                sleep(STEP).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "expected {expected} Commands, recorded {:?}",
                self.backend.commands()
            )
        })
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

fn config() -> SessionConfig {
    SessionConfig {
        host_name: "desk".to_owned(),
        version: "0.1.0".to_owned(),
        text_full: true,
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

async fn hello(socket: &mut Ws) {
    send(socket, HELLO).await;
    let message = timeout(DEADLINE, next_message(socket))
        .await
        .expect("hello is answered")
        .expect("the connection stays open");
    assert!(matches!(message, Message::HelloOk(_)), "got {message:?}");
}

#[tokio::test]
async fn hello_is_answered_with_hello_ok() {
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;

    send(&mut socket, HELLO).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("hello is answered")
        .expect("the connection stays open");

    let Message::HelloOk(hello_ok) = message else {
        panic!("expected hello_ok, got {message:?}");
    };
    assert_eq!(hello_ok.host_name, "desk");
    assert_eq!(hello_ok.version, "0.1.0");
    assert!(hello_ok.text_full);

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_socket_is_only_counted_as_a_session_after_hello() {
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;

    // The WebSocket is open, but no handshake has happened yet.
    assert_eq!(host.status.snapshot().active_sessions, 0);

    hello(&mut socket).await;
    assert_eq!(
        host.status.snapshot().active_sessions,
        1,
        "a valid hello starts the Session"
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
async fn a_session_that_does_not_start_with_hello_is_rejected() {
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;

    send(&mut socket, r#"{"t":"move","dx":1.0,"dy":2.0}"#).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "expected_hello");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_version_mismatch_closes_with_update_wandpad() {
    let host = TestHost::start(config()).await;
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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
async fn ping_is_answered_with_pong() {
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

    send(&mut socket, "not json").await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "bad_message");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn unknown_message_types_close_with_an_error() {
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

    send(&mut socket, r#"{"t":"hologram","beam":true}"#).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "unknown_type");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn oversized_frames_close_with_an_error() {
    let host = TestHost::start(SessionConfig {
        max_message_bytes: 128,
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

    let oversized = format!(r#"{{"t":"text","text":"{}"}}"#, "x".repeat(500));
    send(&mut socket, &oversized).await;
    let error = expect_error_then_close(&mut socket).await;
    assert_eq!(error.code, "frame_too_large");

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn frames_above_the_transport_cap_close_with_an_error() {
    let host = TestHost::start(SessionConfig {
        // The transport cap is max(8 * max_message_bytes, 64 KiB).
        max_message_bytes: 128,
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(SessionConfig {
        heartbeat_interval: Duration::from_millis(25),
        silence_timeout: Duration::from_millis(300),
        ..config()
    })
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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(SessionConfig {
        heartbeat_interval: Duration::from_millis(25),
        silence_timeout: Duration::from_millis(300),
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(SessionConfig {
        heartbeat_interval: Duration::from_millis(25),
        silence_timeout: Duration::from_secs(2),
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(SessionConfig {
        motion_capacity: 3,
        ..config()
    })
    .await;
    // Hold injection so the reader can build a real backlog.
    host.backend.hold();
    let mut socket = host.connect().await;
    hello(&mut socket).await;

    for frame in [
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
    ] {
        send(&mut socket, frame).await;
    }

    // Ordered barrier: every frame above has been enqueued once the pong
    // comes back, and injection is still held.
    send(&mut socket, r#"{"t":"ping","id":1,"ts":0}"#).await;
    let message = timeout(DEADLINE, next_message(&mut socket))
        .await
        .expect("the barrier ping is answered")
        .expect("the connection stays open");
    assert!(matches!(message, Message::Pong(_)), "got {message:?}");

    host.backend.resume();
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
    let host = TestHost::start(SessionConfig {
        heartbeat_interval: Duration::from_millis(25),
        // Generous enough that hello -> key/button cannot race the timeout on
        // a loaded Windows runner.
        silence_timeout: Duration::from_secs(2),
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
    let host = TestHost::start(config()).await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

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
