//! The Host's one user-scoped local channel.
//!
//! The channel is a unix socket on Linux and a named pipe on Windows. It
//! carries newline-delimited JSON: every connection opens with a version
//! handshake, then a client sends commands and the Host answers each one. The
//! CLI uses it today; the future Host window will use the same transport for a
//! snapshot followed by deltas. Nothing here is HTTP or a web surface.
//!
//! Exclusivity is *not* decided here. The lock file in
//! [`crate::single_instance`] remains the single-instance authority; this
//! module only carries state and commands to whoever already connected.
//!
//! ## Wire shape
//!
//! Client to Host:
//!
//! ```json
//! {"proto":1,"kind":"hello"}
//! {"proto":1,"kind":"status"}
//! ```
//!
//! Host to client:
//!
//! ```json
//! {"proto":1,"kind":"hello_ok"}
//! {"proto":1,"kind":"reply","text":"running on port 17321; ..."}
//! {"proto":1,"kind":"error","code":"unknown_command","message":"unknown request: bogus"}
//! ```
//!
//! A protocol mismatch is refused with `protocol_mismatch`; an unknown command
//! gets a typed `unknown_command` error instead of silence. The connection is
//! not dropped for a bad command, so the same client can retry.

use std::io::{self, BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use interprocess::local_socket::{
    GenericNamespaced, ListenerNonblockingMode, ListenerOptions, Stream, prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::net::DisconnectHandle;
use crate::single_instance::Control;
use crate::status::StatusHandle;

/// The protocol version this Host and its clients speak.
///
/// Both halves ship together, so a mismatch is refused rather than migrated.
pub const PROTO_VERSION: u32 = 1;

/// How long a peer may take to send a line or read a reply.
const IPC_TIMEOUT: Duration = Duration::from_millis(250);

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

/// Commands understood by the running Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Ask the window to show itself.
    Show,
    /// One-line Host state.
    Status,
    /// Open the Pair page and show the window.
    Pair,
    /// End the active Session immediately.
    Disconnect,
}

impl Command {
    /// The legacy plain-text spelling used by [`crate::single_instance`].
    pub fn from_legacy(text: &str) -> Option<Self> {
        match text {
            "show" => Some(Self::Show),
            "status" => Some(Self::Status),
            "pair" => Some(Self::Pair),
            "disconnect" => Some(Self::Disconnect),
            _ => None,
        }
    }

    /// The JSON `kind` for this command.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Status => "status",
            Self::Pair => "pair",
            Self::Disconnect => "disconnect",
        }
    }
}

/// One message from a client.
///
/// `proto` is repeated on every message so a client cannot skip the handshake
/// and still look well-formed. New commands (and the window's snapshot and
/// delta messages in #26) are added as variants without changing the framing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello { proto: u32 },
    Show { proto: u32 },
    Status { proto: u32 },
    Pair { proto: u32 },
    Disconnect { proto: u32 },
}

impl ClientMessage {
    /// A handshake for the current protocol version.
    pub fn hello() -> Self {
        Self::Hello {
            proto: PROTO_VERSION,
        }
    }

    /// A command for the current protocol version.
    pub fn command(command: Command) -> Self {
        match command {
            Command::Show => Self::Show {
                proto: PROTO_VERSION,
            },
            Command::Status => Self::Status {
                proto: PROTO_VERSION,
            },
            Command::Pair => Self::Pair {
                proto: PROTO_VERSION,
            },
            Command::Disconnect => Self::Disconnect {
                proto: PROTO_VERSION,
            },
        }
    }

    /// The protocol version the message claims to speak.
    pub fn proto(&self) -> u32 {
        match self {
            Self::Hello { proto }
            | Self::Show { proto }
            | Self::Status { proto }
            | Self::Pair { proto }
            | Self::Disconnect { proto } => *proto,
        }
    }

    /// The command, if this is not the handshake.
    pub fn as_command(&self) -> Option<Command> {
        match self {
            Self::Hello { .. } => None,
            Self::Show { .. } => Some(Command::Show),
            Self::Status { .. } => Some(Command::Status),
            Self::Pair { .. } => Some(Command::Pair),
            Self::Disconnect { .. } => Some(Command::Disconnect),
        }
    }

    fn is_hello(&self) -> bool {
        matches!(self, Self::Hello { .. })
    }
}

/// A typed error the client can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The two halves speak different protocol versions.
    ProtocolMismatch,
    /// The connection did not open with `hello`.
    HandshakeRequired,
    /// A syntactically valid message named a command this Host does not know.
    UnknownCommand,
    /// The line was not a valid protocol message.
    BadRequest,
    /// The peer is not the OS user that owns the Host.
    Forbidden,
}

/// One message from the Host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerMessage {
    HelloOk {
        proto: u32,
    },
    Reply {
        proto: u32,
        text: String,
    },
    Error {
        proto: u32,
        code: ErrorCode,
        message: String,
    },
}

impl ServerMessage {
    fn hello_ok() -> Self {
        Self::HelloOk {
            proto: PROTO_VERSION,
        }
    }

    fn reply(text: impl Into<String>) -> Self {
        Self::Reply {
            proto: PROTO_VERSION,
            text: text.into(),
        }
    }

    fn error(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Error {
            proto: PROTO_VERSION,
            code,
            message: message.into(),
        }
    }

    /// The typed error code, if this is an error.
    pub fn error_code(&self) -> Option<ErrorCode> {
        match self {
            Self::Error { code, .. } => Some(*code),
            _ => None,
        }
    }
}

/// A malformed or refused client message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub code: ErrorCode,
    pub message: String,
}

impl ProtocolError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, message)
    }

    fn mismatch(proto: u32) -> Self {
        Self::new(
            ErrorCode::ProtocolMismatch,
            format!(
                "protocol version {proto} is not supported; this Host speaks version {PROTO_VERSION}"
            ),
        )
    }

    fn unknown_command(kind: &str) -> Self {
        Self::new(
            ErrorCode::UnknownCommand,
            format!("unknown request: {kind}"),
        )
    }

    fn handshake_required() -> Self {
        Self::new(
            ErrorCode::HandshakeRequired,
            "the connection must open with a hello handshake",
        )
    }
}

/// Parse one JSON line into a client message.
///
/// The envelope is inspected before the typed enum so a valid JSON line with an
/// unknown `kind` becomes [`ErrorCode::UnknownCommand`] rather than a generic
/// deserialize failure.
pub fn parse_client_message(line: &str) -> Result<ClientMessage, ProtocolError> {
    let value: serde_json::Value = serde_json::from_str(line)
        .map_err(|error| ProtocolError::bad_request(format!("invalid JSON: {error}")))?;
    let kind = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ProtocolError::bad_request("the message has no string \"kind\""))?
        .to_owned();

    match kind.as_str() {
        "hello" | "show" | "status" | "pair" | "disconnect" => serde_json::from_value(value)
            .map_err(|error| {
                ProtocolError::bad_request(format!("invalid {kind} message: {error}"))
            }),
        _ => Err(ProtocolError::unknown_command(&kind)),
    }
}

/// The core handles a connection may touch.
#[derive(Clone)]
pub struct HostHandles {
    status: StatusHandle,
    control: Arc<Control>,
    disconnects: DisconnectHandle,
}

impl HostHandles {
    /// Bundle the live core handles for the channel.
    pub fn new(status: StatusHandle, control: Arc<Control>, disconnects: DisconnectHandle) -> Self {
        Self {
            status,
            control,
            disconnects,
        }
    }
}

/// Run one command against the core.
pub fn dispatch(command: Command, handles: &HostHandles) -> ServerMessage {
    let text = match command {
        Command::Show => {
            handles.control.request_show();
            "ok".to_owned()
        }
        Command::Status => handles.status.summary(),
        Command::Pair => {
            handles.control.request_pair();
            "opening the Pair page".to_owned()
        }
        Command::Disconnect => {
            // An idle Host must not claim a Session was ended.
            if handles.status.is_active() {
                handles.disconnects.disconnect_all();
                "disconnected".to_owned()
            } else {
                "no active Session".to_owned()
            }
        }
    };
    ServerMessage::reply(text)
}

/// The listening side of the local channel.
///
/// The accept loop is nonblocking and every client runs on its own detached
/// thread, so a silent client cannot block status or shutdown.
pub struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Start serving the named local channel.
    pub fn start(name: &str, handles: HostHandles) -> io::Result<Self> {
        let socket_name = name.to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new()
            .name(socket_name)
            .nonblocking(ListenerNonblockingMode::Accept)
            .create_sync()?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("wandpad-ipc".to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok(stream) => {
                            let handles = handles.clone();
                            // A client is served on its own thread, so a silent
                            // one cannot stall other requests.
                            let _ = thread::Builder::new()
                                .name("wandpad-ipc-client".to_owned())
                                .spawn(move || serve_connection(stream, &handles));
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
    }
}

fn serve_connection(stream: Stream, handles: &HostHandles) {
    if let Err(error) = peer::ensure_same_user(&stream) {
        let mut stream = stream;
        let _ = stream.set_send_timeout(Some(IPC_TIMEOUT));
        let _ = write_message(
            &mut stream,
            &ServerMessage::error(ErrorCode::Forbidden, error.to_string()),
        );
        return;
    }

    let _ = set_timeouts(&stream);

    let mut stream = BufReader::new(stream);
    let mut hello_seen = false;

    loop {
        let mut line = String::new();
        match stream.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }

        let message = match parse_client_message(line.trim()) {
            Ok(message) => message,
            Err(error) => {
                if write_message(
                    stream.get_mut(),
                    &ServerMessage::error(error.code, error.message),
                )
                .is_err()
                {
                    return;
                }
                continue;
            }
        };

        if message.is_hello() {
            if hello_seen {
                let error = ProtocolError::bad_request("the hello handshake was already completed");
                if write_message(
                    stream.get_mut(),
                    &ServerMessage::error(error.code, error.message),
                )
                .is_err()
                {
                    return;
                }
                continue;
            }
            if message.proto() != PROTO_VERSION {
                let _ = write_message(
                    stream.get_mut(),
                    &ServerMessage::error(
                        ErrorCode::ProtocolMismatch,
                        ProtocolError::mismatch(message.proto()).message,
                    ),
                );
                return;
            }
            if write_message(stream.get_mut(), &ServerMessage::hello_ok()).is_err() {
                return;
            }
            hello_seen = true;
            // A window connection is long-lived; only the handshake is guarded
            // by the short timeout. CLI clients send their command immediately.
            let _ = stream.get_mut().set_recv_timeout(None);
            continue;
        }

        if !hello_seen {
            let error = ProtocolError::handshake_required();
            let _ = write_message(
                stream.get_mut(),
                &ServerMessage::error(error.code, error.message),
            );
            return;
        }
        if message.proto() != PROTO_VERSION {
            let _ = write_message(
                stream.get_mut(),
                &ServerMessage::error(
                    ErrorCode::ProtocolMismatch,
                    ProtocolError::mismatch(message.proto()).message,
                ),
            );
            return;
        }

        let Some(command) = message.as_command() else {
            continue;
        };
        let response = dispatch(command, handles);
        if write_message(stream.get_mut(), &response).is_err() {
            return;
        }
    }
}

fn write_message(stream: &mut Stream, message: &ServerMessage) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

/// Why a client could not complete a command.
#[derive(Debug)]
pub enum ClientError {
    /// The channel is not there or the transport failed.
    Io(io::Error),
    /// The Host answered with a typed refusal a user can read.
    Refused { code: ErrorCode, message: String },
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Refused { message, .. } => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Refused { .. } => None,
        }
    }
}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ProtocolError> for ClientError {
    fn from(error: ProtocolError) -> Self {
        Self::Refused {
            code: error.code,
            message: error.message,
        }
    }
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

    /// Send one command and return the Host's plain-text reply.
    pub fn command(&mut self, command: Command) -> Result<String, ClientError> {
        self.send(&ClientMessage::command(command))?;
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

    fn unique_name() -> String {
        format!(
            "wandpad-ipc-test-{}-{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::Relaxed)
        )
    }

    struct Started {
        server: Server,
        status: StatusHandle,
        control: Arc<Control>,
        signals: tokio::sync::broadcast::Receiver<()>,
        name: String,
    }

    fn start() -> Started {
        let name = unique_name();
        let status = StatusHandle::new(17321);
        status.set_listening(17321);
        let control = Control::new();
        let (disconnects, signals) = DisconnectHandle::new();
        let server = Server::start(
            &name,
            HostHandles::new(status.clone(), Arc::clone(&control), disconnects),
        )
        .expect("start the local channel");
        Started {
            server,
            status,
            control,
            signals,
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
        assert_eq!(reply, ServerMessage::reply(started.status.summary()));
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
            ServerMessage::reply(started.status.summary())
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
            ServerMessage::reply("no active Session")
        );

        started.status.session_started();
        send(&mut stream, r#"{"proto":1,"kind":"disconnect"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::reply("disconnected")
        );
        assert!(started.signals.try_recv().is_ok());

        send(&mut stream, r#"{"proto":1,"kind":"pair"}"#);
        assert_eq!(
            read_message(&mut stream),
            ServerMessage::reply("opening the Pair page")
        );
        assert!(started.control.take_pair_request());
        assert!(started.control.take_show_request());
        drop(started.server);
    }

    #[test]
    fn the_client_helper_performs_the_same_round_trip() {
        let started = start();
        started.status.session_started();

        let mut client = Client::connect(&started.name).expect("handshake");
        assert_eq!(
            client.command(Command::Status).expect("ask for the status"),
            started.status.summary()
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
