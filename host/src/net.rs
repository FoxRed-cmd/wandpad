//! The plaintext WebSocket transport for one Host.
//!
//! TLS and Pairing arrive in later slices; this server only upgrades a socket,
//! then feeds every frame to a [`Session`] and its Commands to a separate
//! injection worker.

use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::any;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::time::MissedTickBehavior;
use tungstenite::error::Error as TungsteniteError;

use crate::config::DEFAULT_PORT;
use crate::input::{self, InputBackend};
use crate::latency::LatencyRecorder;
use crate::proto::{self, error_code};
use crate::session::{CommandQueueHandle, Session, SessionConfig, Step};
use crate::status::StatusHandle;

/// RFC 6455 normal closure.
const CLOSE_NORMAL: u16 = 1000;
/// RFC 6455 protocol error.
const CLOSE_PROTOCOL_ERROR: u16 = 1002;

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn InputBackend>,
    config: SessionConfig,
    status: StatusHandle,
    disconnect: broadcast::Sender<()>,
}

/// Asks every live Session to end, releasing held input through the normal
/// Session teardown path.
#[derive(Debug, Clone)]
pub struct DisconnectHandle {
    signal: broadcast::Sender<()>,
}

impl DisconnectHandle {
    /// End every active Session.
    pub fn disconnect_all(&self) {
        let _ = self.signal.send(());
    }
}

/// A bound Host, ready to serve one or more Sessions.
pub struct Server {
    listener: TcpListener,
    backend: Arc<dyn InputBackend>,
    config: SessionConfig,
    status: StatusHandle,
    disconnect: broadcast::Sender<()>,
}

impl Server {
    /// Bind the WebSocket endpoint without accepting connections yet.
    pub async fn bind(
        address: impl tokio::net::ToSocketAddrs,
        backend: Arc<dyn InputBackend>,
        config: SessionConfig,
    ) -> io::Result<Self> {
        let status = StatusHandle::new(DEFAULT_PORT, config.text_full);
        Self::bind_with_status(address, backend, config, status).await
    }

    /// Bind the WebSocket endpoint and publish its state through `status`.
    pub async fn bind_with_status(
        address: impl tokio::net::ToSocketAddrs,
        backend: Arc<dyn InputBackend>,
        mut config: SessionConfig,
        status: StatusHandle,
    ) -> io::Result<Self> {
        // The Client needs to know what this backend can inject before it
        // chooses gestures (a mouse-only Host must not receive a pinch key).
        config.capabilities = backend.capabilities();
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        status.set_listening(address.port());
        let (disconnect, _) = broadcast::channel(16);
        Ok(Self {
            listener,
            backend,
            config,
            status,
            disconnect,
        })
    }

    /// A cloneable handle that can end every live Session.
    pub fn disconnect_handle(&self) -> DisconnectHandle {
        DisconnectHandle {
            signal: self.disconnect.clone(),
        }
    }

    /// The address the endpoint is actually bound to (useful with port 0).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serve until `shutdown` resolves, then drain connections and stop.
    pub async fn serve<F>(self, shutdown: F) -> io::Result<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let status = self.status.clone();
        let state = AppState {
            backend: self.backend,
            config: self.config,
            status: self.status,
            disconnect: self.disconnect,
        };
        let app = Router::new().route("/", any(ws_handler)).with_state(state);

        let result = axum::serve(self.listener, app)
            .with_graceful_shutdown(shutdown)
            .await;
        status.set_stopped();
        result
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    // Two tiers. A message above `message_limit` is read in full and then
    // rejected with a readable `error`; that is why the per-frame ceiling is
    // higher, so a single oversize frame never fails before the payload has
    // been consumed. (A frame beyond even `frame_limit` is cut off by
    // tungstenite; the reader still tries to send an error, but unread bytes
    // may turn the close into a reset.)
    let message_limit = state
        .config
        .max_message_bytes
        .saturating_mul(8)
        .max(64 * 1024);
    let frame_limit = message_limit.max(256 * 1024);

    ws.max_message_size(message_limit)
        .max_frame_size(frame_limit)
        .on_upgrade(move |socket| handle_socket(socket, state))
}

/// How a Session ends, decided by the reader loop and acted on after held
/// inputs have been released and injected.
#[derive(Debug, Clone, Copy)]
struct Terminal {
    code: u16,
    reason: &'static str,
}

/// Keeps the shared Session count accurate for the whole connection lifetime,
/// including early returns and panics.
struct ActiveSession {
    status: StatusHandle,
}

impl ActiveSession {
    fn new(status: StatusHandle) -> Self {
        status.session_started();
        Self { status }
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        self.status.session_ended();
    }
}

async fn handle_socket(mut socket: WebSocket, state: AppState) {
    // A TCP/WebSocket connection is not yet a Session: only a valid `hello`
    // starts one, so unauthenticated sockets never show up in status.
    let mut active: Option<ActiveSession> = None;
    let mut session = Session::new(state.config.clone(), Instant::now());
    let commands = session.commands();
    let latency = Arc::new(LatencyRecorder::new());
    let worker = tokio::spawn(inject_commands(
        commands.clone(),
        state.backend.clone(),
        latency.clone(),
    ));
    let mut disconnect = state.disconnect.subscribe();

    let mut heartbeat = tokio::time::interval(state.config.heartbeat_interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let terminal = 'session: loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Text(text))) => {
                        let step = session.on_text(text.as_str(), Instant::now());
                        if active.is_none() && session.is_active() {
                            active = Some(ActiveSession::new(state.status.clone()));
                        }
                        if let Some(terminal) = handle_step(&mut socket, step).await {
                            break 'session Some(terminal);
                        }
                    }
                    Some(Ok(WsMessage::Binary(_))) => {
                        let step = session.on_binary();
                        if let Some(terminal) = handle_step(&mut socket, step).await {
                            break 'session Some(terminal);
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) => break 'session None,
                    // Liveness is the application-level ping/pong, not
                    // arbitrary traffic. Axum answers WebSocket pings itself.
                    Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
                    Some(Err(error)) => {
                        if is_capacity_error(&error) {
                            let _ = send_error(
                                &mut socket,
                                error_code::FRAME_TOO_LARGE,
                                "frame is larger than the transport allows",
                            )
                            .await;
                            break 'session Some(Terminal {
                                code: CLOSE_PROTOCOL_ERROR,
                                reason: "frame too large",
                            });
                        }
                        break 'session None;
                    }
                    None => break 'session None,
                }
            }
            _ = heartbeat.tick() => {
                if session.timed_out(Instant::now()) {
                    let terminal = if session.is_active() {
                        Terminal {
                            code: CLOSE_NORMAL,
                            reason: "heartbeat timeout",
                        }
                    } else {
                        let _ = send_error(
                            &mut socket,
                            error_code::HANDSHAKE_TIMEOUT,
                            "no hello arrived before the handshake deadline",
                        )
                        .await;
                        Terminal {
                            code: CLOSE_PROTOCOL_ERROR,
                            reason: "handshake timeout",
                        }
                    };
                    break 'session Some(terminal);
                }
            }
            signal = disconnect.recv() => {
                if signal.is_ok() {
                    break 'session Some(Terminal {
                        code: CLOSE_NORMAL,
                        reason: "disconnected by the Host",
                    });
                }
                // The Server was dropped; shutdown handles the sockets.
                break 'session None;
            }
        }
    };

    // Whatever ended the Session, never leave a key or button held down.
    // Releases go through the same queue so they stay ordered after every
    // Command the Client already sent.
    for command in session.release_all() {
        commands.push(command);
    }
    commands.close();
    let _ = worker.await;
    log_latency(&latency);

    if let Some(terminal) = terminal {
        let _ = socket
            .send(close_message(terminal.code, terminal.reason))
            .await;
    }
}

/// Apply a protocol step to the socket.
///
/// Returns the terminal state when the connection must stop reading.
async fn handle_step(socket: &mut WebSocket, step: Step) -> Option<Terminal> {
    match step {
        Step::Continue => None,
        Step::Reply(message) => {
            let _ = socket.send(WsMessage::Text(message.encode().into())).await;
            None
        }
        Step::Reject(rejection) => {
            let _ = socket
                .send(WsMessage::Text(
                    proto::Message::Error(rejection.error).encode().into(),
                ))
                .await;
            Some(Terminal {
                code: CLOSE_PROTOCOL_ERROR,
                reason: "protocol error",
            })
        }
        Step::Close => Some(Terminal {
            code: CLOSE_NORMAL,
            reason: "bye",
        }),
    }
}

/// Send one protocol `error` frame, best effort.
async fn send_error(socket: &mut WebSocket, code: &str, message: impl Into<String>) {
    let error = proto::Error {
        code: code.to_owned(),
        message: message.into(),
    };
    let _ = socket
        .send(WsMessage::Text(
            proto::Message::Error(error).encode().into(),
        ))
        .await;
}

/// Whether the transport failed the frame because it exceeded its capacity.
fn is_capacity_error(error: &axum::Error) -> bool {
    error
        .source()
        .and_then(|source| source.downcast_ref::<TungsteniteError>())
        .is_some_and(|error| matches!(error, TungsteniteError::Capacity(_)))
}

/// Consume Commands off the shared queue and realize them on the backend.
///
/// Injection runs on the blocking pool because real platform backends make
/// blocking OS calls.
async fn inject_commands(
    commands: CommandQueueHandle,
    backend: Arc<dyn InputBackend>,
    latency: Arc<LatencyRecorder>,
) {
    loop {
        commands.wait_for_work().await;
        let batch = commands.drain_timed();
        let had_work = !batch.is_empty();
        if had_work {
            let backend = backend.clone();
            let latency = latency.clone();
            let injected = tokio::task::spawn_blocking(move || {
                for timed in &batch {
                    // Only a realized Command is a real command-to-inject
                    // sample. A backend that refuses the Command (for example
                    // a mouse-only M0 backend receiving `key`) never injected
                    // anything, so it must not improve the percentiles.
                    match input::apply(backend.as_ref(), &timed.command) {
                        Ok(()) => latency.record(timed.received.elapsed()),
                        Err(error) => {
                            // The Session stays open, but this Command did not
                            // reach the desktop. A runtime EACCES already
                            // contains the setup/re-login remediation from the
                            // backend, so surface it verbatim instead of
                            // discarding it.
                            eprintln!("wandpad: input injection failed: {error}");
                        }
                    }
                }
            })
            .await;
            if let Err(error) = injected {
                eprintln!("wandpad: the input injection worker stopped unexpectedly: {error}");
            }
        }
        if commands.is_closed() && !had_work {
            break;
        }
    }
}

/// Report the Session's command-to-inject distribution on the Host console.
fn log_latency(latency: &LatencyRecorder) {
    match latency.snapshot() {
        Some(snapshot) => println!(
            "session ended: {} Commands, command-to-inject p50 {:.2} ms, p95 {:.2} ms",
            snapshot.samples,
            snapshot.p50.as_secs_f64() * 1_000.0,
            snapshot.p95.as_secs_f64() * 1_000.0,
        ),
        None => println!("session ended: no Commands injected"),
    }
}

fn close_message(code: u16, reason: &str) -> WsMessage {
    WsMessage::Close(Some(CloseFrame {
        code,
        reason: reason.to_owned().into(),
    }))
}

/// Serve the Host on `port` until Ctrl-C.
pub async fn serve_forever(port: u16, backend: Arc<dyn InputBackend>) -> io::Result<()> {
    let server = Server::bind(("0.0.0.0", port), backend, SessionConfig::default()).await?;
    let address = server.local_addr()?;

    println!(
        "wandpad {} listening on ws://{address}",
        env!("CARGO_PKG_VERSION")
    );

    server
        .serve(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Capabilities, Command, FakeBackend, InputError, InputResult};
    use crate::proto::{MediaAction, MouseButton};
    use crate::session::Session;

    /// A backend that refuses every Command, like a mouse-only M0 backend
    /// receiving `key`/`text`/`media`.
    #[derive(Debug)]
    struct RefusingBackend;

    impl InputBackend for RefusingBackend {
        fn capabilities(&self) -> Capabilities {
            Capabilities::NONE
        }

        fn move_pointer(&self, _dx: f64, _dy: f64) -> InputResult {
            Err(InputError::new("refused"))
        }

        fn button(&self, _button: MouseButton, _down: bool) -> InputResult {
            Err(InputError::new("refused"))
        }

        fn scroll(&self, _dx: f64, _dy: f64, _finish: bool) -> InputResult {
            Err(InputError::new("refused"))
        }

        fn key(&self, _code: u32, _down: bool) -> InputResult {
            Err(InputError::new("refused"))
        }

        fn text(&self, _text: &str) -> InputResult {
            Err(InputError::new("refused"))
        }

        fn media(&self, _action: MediaAction) -> InputResult {
            Err(InputError::new("refused"))
        }
    }

    fn queue_with(command: Command) -> CommandQueueHandle {
        let session = Session::new(SessionConfig::default(), Instant::now());
        let queue = session.commands();
        queue.push(command);
        queue.close();
        queue
    }

    #[tokio::test]
    async fn a_refused_apply_is_not_recorded_as_latency() {
        let latency = Arc::new(LatencyRecorder::new());

        inject_commands(
            queue_with(Command::Move { dx: 1.0, dy: 0.0 }),
            Arc::new(RefusingBackend),
            latency.clone(),
        )
        .await;

        assert!(
            latency.snapshot().is_none(),
            "a refused Command injected nothing and needs no latency sample"
        );
    }

    #[tokio::test]
    async fn an_applied_command_is_recorded_once() {
        let latency = Arc::new(LatencyRecorder::new());

        inject_commands(
            queue_with(Command::Move { dx: 1.0, dy: 0.0 }),
            Arc::new(FakeBackend::new()),
            latency.clone(),
        )
        .await;

        assert_eq!(latency.snapshot().expect("one sample").samples, 1);
    }
}
