//! The wire types of the Host's local JSON-lines channel.
//!
//! This module is the contract the CLI and the WinUI Host window share. It
//! contains no transport code: `crate::ipc` owns the socket/pipe and
//! `crate::live` builds the snapshot and deltas from the core.
//!
//! ## Shape
//!
//! Every message is one JSON object on one line, tagged by `kind`. Field names
//! are `camelCase`; `kind` values and enum names are `snake_case`. Every
//! message repeats `proto`, so a client cannot skip the handshake.
//!
//! A one-shot client (the CLI) sends `hello` and then one command. A live
//! client sends `hello` and then `subscribe`; the Host answers `hello_ok`, one
//! `snapshot`, and then typed deltas until the connection closes.
//!
//! Pairing secrets are never part of this contract. The one-time offer token is
//! present only inside the `wandpad://pair?...` URI, which the window needs to
//! draw the QR code.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::input::Capabilities;
use crate::settings::ConfigField;

/// The channel protocol version this Host and its clients speak.
///
/// Both halves ship together, so a mismatch is refused rather than migrated.
pub const PROTO_VERSION: u32 = 1;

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
    /// Restore the stored full-text grant, or open a new one.
    TextOpen,
    /// Stop the Host core (the window's footer Quit).
    Quit,
}

impl Command {
    /// The legacy plain-text spelling used by [`crate::single_instance`].
    pub fn from_legacy(text: &str) -> Option<Self> {
        match text {
            "show" => Some(Self::Show),
            "status" => Some(Self::Status),
            "pair" => Some(Self::Pair),
            "disconnect" => Some(Self::Disconnect),
            "text_open" => Some(Self::TextOpen),
            "quit" => Some(Self::Quit),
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
            Self::TextOpen => "text_open",
            Self::Quit => "quit",
        }
    }
}

/// The page a window should bring to the front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowPage {
    Status,
    Pair,
    Clients,
    Settings,
}

impl WindowPage {
    /// The spelling used on the window executable's command line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Pair => "pair",
            Self::Clients => "clients",
            Self::Settings => "settings",
        }
    }
}

/// One message from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Open the connection.
    Hello {
        proto: u32,
    },
    /// Ask for one snapshot and then a stream of deltas.
    Subscribe {
        proto: u32,
    },
    Show {
        proto: u32,
    },
    Status {
        proto: u32,
    },
    Pair {
        proto: u32,
    },
    Disconnect {
        proto: u32,
    },
    /// Restore the stored full-text grant, or open a new one.
    TextOpen {
        proto: u32,
    },
    /// Stop the Host core.
    Quit {
        proto: u32,
    },
    /// Create (or replace) the one-time pairing offer.
    PairingStart {
        proto: u32,
    },
    /// Cancel the live offer and deny any waiting request.
    PairingCancel {
        proto: u32,
    },
    /// Approve the pending request with the backend's capabilities.
    PairingApprove {
        proto: u32,
        id: String,
    },
    /// Deny the pending request with a reason the phone can read.
    PairingDeny {
        proto: u32,
        id: String,
        /// A stable code such as `denied_by_user`, or free-form text.
        #[serde(default)]
        reason: Option<String>,
    },
    /// Remove one saved Pairing; a live Session using it is closed.
    PairingRevoke {
        proto: u32,
        id: String,
    },
    /// Allow one pending takeover request.
    TakeoverAllow {
        proto: u32,
        id: String,
    },
    /// Deny one pending takeover request with an English reason.
    TakeoverDeny {
        proto: u32,
        id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Change one setting. `field` is one of `settings::ConfigField`.
    Set {
        proto: u32,
        field: String,
        value: Value,
    },
    /// Report whether the window is shown and not minimized.
    ///
    /// The notifier and the takeover prompt need this to know whether a
    /// notification is the only way to reach the person at the Host.
    WindowVisible {
        proto: u32,
        visible: bool,
    },
}

impl ClientMessage {
    /// A handshake for the current protocol version.
    pub fn hello() -> Self {
        Self::Hello {
            proto: PROTO_VERSION,
        }
    }

    /// A subscription request for the current protocol version.
    pub fn subscribe() -> Self {
        Self::Subscribe {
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
            Command::TextOpen => Self::TextOpen {
                proto: PROTO_VERSION,
            },
            Command::Quit => Self::Quit {
                proto: PROTO_VERSION,
            },
        }
    }

    /// A field-level `set` for the current protocol version.
    pub fn set(field: ConfigField) -> Self {
        Self::Set {
            proto: PROTO_VERSION,
            field: field.name().to_owned(),
            value: field.value_json(),
        }
    }

    /// Create a pairing offer.
    pub fn pairing_start() -> Self {
        Self::PairingStart {
            proto: PROTO_VERSION,
        }
    }

    /// Cancel the live pairing offer.
    pub fn pairing_cancel() -> Self {
        Self::PairingCancel {
            proto: PROTO_VERSION,
        }
    }

    /// Approve one pending pairing request.
    pub fn pairing_approve(id: impl Into<String>) -> Self {
        Self::PairingApprove {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    /// Deny one pending pairing request with a stable reason code.
    pub fn pairing_deny(id: impl Into<String>, reason: Option<String>) -> Self {
        Self::PairingDeny {
            proto: PROTO_VERSION,
            id: id.into(),
            reason,
        }
    }

    /// Remove one saved Pairing.
    pub fn pairing_revoke(id: impl Into<String>) -> Self {
        Self::PairingRevoke {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    /// Allow one pending takeover request.
    pub fn takeover_allow(id: impl Into<String>) -> Self {
        Self::TakeoverAllow {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    /// Deny one pending takeover request with an English reason.
    pub fn takeover_deny(id: impl Into<String>, reason: Option<String>) -> Self {
        Self::TakeoverDeny {
            proto: PROTO_VERSION,
            id: id.into(),
            reason,
        }
    }

    /// The protocol version the message claims to speak.
    pub fn proto(&self) -> u32 {
        match self {
            Self::Hello { proto }
            | Self::Subscribe { proto }
            | Self::Show { proto }
            | Self::Status { proto }
            | Self::Pair { proto }
            | Self::Disconnect { proto }
            | Self::TextOpen { proto }
            | Self::Quit { proto }
            | Self::PairingStart { proto }
            | Self::PairingCancel { proto }
            | Self::PairingApprove { proto, .. }
            | Self::PairingDeny { proto, .. }
            | Self::PairingRevoke { proto, .. }
            | Self::TakeoverAllow { proto, .. }
            | Self::TakeoverDeny { proto, .. }
            | Self::Set { proto, .. }
            | Self::WindowVisible { proto, .. } => *proto,
        }
    }

    /// The command, if this is a one-shot legacy command.
    pub fn as_command(&self) -> Option<Command> {
        match self {
            Self::Hello { .. }
            | Self::Subscribe { .. }
            | Self::Set { .. }
            | Self::PairingStart { .. }
            | Self::PairingCancel { .. }
            | Self::PairingApprove { .. }
            | Self::PairingDeny { .. }
            | Self::PairingRevoke { .. }
            | Self::TakeoverAllow { .. }
            | Self::TakeoverDeny { .. }
            | Self::WindowVisible { .. } => None,
            Self::Show { .. } => Some(Command::Show),
            Self::Status { .. } => Some(Command::Status),
            Self::Pair { .. } => Some(Command::Pair),
            Self::Disconnect { .. } => Some(Command::Disconnect),
            Self::TextOpen { .. } => Some(Command::TextOpen),
            Self::Quit { .. } => Some(Command::Quit),
        }
    }

    /// The pairing command, if this message is one.
    pub fn as_pairing(&self) -> Option<PairingCommand<'_>> {
        match self {
            Self::PairingStart { .. } => Some(PairingCommand::Start),
            Self::PairingCancel { .. } => Some(PairingCommand::Cancel),
            Self::PairingApprove { id, .. } => Some(PairingCommand::Approve(id)),
            Self::PairingDeny { id, reason, .. } => {
                Some(PairingCommand::Deny(id, reason.as_deref()))
            }
            _ => None,
        }
    }

    /// The saved-Pairing command, if this message is one.
    pub fn as_pairing_admin(&self) -> Option<PairingAdminCommand<'_>> {
        match self {
            Self::PairingRevoke { id, .. } => Some(PairingAdminCommand::Revoke(id)),
            _ => None,
        }
    }

    /// The takeover command, if this message is one.
    pub fn as_takeover(&self) -> Option<TakeoverCommand<'_>> {
        match self {
            Self::TakeoverAllow { id, .. } => Some(TakeoverCommand::Allow(id)),
            Self::TakeoverDeny { id, reason, .. } => {
                Some(TakeoverCommand::Deny(id, reason.as_deref()))
            }
            _ => None,
        }
    }

    /// Whether this is the `hello` handshake.
    pub fn is_hello(&self) -> bool {
        matches!(self, Self::Hello { .. })
    }

    /// Whether this message starts the live feed.
    pub fn is_subscribe(&self) -> bool {
        matches!(self, Self::Subscribe { .. })
    }

    /// Parse this message as a field-level `set`.
    pub fn as_set(&self) -> Option<Result<ConfigField, ProtocolError>> {
        let Self::Set { field, value, .. } = self else {
            return None;
        };
        Some(parse_config_field(field, value.clone()))
    }

    /// The reported window visibility, if this is a `window_visible` message.
    pub fn window_visible(&self) -> Option<bool> {
        match self {
            Self::WindowVisible { visible, .. } => Some(*visible),
            _ => None,
        }
    }
}

/// One pairing command carried by a [`ClientMessage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingCommand<'a> {
    /// Create (or replace) the offer.
    Start,
    /// Clear the offer and deny a waiting request.
    Cancel,
    /// Approve the pending request with the core's backend capabilities.
    Approve(&'a str),
    /// Deny the pending request; the reason is a code or free-form text.
    Deny(&'a str, Option<&'a str>),
}

/// One saved-Pairing command carried by a [`ClientMessage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingAdminCommand<'a> {
    /// Remove the Pairing and close its live Session.
    Revoke(&'a str),
}

/// One takeover command carried by a [`ClientMessage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverCommand<'a> {
    /// Evict the current Session and admit the requester.
    Allow(&'a str),
    /// Leave the current Session untouched and tell the requester why.
    Deny(&'a str, Option<&'a str>),
}

/// Turn a `set` field name and JSON value into a typed setting.
pub fn parse_config_field(field: &str, value: Value) -> Result<ConfigField, ProtocolError> {
    let invalid = || {
        ProtocolError::new(
            ErrorCode::InvalidValue,
            format!("the value for {field} is not valid for that setting"),
        )
    };
    match field {
        "port" => serde_json::from_value(value)
            .map(ConfigField::Port)
            .map_err(|_| invalid()),
        "sensitivity" => serde_json::from_value(value)
            .map(ConfigField::Sensitivity)
            .map_err(|_| invalid()),
        "hostLayout" => serde_json::from_value(value)
            .map(ConfigField::HostLayout)
            .map_err(|_| invalid()),
        "autostart" => serde_json::from_value(value)
            .map(ConfigField::Autostart)
            .map_err(|_| invalid()),
        "startMinimized" => serde_json::from_value(value)
            .map(ConfigField::StartMinimized)
            .map_err(|_| invalid()),
        _ => Err(ProtocolError::new(
            ErrorCode::UnknownField,
            format!("unknown setting: {field}"),
        )),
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
    /// A `set` named a setting this Host does not know.
    UnknownField,
    /// A `set` value was the wrong type or out of range.
    InvalidValue,
    /// The line was not a valid protocol message.
    BadRequest,
    /// The peer is not the OS user that owns the Host.
    Forbidden,
    /// The debounced config write failed.
    ConfigWriteFailed,
    /// The pairing offer expired before the decision.
    PairingOfferExpired,
    /// The pairing request is no longer waiting (stale, decided or withdrawn).
    PairingNotWaiting,
    /// The pairing store could not be written.
    PairingStoreFailed,
    /// Any other pairing failure; `message` is the core's English text.
    PairingFailed,
    /// No saved Pairing has that id (it was already revoked).
    PairingNotFound,
    /// The takeover request is no longer waiting (stale, decided or expired).
    TakeoverNotWaiting,
    /// The Host core is stopping; the feed is over and the window should close
    /// or offer to start the Host again.
    HostStopping,
}

/// One message from the Host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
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
    /// Show the window. `focus` is false when a request may raise the window
    /// without stealing focus (the takeover seam; #30).
    WindowShow {
        proto: u32,
        focus: bool,
    },
    /// Bring one page to the front. Sent after `window_show`.
    WindowNavigate {
        proto: u32,
        page: WindowPage,
    },
    /// The complete state after `subscribe`, or a resync after a slow client.
    Snapshot {
        proto: u32,
        revision: u64,
        state: Box<HostSnapshot>,
    },
    ListenerChanged {
        proto: u32,
        revision: u64,
        listener: ListenerState,
    },
    SessionChanged {
        proto: u32,
        revision: u64,
        session: SessionState,
    },
    /// One Session lifecycle moment, immediately followed by fresh sections.
    SessionEvent {
        proto: u32,
        revision: u64,
        event: SessionEventKind,
        client_name: String,
        session: SessionState,
    },
    TextChanged {
        proto: u32,
        revision: u64,
        text: TextStateView,
    },
    PairingsChanged {
        proto: u32,
        revision: u64,
        pairings: Vec<PairingView>,
    },
    PairingOfferChanged {
        proto: u32,
        revision: u64,
        offer: Option<PairingOfferView>,
    },
    PairingPendingChanged {
        proto: u32,
        revision: u64,
        pending: Option<PendingPairingView>,
    },
    PairingDecided {
        proto: u32,
        revision: u64,
        id: String,
        client_name: String,
        approved: bool,
        /// A stable reason code such as `denied_by_user` or `expired`.
        reason_code: String,
        reason: Option<String>,
    },
    TakeoverPendingChanged {
        proto: u32,
        revision: u64,
        pending: Option<TakeoverPendingView>,
    },
    TakeoverDecided {
        proto: u32,
        revision: u64,
        id: String,
        client_name: String,
        allowed: bool,
        reason: Option<String>,
    },
    AutostartChanged {
        proto: u32,
        revision: u64,
        autostart: AutostartView,
    },
    ConfigChanged {
        proto: u32,
        revision: u64,
        config: ConfigView,
    },
    /// The accepted value of this client's `set`, with the whole config.
    SetAck {
        proto: u32,
        field: String,
        value: Value,
        config: ConfigView,
    },
    ConfigWarningChanged {
        proto: u32,
        revision: u64,
        warning: Option<Notice>,
    },
    /// A config write failure. The value is still in memory.
    ConfigError {
        proto: u32,
        field: Option<String>,
        code: ErrorCode,
        message: String,
    },
}

impl ServerMessage {
    /// The typed error code, if this is an error.
    pub fn error_code(&self) -> Option<ErrorCode> {
        match self {
            Self::Error { code, .. } | Self::ConfigError { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// The revision a delta belongs to; `None` for handshake and replies.
    pub fn revision(&self) -> Option<u64> {
        match self {
            Self::Snapshot { revision, .. }
            | Self::ListenerChanged { revision, .. }
            | Self::SessionChanged { revision, .. }
            | Self::SessionEvent { revision, .. }
            | Self::TextChanged { revision, .. }
            | Self::PairingsChanged { revision, .. }
            | Self::PairingOfferChanged { revision, .. }
            | Self::PairingPendingChanged { revision, .. }
            | Self::PairingDecided { revision, .. }
            | Self::TakeoverPendingChanged { revision, .. }
            | Self::TakeoverDecided { revision, .. }
            | Self::AutostartChanged { revision, .. }
            | Self::ConfigChanged { revision, .. }
            | Self::ConfigWarningChanged { revision, .. } => Some(*revision),
            Self::HelloOk { .. }
            | Self::Reply { .. }
            | Self::Error { .. }
            | Self::WindowShow { .. }
            | Self::WindowNavigate { .. }
            | Self::SetAck { .. }
            | Self::ConfigError { .. } => None,
        }
    }
}

/// Why a client could not complete a command.
#[derive(Debug)]
pub enum ClientError {
    /// The channel is not there or the transport failed.
    Io(std::io::Error),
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

impl From<std::io::Error> for ClientError {
    fn from(error: std::io::Error) -> Self {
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

/// A malformed or refused client message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub code: ErrorCode,
    pub message: String,
}

impl ProtocolError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, message)
    }

    pub(crate) fn mismatch(proto: u32) -> Self {
        Self::new(
            ErrorCode::ProtocolMismatch,
            format!(
                "protocol version {proto} is not supported; this Host speaks version {PROTO_VERSION}"
            ),
        )
    }

    pub(crate) fn unknown_command(kind: &str) -> Self {
        Self::new(
            ErrorCode::UnknownCommand,
            format!("unknown request: {kind}"),
        )
    }

    pub(crate) fn handshake_required() -> Self {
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
    let value: Value = serde_json::from_str(line)
        .map_err(|error| ProtocolError::bad_request(format!("invalid JSON: {error}")))?;
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::bad_request("the message has no string \"kind\""))?
        .to_owned();

    match kind.as_str() {
        "hello" | "subscribe" | "show" | "status" | "pair" | "disconnect" | "text_open"
        | "quit" | "set" | "window_visible" | "pairing_start" | "pairing_cancel"
        | "pairing_approve" | "pairing_deny" | "pairing_revoke" | "takeover_allow"
        | "takeover_deny" => serde_json::from_value(value).map_err(|error| {
            ProtocolError::bad_request(format!("invalid {kind} message: {error}"))
        }),
        _ => Err(ProtocolError::unknown_command(&kind)),
    }
}

/// One immutable view of the Host, sent after `subscribe` and on resync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    /// The core's package version.
    pub version: String,
    /// Listener port, source and restart state.
    pub listener: ListenerState,
    /// The Host identity fingerprint in colon-separated uppercase hex.
    pub fingerprint: Option<String>,
    /// The LAN address and port the manual pairing path advertises.
    pub advertisement: AdvertisementView,
    /// The one Session summary.
    pub session: SessionState,
    /// Full-text state and the restore affordance.
    pub text: TextStateView,
    /// Saved Pairings, never their secrets.
    pub pairings: Vec<PairingView>,
    /// The live pairing offer, if one is open.
    pub pairing_offer: Option<PairingOfferView>,
    /// The pairing request waiting for Allow/Deny.
    pub pairing_pending: Option<PendingPairingView>,
    /// The takeover request waiting for Allow/Deny.
    pub takeover_pending: Option<TakeoverPendingView>,
    /// Remembered autostart choice and background progress.
    pub autostart: AutostartView,
    /// Accepted settings.
    pub config: ConfigView,
    /// The startup config warning, if the file was malformed.
    pub config_warning: Option<Notice>,
}

/// Where the live listener port came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortSource {
    /// The saved config, with no run override.
    Config,
    /// A `--port` value for this run only.
    Override,
}

/// The listener and its relationship to the saved port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerState {
    /// The port actually accepting connections.
    pub port: u16,
    /// Whether the listener is accepting.
    pub listening: bool,
    /// The port saved in config (or the override when one is active).
    pub configured_port: u16,
    /// Whether this run used `--port`.
    pub port_source: PortSource,
    /// A saved port change will take effect at the next start.
    pub restart_required: bool,
    /// The `--port` value, when one is active.
    pub override_port: Option<u16>,
}

/// The address the manual pairing path advertises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisementView {
    /// The LAN address or host name a phone should connect to.
    pub host: String,
    /// The TCP port the listener bound.
    pub port: u16,
}

/// The active Session as the Host window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    /// The number of authenticated Sessions.
    pub count: u32,
    /// The one wording shared with `wandpad status`.
    pub summary: String,
    /// The name of the Client that owns the Host, if any.
    pub active_client: Option<String>,
    /// The Pairing id behind the active Session, for the Clients page.
    pub active_pairing_id: Option<String>,
}

/// The full-text state for the banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStateView {
    /// Stable machine-readable state: `unavailable`, `needs_grant`, ...
    pub state: String,
    /// The compact English label.
    pub label: String,
    /// A machine-readable reason with the core's English fallback.
    pub notice: Option<Notice>,
    /// The exact `hello_ok.text_full` value.
    pub text_full: bool,
    /// Whether a restore token can be offered.
    pub can_restore: bool,
}

/// One saved Pairing without its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    pub id: String,
    pub name: String,
    pub capabilities: Vec<crate::proto::Capability>,
    /// Whether this Pairing currently owns the Host.
    pub connected: bool,
}

/// The live six-digit/QR offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingOfferView {
    /// The `wandpad://pair?...` URI drawn as a QR code.
    pub uri: String,
    /// Six decimal digits for the manual path.
    pub code: String,
    /// The code grouped for reading aloud.
    pub code_display: String,
    /// The advertised LAN address.
    pub host: String,
    /// The advertised port.
    pub port: u16,
    /// Whole seconds left.
    pub expires_in_secs: u64,
    /// Wall-clock expiry for a UI countdown.
    pub expires_at_unix_ms: u64,
}

/// A Client waiting for pairing consent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPairingView {
    pub id: String,
    pub client_name: String,
    pub remote: String,
}

/// A Client waiting for takeover consent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeoverPendingView {
    pub id: String,
    /// The name of the Client that would gain the Host.
    pub requester: String,
    /// The Client that would be evicted.
    pub active_client: String,
    pub remote: String,
    /// Whole seconds left before the request expires.
    pub expires_in_secs: u64,
    /// Wall-clock expiry for a UI countdown.
    pub expires_at_unix_ms: u64,
}

/// The background autostart phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutostartStateName {
    Idle,
    Applying,
    Settled,
    Failed,
}

/// Remembered autostart choice and the system change's progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartView {
    pub enabled: bool,
    pub state: AutostartStateName,
    pub message: Option<String>,
}

/// The accepted settings, as the core sees them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigView {
    pub port: u16,
    pub sensitivity: f64,
    pub host_layout: String,
    pub autostart: bool,
    pub start_minimized: bool,
}

impl From<crate::config::Config> for ConfigView {
    fn from(config: crate::config::Config) -> Self {
        Self {
            port: config.port,
            sensitivity: config.sensitivity,
            host_layout: config.host_layout,
            autostart: config.autostart,
            start_minimized: config.start_minimized,
        }
    }
}

/// A machine-readable notice with the core's English fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// A stable code such as `text_restore_failed` or `config_invalid`.
    pub code: String,
    /// The core's English text, used when the window has no translation.
    pub message: String,
    /// Values for a translated string, when the code needs any.
    pub params: BTreeMap<String, String>,
}

impl Notice {
    /// A notice without parameters.
    pub fn plain(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            params: BTreeMap::new(),
        }
    }
}

/// A Session lifecycle moment carried by `session_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionEventKind {
    Started,
    Reconnected,
    Takeover,
    Ended,
}

/// Build a [`TextStateView`] for the snapshot and deltas.
pub fn text_view(
    state: crate::text::TextState,
    notice: Option<String>,
    text_full: bool,
    can_restore: bool,
) -> TextStateView {
    let code = match state {
        crate::text::TextState::Unavailable => "text_unavailable",
        crate::text::TextState::NeedsGrant => "text_needs_grant",
        crate::text::TextState::Granted => "text_granted",
        crate::text::TextState::RestoreFailed => "text_restore_failed",
        crate::text::TextState::Native => "text_native",
        crate::text::TextState::Clipboard => "text_clipboard",
    };
    TextStateView {
        state: code.trim_start_matches("text_").to_owned(),
        label: state.label().to_owned(),
        notice: notice.map(|message| Notice::plain(code, message)),
        text_full,
        can_restore,
    }
}

/// Build a [`ConfigView`].
pub fn config_view(config: &crate::config::Config) -> ConfigView {
    ConfigView::from(config.clone())
}

/// The capabilities helper the snapshot uses for a saved Pairing.
pub fn capabilities_of(capabilities: &[crate::proto::Capability]) -> Capabilities {
    crate::pairing::to_input_capabilities(capabilities)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_message_round_trips_through_json() {
        let snapshot = HostSnapshot {
            version: "0.1.0".to_owned(),
            listener: ListenerState {
                port: 17321,
                listening: true,
                configured_port: 17321,
                port_source: PortSource::Config,
                restart_required: false,
                override_port: None,
            },
            fingerprint: None,
            advertisement: AdvertisementView {
                host: "192.168.1.10".to_owned(),
                port: 17321,
            },
            session: SessionState {
                count: 0,
                summary: "no active Session".to_owned(),
                active_client: None,
                active_pairing_id: None,
            },
            text: text_view(crate::text::TextState::Unavailable, None, false, false),
            pairings: Vec::new(),
            pairing_offer: None,
            pairing_pending: None,
            takeover_pending: None,
            autostart: AutostartView {
                enabled: false,
                state: AutostartStateName::Idle,
                message: None,
            },
            config: config_view(&crate::config::Config::default()),
            config_warning: None,
        };
        let messages = [
            ServerMessage::HelloOk {
                proto: PROTO_VERSION,
            },
            ServerMessage::Reply {
                proto: PROTO_VERSION,
                text: "ok".to_owned(),
            },
            ServerMessage::Error {
                proto: PROTO_VERSION,
                code: ErrorCode::BadRequest,
                message: "bad".to_owned(),
            },
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: true,
            },
            ServerMessage::WindowNavigate {
                proto: PROTO_VERSION,
                page: WindowPage::Pair,
            },
            ServerMessage::Snapshot {
                proto: PROTO_VERSION,
                revision: 1,
                state: Box::new(snapshot),
            },
        ];
        for message in messages {
            let text = serde_json::to_string(&message).expect("serialise");
            let parsed: ServerMessage = serde_json::from_str(&text).expect("parse");
            assert_eq!(parsed, message);
        }
    }

    #[test]
    fn pairing_client_commands_round_trip_with_their_fields() {
        for message in [
            ClientMessage::pairing_start(),
            ClientMessage::pairing_cancel(),
            ClientMessage::pairing_approve("request-1"),
            ClientMessage::pairing_deny("request-1", Some("denied_by_user".to_owned())),
        ] {
            let text = serde_json::to_string(&message).expect("serialise");
            let parsed: ClientMessage = serde_json::from_str(&text).expect("parse");
            assert_eq!(parsed, message);
        }
        let deny: ClientMessage =
            serde_json::from_str(r#"{"proto":1,"kind":"pairing_deny","id":"request-1"}"#)
                .expect("a deny without a reason is valid");
        assert_eq!(
            deny.as_pairing(),
            Some(PairingCommand::Deny("request-1", None))
        );
        assert!(ClientMessage::pairing_start().as_command().is_none());
    }

    #[test]
    fn takeover_and_revoke_commands_round_trip_and_parse() {
        for message in [
            ClientMessage::takeover_allow("takeover-1"),
            ClientMessage::takeover_deny("takeover-1", Some("not now".to_owned())),
            ClientMessage::pairing_revoke("pair-1"),
        ] {
            let text = serde_json::to_string(&message).expect("serialise");
            let parsed: ClientMessage = serde_json::from_str(&text).expect("parse");
            assert_eq!(parsed, message);
            assert_eq!(parsed.as_command(), None);
        }

        let allow =
            parse_client_message(r#"{"proto":1,"kind":"takeover_allow","id":"takeover-1"}"#)
                .expect("allow parses");
        assert_eq!(
            allow.as_takeover(),
            Some(TakeoverCommand::Allow("takeover-1"))
        );

        let deny = parse_client_message(r#"{"proto":1,"kind":"takeover_deny","id":"takeover-1"}"#)
            .expect("deny without a reason parses");
        assert_eq!(
            deny.as_takeover(),
            Some(TakeoverCommand::Deny("takeover-1", None))
        );

        let revoke = parse_client_message(r#"{"proto":1,"kind":"pairing_revoke","id":"pair-1"}"#)
            .expect("revoke parses");
        assert_eq!(
            revoke.as_pairing_admin(),
            Some(PairingAdminCommand::Revoke("pair-1"))
        );
    }

    #[test]
    fn set_parses_every_field_in_camel_case_and_refuses_unknown_ones() {
        assert_eq!(
            parse_config_field("port", serde_json::json!(18000)).expect("port"),
            ConfigField::Port(18000)
        );
        assert_eq!(
            parse_config_field("hostLayout", serde_json::json!("ru")).expect("layout"),
            ConfigField::HostLayout("ru".to_owned())
        );
        assert_eq!(
            parse_config_field("startMinimized", serde_json::json!(true)).expect("minimized"),
            ConfigField::StartMinimized(true)
        );
        let error = parse_config_field("bogus", serde_json::json!(1)).expect_err("unknown");
        assert_eq!(error.code, ErrorCode::UnknownField);
        let error = parse_config_field("port", serde_json::json!("high")).expect_err("invalid");
        assert_eq!(error.code, ErrorCode::InvalidValue);
        for legacy in ["host_layout", "start_minimized"] {
            let error = parse_config_field(legacy, serde_json::json!(true)).expect_err("legacy");
            assert_eq!(error.code, ErrorCode::UnknownField, "{legacy}");
        }
    }

    #[test]
    fn every_config_field_name_matches_its_wire_spelling() {
        let fields = [
            ConfigField::Port(18000),
            ConfigField::Sensitivity(1.5),
            ConfigField::HostLayout("us".to_owned()),
            ConfigField::Autostart(true),
            ConfigField::StartMinimized(true),
        ];
        for field in fields {
            let json = serde_json::to_value(&field).expect("serialise a setting");
            assert_eq!(
                json.get("field").and_then(Value::as_str),
                Some(field.name()),
                "{field:?}"
            );
        }
    }

    #[test]
    fn error_codes_stay_snake_case_on_the_wire() {
        assert_eq!(
            serde_json::to_value(ErrorCode::HostStopping).expect("serialise"),
            serde_json::json!("host_stopping")
        );
        assert_eq!(
            serde_json::to_value(ErrorCode::PairingNotWaiting).expect("serialise"),
            serde_json::json!("pairing_not_waiting")
        );
    }

    #[test]
    fn window_commands_understand_the_page_names() {
        assert_eq!(
            serde_json::to_value(WindowPage::Pair).expect("serialise"),
            serde_json::json!("pair")
        );
        let message = parse_client_message(r#"{"proto":1,"kind":"window_visible","visible":true}"#)
            .expect("window visibility parses");
        assert_eq!(message.window_visible(), Some(true));
        assert_eq!(message.as_command(), None);
        assert_eq!(message.proto(), PROTO_VERSION);

        let hidden = parse_client_message(r#"{"proto":1,"kind":"window_visible","visible":false}"#)
            .expect("window visibility parses");
        assert_eq!(hidden.window_visible(), Some(false));
    }
}
