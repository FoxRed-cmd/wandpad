//! The line transport under the local-channel JSON protocol.
//!
//! [`Transport`] is the seam every bridge test scripts: one line in, one line
//! out, with an explicit timeout outcome so a live feed can be polled without
//! blocking the window's main loop forever. The production implementation,
//! [`SocketTransport`], speaks the same `interprocess::local_socket`
//! `GenericNamespaced` channel as the Host core: a unix socket named
//! `wandpad-host-v1-<euid>` (or `WANDPAD_INSTANCE_NAME` when a test overrides
//! it).

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::sync::mpsc;
use std::time::Duration;

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};

/// The channel prefix shared with the Host core.
pub const CHANNEL_PREFIX: &str = "wandpad-host-v1";

/// Test-only override of the channel name, as the core reads it.
pub const INSTANCE_NAME_VARIABLE: &str = "WANDPAD_INSTANCE_NAME";

/// How long one read may wait for the next line before reporting [`ReadOutcome::Timeout`].
pub const READ_POLL: Duration = Duration::from_millis(50);

/// How long opening the channel may take before reporting the Host missing.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// One read attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    /// A complete line, without its terminator.
    Line(String),
    /// Nothing arrived before the poll interval ended; the feed is still open.
    Timeout,
    /// The peer closed the channel.
    Closed,
}

/// Why a line could not be exchanged.
#[derive(Debug)]
pub enum TransportError {
    /// The channel could not be opened.
    Connect(io::Error),
    /// The channel failed after it was opened.
    Io(io::Error),
}

impl TransportError {
    pub fn kind(&self) -> io::ErrorKind {
        match self {
            Self::Connect(error) | Self::Io(error) => error.kind(),
        }
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect(error) => write!(formatter, "could not open the Host channel: {error}"),
            Self::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for TransportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connect(error) | Self::Io(error) => Some(error),
        }
    }
}

/// One newline-delimited JSON connection to the Host core.
pub trait Transport: Send {
    /// Open the channel. A failure here means the Host is not running.
    fn connect(&mut self) -> Result<(), TransportError>;

    /// Read one line, or report that nothing is ready / the peer closed.
    fn read_line(&mut self) -> Result<ReadOutcome, TransportError>;

    /// Write one complete line, including its terminating newline.
    fn write_line(&mut self, line: &str) -> Result<(), TransportError>;

    /// Close the channel; further reads report [`ReadOutcome::Closed`].
    fn close(&mut self);
}

/// The channel name for the current OS user.
///
/// Unix uses the effective uid, exactly like the core: the Windows window's
/// `USERNAME` rule would not find a Linux core.
pub fn channel_name() -> String {
    let override_name = std::env::var_os(INSTANCE_NAME_VARIABLE)
        .filter(|name| !name.is_empty())
        .map(|name| name.to_string_lossy().into_owned());
    build_channel_name(override_name.as_deref(), &user_identity())
}

/// The default name for one OS-user identity.
///
/// Kept separate from the environment so the shared `protocol/ipc/channel.json`
/// fixture can assert the same rule the Host core implements.
pub fn channel_name_with_identity(user: &str) -> String {
    format!("{CHANNEL_PREFIX}-{user}")
}

/// The pure naming rule, so it can be tested without touching the environment.
pub fn build_channel_name(override_name: Option<&str>, user: &str) -> String {
    match override_name.filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => channel_name_with_identity(user),
    }
}

#[cfg(unix)]
fn user_identity() -> String {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }.to_string()
}

#[cfg(windows)]
fn user_identity() -> String {
    let name = std::env::var("USERNAME").unwrap_or_else(|_| "unknown".to_owned());
    let user: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if user.is_empty() {
        "unknown".to_owned()
    } else {
        user
    }
}

/// The production transport: a user-scoped local socket carrying JSON lines.
pub struct SocketTransport {
    name: String,
    connect_timeout: Duration,
    read_timeout: Duration,
    reader: Option<BufReader<Stream>>,
    pending: Vec<u8>,
    closed: bool,
}

impl SocketTransport {
    /// The channel of the current OS user's Host.
    pub fn for_current_user() -> Self {
        Self::new(channel_name())
    }

    /// A transport for an explicit channel name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            connect_timeout: CONNECT_TIMEOUT,
            read_timeout: READ_POLL,
            reader: None,
            pending: Vec::new(),
            closed: false,
        }
    }

    /// Override the connect budget.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Override the per-read poll interval.
    pub fn with_read_timeout(mut self, timeout: Duration) -> Self {
        self.read_timeout = timeout;
        self
    }

    /// The channel this transport speaks to.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Transport for SocketTransport {
    fn connect(&mut self) -> Result<(), TransportError> {
        if self.reader.is_some() {
            return Ok(());
        }
        let name = self.name.clone();
        let (sender, receiver) = mpsc::channel();
        // `Stream::connect` has no timeout of its own. A helper thread keeps a
        // stuck connect from freezing the window; a late connection is dropped
        // with the thread's result.
        std::thread::Builder::new()
            .name("wandpad-window-connect".to_owned())
            .spawn(move || {
                let result = name
                    .as_str()
                    .to_ns_name::<GenericNamespaced>()
                    .and_then(Stream::connect);
                let _ = sender.send(result);
            })
            .map_err(TransportError::Connect)?;

        let stream = match receiver.recv_timeout(self.connect_timeout) {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => return Err(TransportError::Connect(error)),
            Err(_) => {
                return Err(TransportError::Connect(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out opening the Host channel",
                )));
            }
        };

        match stream.set_recv_timeout(Some(self.read_timeout)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {}
            Err(error) => return Err(TransportError::Connect(error)),
        }
        self.reader = Some(BufReader::new(stream));
        self.pending.clear();
        self.closed = false;
        Ok(())
    }

    fn read_line(&mut self) -> Result<ReadOutcome, TransportError> {
        if self.closed {
            return Ok(ReadOutcome::Closed);
        }
        let Some(reader) = self.reader.as_mut() else {
            return Ok(ReadOutcome::Closed);
        };
        // A read may return some bytes and then the poll timeout before the
        // newline arrives. Keep the partial line, or the next read would start
        // in the middle of a JSON object.
        let mut pending = std::mem::take(&mut self.pending);
        let result = reader.read_until(b'\n', &mut pending);
        self.pending = pending;

        match result {
            Ok(0) => {
                if self.pending.is_empty() {
                    self.closed = true;
                    Ok(ReadOutcome::Closed)
                } else {
                    let tail = std::mem::take(&mut self.pending);
                    Ok(ReadOutcome::Line(trim_line(tail)?))
                }
            }
            Ok(_) => {
                let Some(index) = self.pending.iter().position(|byte| *byte == b'\n') else {
                    // `read_until` returned without a newline only at end of
                    // stream; the next call reports the partial line.
                    return Ok(ReadOutcome::Timeout);
                };
                let rest = self.pending.split_off(index + 1);
                let mut line = std::mem::replace(&mut self.pending, rest);
                line.truncate(index);
                Ok(ReadOutcome::Line(trim_line(line)?))
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(ReadOutcome::Timeout)
            }
            Err(error) => Err(TransportError::Io(error)),
        }
    }

    fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        let Some(reader) = self.reader.as_mut() else {
            return Err(TransportError::Io(io::Error::new(
                io::ErrorKind::NotConnected,
                "the Host channel is not open",
            )));
        };
        let stream = reader.get_mut();
        let mut bytes = line.as_bytes().to_vec();
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        stream
            .write_all(&bytes)
            .and_then(|()| stream.flush())
            .map_err(TransportError::Io)
    }

    fn close(&mut self) {
        self.closed = true;
        self.pending.clear();
        self.reader = None;
    }
}

fn trim_line(mut bytes: Vec<u8>) -> Result<String, TransportError> {
    while matches!(bytes.last(), Some(b'\r' | b'\n')) {
        bytes.pop();
    }
    String::from_utf8(bytes)
        .map_err(|error| TransportError::Io(io::Error::new(io::ErrorKind::InvalidData, error)))
}

impl Drop for SocketTransport {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_name_is_scoped_to_the_unix_effective_uid() {
        let name = build_channel_name(None, "1000");
        assert_eq!(name, "wandpad-host-v1-1000");
    }

    #[test]
    fn the_test_override_replaces_the_whole_name() {
        assert_eq!(
            build_channel_name(Some("wandpad-test-1"), "1000"),
            "wandpad-test-1"
        );
        assert_eq!(build_channel_name(Some(""), "1000"), "wandpad-host-v1-1000");
    }

    #[test]
    fn the_current_name_prefers_the_environment_override() {
        // The test process owns this variable for its lifetime; no other test
        // reads it.
        // SAFETY: this is a single-threaded test-local mutation.
        unsafe { std::env::set_var(INSTANCE_NAME_VARIABLE, "wandpad-name-test") };
        assert_eq!(channel_name(), "wandpad-name-test");
        // SAFETY: as above.
        unsafe { std::env::remove_var(INSTANCE_NAME_VARIABLE) };
    }

    #[test]
    fn the_read_poll_is_short_enough_to_keep_a_feed_responsive() {
        assert!(READ_POLL <= Duration::from_millis(100));
        assert_eq!(CONNECT_TIMEOUT, Duration::from_secs(2));
    }

    #[test]
    fn the_channel_name_matches_the_shared_identity_contract() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../protocol/ipc/channel.json");
        let text = std::fs::read_to_string(path).expect("read the shared channel contract");
        let contract: serde_json::Value =
            serde_json::from_str(&text).expect("parse the shared channel contract");

        assert_eq!(
            CHANNEL_PREFIX,
            contract["prefix"].as_str().expect("a prefix")
        );
        assert_eq!(
            INSTANCE_NAME_VARIABLE,
            contract["overrideEnvironment"]
                .as_str()
                .expect("an override variable")
        );

        let expected = contract["format"]
            .as_str()
            .expect("a format")
            .replace("{prefix}", CHANNEL_PREFIX)
            .replace("{identity}", "1000");
        assert_eq!(channel_name_with_identity("1000"), expected);
        assert_eq!(build_channel_name(None, "1000"), expected);
    }
}
