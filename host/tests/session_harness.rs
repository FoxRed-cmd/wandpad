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
use wandpad::net::Server;
use wandpad::proto::{self, MediaAction, Message, MouseButton};
use wandpad::session::SessionConfig;

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const STEP: Duration = Duration::from_millis(5);
const DEADLINE: Duration = Duration::from_secs(2);

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct TestHost {
    url: String,
    backend: Arc<FakeBackend>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl TestHost {
    async fn start(config: SessionConfig) -> Self {
        let backend = Arc::new(FakeBackend::new());
        let server = Server::bind(("127.0.0.1", 0), backend.clone(), config)
            .await
            .expect("bind the test Host");
        let address = server.local_addr().expect("read the bound address");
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
async fn heartbeat_silence_ends_the_session_and_releases_held_input() {
    let host = TestHost::start(SessionConfig {
        heartbeat_interval: Duration::from_millis(20),
        silence_timeout: Duration::from_millis(120),
        ..config()
    })
    .await;
    let mut socket = host.connect().await;
    hello(&mut socket).await;

    send(&mut socket, r#"{"t":"key","code":30,"down":true}"#).await;
    send(&mut socket, r#"{"t":"button","b":"left","down":true}"#).await;
    host.wait_for_commands(2).await;

    // Stay silent past the timeout; the Host closes and releases newest first.
    assert_eq!(
        timeout(DEADLINE, next_text(&mut socket))
            .await
            .expect("the silent Session ends"),
        None
    );

    let commands = host.wait_for_commands(4).await;
    assert_eq!(
        &commands[2..],
        &[
            Command::Button {
                button: MouseButton::Left,
                down: false
            },
            Command::Key {
                code: 30,
                down: false
            },
        ]
    );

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
    assert_eq!(
        &commands[2..],
        &[
            Command::Button {
                button: MouseButton::Right,
                down: false
            },
            Command::Key {
                code: 30,
                down: false
            },
        ]
    );

    host.stop().await;
}
