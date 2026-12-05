//! The plaintext WebSocket transport for one Host.
//!
//! TLS and Pairing arrive in later slices; this server only upgrades a socket,
//! then hands every frame to a [`Session`].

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
use tokio::time::MissedTickBehavior;

use crate::input::{self, InputBackend, NullBackend};
use crate::proto;
use crate::session::{Session, SessionConfig, Step};

/// The default TCP port from `docs/spec.md` section 5.
pub const DEFAULT_PORT: u16 = 17321;

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn InputBackend>,
    config: SessionConfig,
}

/// A bound Host, ready to serve one or more Sessions.
pub struct Server {
    listener: TcpListener,
    backend: Arc<dyn InputBackend>,
    config: SessionConfig,
}

impl Server {
    /// Bind the WebSocket endpoint without accepting connections yet.
    pub async fn bind(
        address: impl tokio::net::ToSocketAddrs,
        backend: Arc<dyn InputBackend>,
        config: SessionConfig,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(address).await?;
        Ok(Self {
            listener,
            backend,
            config,
        })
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
        let state = AppState {
            backend: self.backend,
            config: self.config,
        };
        let app = Router::new().route("/", any(ws_handler)).with_state(state);

        axum::serve(self.listener, app)
            .with_graceful_shutdown(shutdown)
            .await
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    // The application-level limit produces a readable `error`; the transport
    // limit is the hard stop for frames too large to even inspect.
    let transport_limit = state
        .config
        .max_message_bytes
        .saturating_mul(8)
        .max(64 * 1024);

    ws.max_message_size(transport_limit)
        .max_frame_size(transport_limit)
        .on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: AppState) {
    let mut session = Session::new(state.config.clone(), Instant::now());
    let mut heartbeat = tokio::time::interval(state.config.heartbeat_interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Text(text))) => {
                        let step = session.on_text(text.as_str(), Instant::now());
                        if !handle_step(&mut socket, step).await {
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Binary(_))) => {
                        let step = session.on_binary(Instant::now());
                        if !handle_step(&mut socket, step).await {
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) => break,
                    Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {
                        // Axum answers pings itself; both count as liveness.
                        session.touch(Instant::now());
                    }
                    Some(Err(_)) | None => break,
                }
                drain(state.backend.as_ref(), &mut session);
            }
            _ = heartbeat.tick() => {
                if session.timed_out(Instant::now()) {
                    let _ = socket.send(close_message(1000, "heartbeat timeout")).await;
                    break;
                }
            }
        }
    }

    // Whatever ended the Session, never leave a key or button held down.
    drain(state.backend.as_ref(), &mut session);
    for command in session.release_all() {
        let _ = input::apply(state.backend.as_ref(), &command);
    }
}

/// Apply a protocol step to the socket; false means the connection must close.
async fn handle_step(socket: &mut WebSocket, step: Step) -> bool {
    match step {
        Step::Continue => true,
        Step::Reply(message) => {
            let _ = socket.send(WsMessage::Text(message.encode().into())).await;
            true
        }
        Step::Reject(rejection) => {
            let _ = socket
                .send(WsMessage::Text(
                    proto::Message::Error(rejection.error).encode().into(),
                ))
                .await;
            let _ = socket.send(close_message(1002, "protocol error")).await;
            false
        }
    }
}

fn close_message(code: u16, reason: &str) -> WsMessage {
    WsMessage::Close(Some(CloseFrame {
        code,
        reason: reason.to_owned().into(),
    }))
}

fn drain(backend: &dyn InputBackend, session: &mut Session) {
    for command in session.take_commands() {
        let _ = input::apply(backend, &command);
    }
}

/// Serve the Host on `port` until Ctrl-C.
pub async fn serve_forever(port: u16) -> io::Result<()> {
    let backend: Arc<dyn InputBackend> = Arc::new(NullBackend);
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
