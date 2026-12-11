//! The Host's one user-scoped local channel.
//!
//! The channel is a unix socket on Linux and a named pipe on Windows. It
//! carries newline-delimited JSON: every connection opens with a version
//! handshake. A one-shot client (the CLI) sends one command and gets one reply;
//! a live client subscribes and then receives one snapshot plus typed deltas
//! until it disconnects. The wire types live in [`crate::ipc_protocol`]; this
//! module owns the transport, the per-connection threads and the peer check.
//! Nothing here is HTTP or a web surface.
//!
//! Exclusivity is *not* decided here. The lock file in
//! [`crate::single_instance`] remains the single-instance authority; this
//! module only carries state and commands to whoever already connected.
//!
//! ## Wire shape
//!
//! ```json
//! {"proto":1,"kind":"hello"}
//! {"proto":1,"kind":"subscribe"}
//! {"proto":1,"kind":"set","field":"port","value":18000}
//! {"proto":1,"kind":"status"}
//! ```
//!
//! A live connection gets:
//!
//! ```json
//! {"proto":1,"kind":"hello_ok"}
//! {"proto":1,"kind":"snapshot","revision":7,"state":{...}}
//! {"proto":1,"kind":"pairing_pending_changed","revision":8,"pending":{...}}
//! ```
//!
//! Deltas are section replacements or typed moments; they all carry the feed
//! `revision` so a client can drop anything older than its snapshot. See
//! `protocol/ipc/README.md` for the message index and fixtures.

use std::io::{self, BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use interprocess::TryClone;
use interprocess::local_socket::{
    GenericNamespaced, ListenerNonblockingMode, ListenerOptions, Stream, prelude::*,
};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, watch};

pub use crate::ipc_protocol::*;

pub use crate::live::HostHandles;
use crate::live::LiveFeed;
use crate::settings::ConfigField;
use crate::window::WindowLease;

/// How long a peer may take to send a line or read a reply.
const IPC_TIMEOUT: Duration = Duration::from_millis(250);

/// Bound the outbound command replies; a stuck client is disconnected rather
/// than allowed to grow memory.
const REPLY_CAPACITY: usize = 64;

/// Apply the short channel timeout where the platform supports it.
///
/// Windows named pipes reject I/O timeouts (`ErrorKind::Unsupported`). The
/// per-client thread still isolates a silent peer from the accept loop and
/// shutdown, so the timeout is an optimisation there, not a correctness
/// requirement.
fn set_timeouts(stream: &Stream) -> io::Result<()> {
    match stream.set_recv_timeout(Some(IPC_TIMEOUT)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {}
        Err(error) => return Err(error),
    }
    match stream.set_send_timeout(Some(IPC_TIMEOUT)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Run one legacy command against the core.
pub fn dispatch(command: Command, handles: &HostHandles) -> ServerMessage {
    let text = match command {
        Command::Show => {
            // The manager focuses a connected window or starts one; no window
            // process ever runs inside the core.
            handles.window().request_show(true);
            "ok".to_owned()
        }
        Command::Status => status_text(handles),
        Command::Pair => {
            handles.window().request_page(WindowPage::Pair);
            "opening the Pair page".to_owned()
        }
        Command::Disconnect => {
            // An idle Host must not claim a Session was ended.
            if handles.status().is_active() {
                handles.disconnects().disconnect_all();
                "disconnected".to_owned()
            } else {
                "no active Session".to_owned()
            }
        }
        Command::TextOpen => {
            // The portal dialog belongs to the core; the window only asks.
            handles.request_text_open();
            "ok".to_owned()
        }
        Command::Quit => {
            // The core waits on this flag, so the reply is queued
            // before the core begins shutting the listener down.
            handles.control().request_quit();
            "quitting".to_owned()
        }
    };
    ServerMessage::Reply {
        proto: PROTO_VERSION,
        text,
    }
}

/// The `wandpad status` line, including the address a QR would carry.
///
/// Status refreshes a discovered advertisement for the same reason an offer
/// does: a login autostart may have captured the loopback fallback before the
/// network was up. An explicit override is pinned and stays put.
fn status_text(handles: &HostHandles) -> String {
    handles.pairing().refresh_advertisement();
    let advertisement = handles.pairing().advertisement();
    format!(
        "{}; advertising {}:{}",
        handles.status().summary(),
        advertisement.host,
        advertisement.port
    )
}

/// Apply one field-level `set`, returning the accepted value or a typed error.
pub fn dispatch_set(field: &str, value: &Value, handles: &HostHandles) -> ServerMessage {
    let field = match parse_config_field(field, value.clone()) {
        Ok(field) => field,
        Err(error) => {
            return ServerMessage::Error {
                proto: PROTO_VERSION,
                code: error.code,
                message: error.message,
            };
        }
    };
    match handles.apply_set(field.clone()) {
        Ok(config) => ServerMessage::SetAck {
            proto: PROTO_VERSION,
            field: field.name().to_owned(),
            value: field.value_json(),
            config: crate::ipc_protocol::config_view(&config),
        },
        Err(error) => ServerMessage::Error {
            proto: PROTO_VERSION,
            code: ErrorCode::InvalidValue,
            message: error.message,
        },
    }
}

/// Run one pairing command against the core.
///
/// The core decides every pairing outcome. Approval uses exactly the
/// capabilities the chosen Input backend grants, so a mouse-only Host can
/// never hand a phone the keyboard. The returned [`crate::proto::PairResult`]
/// carries the one-time secret to the waiting network connection; the local
/// channel only ever sees the plain reply, never the secret.
pub fn dispatch_pairing(command: PairingCommand<'_>, handles: &HostHandles) -> ServerMessage {
    match command {
        PairingCommand::Start => {
            // A login autostart can start before the network is up. Resolve
            // the address again at the moment the user asks for a code, so the
            // QR never keeps the loopback fallback from the early startup. An
            // explicit override is pinned and stays untouched.
            handles.pairing().refresh_advertisement();
            handles.pairing().start_pairing(Instant::now());
            reply("pairing offer created")
        }
        PairingCommand::Cancel => {
            handles.pairing().cancel_pairing();
            reply("pairing offer cancelled")
        }
        PairingCommand::Approve(id) => {
            let capabilities = crate::pairing::from_input_capabilities(handles.capabilities());
            match handles.pairing().approve(id, capabilities, Instant::now()) {
                Ok(_stored) => reply("pairing approved"),
                Err(error) => pairing_error(error),
            }
        }
        PairingCommand::Deny(id, reason) => {
            let (reason_code, sentence) = deny_reason(reason);
            if handles.pairing().deny_coded(id, reason_code, &sentence) {
                reply("pairing denied")
            } else {
                ServerMessage::Error {
                    proto: PROTO_VERSION,
                    code: ErrorCode::PairingNotWaiting,
                    message: "the pairing request is no longer waiting".to_owned(),
                }
            }
        }
    }
}

fn reply(text: &str) -> ServerMessage {
    ServerMessage::Reply {
        proto: PROTO_VERSION,
        text: text.to_owned(),
    }
}

fn pairing_error(error: crate::pairing::PairingError) -> ServerMessage {
    use crate::pairing::PairingErrorCode;
    let code = match error.code() {
        PairingErrorCode::OfferExpired => ErrorCode::PairingOfferExpired,
        PairingErrorCode::NotWaiting => ErrorCode::PairingNotWaiting,
        PairingErrorCode::StoreFailed => ErrorCode::PairingStoreFailed,
        PairingErrorCode::Other => ErrorCode::PairingFailed,
    };
    ServerMessage::Error {
        proto: PROTO_VERSION,
        code,
        message: error.message().to_owned(),
    }
}

/// Interpret the window's deny reason: a known code becomes its sentence, any
/// other text is sent to the phone verbatim.
fn deny_reason(reason: Option<&str>) -> (&'static str, String) {
    let Some(reason) = reason.map(str::trim).filter(|text| !text.is_empty()) else {
        return (
            crate::pairing::reason::DENIED_BY_USER,
            "the Host denied the pairing request".to_owned(),
        );
    };
    match crate::pairing::known_reason(reason) {
        Some((code, sentence)) => (code, sentence.to_owned()),
        None => (crate::pairing::reason::DENIED, reason.to_owned()),
    }
}

/// Run one saved-Pairing command against the core.
///
/// Revoking removes the Pairing from the store and publishes the existing
/// revocation notice, so the live Session closes through its normal teardown.
pub fn dispatch_pairing_admin(
    command: PairingAdminCommand<'_>,
    handles: &HostHandles,
) -> ServerMessage {
    match command {
        PairingAdminCommand::Revoke(id) => match handles.pairing().revoke(id) {
            Ok(true) => reply("pairing revoked"),
            Ok(false) => ServerMessage::Error {
                proto: PROTO_VERSION,
                code: ErrorCode::PairingNotFound,
                message: "that Pairing is no longer saved".to_owned(),
            },
            Err(error) => pairing_error(error),
        },
    }
}

/// Run one takeover Allow/Deny command against the arbiter.
///
/// Allow evicts the current Session with a stated reason and admits the
/// requester; Deny leaves the current Session untouched and tells the
/// requester why. The core still enforces the one-request rule, the rate limit
/// and the 30-second decision deadline.
pub fn dispatch_takeover(command: TakeoverCommand<'_>, handles: &HostHandles) -> ServerMessage {
    match command {
        TakeoverCommand::Allow(id) => match handles.arbiter().allow(id) {
            Ok(crate::arbiter::TakeoverDecision::Allowed { .. }) => reply("takeover allowed"),
            Ok(crate::arbiter::TakeoverDecision::Denied { reason }) => ServerMessage::Error {
                proto: PROTO_VERSION,
                code: ErrorCode::TakeoverNotWaiting,
                message: reason,
            },
            Err(message) => ServerMessage::Error {
                proto: PROTO_VERSION,
                code: ErrorCode::TakeoverNotWaiting,
                message,
            },
        },
        TakeoverCommand::Deny(id, reason) => {
            let reason = reason
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("the Host denied the takeover request");
            if handles.arbiter().deny(id, reason) {
                reply("takeover denied")
            } else {
                ServerMessage::Error {
                    proto: PROTO_VERSION,
                    code: ErrorCode::TakeoverNotWaiting,
                    message: "the takeover request is no longer waiting".to_owned(),
                }
            }
        }
    }
}

/// The listening side of the local channel.
///
/// The accept loop is nonblocking and every client runs on its own detached
/// thread, so a silent client cannot block status or shutdown. One [`LiveFeed`]
/// per Host broadcasts deltas to every subscriber without copying per client.
pub struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    feed: Arc<LiveFeed>,
    handles: HostHandles,
}

impl Server {
    /// Start serving the named local channel.
    pub fn start(name: &str, handles: HostHandles) -> io::Result<Self> {
        let socket_name = name.to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new()
            .name(socket_name)
            .nonblocking(ListenerNonblockingMode::Accept)
            .create_sync()?;

        let feed = Arc::new(LiveFeed::start(handles.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_handles = handles.clone();
        let thread_feed = Arc::clone(&feed);
        let thread = thread::Builder::new()
            .name("wandpad-ipc".to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok(stream) => {
                            let handles = thread_handles.clone();
                            let feed = Arc::clone(&thread_feed);
                            // A client is served on its own thread, so a silent
                            // one cannot stall other requests.
                            let _ = thread::Builder::new()
                                .name("wandpad-ipc-client".to_owned())
                                .spawn(move || serve_connection(stream, &handles, &feed));
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?;

        Ok(Self {
            stop,
            thread: Some(thread),
            feed,
            handles,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // The accept loop is nonblocking and only ever sleeps for 20 ms, so
            // this join is bounded. Clients run on detached workers.
            let _ = thread.join();
        }
        self.feed.stop();
        self.handles.shutdown();
    }
}

fn serve_connection(stream: Stream, handles: &HostHandles, feed: &Arc<LiveFeed>) {
    if let Err(error) = peer::ensure_same_user(&stream) {
        let mut stream = stream;
        let _ = stream.set_send_timeout(Some(IPC_TIMEOUT));
        let _ = write_message(
            &mut stream,
            &ServerMessage::Error {
                proto: PROTO_VERSION,
                code: ErrorCode::Forbidden,
                message: error.to_string(),
            },
        );
        return;
    }

    let _ = set_timeouts(&stream);
    let writer_stream = match stream.try_clone() {
        Ok(stream) => stream,
        Err(_) => return,
    };

    let (replies, reply_rx) = mpsc::channel::<ServerMessage>(REPLY_CAPACITY);
    let (stop_writer, stop_rx) = watch::channel(false);
    // A one-shot CLI client never subscribes, so it must never be written a
    // delta: its first line has to be the reply to the command it sent.
    let live = Arc::new(AtomicBool::new(false));
    let writer_live = Arc::clone(&live);
    let deltas = feed.subscribe();
    let window_commands = handles.window().subscribe_commands();
    let writer_feed = Arc::clone(feed);
    let writer = thread::Builder::new()
        .name("wandpad-ipc-writer".to_owned())
        .spawn(move || {
            writer_loop(
                writer_stream,
                reply_rx,
                deltas,
                window_commands,
                writer_feed,
                writer_live,
                stop_rx,
            )
        });

    let mut stream = BufReader::new(stream);
    let mut hello_seen = false;
    let mut subscribed = false;
    let mut window_lease: Option<WindowLease> = None;

    loop {
        let mut line = String::new();
        match stream.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }

        let message = match parse_client_message(line.trim()) {
            Ok(message) => message,
            Err(error) => {
                if replies
                    .blocking_send(ServerMessage::Error {
                        proto: PROTO_VERSION,
                        code: error.code,
                        message: error.message,
                    })
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };

        if message.is_hello() {
            if hello_seen {
                let error = ProtocolError::bad_request("the hello handshake was already completed");
                if replies
                    .blocking_send(ServerMessage::Error {
                        proto: PROTO_VERSION,
                        code: error.code,
                        message: error.message,
                    })
                    .is_err()
                {
                    break;
                }
                continue;
            }
            if message.proto() != PROTO_VERSION {
                let error = ProtocolError::mismatch(message.proto());
                let _ = replies.blocking_send(ServerMessage::Error {
                    proto: PROTO_VERSION,
                    code: error.code,
                    message: error.message,
                });
                break;
            }
            if replies
                .blocking_send(ServerMessage::HelloOk {
                    proto: PROTO_VERSION,
                })
                .is_err()
            {
                break;
            }
            hello_seen = true;
            // A window connection is long-lived; only the handshake is guarded
            // by the short timeout. CLI clients send their command immediately.
            let _ = stream.get_mut().set_recv_timeout(None);
            continue;
        }

        if !hello_seen {
            let error = ProtocolError::handshake_required();
            let _ = replies.blocking_send(ServerMessage::Error {
                proto: PROTO_VERSION,
                code: error.code,
                message: error.message,
            });
            break;
        }
        if message.proto() != PROTO_VERSION {
            let error = ProtocolError::mismatch(message.proto());
            let _ = replies.blocking_send(ServerMessage::Error {
                proto: PROTO_VERSION,
                code: error.code,
                message: error.message,
            });
            break;
        }

        if message.is_subscribe() {
            if subscribed {
                let error = ProtocolError::bad_request("the connection is already subscribed");
                let _ = replies.blocking_send(ServerMessage::Error {
                    proto: PROTO_VERSION,
                    code: error.code,
                    message: error.message,
                });
                continue;
            }
            let (revision, state) = feed.snapshot();
            if replies
                .blocking_send(ServerMessage::Snapshot {
                    proto: PROTO_VERSION,
                    revision,
                    state: Box::new(state),
                })
                .is_err()
            {
                break;
            }
            live.store(true, Ordering::SeqCst);
            subscribed = true;
            // From here on this connection counts as a window; the lease
            // clears the visible flag if the process crashes or closes.
            if window_lease.is_none() {
                window_lease = Some(handles.window().connect());
            }
            continue;
        }

        if let Some(visible) = message.window_visible() {
            // A window may report between `connected` and `subscribe`; track
            // the connection either way so closing it clears the flag.
            if window_lease.is_none() {
                window_lease = Some(handles.window().connect());
            }
            handles.window().report_visible(visible);
            continue;
        }

        if let Some(set) = message.as_set() {
            let response = match set {
                Ok(field) => dispatch_set(field.name(), &field.value_json(), handles),
                Err(error) => ServerMessage::Error {
                    proto: PROTO_VERSION,
                    code: error.code,
                    message: error.message,
                },
            };
            if replies.blocking_send(response).is_err() {
                break;
            }
            continue;
        }

        if let Some(pairing) = message.as_pairing() {
            let response = dispatch_pairing(pairing, handles);
            if replies.blocking_send(response).is_err() {
                break;
            }
            continue;
        }

        if let Some(pairing) = message.as_pairing_admin() {
            let response = dispatch_pairing_admin(pairing, handles);
            if replies.blocking_send(response).is_err() {
                break;
            }
            continue;
        }

        if let Some(takeover) = message.as_takeover() {
            let response = dispatch_takeover(takeover, handles);
            if replies.blocking_send(response).is_err() {
                break;
            }
            continue;
        }

        let Some(command) = message.as_command() else {
            continue;
        };
        let response = dispatch(command, handles);
        if replies.blocking_send(response).is_err() {
            break;
        }
    }

    drop(window_lease);
    let _ = stop_writer.send(true);
    drop(replies);
    if let Ok(writer) = writer {
        let _ = writer.join();
    }
}

fn writer_loop(
    mut stream: Stream,
    mut replies: mpsc::Receiver<ServerMessage>,
    mut deltas: broadcast::Receiver<ServerMessage>,
    mut window_commands: broadcast::Receiver<ServerMessage>,
    feed: Arc<LiveFeed>,
    live: Arc<AtomicBool>,
    mut stop: watch::Receiver<bool>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return,
    };
    runtime.block_on(async move {
        // Until the first snapshot is written, every queued delta is stale.
        let mut floor = u64::MAX;
        loop {
            tokio::select! {
                message = replies.recv() => {
                    let Some(message) = message else { break };
                    if let ServerMessage::Snapshot { revision, .. } = &message {
                        floor = *revision;
                    }
                    if write_message(&mut stream, &message).is_err() {
                        break;
                    }
                }
                message = window_commands.recv() => {
                    // Window commands are addressed to live windows only.
                    // They wait behind the snapshot like every other message.
                    if !live.load(Ordering::SeqCst) || floor == u64::MAX {
                        continue;
                    }
                    match message {
                        Ok(message) => {
                            if write_message(&mut stream, &message).is_err() {
                                break;
                            }
                        }
                        // A lagging window does not need a replay of old focus
                        // requests; the next show command is fresh truth.
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {}
                    }
                }
                message = deltas.recv() => {
                    // Only a subscribed connection sees the feed, and nothing
                    // may overtake its snapshot. A non-revisioned message such
                    // as `config_error` must wait for the same barrier.
                    if !live.load(Ordering::SeqCst) || floor == u64::MAX {
                        continue;
                    }
                    match message {
                        Ok(message) => {
                            if let Some(revision) = message.revision()
                                && revision <= floor
                            {
                                continue;
                            }
                            if write_message(&mut stream, &message).is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            // The client is too slow. Replace the backlog with
                            // the current truth instead of growing memory.
                            let (revision, state) = feed.snapshot();
                            floor = revision;
                            let snapshot = ServerMessage::Snapshot {
                                proto: PROTO_VERSION,
                                revision,
                                state: Box::new(state),
                            };
                            if write_message(&mut stream, &snapshot).is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = stop.changed() => {
                    // Flush the last error/reply the reader queued before it
                    // closed; a refused handshake must reach the client.
                    while let Ok(message) = replies.try_recv() {
                        if write_message(&mut stream, &message).is_err() {
                            break;
                        }
                    }
                    break;
                }
            }
        }
    });
}

fn write_message(stream: &mut Stream, message: &ServerMessage) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

/// A connected, handshaken client.
pub struct Client {
    stream: BufReader<Stream>,
}

impl Client {
    /// Connect to the named channel and complete the version handshake.
    pub fn connect(name: &str) -> Result<Self, ClientError> {
        let socket_name = name.to_ns_name::<GenericNamespaced>()?;
        let stream = Stream::connect(socket_name)?;
        set_timeouts(&stream)?;

        let mut client = Self {
            stream: BufReader::new(stream),
        };
        client.send(&ClientMessage::hello())?;
        match client.read()? {
            ServerMessage::HelloOk { proto } if proto == PROTO_VERSION => Ok(client),
            ServerMessage::HelloOk { proto } => Err(ProtocolError::mismatch(proto).into()),
            ServerMessage::Error { code, message, .. } => {
                Err(ClientError::Refused { code, message })
            }
            other => Err(ClientError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected handshake reply: {other:?}"),
            ))),
        }
    }

    /// Connect for a long-lived subscription: no short read timeout after the
    /// handshake, so `next` waits for real deltas.
    pub fn connect_live(name: &str) -> Result<Self, ClientError> {
        let client = Self::connect(name)?;
        // Windows named pipes reject I/O timeouts; the live stream simply
        // blocks until a delta arrives there.
        match client.stream.get_ref().set_recv_timeout(None) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {}
            Err(error) => return Err(ClientError::Io(error)),
        }
        Ok(client)
    }

    /// Ask for the snapshot and start the delta stream.
    pub fn subscribe(&mut self) -> Result<HostSnapshot, ClientError> {
        self.send(&ClientMessage::subscribe())?;
        loop {
            match self.read()? {
                ServerMessage::Snapshot { state, .. } => return Ok(*state),
                ServerMessage::Error { code, message, .. } => {
                    return Err(ClientError::Refused { code, message });
                }
                _ => continue,
            }
        }
    }

    /// Send one field-level `set` and read its echo or typed error.
    pub fn set(&mut self, field: ConfigField) -> Result<ServerMessage, ClientError> {
        self.send(&ClientMessage::set(field))?;
        self.read()
    }

    /// Send a `set` with an untyped field/value pair; used to test refusals and
    /// by a bridge that has not mapped the field yet.
    pub fn set_raw(&mut self, field: &str, value: Value) -> Result<ServerMessage, ClientError> {
        self.send(&ClientMessage::Set {
            proto: PROTO_VERSION,
            field: field.to_owned(),
            value,
        })?;
        self.read()
    }

    /// Send one command and return the Host's plain-text reply.
    pub fn command(&mut self, command: Command) -> Result<String, ClientError> {
        self.send(&ClientMessage::command(command))?;
        self.reply()
    }

    /// Create a pairing offer and return its plain reply.
    pub fn pairing_start(&mut self) -> Result<String, ClientError> {
        self.send(&ClientMessage::pairing_start())?;
        self.reply()
    }

    /// Cancel the live pairing offer and return its plain reply.
    pub fn pairing_cancel(&mut self) -> Result<String, ClientError> {
        self.send(&ClientMessage::pairing_cancel())?;
        self.reply()
    }

    /// Approve one pending pairing request.
    pub fn pairing_approve(&mut self, id: &str) -> Result<String, ClientError> {
        self.send(&ClientMessage::pairing_approve(id))?;
        self.reply()
    }

    /// Deny one pending pairing request with a stable reason code.
    pub fn pairing_deny(&mut self, id: &str, reason: Option<&str>) -> Result<String, ClientError> {
        self.send(&ClientMessage::pairing_deny(id, reason.map(str::to_owned)))?;
        self.reply()
    }

    /// Remove one saved Pairing and close its live Session.
    pub fn pairing_revoke(&mut self, id: &str) -> Result<String, ClientError> {
        self.send(&ClientMessage::pairing_revoke(id))?;
        self.reply()
    }

    /// Allow one pending takeover request.
    pub fn takeover_allow(&mut self, id: &str) -> Result<String, ClientError> {
        self.send(&ClientMessage::takeover_allow(id))?;
        self.reply()
    }

    /// Deny one pending takeover request with an English reason.
    pub fn takeover_deny(&mut self, id: &str, reason: Option<&str>) -> Result<String, ClientError> {
        self.send(&ClientMessage::takeover_deny(id, reason.map(str::to_owned)))?;
        self.reply()
    }

    fn reply(&mut self) -> Result<String, ClientError> {
        match self.read()? {
            ServerMessage::Reply { text, .. } => Ok(text),
            ServerMessage::Error { code, message, .. } => {
                Err(ClientError::Refused { code, message })
            }
            other => Err(ClientError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected command reply: {other:?}"),
            ))),
        }
    }

    /// Report whether the window is shown and not minimized.
    pub fn report_visible(&mut self, visible: bool) -> Result<(), ClientError> {
        self.send(&ClientMessage::WindowVisible {
            proto: PROTO_VERSION,
            visible,
        })?;
        Ok(())
    }

    /// Read the next message; used by one-shot tests and the window bridge.
    pub fn next_message(&mut self) -> Result<ServerMessage, ClientError> {
        self.read()
    }

    /// Change the socket read timeout; `None` blocks until data arrives.
    ///
    /// Windows named pipes report `Unsupported`; that is not an error there.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self.stream.get_ref().set_recv_timeout(timeout) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Unsupported => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, message: &ClientMessage) -> io::Result<()> {
        let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
        line.push(b'\n');
        self.stream.get_mut().write_all(&line)?;
        self.stream.get_mut().flush()
    }

    fn read(&mut self) -> Result<ServerMessage, ClientError> {
        let mut line = String::new();
        self.stream.read_line(&mut line)?;
        if line.is_empty() {
            return Err(ClientError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the Host closed the channel",
            )));
        }
        serde_json::from_str(line.trim()).map_err(|error| {
            ClientError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid Host reply: {error}"),
            ))
        })
    }
}

/// Connect to `name`, complete the handshake, and run one command.
pub fn request(name: &str, command: Command) -> Result<String, ClientError> {
    Client::connect(name)?.command(command)
}

/// Peer-identity checks for the local channel.
///
/// The channel name is already scoped to the OS user, but that is a name, not
/// a proof. Every accepted connection is checked against the user that owns the
/// Host before any command is read.
mod peer {
    use std::io;

    use interprocess::local_socket::{Stream, prelude::*};

    /// Refuse a connection that is not from this process's OS user.
    pub fn ensure_same_user(stream: &Stream) -> io::Result<()> {
        let same = same_user(stream)?;
        if same {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "this connection is not from the OS user that owns the Host",
            ))
        }
    }

    #[cfg(unix)]
    fn same_user(stream: &Stream) -> io::Result<bool> {
        // `interprocess` reads `SO_PEERCRED` (or the platform equivalent) for
        // the accepted socket on Unix.
        let peer = stream.peer_creds()?;
        let peer = peer.euid().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the peer user id is not available",
            )
        })?;
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let owner = unsafe { libc::geteuid() };
        Ok(same_uid(peer, owner))
    }

    /// Compare two Unix user ids.
    ///
    /// Kept separate so the refusal rule is unit-tested on a CI runner where a
    /// second OS user cannot be created or switched to.
    #[cfg(unix)]
    pub(super) fn same_uid(peer: libc::uid_t, owner: libc::uid_t) -> bool {
        peer == owner
    }

    #[cfg(windows)]
    fn same_user(stream: &Stream) -> io::Result<bool> {
        // `interprocess` asks the pipe for the client process id with
        // `GetNamedPipeClientProcessId`; the user SID comes from that process's
        // token, never from the pipe name.
        let peer = stream.peer_creds()?;
        let pid = peer.pid().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the peer process id is not available",
            )
        })?;
        let peer_sid = process_user_sid(pid)?;
        let owner_sid = process_user_sid(std::process::id())?;
        Ok(same_sid(&peer_sid, &owner_sid))
    }

    /// Compare two binary SID values.
    ///
    /// Kept separate so the refusal rule is unit-tested on a CI runner where a
    /// second OS account cannot be used. A SID is self-describing and has no
    /// padding, so byte equality is the same decision as `EqualSid`.
    #[cfg(windows)]
    pub(super) fn same_sid(peer: &[u8], owner: &[u8]) -> bool {
        peer == owner
    }

    #[cfg(not(any(unix, windows)))]
    fn same_user(_stream: &Stream) -> io::Result<bool> {
        Ok(true)
    }

    #[cfg(windows)]
    fn process_user_sid(pid: u32) -> io::Result<Vec<u8>> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        let (process, owned) = if pid == std::process::id() {
            // SAFETY: the pseudo handle is valid for the calling process and
            // must not be closed.
            (unsafe { GetCurrentProcess() }, false)
        } else {
            // SAFETY: no pointer arguments; the returned handle is closed below.
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            (process, true)
        };

        let result = token_user_sid(process);
        if owned {
            // SAFETY: the handle was returned by `OpenProcess` and is not used
            // after this point.
            unsafe {
                CloseHandle(process);
            }
        }
        result
    }

    #[cfg(windows)]
    fn token_user_sid(process: windows_sys::Win32::Foundation::HANDLE) -> io::Result<Vec<u8>> {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::TOKEN_QUERY;
        use windows_sys::Win32::System::Threading::OpenProcessToken;

        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `process` is a valid process handle and `token` is writable.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = sid_from_token(token);
        // SAFETY: the token handle was returned by `OpenProcessToken`.
        unsafe {
            CloseHandle(token);
        }
        result
    }

    #[cfg(windows)]
    fn sid_from_token(token: windows_sys::Win32::Foundation::HANDLE) -> io::Result<Vec<u8>> {
        use windows_sys::Win32::Security::{
            GetLengthSid, GetTokenInformation, TOKEN_USER, TokenUser,
        };

        let mut length = 0u32;
        // SAFETY: a null buffer asks for the required length; the call is
        // expected to fail with ERROR_INSUFFICIENT_BUFFER.
        unsafe {
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut length);
        }
        if length == 0 {
            return Err(io::Error::last_os_error());
        }

        // `TOKEN_USER` contains pointers, so the buffer must be pointer-aligned
        // even though the API reports its size in bytes.
        let words = (length as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buffer = vec![0usize; words];
        // SAFETY: the buffer is at least `length` bytes, pointer-aligned, and
        // writable.
        if unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: the call above filled `buffer` with a `TOKEN_USER` followed by
        // its SID.
        let user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
        let sid = user.User.Sid;
        if sid.is_null() {
            return Err(io::Error::other("the process token has no user SID"));
        }
        // SAFETY: `sid` points into the valid token buffer.
        let sid_length = unsafe { GetLengthSid(sid) } as usize;
        if sid_length == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut bytes = vec![0u8; sid_length];
        // SAFETY: both buffers are valid for `sid_length` bytes and do not
        // overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(sid.cast::<u8>(), bytes.as_mut_ptr(), sid_length);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::*;

    static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(
                std::time::Instant::now() < deadline,
                "the condition was not met before the deadline"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn unique_name() -> String {
        format!(
            "wandpad-ipc-test-{}-{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::Relaxed)
        )
    }

    struct Started {
        server: Server,
        status: crate::status::StatusHandle,
        control: Arc<crate::single_instance::Control>,
        signals: tokio::sync::broadcast::Receiver<()>,
        text: crate::text::TextController,
        name: String,
    }

    fn start() -> Started {
        let name = unique_name();
        let status = crate::status::StatusHandle::new(17321);
        status.set_listening(17321);
        let control = crate::single_instance::Control::new();
        let (disconnects, signals) = crate::net::DisconnectHandle::new();
        let advertisement = crate::pairing::HostAdvertisement {
            host: "127.0.0.1".to_owned(),
            port: 17321,
            fingerprint: String::new(),
            name: "wandpad".to_owned(),
        };
        let text = crate::text::TextController::native(status.clone());
        let pairing = crate::pairing::PairingManager::in_memory(advertisement);
        pairing.pin_advertisement();
        let server = Server::start(
            &name,
            HostHandles::with_core(
                status.clone(),
                Arc::clone(&control),
                disconnects,
                Arc::new(pairing),
                Arc::new(crate::arbiter::Arbiter::new()),
                crate::settings::ConfigHandle::memory(crate::config::Config::default()),
                crate::autostart::AutostartHandle::noop(),
                Some(text.clone()),
                crate::input::Capabilities::ALL,
            ),
        )
        .expect("start the local channel");
        Started {
            server,
            status,
            control,
            signals,
            text,
            name,
        }
    }

    fn connect(name: &str) -> BufReader<Stream> {
        let socket_name = name
            .to_ns_name::<GenericNamespaced>()
            .expect("the test name is valid");
        let stream = Stream::connect(socket_name).expect("connect to the test Host");
        // Windows named pipes do not support I/O timeouts; the test reads are
        // bounded by the protocol, so leave them blocking there.
        let _ = stream.set_send_timeout(Some(Duration::from_secs(1)));
        let _ = stream.set_recv_timeout(Some(Duration::from_secs(1)));
        BufReader::new(stream)
    }

    fn send(stream: &mut BufReader<Stream>, line: &str) {
        stream
            .get_mut()
            .write_all(format!("{line}\n").as_bytes())
            .expect("write one line");
        stream.get_mut().flush().expect("flush");
    }

    fn read_line(stream: &mut BufReader<Stream>) -> String {
        let mut line = String::new();
        stream.read_line(&mut line).expect("read one line");
        assert!(!line.is_empty(), "the Host closed the connection");
        line
    }

    fn read_message(stream: &mut BufReader<Stream>) -> ServerMessage {
        serde_json::from_str(read_line(stream).trim()).expect("the Host sends valid JSON")
    }

    fn handshake(stream: &mut BufReader<Stream>) {
        send(stream, r#"{"proto":1,"kind":"hello"}"#);
        assert_eq!(
            read_message(stream),
            ServerMessage::HelloOk {
                proto: PROTO_VERSION
            }
        );
    }

    #[test]
    fn a_valid_client_round_trips_a_command_as_json_lines() {
        let started = start();
        started.status.session_started();
        let mut stream = connect(&started.name);

        handshake(&mut stream);
        send(&mut stream, r#"{"proto":1,"kind":"status"}"#);

        let raw = read_line(&mut stream);
        assert!(raw.ends_with('\n'), "every reply is one complete line");
        let reply: ServerMessage = serde_json::from_str(raw.trim()).expect("valid JSON reply");
        assert_eq!(
            reply,
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: format!("{}; advertising 127.0.0.1:17321", started.status.summary())
            }
        );
        drop(started.server);
    }

    #[test]
    fn a_one_shot_client_is_never_written_a_delta_before_its_reply() {
        let started = start();
        let mut stream = connect(&started.name);
        handshake(&mut stream);

        // Publish a real change while the connection is open but not
        // subscribed. The feed's revision proves it was broadcast before the
        // command below is sent.
        let before = started.server.feed.snapshot().0;
        started.status.session_started();
        wait_until(|| started.server.feed.snapshot().0 > before);
        thread::sleep(Duration::from_millis(50));

        send(&mut stream, r#"{"proto":1,"kind":"status"}"#);
        let first = read_message(&mut stream);
        assert!(
            matches!(first, ServerMessage::Reply { .. }),
            "a one-shot client must get its reply first, not a delta: {first:?}"
        );
        drop(started.server);
    }

    #[test]
    fn a_live_subscription_receives_a_snapshot_and_a_delta() {
        let started = start();
        let mut stream = connect(&started.name);
        handshake(&mut stream);
        send(&mut stream, r#"{"proto":1,"kind":"subscribe"}"#);
        let first = read_message(&mut stream);
        let ServerMessage::Snapshot { state, .. } = first else {
            panic!("the first live message must be a snapshot, got {first:?}");
        };
        assert!(state.listener.listening);
        assert_eq!(state.listener.port, 17321);

        started
            .status
            .session_started_with(crate::status::SessionEvent::Started {
                client_name: "Phone A".to_owned(),
            });
        let delta = read_message(&mut stream);
        assert!(
            matches!(delta, ServerMessage::SessionEvent { .. })
                || matches!(delta, ServerMessage::SessionChanged { .. }),
            "a session start must arrive as a delta, got {delta:?}"
        );
        drop(started.server);
    }

    #[test]
    fn a_protocol_mismatch_is_refused_with_a_displayable_error() {
        let started = start();
        let mut stream = connect(&started.name);

        send(&mut stream, r#"{"proto":999,"kind":"hello"}"#);

        let reply = read_message(&mut stream);
        let ServerMessage::Error { code, message, .. } = reply else {
            panic!("a mismatched handshake must be refused, got {reply:?}");
        };
        assert_eq!(code, ErrorCode::ProtocolMismatch);
        assert!(message.contains("999"), "{message}");
        assert!(message.contains(&PROTO_VERSION.to_string()), "{message}");
        drop(started.server);
    }

    #[test]
    fn an_unknown_command_gets_a_typed_error_and_keeps_the_connection() {
        let started = start();
        started.status.session_started();
        let mut stream = connect(&started.name);

        handshake(&mut stream);
        send(&mut stream, r#"{"proto":1,"kind":"bogus"}"#);

        let reply = read_message(&mut stream);
        let ServerMessage::Error { code, message, .. } = reply else {
            panic!("an unknown command must get a typed error, got {reply:?}");
        };
        assert_eq!(code, ErrorCode::UnknownCommand);
        assert_eq!(message, "unknown request: bogus");

        // The connection survives the bad command: the next command still works.
        send(&mut stream, r#"{"proto":1,"kind":"status"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: format!("{}; advertising 127.0.0.1:17321", started.status.summary())
            }
        );
        drop(started.server);
    }

    #[test]
    fn a_command_before_the_handshake_is_refused() {
        let started = start();
        let mut stream = connect(&started.name);

        send(&mut stream, r#"{"proto":1,"kind":"status"}"#);

        let reply = read_message(&mut stream);
        assert_eq!(reply.error_code(), Some(ErrorCode::HandshakeRequired));
        drop(started.server);
    }

    #[test]
    fn malformed_json_gets_a_typed_bad_request() {
        let started = start();
        let mut stream = connect(&started.name);

        send(&mut stream, "not json");

        let reply = read_message(&mut stream);
        assert_eq!(reply.error_code(), Some(ErrorCode::BadRequest));
        drop(started.server);
    }

    #[test]
    fn a_same_user_connection_is_accepted() {
        let started = start();
        let mut stream = connect(&started.name);

        // Reaching `hello_ok` means the peer check accepted this test process.
        handshake(&mut stream);
        drop(started.server);
    }

    #[test]
    fn disconnect_and_pair_keep_their_exact_cli_wording() {
        let mut started = start();
        let mut stream = connect(&started.name);
        handshake(&mut stream);

        send(&mut stream, r#"{"proto":1,"kind":"disconnect"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: "no active Session".to_owned()
            }
        );

        started.status.session_started();
        send(&mut stream, r#"{"proto":1,"kind":"disconnect"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: "disconnected".to_owned()
            }
        );
        assert!(started.signals.try_recv().is_ok());

        send(&mut stream, r#"{"proto":1,"kind":"pair"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: "opening the Pair page".to_owned()
            }
        );
        assert!(started.control.take_pair_request());
        assert!(started.control.take_show_request());
        drop(started.server);
    }

    #[test]
    fn a_quit_command_asks_the_core_to_stop() {
        let started = start();
        let mut client = Client::connect(&started.name).expect("handshake");
        assert_eq!(
            client.command(Command::Quit).expect("quit the Host"),
            "quitting"
        );
        assert!(
            started.control.take_quit_request(),
            "quit stops the headless core"
        );
        drop(started.server);
    }

    #[test]
    fn a_text_open_asks_the_full_text_controller_to_restore() {
        let started = start();
        let mut client = Client::connect(&started.name).expect("handshake");
        assert_eq!(
            client
                .command(Command::TextOpen)
                .expect("ask for full-text access"),
            "ok"
        );
        wait_until(|| started.text.open_count() == 1);
        drop(started.server);
    }

    #[test]
    fn a_set_echoes_the_accepted_value() {
        let started = start();
        let mut client = Client::connect(&started.name).expect("handshake");
        let response = client
            .set(ConfigField::Sensitivity(1.5))
            .expect("set sensitivity");
        let ServerMessage::SetAck { field, value, .. } = response else {
            panic!("a set must be acknowledged, got {response:?}");
        };
        assert_eq!(field, "sensitivity");
        assert_eq!(value, serde_json::json!(1.5));
        drop(started.server);
    }

    #[test]
    fn an_unknown_set_field_is_a_typed_error() {
        let started = start();
        let mut client = Client::connect(&started.name).expect("handshake");
        let response = client
            .set(ConfigField::Sensitivity(1.0))
            .expect("set sensitivity");
        assert!(matches!(response, ServerMessage::SetAck { .. }));

        let mut stream = connect(&started.name);
        handshake(&mut stream);
        send(
            &mut stream,
            r#"{"proto":1,"kind":"set","field":"bogus","value":1}"#,
        );
        let reply = read_message(&mut stream);
        assert_eq!(reply.error_code(), Some(ErrorCode::UnknownField));
        drop(started.server);
    }

    #[test]
    fn the_client_helper_performs_the_same_round_trip() {
        let started = start();
        started.status.session_started();

        let mut client = Client::connect(&started.name).expect("handshake");
        assert_eq!(
            client.command(Command::Status).expect("ask for the status"),
            format!("{}; advertising 127.0.0.1:17321", started.status.summary())
        );
        drop(started.server);
    }

    #[test]
    fn a_request_without_a_running_host_fails() {
        let name = unique_name();
        assert!(matches!(
            request(&name, Command::Status),
            Err(ClientError::Io(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_unix_user_check_refuses_a_different_uid() {
        let owner = unsafe { libc::geteuid() };
        assert!(peer::same_uid(owner, owner));
        assert!(!peer::same_uid(owner.wrapping_add(1), owner));
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_user_check_refuses_a_different_sid() {
        let owner = [1u8, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0];
        assert!(peer::same_sid(&owner, &owner));
        let mut other = owner;
        other[1] = 3;
        assert!(!peer::same_sid(&other, &owner));
    }
}
