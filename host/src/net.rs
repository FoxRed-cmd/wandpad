//! The TLS 1.3 WebSocket transport for one Host.
//!
//! There is deliberately no plaintext listener: every accepted TCP socket is
//! wrapped in rustls before axum sees an HTTP request. After the upgrade each
//! frame is fed to a [`Session`] and its Commands to a separate injection
//! worker.

use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::response::Response;
use axum::routing::any;
use axum::serve::{Listener, ListenerExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{MissedTickBehavior, sleep_until, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tungstenite::error::Error as TungsteniteError;

use crate::arbiter::{
    Admission, Arbiter, BUSY_WAIT, Eviction, EvictionCode, RequestOutcome, TakeoverDecision,
};
use crate::auth::{AuthStep, ConnectionAuth};
use crate::config::DEFAULT_PORT;
use crate::identity::HostIdentity;
use crate::input::{self, Capabilities, Command, InputBackend, TextInjector};
use crate::latency::LatencyRecorder;
use crate::pairing::{PairDecision, PairingManager};
use crate::proto::{
    self, Busy, BusyReason, Evicted, EvictionReason, Message, Rejection, Takeover, TextFullUpdate,
    error_code,
};
use crate::session::{CommandQueueHandle, Session, SessionConfig, Step, TimedCommand};
use crate::status::StatusHandle;
use crate::window::WindowManager;

/// RFC 6455 normal closure.
const CLOSE_NORMAL: u16 = 1000;
/// RFC 6455 protocol error.
const CLOSE_PROTOCOL_ERROR: u16 = 1002;

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn InputBackend>,
    /// The portal injector, when this Host has one. `None` means `text`
    /// Commands go straight to the backend on the same ordered path: Windows
    /// and X11 type Unicode natively, and the fake backend records it. Only
    /// the Wayland portal uses an injector.
    text: Option<Arc<dyn TextInjector>>,
    config: SessionConfig,
    status: StatusHandle,
    disconnect: broadcast::Sender<()>,
    pairing: Arc<PairingManager>,
    /// One Session at a time, plus confirmed takeover.
    arbiter: Arc<Arbiter>,
    /// The window manager, when a Host window exists.
    window: Option<WindowManager>,
}

/// Asks every live Session to end, releasing held input through the normal
/// Session teardown path.
#[derive(Debug, Clone)]
pub struct DisconnectHandle {
    signal: broadcast::Sender<()>,
}

impl DisconnectHandle {
    /// A standalone disconnect channel, for the CLI/IPC harness and tests.
    ///
    /// The receiver is returned explicitly so a caller that wants to observe
    /// the signal holds it; [`DisconnectHandle::disconnect_all`] never
    /// pretends a Session was ended when nobody is listening.
    pub fn new() -> (Self, broadcast::Receiver<()>) {
        let (signal, receiver) = broadcast::channel(16);
        (Self { signal }, receiver)
    }

    /// End every active Session.
    pub fn disconnect_all(&self) {
        let _ = self.signal.send(());
    }
}

/// A bound Host, ready to serve one or more Sessions.
pub struct Server {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    backend: Arc<dyn InputBackend>,
    text: Option<Arc<dyn TextInjector>>,
    config: SessionConfig,
    status: StatusHandle,
    disconnect: broadcast::Sender<()>,
    pairing: Arc<PairingManager>,
    arbiter: Arc<Arbiter>,
    /// The window manager, when this Server runs inside a Host process.
    ///
    /// A takeover request must bring a hidden window back so the user can see
    /// the Allow/Deny dialog, without stealing focus; tests and the bare
    /// server leave it `None`.
    window: Option<WindowManager>,
}

impl Server {
    /// Bind the TLS WebSocket endpoint without accepting connections yet.
    pub async fn bind(
        address: impl tokio::net::ToSocketAddrs,
        backend: Arc<dyn InputBackend>,
        config: SessionConfig,
        identity: HostIdentity,
        pairing: Arc<PairingManager>,
    ) -> io::Result<Self> {
        let status = StatusHandle::new(DEFAULT_PORT);
        Self::bind_with_status(address, backend, None, config, status, identity, pairing).await
    }

    /// Bind the TLS WebSocket endpoint and publish its state through `status`.
    pub async fn bind_with_status(
        address: impl tokio::net::ToSocketAddrs,
        backend: Arc<dyn InputBackend>,
        text: Option<Arc<dyn TextInjector>>,
        mut config: SessionConfig,
        status: StatusHandle,
        identity: HostIdentity,
        pairing: Arc<PairingManager>,
    ) -> io::Result<Self> {
        // The Client needs to know what this backend can inject before it
        // chooses gestures (a mouse-only Host must not receive a pinch key).
        config.capabilities = backend.capabilities();
        let acceptor = TlsAcceptor::from(
            identity
                .server_config()
                .map_err(|error| io::Error::other(error.to_string()))?,
        );
        status.set_identity_fingerprint(identity.fingerprint());
        // Every Session and every advertisement reads the one live value,
        // never a copy taken at bind or accept time.
        config.text_full = status.text_full();
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        status.set_listening(address.port());
        let (disconnect, _) = broadcast::channel(16);
        Ok(Self {
            listener,
            acceptor,
            backend,
            text,
            config,
            status,
            disconnect,
            pairing,
            arbiter: Arc::new(Arbiter::new()),
            window: None,
        })
    }

    /// Give the Server the window manager, so a takeover request can raise a
    /// hidden or minimized window before it waits for Allow.
    pub fn with_window(mut self, window: WindowManager) -> Self {
        self.window = Some(window);
        self
    }

    /// A cloneable handle that can end every live Session.
    pub fn disconnect_handle(&self) -> DisconnectHandle {
        DisconnectHandle {
            signal: self.disconnect.clone(),
        }
    }

    /// The one-Session policy shared with the Host window.
    pub fn arbiter(&self) -> Arc<Arbiter> {
        Arc::clone(&self.arbiter)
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
            text: self.text,
            config: self.config,
            status: self.status,
            disconnect: self.disconnect,
            pairing: self.pairing,
            arbiter: self.arbiter,
            window: self.window,
        };
        let app = Router::new().route("/", any(ws_handler)).with_state(state);
        // `tap_io` is the axum-supported way for a custom Listener to feed the
        // peer address into `ConnectInfo`; the closure itself does nothing.
        let listener = TlsListener {
            inner: self.listener,
            acceptor: self.acceptor,
            permits: Arc::new(Semaphore::new(MAX_IN_FLIGHT_HANDSHAKES)),
            pending: JoinSet::new(),
        }
        .tap_io(|_| {});

        let result = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await;
        status.set_stopped();
        result
    }
}

/// A TCP listener whose connections are TLS-terminated before axum sees them.
///
/// Handshakes run in their own tasks: a client that opens TCP and then sends
/// nothing cannot block every later Client behind it. A handshake that does
/// not finish within [`TLS_HANDSHAKE_TIMEOUT`] is dropped, and
/// [`MAX_IN_FLIGHT_HANDSHAKES`] bounds how many run at once. Repeated accept
/// errors back off instead of spinning.
struct TlsListener {
    inner: TcpListener,
    acceptor: TlsAcceptor,
    permits: Arc<Semaphore>,
    pending: JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}

const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_IN_FLIGHT_HANDSHAKES: usize = 64;
const ACCEPT_BACKOFF_START: Duration = Duration::from_millis(20);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(1);

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let mut backoff = ACCEPT_BACKOFF_START;
        loop {
            tokio::select! {
                accepted = self.inner.accept() => {
                    let (stream, address) = match accepted {
                        Ok(accepted) => {
                            backoff = ACCEPT_BACKOFF_START;
                            accepted
                        }
                        Err(error) => {
                            // Do not stop the Host on a transient error, but do
                            // not spin on a persistent one (for example EMFILE).
                            eprintln!(
                                "wandpad: TLS accept failed: {error}; retrying in {backoff:?}"
                            );
                            tokio::select! {
                                _ = tokio::time::sleep(backoff) => {}
                                result = self.pending.join_next(), if !self.pending.is_empty() => {
                                    if let Some(Ok(Some(connection))) = result {
                                        return connection;
                                    }
                                }
                            }
                            backoff = (backoff * 2).min(ACCEPT_BACKOFF_MAX);
                            continue;
                        }
                    };
                    let permit = match self.permits.clone().try_acquire_owned() {
                        Ok(permit) => permit,
                        Err(_) => {
                            // At capacity: drop this connection rather than
                            // spawn an unbounded task. Finished handshakes are
                            // still reaped so a permit becomes available.
                            if let Some(result) = self.pending.join_next().await
                                && let Ok(Some(connection)) = result
                            {
                                return connection;
                            }
                            continue;
                        }
                    };
                    let acceptor = self.acceptor.clone();
                    self.pending.spawn(async move {
                        let _permit = permit;
                        match timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                            Ok(Ok(tls)) => Some((tls, address)),
                            // A plaintext client, an old TLS version or a
                            // Client that does not trust this identity never
                            // becomes an HTTP/WebSocket connection.
                            _ => None,
                        }
                    });
                }
                result = self.pending.join_next(), if !self.pending.is_empty() => {
                    match result {
                        Some(Ok(Some(connection))) => return connection,
                        Some(Ok(None) | Err(_)) | None => continue,
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
) -> Response {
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
        .on_upgrade(move |socket| handle_socket(socket, state, remote.ip()))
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
    client_name: String,
}

impl ActiveSession {
    fn new(status: StatusHandle, event: crate::status::SessionEvent) -> Self {
        let client_name = event.client_name().to_owned();
        status.session_started_with(event);
        Self {
            status,
            client_name,
        }
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        self.status
            .session_ended_with(crate::status::SessionEvent::Ended {
                client_name: self.client_name.clone(),
            });
    }
}

/// A paired Client that was told `busy` and may now ask to take over.
struct BusyWait {
    pairing_id: String,
    client_name: String,
    remote: IpAddr,
    granted: Capabilities,
    /// The `auth_ok` that was held back until the Host admits this Client.
    reply: Message,
    /// When the wait (or a pending request) stops being useful.
    deadline: Instant,
    /// The request currently shown in the Host window.
    request_id: Option<String>,
}

async fn handle_socket(mut socket: WebSocket, state: AppState, remote: IpAddr) {
    // A TCP/WebSocket connection is not a Session until a stored pairing
    // secret has been proved. `hello` only gets a fresh challenge.
    let mut auth = ConnectionAuth::new(
        state.config.clone(),
        Arc::clone(&state.pairing),
        remote,
        Instant::now(),
    );
    let mut session: Option<Session> = None;
    let mut active_session: Option<ActiveSession> = None;
    let mut session_id: Option<u64> = None;
    let mut evictions: Option<broadcast::Receiver<Eviction>> = None;
    let mut busy: Option<BusyWait> = None;
    let mut pairing_id: Option<String> = None;
    let mut commands: Option<CommandQueueHandle> = None;
    let mut worker: Option<JoinHandle<()>> = None;
    let latency = Arc::new(LatencyRecorder::new());
    // Injection failures are about one Command, not the Session: the worker
    // reports them to the socket loop, which forwards an `error` frame and
    // keeps reading.
    let (injection_errors, mut injection_failures) = mpsc::unbounded_channel();
    let mut disconnect = state.disconnect.subscribe();
    let mut revocations = state.pairing.subscribe_revocations();
    // `text_full` is a live handle: the handshake reads it at send time and
    // this watch pushes flips to a Session that is already authenticated.
    let mut text_updates = state.status.text_full().subscribe();
    let mut watch_text = true;
    let mut advertised_text_full = state.status.text_full().get();
    let mut errors_open = true;

    let mut heartbeat = tokio::time::interval(state.config.heartbeat_interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let terminal = 'session: loop {
        let pending_request = busy.as_ref().and_then(|waiting| waiting.request_id.clone());
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Text(text))) => {
                        if let Some(open) = session.as_mut() {
                            // A takeover may have moved ownership between two
                            // frames. The old Session must not inject anything
                            // after Allow, even before the eviction branch runs.
                            if let Some(id) = session_id
                                && !state.arbiter.is_active(id)
                            {
                                let (reason, code) = evictions
                                    .as_mut()
                                    .and_then(|evictions| evictions.try_recv().ok())
                                    .map(|eviction| {
                                        (eviction.reason, eviction_code(eviction.code))
                                    })
                                    .unwrap_or_else(|| {
                                        (
                                            "another Client took over the Host".to_owned(),
                                            EvictionReason::Takeover,
                                        )
                                    });
                                let _ = send_message(
                                    &mut socket,
                                    Message::Evicted(Evicted {
                                        reason: reason.clone(),
                                        reason_code: code,
                                    }),
                                )
                                .await;
                                break 'session Some(Terminal {
                                    code: CLOSE_NORMAL,
                                    reason: "evicted",
                                });
                            }
                            let step = open.on_text(text.as_str(), Instant::now());
                            if let Some(terminal) = handle_step(&mut socket, step).await {
                                break 'session Some(terminal);
                            }
                            continue;
                        }
                        if let Some(waiting) = busy.as_mut() {
                            match on_busy_text(
                                &mut socket,
                                waiting,
                                text.as_str(),
                                &state,
                                &mut auth,
                                Instant::now(),
                            )
                            .await
                            {
                                BusyStep::Continue => {}
                                BusyStep::Close(terminal) => break 'session Some(terminal),
                            }
                            continue;
                        }

                        match auth.on_text(text.as_str(), Instant::now()) {
                            AuthStep::Continue => {}
                            AuthStep::Greeting {
                                hello_ok,
                                challenge,
                            } => {
                                if let Message::HelloOk(ok) = &hello_ok {
                                    advertised_text_full = ok.text_full;
                                }
                                // Informational first, then the proof challenge.
                                send_message(&mut socket, hello_ok).await;
                                send_message(&mut socket, challenge).await;
                            }
                            AuthStep::Reject(rejection) => {
                                if let Some(terminal) =
                                    handle_step(&mut socket, Step::Reject(rejection)).await
                                {
                                    break 'session Some(terminal);
                                }
                            }
                            AuthStep::Finish(message) => {
                                send_message(&mut socket, message).await;
                                break 'session Some(Terminal {
                                    code: CLOSE_NORMAL,
                                    reason: "pairing request ended",
                                });
                            }
                            AuthStep::Authenticated {
                                pairing_id: id,
                                client_name,
                                granted,
                                reply,
                            } => {
                                // One Session per Host. A second paired Client
                                // is told who is using it and may ask to take
                                // over; nothing is stolen without the window.
                                match state.arbiter.admit(&id, &client_name) {
                                    Admission::Admitted {
                                        session_id: admitted,
                                        superseded,
                                    } => {
                                        // A same-Pairing reconnect superseded its
                                        // stale socket; let that worker stop and
                                        // discard its queue before this one starts.
                                        if let Some(old) = superseded {
                                            state.arbiter.wait_until_stopped(old).await;
                                        }
                                        let started = start_session(
                                            &mut socket,
                                            &state,
                                            reply,
                                            granted,
                                            &latency,
                                            &injection_errors,
                                        )
                                        .await;
                                        advertised_text_full = started.text_full;
                                        session = Some(started.session);
                                        commands = Some(started.commands);
                                        worker = Some(started.worker);
                                        session_id = Some(admitted);
                                        evictions = Some(state.arbiter.subscribe_evictions());
                                        pairing_id = Some(id);
                                        let event = admission_event(superseded, &client_name);
                                        active_session = Some(ActiveSession::new(
                                            state.status.clone(),
                                            event,
                                        ));
                                    }
                                    Admission::Busy { reason } => {
                                        send_message(
                                            &mut socket,
                                            Message::Busy(Busy {
                                                reason,
                                                reason_code: BusyReason::InUse,
                                            }),
                                        )
                                        .await;
                                        pairing_id = Some(id.clone());
                                        busy = Some(BusyWait {
                                            pairing_id: id,
                                            client_name,
                                            remote,
                                            granted,
                                            reply,
                                            deadline: Instant::now() + BUSY_WAIT,
                                            request_id: None,
                                        });
                                    }
                                }
                            }
                            AuthStep::AwaitPairing { id, expires_at } => {
                                let decision = await_pairing_decision(
                                    &mut socket,
                                    &state.pairing,
                                    &id,
                                    expires_at,
                                    &mut disconnect,
                                )
                                .await;
                                match decision {
                                    Some(decision) => {
                                        let step = auth.decision_step(decision);
                                        if let AuthStep::Finish(message) = step {
                                            send_message(&mut socket, message).await;
                                        }
                                        break 'session Some(Terminal {
                                            code: CLOSE_NORMAL,
                                            reason: "pairing request ended",
                                        });
                                    }
                                    None => {
                                        // The waiting Client vanished or the Host
                                        // is shutting down; do not leave a ghost
                                        // request in the window. The offer stays
                                        // valid so a reconnect can retry it.
                                        state.pairing.client_left(&id);
                                        break 'session None;
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(WsMessage::Binary(_))) => {
                        let step = if let Some(open) = session.as_mut() {
                            open.on_binary()
                        } else {
                            match auth.on_binary() {
                                AuthStep::Reject(rejection) => Step::Reject(rejection),
                                _ => Step::Continue,
                            }
                        };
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
            changed = text_updates.changed(), if watch_text => {
                match changed {
                    Ok(()) => {
                        let value = *text_updates.borrow_and_update();
                        if session.as_ref().is_some_and(Session::is_active)
                            && value != advertised_text_full
                        {
                            let update = Message::TextFull(TextFullUpdate { v: value });
                            let _ = socket
                                .send(WsMessage::Text(update.encode().into()))
                                .await;
                            advertised_text_full = value;
                        }
                    }
                    // The Host is shutting down; stop watching instead of
                    // spinning on a closed channel.
                    Err(_) => watch_text = false,
                }
            }
            decision = wait_for_decision(&state.arbiter, pending_request.clone()),
                if pending_request.is_some() =>
            {
                let Some(decision) = decision else {
                    continue;
                };
                let waiting = busy.take().expect("a decision belongs to a busy wait");
                match decision {
                    TakeoverDecision::Allowed {
                        session_id: admitted,
                        reason,
                        evicted_session_id,
                    } => {
                        // The evicted connection discards its queued Commands,
                        // releases held input and stops its worker before it
                        // calls `release`; only then may the new owner inject.
                        state.arbiter.wait_until_stopped(evicted_session_id).await;
                        let started = start_session(
                            &mut socket,
                            &state,
                            waiting.reply,
                            waiting.granted,
                            &latency,
                            &injection_errors,
                        )
                        .await;
                        advertised_text_full = started.text_full;
                        session = Some(started.session);
                        commands = Some(started.commands);
                        worker = Some(started.worker);
                        session_id = Some(admitted);
                        evictions = Some(state.arbiter.subscribe_evictions());
                        pairing_id = Some(waiting.pairing_id);
                        active_session = Some(ActiveSession::new(
                            state.status.clone(),
                            crate::status::SessionEvent::Takeover {
                                client_name: waiting.client_name.clone(),
                            },
                        ));
                        println!(
                            "wandpad: {} took over the Session ({reason})",
                            waiting.client_name
                        );
                    }
                    TakeoverDecision::Denied { reason } => {
                        send_message(
                            &mut socket,
                            Message::Busy(Busy {
                                reason: reason.clone(),
                                reason_code: BusyReason::Denied,
                            }),
                        )
                        .await;
                        break 'session Some(Terminal {
                            code: CLOSE_NORMAL,
                            reason: "takeover denied",
                        });
                    }
                }
            }
            _ = heartbeat.tick() => {
                let now = Instant::now();
                if let Some(waiting) = busy.as_mut() {
                    // A Client waiting on busy is not a Session yet, but the
                    // handshake timer must not close it while the person at
                    // the Host decides.
                    auth.keep_alive(now);
                    if now >= waiting.deadline {
                        if let Some(request_id) = waiting.request_id.take() {
                            state.arbiter.expire_pending(
                                &request_id,
                                "the Host did not answer the takeover request in time",
                            );
                        }
                        send_message(
                            &mut socket,
                            Message::Busy(Busy {
                                reason: "the Host did not answer the takeover request".to_owned(),
                                reason_code: BusyReason::Denied,
                            }),
                        )
                        .await;
                        break 'session Some(Terminal {
                            code: CLOSE_NORMAL,
                            reason: "takeover timed out",
                        });
                    }
                } else if let Some(open) = session.as_ref() {
                    if open.timed_out(now) {
                        break 'session Some(Terminal {
                            code: CLOSE_NORMAL,
                            reason: "heartbeat timeout",
                        });
                    }
                } else if auth.timed_out(now) {
                    let _ = send_error(
                        &mut socket,
                        error_code::HANDSHAKE_TIMEOUT,
                        "no hello or auth arrived before the handshake deadline",
                    )
                    .await;
                    break 'session Some(Terminal {
                        code: CLOSE_PROTOCOL_ERROR,
                        reason: "handshake timeout",
                    });
                }
            }
            evicted = async {
                evictions
                    .as_mut()
                    .expect("the eviction branch is enabled only for a Session")
                    .recv()
                    .await
            }, if evictions.is_some() => {
                match evicted {
                    Ok(eviction) if Some(eviction.session_id) == session_id => {
                        let _ = send_message(
                            &mut socket,
                            Message::Evicted(Evicted {
                                reason: eviction.reason.clone(),
                                reason_code: eviction_code(eviction.code),
                            }),
                        )
                        .await;
                        println!("wandpad: Session evicted: {}", eviction.reason);
                        break 'session Some(Terminal {
                            code: CLOSE_NORMAL,
                            reason: "evicted",
                        });
                    }
                    Ok(_) => {}
                    // The arbiter is gone; the Server is shutting down.
                    Err(_) => break 'session None,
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
            failure = injection_failures.recv(), if errors_open => {
                match failure {
                    Some(error) => {
                        let _ = send_error(&mut socket, &error.code, error.message).await;
                    }
                    // The injection worker ended (the queue was closed); no
                    // more failures can arrive for this Session.
                    None => errors_open = false,
                }
            }
            revoked = revocations.recv() => {
                match revoked {
                    Ok(id) if pairing_id.as_deref() == Some(id.as_str()) => {
                        break 'session Some(Terminal {
                            code: CLOSE_NORMAL,
                            reason: "pairing revoked",
                        });
                    }
                    Ok(_) => {}
                    // The manager is gone; the Server is shutting down.
                    Err(_) => break 'session None,
                }
            }
        }
    };

    // Whatever ended the Session, never leave a key or button held down.
    // A takeover is special: the evicted Session discards input that was
    // queued before the switch, stops its worker, and only then injects the
    // releases. The new owner waits for `release` below, so no old Command is
    // injected after it starts.
    let evicted = terminal.is_some_and(|terminal| terminal.reason == "evicted");
    if let Some(open) = session.as_mut() {
        let releases = open.release_all();
        if evicted {
            if let Some(queue) = &commands {
                queue.abort();
            }
            if let Some(worker) = worker.take() {
                let _ = worker.await;
                log_latency(&latency);
            }
            if !releases.is_empty() {
                let batch = releases
                    .into_iter()
                    .map(|command| TimedCommand {
                        received: Instant::now(),
                        command,
                    })
                    .collect();
                inject_batch(
                    batch,
                    state.backend.clone(),
                    Arc::clone(&latency),
                    injection_errors.clone(),
                )
                .await;
            }
        } else if let Some(queue) = &commands {
            // Releases go through the same queue so they stay ordered after
            // every Command the Client already sent.
            for command in releases {
                queue.push(command);
            }
        }
    }
    if !evicted {
        if let Some(queue) = commands.take() {
            queue.close();
        }
        if let Some(worker) = worker.take() {
            let _ = worker.await;
            log_latency(&latency);
        }
    }
    if let Some(id) = session_id {
        state.arbiter.release(id);
    }
    // A requester that vanished must not leave a ghost Allow/Deny prompt, nor
    // keep a granted-but-unconsumed Session alive.
    if let Some(waiting) = busy.take()
        && let Some(request_id) = waiting.request_id
    {
        state.arbiter.cancel_wait(&request_id);
    }
    // Held until the Session has fully torn down so the status count stays
    // accurate through the release/injection path.
    drop(active_session);

    if let Some(terminal) = terminal {
        let _ = socket
            .send(close_message(terminal.code, terminal.reason))
            .await;
    }
}

enum BusyStep {
    Continue,
    Close(Terminal),
}

/// One frame from a paired Client that was told `busy`.
///
/// Only `takeover` and heartbeat messages are meaningful here. A takeover is
/// forwarded to the Host window; it never bypasses the HMAC proof that
/// produced the `busy`, and it never admits the Client on its own.
/// The lifecycle event for a first admission versus a same-Pairing reconnect.
///
/// A reconnect supersedes its own stale socket; calling that a fresh Session
/// or a takeover would both be wrong.
fn admission_event(superseded: Option<u64>, client_name: &str) -> crate::status::SessionEvent {
    if superseded.is_some() {
        crate::status::SessionEvent::Reconnected {
            client_name: client_name.to_owned(),
        }
    } else {
        crate::status::SessionEvent::Started {
            client_name: client_name.to_owned(),
        }
    }
}

/// Bring the Allow/Deny dialog to the user's attention.
///
/// The dialog lives in the window, so a hidden or minimized window must be
/// raised before it can ask. The raise never takes focus: a connected window
/// gets `window_show{focus:false}` and a closed one is started with
/// `--no-focus`. The notifier gets a `TakeoverRequested` event only when the
/// window was not visible at this moment; a visible window already shows the
/// dialog, and the core's `window_visible` report drives that decision.
fn raise_takeover_prompt(status: &StatusHandle, window: Option<&WindowManager>, client_name: &str) {
    if !status.window_visible() {
        status.publish_event(crate::status::SessionEvent::TakeoverRequested {
            client_name: client_name.to_owned(),
        });
    }
    if let Some(window) = window {
        window.request_show(false);
    }
}

async fn on_busy_text(
    socket: &mut WebSocket,
    waiting: &mut BusyWait,
    frame: &str,
    state: &AppState,
    auth: &mut ConnectionAuth,
    now: Instant,
) -> BusyStep {
    let max_message_bytes = state.config.max_message_bytes;
    let arbiter = state.arbiter.as_ref();
    let status = &state.status;
    let window = state.window.as_ref();
    // The waiting socket is still a connection; apply the same frame bound
    // the authenticated Session uses before decoding.
    if frame.len() > max_message_bytes {
        let _ = send_error(
            socket,
            error_code::FRAME_TOO_LARGE,
            format!(
                "frame is {} bytes; the limit is {max_message_bytes}",
                frame.len()
            ),
        )
        .await;
        return BusyStep::Close(Terminal {
            code: CLOSE_PROTOCOL_ERROR,
            reason: "frame too large",
        });
    }

    let message = match proto::decode(frame) {
        Ok(message) => message,
        Err(error) => {
            let _ = handle_step(socket, Step::Reject(Rejection::from(error))).await;
            return BusyStep::Close(Terminal {
                code: CLOSE_PROTOCOL_ERROR,
                reason: "protocol error",
            });
        }
    };

    match message {
        Message::Takeover(Takeover { request: true }) => {
            if waiting.request_id.is_some() {
                send_message(
                    socket,
                    Message::Busy(Busy {
                        reason: "the takeover request is already waiting for the Host".to_owned(),
                        reason_code: BusyReason::Waiting,
                    }),
                )
                .await;
                return BusyStep::Continue;
            }
            match arbiter.request_takeover(
                &waiting.pairing_id,
                &waiting.client_name,
                waiting.remote,
                now,
            ) {
                RequestOutcome::Pending {
                    request_id,
                    expires_at,
                } => {
                    waiting.request_id = Some(request_id);
                    waiting.deadline = expires_at;
                    send_message(
                        socket,
                        Message::Busy(Busy {
                            reason: "waiting for the Host to confirm the takeover".to_owned(),
                            reason_code: BusyReason::Waiting,
                        }),
                    )
                    .await;
                    // Approving needs the visible banner, so never leave the
                    // question hidden. A minimized or hidden window gets a
                    // notification as well; the prompt is the one event that
                    // always deserves one.
                    raise_takeover_prompt(status, window, &waiting.client_name);
                    BusyStep::Continue
                }
                RequestOutcome::Denied { reason } => {
                    send_message(
                        socket,
                        Message::Busy(Busy {
                            reason: reason.clone(),
                            reason_code: BusyReason::Denied,
                        }),
                    )
                    .await;
                    BusyStep::Close(Terminal {
                        code: CLOSE_NORMAL,
                        reason: "takeover denied",
                    })
                }
            }
        }
        Message::Takeover(Takeover { request: false }) => {
            send_message(
                socket,
                Message::Busy(Busy {
                    reason: "the Host is busy; send takeover{request:true} to ask".to_owned(),
                    reason_code: BusyReason::InUse,
                }),
            )
            .await;
            BusyStep::Continue
        }
        Message::Ping(ping) => {
            auth.keep_alive(now);
            send_message(
                socket,
                Message::Pong(proto::Pong {
                    id: ping.id,
                    ts: ping.ts,
                }),
            )
            .await;
            BusyStep::Continue
        }
        Message::Pong(_) => {
            auth.keep_alive(now);
            BusyStep::Continue
        }
        Message::Bye(_) => BusyStep::Close(Terminal {
            code: CLOSE_NORMAL,
            reason: "bye",
        }),
        other => {
            let _ = handle_step(
                socket,
                Step::Reject(proto::Rejection {
                    error: proto::Error {
                        code: error_code::UNEXPECTED_MESSAGE.to_owned(),
                        message: format!(
                            "the Host is busy; {} is not accepted before admission",
                            other.type_name()
                        ),
                    },
                    close: proto::CloseDecision::AfterError,
                }),
            )
            .await;
            BusyStep::Close(Terminal {
                code: CLOSE_PROTOCOL_ERROR,
                reason: "protocol error",
            })
        }
    }
}

/// The pieces installed when a connection becomes the active Session.
struct StartedSession {
    session: Session,
    commands: CommandQueueHandle,
    worker: JoinHandle<()>,
    text_full: bool,
}

/// Send `auth_ok` and start the ordered injection worker.
///
/// Shared by first admission and confirmed takeover so both paths send the
/// same handshake reply and build the Session identically.
async fn start_session(
    socket: &mut WebSocket,
    state: &AppState,
    reply: Message,
    granted: Capabilities,
    latency: &Arc<LatencyRecorder>,
    injection_errors: &mpsc::UnboundedSender<proto::Error>,
) -> StartedSession {
    let text_full = match &reply {
        Message::AuthOk(ok) => ok.text_full,
        _ => state.status.text_full().get(),
    };
    send_message(socket, reply).await;
    let open = Session::authenticated(state.config.clone(), Instant::now(), granted);
    let queue = open.commands();
    let worker = tokio::spawn(inject_commands(
        queue.clone(),
        state.backend.clone(),
        state.text.clone(),
        Arc::clone(latency),
        injection_errors.clone(),
    ));
    StartedSession {
        session: open,
        commands: queue,
        worker,
        text_full,
    }
}

/// Wait for a decision only when the connection is actually waiting.
///
/// Keeping the request id as an `Option` avoids a `""` sentinel that could
/// accidentally match a real (empty) id.
async fn wait_for_decision(
    arbiter: &Arbiter,
    request_id: Option<String>,
) -> Option<TakeoverDecision> {
    let request_id = request_id?;
    Some(arbiter.wait_for_decision(&request_id).await)
}

fn eviction_code(code: EvictionCode) -> EvictionReason {
    match code {
        EvictionCode::Takeover => EvictionReason::Takeover,
        EvictionCode::Reconnected => EvictionReason::Reconnected,
    }
}

/// Send one protocol message, best effort.
async fn send_message(socket: &mut WebSocket, message: proto::Message) {
    let _ = socket.send(WsMessage::Text(message.encode().into())).await;
}

/// Wait for the Host window's decision or the offer's expiry.
async fn await_pairing_decision(
    socket: &mut WebSocket,
    pairing: &PairingManager,
    pending_id: &str,
    expires_at: Instant,
    disconnect: &mut broadcast::Receiver<()>,
) -> Option<PairDecision> {
    loop {
        tokio::select! {
            decision = pairing.wait_for_decision(pending_id) => return Some(decision),
            _ = sleep_until(tokio::time::Instant::from_std(expires_at)) => {
                pairing.expire_pending(pending_id, crate::pairing::reason::EXPIRED, "the pairing offer expired");
                return Some(PairDecision::Denied("the pairing offer expired".to_owned()));
            }
            signal = disconnect.recv() => {
                if signal.is_ok() {
                    pairing.expire_pending(
                        pending_id,
                        crate::pairing::reason::CANCELLED,
                        "the Host cancelled the pairing request",
                    );
                    return Some(PairDecision::Denied(
                        "the Host cancelled the pairing request".to_owned(),
                    ));
                }
                return None;
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => return None,
                    // The Client is expected to wait for pair_result.
                    Some(Ok(_)) => continue,
                }
            }
        }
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
        Step::Error(error) => {
            // A per-Command failure: the Client can correct the Command and
            // keep using the Session.
            let _ = socket
                .send(WsMessage::Text(
                    proto::Message::Error(error).encode().into(),
                ))
                .await;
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
/// This is the one ordered injection path: a `text` Command either goes to
/// the portal (and is awaited) or to the backend — which may type it natively
/// (X11/Windows) or with its layout mapping (Wayland fallback) — before the
/// Commands that follow it, so `text` followed by `key` cannot overtake.
/// Injection runs on the blocking pool because real platform backends make
/// blocking OS calls.
async fn inject_commands(
    commands: CommandQueueHandle,
    backend: Arc<dyn InputBackend>,
    text: Option<Arc<dyn TextInjector>>,
    latency: Arc<LatencyRecorder>,
    errors: mpsc::UnboundedSender<proto::Error>,
) {
    loop {
        commands.wait_for_work().await;
        let batch = commands.drain_timed();
        if commands.is_discarded() {
            // An evicted Session must not inject its pre-Allow backlog. A
            // batch already taken before `abort` still finishes (and the new
            // owner waits for this worker), but nothing new is realized.
            if commands.is_closed() {
                break;
            }
            continue;
        }
        let had_work = !batch.is_empty();
        let mut plain: Vec<TimedCommand> = Vec::new();

        for timed in batch {
            // The capability is checked once, at the boundary, at dequeue
            // time. A grant that disappears after this check makes
            // `type_text` fail and the text falls back below.
            let portal_text = match (&text, &timed.command) {
                (Some(injector), Command::Text { text }) if injector.is_full_text() => {
                    Some((Arc::clone(injector), text.clone()))
                }
                _ => None,
            };
            let Some((injector, string)) = portal_text else {
                plain.push(timed);
                continue;
            };

            // Everything queued before the text must reach the desktop first.
            inject_batch(
                std::mem::take(&mut plain),
                backend.clone(),
                latency.clone(),
                errors.clone(),
            )
            .await;
            match injector.type_text(&string).await {
                Ok(()) => latency.record(timed.received.elapsed()),
                Err(error) => {
                    // Never drop text: the grant was lost while this Command
                    // waited, so hand it to the backend (layout keycodes on
                    // Wayland) in the same ordered position.
                    eprintln!(
                        "wandpad: full text is no longer available ({error}); using layout keycodes"
                    );
                    inject_batch(
                        vec![TimedCommand {
                            received: timed.received,
                            command: Command::Text { text: string },
                        }],
                        backend.clone(),
                        latency.clone(),
                        errors.clone(),
                    )
                    .await;
                }
            }
        }

        inject_batch(plain, backend.clone(), latency.clone(), errors.clone()).await;
        if commands.is_closed() && !had_work {
            break;
        }
    }
}

/// Realize one ordered run of Commands on the blocking pool.
async fn inject_batch(
    batch: Vec<TimedCommand>,
    backend: Arc<dyn InputBackend>,
    latency: Arc<LatencyRecorder>,
    errors: mpsc::UnboundedSender<proto::Error>,
) {
    if batch.is_empty() {
        return;
    }
    let injected = tokio::task::spawn_blocking(move || {
        for timed in &batch {
            // Only a realized Command is a real command-to-inject sample. A
            // backend that refuses the Command (for example a mouse-only M0
            // backend receiving `key`) never injected anything, so it must
            // not improve the percentiles.
            match input::apply(backend.as_ref(), &timed.command) {
                Ok(()) => latency.record(timed.received.elapsed()),
                Err(error) => {
                    // The Session stays open, but this Command did not reach
                    // the desktop. Tell the Client; a runtime EACCES already
                    // contains the setup/re-login remediation from the
                    // backend, so pass it through verbatim.
                    eprintln!("wandpad: input injection failed: {error}");
                    let _ = errors.send(proto::Error {
                        code: proto::error_code::INJECTION_FAILED.to_owned(),
                        message: error.to_string(),
                    });
                }
            }
        }
    })
    .await;
    if let Err(error) = injected {
        eprintln!("wandpad: the input injection worker stopped unexpectedly: {error}");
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
pub async fn serve_forever(
    port: u16,
    backend: Arc<dyn InputBackend>,
    identity: HostIdentity,
    pairing: Arc<PairingManager>,
) -> io::Result<()> {
    let server = Server::bind(
        ("0.0.0.0", port),
        backend,
        SessionConfig::default(),
        identity,
        pairing,
    )
    .await?;
    let address = server.local_addr()?;

    println!(
        "wandpad {} listening on wss://{address}",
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
    use crate::single_instance::Control;
    use crate::window::{WindowLauncher, WindowProcess};
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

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
        queue_with_commands([command])
    }

    fn queue_with_commands(commands: impl IntoIterator<Item = Command>) -> CommandQueueHandle {
        let session =
            Session::authenticated(SessionConfig::default(), Instant::now(), Capabilities::ALL);
        let queue = session.commands();
        for command in commands {
            queue.push(command);
        }
        queue.close();
        queue
    }

    #[tokio::test]
    async fn a_refused_apply_is_not_recorded_as_latency() {
        let latency = Arc::new(LatencyRecorder::new());
        let (errors, _failures) = mpsc::unbounded_channel();

        inject_commands(
            queue_with(Command::Move { dx: 1.0, dy: 0.0 }),
            Arc::new(RefusingBackend),
            None,
            latency.clone(),
            errors,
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
        let (errors, _failures) = mpsc::unbounded_channel();

        inject_commands(
            queue_with(Command::Move { dx: 1.0, dy: 0.0 }),
            Arc::new(FakeBackend::new()),
            None,
            latency.clone(),
            errors,
        )
        .await;

        assert_eq!(latency.snapshot().expect("one sample").samples, 1);
    }

    /// Records the order in which realizations happen, across the portal and
    /// the layout path.
    struct OrderBackend {
        log: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl InputBackend for OrderBackend {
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
            self.log.lock().unwrap().push(format!("key:{code}"));
            Ok(())
        }

        fn text(&self, text: &str) -> InputResult {
            self.log.lock().unwrap().push(format!("layout:{text}"));
            Ok(())
        }

        fn media(&self, _action: MediaAction) -> InputResult {
            Ok(())
        }
    }

    struct RecordingText {
        log: Arc<std::sync::Mutex<Vec<String>>>,
        full: bool,
        fail: bool,
        delay: Duration,
    }

    impl TextInjector for RecordingText {
        fn is_full_text(&self) -> bool {
            self.full
        }

        fn type_text<'a>(&'a self, text: &'a str) -> crate::input::BoxFuture<'a, InputResult> {
            let text = text.to_owned();
            Box::pin(async move {
                tokio::time::sleep(self.delay).await;
                if self.fail {
                    return Err(InputError::new("the portal session was lost"));
                }
                self.log.lock().unwrap().push(format!("portal:{text}"));
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn text_is_typed_before_the_key_that_follows_it() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let injector = Arc::new(RecordingText {
            log: log.clone(),
            full: true,
            fail: false,
            delay: Duration::from_millis(50),
        });
        let backend = Arc::new(OrderBackend { log: log.clone() });
        let (errors, _failures) = mpsc::unbounded_channel();
        let queue = queue_with_commands([
            Command::Text {
                text: "hi".to_owned(),
            },
            Command::Key {
                code: 30,
                down: true,
            },
        ]);

        inject_commands(
            queue,
            backend,
            Some(injector),
            Arc::new(LatencyRecorder::new()),
            errors,
        )
        .await;

        assert_eq!(
            *log.lock().unwrap(),
            vec!["portal:hi".to_owned(), "key:30".to_owned()],
            "a key must not overtake the portal text before it"
        );
    }

    #[tokio::test]
    async fn text_is_not_dropped_when_the_grant_disappears_at_dequeue_time() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let injector = Arc::new(RecordingText {
            log: log.clone(),
            full: true,
            fail: true,
            delay: Duration::from_millis(5),
        });
        let backend = Arc::new(OrderBackend { log: log.clone() });
        let (errors, _failures) = mpsc::unbounded_channel();
        let queue = queue_with_commands([
            Command::Text {
                text: "Привет".to_owned(),
            },
            Command::Key {
                code: 30,
                down: true,
            },
        ]);

        inject_commands(
            queue,
            backend,
            Some(injector),
            Arc::new(LatencyRecorder::new()),
            errors,
        )
        .await;

        assert_eq!(
            *log.lock().unwrap(),
            vec!["layout:Привет".to_owned(), "key:30".to_owned()],
            "a lost grant falls back to layout keycodes in order"
        );
    }

    #[tokio::test]
    async fn a_lost_wlroots_clipboard_falls_back_in_order_and_keeps_the_session() {
        use crate::text::TextController;
        use crate::text::clipboard::{ClipboardInjector, FakeClipboard};

        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let backend = Arc::new(OrderBackend { log: log.clone() });
        let status = StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        let injector: Arc<dyn TextInjector> = Arc::new(ClipboardInjector::new(
            controller,
            Box::new(FakeClipboard::failing_set(log.clone())),
            backend.clone(),
            Duration::ZERO,
        ));
        let (errors, _failures) = mpsc::unbounded_channel();
        let queue = queue_with_commands([
            Command::Text {
                text: "Привет".to_owned(),
            },
            Command::Key {
                code: 30,
                down: true,
            },
        ]);

        inject_commands(
            queue,
            backend,
            Some(injector),
            Arc::new(LatencyRecorder::new()),
            errors,
        )
        .await;

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:failed".to_owned(),
                "layout:Привет".to_owned(),
                "key:30".to_owned(),
            ],
            "the layout fallback stays in order and the Session is still alive"
        );
        assert!(!status.snapshot().text_full);
        let notice = status.snapshot().text_notice.unwrap_or_default();
        assert!(notice.contains("clipboard"), "{notice}");
    }

    #[tokio::test]
    async fn without_a_live_grant_text_stays_on_the_layout_path() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let injector = Arc::new(RecordingText {
            log: log.clone(),
            full: false,
            fail: false,
            delay: Duration::ZERO,
        });
        let backend = Arc::new(OrderBackend { log: log.clone() });
        let (errors, _failures) = mpsc::unbounded_channel();

        inject_commands(
            queue_with(Command::Text {
                text: "hi".to_owned(),
            }),
            backend,
            Some(injector),
            Arc::new(LatencyRecorder::new()),
            errors,
        )
        .await;

        assert_eq!(*log.lock().unwrap(), vec!["layout:hi".to_owned()]);
    }

    #[tokio::test]
    async fn a_refused_command_reports_an_error_frame_for_the_client() {
        let latency = Arc::new(LatencyRecorder::new());
        let (errors, mut failures) = mpsc::unbounded_channel();

        inject_commands(
            queue_with(Command::Key {
                code: 999,
                down: true,
            }),
            Arc::new(RefusingBackend),
            None,
            latency,
            errors,
        )
        .await;

        let failure = failures.recv().await.expect("a failure frame was queued");
        assert_eq!(failure.code, proto::error_code::INJECTION_FAILED);
        assert_eq!(failure.message, "refused");
    }

    #[test]
    fn a_first_admission_and_a_reconnect_are_different_events() {
        assert_eq!(
            admission_event(None, "Phone A"),
            crate::status::SessionEvent::Started {
                client_name: "Phone A".to_owned()
            }
        );
        assert_eq!(
            admission_event(Some(7), "Phone A"),
            crate::status::SessionEvent::Reconnected {
                client_name: "Phone A".to_owned()
            }
        );
    }

    struct PromptChild;

    impl WindowProcess for PromptChild {
        fn has_exited(&mut self) -> bool {
            false
        }
    }

    struct PromptLauncher {
        launches: AtomicUsize,
        focuses: Mutex<Vec<bool>>,
    }

    impl PromptLauncher {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                launches: AtomicUsize::new(0),
                focuses: Mutex::new(Vec::new()),
            })
        }

        fn launches(&self) -> usize {
            self.launches.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn focuses(&self) -> Vec<bool> {
            self.focuses.lock().expect("prompt launcher lock").clone()
        }
    }

    impl WindowLauncher for PromptLauncher {
        fn executable_path(&self) -> &Path {
            Path::new(r"C:\stub\Wandpad.HostWindow.exe")
        }

        fn spawn(
            &self,
            _page: Option<crate::ipc_protocol::WindowPage>,
            focus: bool,
        ) -> std::io::Result<Box<dyn WindowProcess>> {
            self.launches
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.focuses
                .lock()
                .expect("prompt launcher lock")
                .push(focus);
            Ok(Box::new(PromptChild))
        }
    }

    fn prompt_manager(launcher: Arc<PromptLauncher>, status: &StatusHandle) -> WindowManager {
        WindowManager::new(
            status.clone(),
            Control::new(),
            Some(launcher as Arc<dyn WindowLauncher>),
        )
    }

    #[test]
    fn a_takeover_prompt_raises_a_closed_window_without_focus_and_notifies() {
        let status = StatusHandle::new(17321);
        status.set_window_visible(false);
        let launcher = PromptLauncher::new();
        let window = prompt_manager(Arc::clone(&launcher), &status);
        let mut events = status.subscribe_events();

        raise_takeover_prompt(&status, Some(&window), "Phone B");

        assert_eq!(launcher.launches(), 1, "a closed window is started");
        assert_eq!(
            launcher.focuses(),
            vec![false],
            "the started window must not take focus"
        );
        assert_eq!(
            events.try_recv().expect("a notification event"),
            crate::status::SessionEvent::TakeoverRequested {
                client_name: "Phone B".to_owned()
            }
        );
    }

    #[test]
    fn a_takeover_prompt_keeps_a_visible_window_unfocused_and_skips_the_toast() {
        let status = StatusHandle::new(17321);
        status.set_window_visible(true);
        let launcher = PromptLauncher::new();
        let window = prompt_manager(Arc::clone(&launcher), &status);
        let mut commands = window.subscribe_commands();
        let lease = window.connect();
        let mut events = status.subscribe_events();

        raise_takeover_prompt(&status, Some(&window), "Phone B");

        assert_eq!(launcher.launches(), 0, "the open window is reused");
        assert_eq!(
            commands.try_recv().expect("a show command"),
            crate::ipc_protocol::ServerMessage::WindowShow {
                proto: crate::ipc_protocol::PROTO_VERSION,
                focus: false,
            }
        );
        assert!(
            events.try_recv().is_err(),
            "the visible dialog is already the prompt"
        );
        drop(lease);
    }
}
