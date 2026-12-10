//! The window's copy of the Host local-channel wire types.
//!
//! These types deliberately duplicate `host/src/ipc_protocol.rs` instead of
//! sharing a crate: the Host core and the window ship together, the Windows
//! window duplicates them the same way, and the shared fixtures in
//! `protocol/ipc/fixtures/` are the contract that keeps the two copies honest.
//!
//! Casing follows the core exactly: fields are `camelCase`, while `kind`
//! values, enum names and error codes are `snake_case`. Every message repeats
//! `proto` ([`PROTO_VERSION`]). One message is one newline-terminated JSON
//! object; no pairing secret is ever part of this contract.

use std::collections::BTreeMap;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The channel protocol version this window speaks.
pub const PROTO_VERSION: u32 = 1;

/// A command understood by the running Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Show,
    Status,
    Pair,
    Disconnect,
    TextOpen,
    Quit,
}

impl Command {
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum WindowPage {
    #[default]
    Status,
    Pair,
    Clients,
    Settings,
}

impl WindowPage {
    /// The spelling used by the window executable's `--page` argument.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Pair => "pair",
            Self::Clients => "clients",
            Self::Settings => "settings",
        }
    }
}

impl std::fmt::Display for WindowPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One setting a `set` command may change, with its wire spelling.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigField {
    Port(u16),
    Sensitivity(f64),
    HostLayout(String),
    Autostart(bool),
    StartMinimized(bool),
}

impl ConfigField {
    /// The `camelCase` field name the core expects.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Port(_) => "port",
            Self::Sensitivity(_) => "sensitivity",
            Self::HostLayout(_) => "hostLayout",
            Self::Autostart(_) => "autostart",
            Self::StartMinimized(_) => "startMinimized",
        }
    }

    /// The JSON value for this field, typed as the core expects it.
    pub fn value(&self) -> Value {
        match self {
            Self::Port(port) => Value::from(*port),
            Self::Sensitivity(sensitivity) => Value::from(*sensitivity),
            Self::HostLayout(layout) => Value::from(layout.clone()),
            Self::Autostart(enabled) => Value::from(*enabled),
            Self::StartMinimized(minimized) => Value::from(*minimized),
        }
    }
}

/// One message from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello {
        proto: u32,
    },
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
    TextOpen {
        proto: u32,
    },
    Quit {
        proto: u32,
    },
    PairingStart {
        proto: u32,
    },
    PairingCancel {
        proto: u32,
    },
    PairingApprove {
        proto: u32,
        id: String,
    },
    PairingDeny {
        proto: u32,
        id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    PairingRevoke {
        proto: u32,
        id: String,
    },
    TakeoverAllow {
        proto: u32,
        id: String,
    },
    TakeoverDeny {
        proto: u32,
        id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    Set {
        proto: u32,
        field: String,
        value: Value,
    },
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

    /// A one-word command for the current protocol version.
    pub fn command(command: Command) -> Self {
        let proto = PROTO_VERSION;
        match command {
            Command::Show => Self::Show { proto },
            Command::Status => Self::Status { proto },
            Command::Pair => Self::Pair { proto },
            Command::Disconnect => Self::Disconnect { proto },
            Command::TextOpen => Self::TextOpen { proto },
            Command::Quit => Self::Quit { proto },
        }
    }

    /// A field-level `set` for the current protocol version.
    pub fn set(field: ConfigField) -> Self {
        Self::Set {
            proto: PROTO_VERSION,
            field: field.name().to_owned(),
            value: field.value(),
        }
    }

    pub fn pairing_start() -> Self {
        Self::PairingStart {
            proto: PROTO_VERSION,
        }
    }

    pub fn pairing_cancel() -> Self {
        Self::PairingCancel {
            proto: PROTO_VERSION,
        }
    }

    pub fn pairing_approve(id: impl Into<String>) -> Self {
        Self::PairingApprove {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    pub fn pairing_deny(id: impl Into<String>, reason: Option<String>) -> Self {
        Self::PairingDeny {
            proto: PROTO_VERSION,
            id: id.into(),
            reason,
        }
    }

    pub fn pairing_revoke(id: impl Into<String>) -> Self {
        Self::PairingRevoke {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    pub fn takeover_allow(id: impl Into<String>) -> Self {
        Self::TakeoverAllow {
            proto: PROTO_VERSION,
            id: id.into(),
        }
    }

    pub fn takeover_deny(id: impl Into<String>, reason: Option<String>) -> Self {
        Self::TakeoverDeny {
            proto: PROTO_VERSION,
            id: id.into(),
            reason,
        }
    }

    pub fn window_visible(visible: bool) -> Self {
        Self::WindowVisible {
            proto: PROTO_VERSION,
            visible,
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

    /// The wire line for this message, including its terminating newline.
    pub fn to_line(&self) -> Result<String, ProtocolError> {
        let mut line = serde_json::to_string(self)
            .map_err(|error| ProtocolError::bad_request(format!("invalid JSON: {error}")))?;
        line.push('\n');
        Ok(line)
    }
}

/// A typed error the client can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ProtocolMismatch,
    HandshakeRequired,
    UnknownCommand,
    UnknownField,
    InvalidValue,
    BadRequest,
    Forbidden,
    ConfigWriteFailed,
    PairingOfferExpired,
    PairingNotWaiting,
    PairingStoreFailed,
    PairingFailed,
    PairingNotFound,
    TakeoverNotWaiting,
    HostStopping,
}

impl ErrorCode {
    /// The stable wire code as a string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::HandshakeRequired => "handshake_required",
            Self::UnknownCommand => "unknown_command",
            Self::UnknownField => "unknown_field",
            Self::InvalidValue => "invalid_value",
            Self::BadRequest => "bad_request",
            Self::Forbidden => "forbidden",
            Self::ConfigWriteFailed => "config_write_failed",
            Self::PairingOfferExpired => "pairing_offer_expired",
            Self::PairingNotWaiting => "pairing_not_waiting",
            Self::PairingStoreFailed => "pairing_store_failed",
            Self::PairingFailed => "pairing_failed",
            Self::PairingNotFound => "pairing_not_found",
            Self::TakeoverNotWaiting => "takeover_not_waiting",
            Self::HostStopping => "host_stopping",
        }
    }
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
    WindowShow {
        proto: u32,
        focus: bool,
    },
    WindowNavigate {
        proto: u32,
        page: WindowPage,
    },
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

    /// The `kind` this message serialises as.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::HelloOk { .. } => "hello_ok",
            Self::Reply { .. } => "reply",
            Self::Error { .. } => "error",
            Self::WindowShow { .. } => "window_show",
            Self::WindowNavigate { .. } => "window_navigate",
            Self::Snapshot { .. } => "snapshot",
            Self::ListenerChanged { .. } => "listener_changed",
            Self::SessionChanged { .. } => "session_changed",
            Self::SessionEvent { .. } => "session_event",
            Self::TextChanged { .. } => "text_changed",
            Self::PairingsChanged { .. } => "pairings_changed",
            Self::PairingOfferChanged { .. } => "pairing_offer_changed",
            Self::PairingPendingChanged { .. } => "pairing_pending_changed",
            Self::PairingDecided { .. } => "pairing_decided",
            Self::TakeoverPendingChanged { .. } => "takeover_pending_changed",
            Self::TakeoverDecided { .. } => "takeover_decided",
            Self::AutostartChanged { .. } => "autostart_changed",
            Self::ConfigChanged { .. } => "config_changed",
            Self::SetAck { .. } => "set_ack",
            Self::ConfigWarningChanged { .. } => "config_warning_changed",
            Self::ConfigError { .. } => "config_error",
        }
    }
}

/// A malformed or refused message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub code: ErrorCode,
    pub message: String,
}

impl ProtocolError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, message)
    }

    pub fn mismatch(proto: u32) -> Self {
        Self::new(
            ErrorCode::ProtocolMismatch,
            format!(
                "protocol version {proto} is not supported; this Host speaks version {PROTO_VERSION}"
            ),
        )
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ProtocolError {}

/// Parse one JSON line from the Host.
///
/// The envelope is inspected first so an unknown `kind` becomes a readable
/// `bad_request` instead of a generic serde message.
pub fn parse_server_message(line: &str) -> Result<ServerMessage, ProtocolError> {
    let value: Value = serde_json::from_str(line)
        .map_err(|error| ProtocolError::bad_request(format!("invalid JSON: {error}")))?;
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::bad_request("the message has no string \"kind\""))?
        .to_owned();

    match kind.as_str() {
        "hello_ok"
        | "reply"
        | "error"
        | "window_show"
        | "window_navigate"
        | "snapshot"
        | "listener_changed"
        | "session_changed"
        | "session_event"
        | "text_changed"
        | "pairings_changed"
        | "pairing_offer_changed"
        | "pairing_pending_changed"
        | "pairing_decided"
        | "takeover_pending_changed"
        | "takeover_decided"
        | "autostart_changed"
        | "config_changed"
        | "set_ack"
        | "config_warning_changed"
        | "config_error" => serde_json::from_value(value).map_err(|error| {
            ProtocolError::bad_request(format!("invalid {kind} message: {error}"))
        }),
        _ => Err(ProtocolError::bad_request(format!(
            "unknown Host message kind: {kind}"
        ))),
    }
}

/// A capability a saved Pairing may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Mouse,
    Keyboard,
    Media,
}

impl Capability {
    /// The wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mouse => "mouse",
            Self::Keyboard => "keyboard",
            Self::Media => "media",
        }
    }
}

/// Where the live listener port came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortSource {
    Config,
    Override,
}

/// The listener and its relationship to the saved port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerState {
    pub port: u16,
    pub listening: bool,
    pub configured_port: u16,
    pub port_source: PortSource,
    pub restart_required: bool,
    pub override_port: Option<u16>,
}

/// The address the manual pairing path advertises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisementView {
    pub host: String,
    pub port: u16,
}

/// The active Session as the Host window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub count: u32,
    pub summary: String,
    pub active_client: Option<String>,
    pub active_pairing_id: Option<String>,
}

/// The full-text state for the banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStateView {
    pub state: String,
    pub label: String,
    pub notice: Option<Notice>,
    pub text_full: bool,
    pub can_restore: bool,
}

/// One saved Pairing without its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    pub id: String,
    pub name: String,
    pub capabilities: Vec<Capability>,
    pub connected: bool,
}

/// The live six-digit/QR offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingOfferView {
    pub uri: String,
    pub code: String,
    pub code_display: String,
    pub host: String,
    pub port: u16,
    pub expires_in_secs: u64,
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
    pub requester: String,
    pub active_client: String,
    pub remote: String,
    pub expires_in_secs: u64,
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

impl AutostartStateName {
    /// The wire spelling.
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Applying => "applying",
            Self::Settled => "settled",
            Self::Failed => "failed",
        }
    }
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

/// A machine-readable notice with the core's English fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub code: String,
    pub message: String,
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

    /// The value of one parameter, or `None` when it is absent.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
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

impl SessionEventKind {
    /// The wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Reconnected => "reconnected",
            Self::Takeover => "takeover",
            Self::Ended => "ended",
        }
    }
}

/// A decision the core already made, kept for the next page that needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingDecision {
    pub id: String,
    pub client_name: String,
    pub approved: bool,
    pub reason_code: String,
    pub reason: Option<String>,
}

/// A takeover decision the core already made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeoverDecision {
    pub id: String,
    pub client_name: String,
    pub allowed: bool,
    pub reason: Option<String>,
}

/// The complete truth the window displays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    pub version: String,
    pub listener: ListenerState,
    pub fingerprint: Option<String>,
    pub advertisement: AdvertisementView,
    pub session: SessionState,
    pub text: TextStateView,
    pub pairings: Vec<PairingView>,
    pub pairing_offer: Option<PairingOfferView>,
    pub pairing_pending: Option<PendingPairingView>,
    pub takeover_pending: Option<TakeoverPendingView>,
    pub autostart: AutostartView,
    pub config: ConfigView,
    pub config_warning: Option<Notice>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_pages_use_the_wire_spelling_and_the_clap_spelling() {
        for page in [
            WindowPage::Status,
            WindowPage::Pair,
            WindowPage::Clients,
            WindowPage::Settings,
        ] {
            assert_eq!(
                serde_json::to_value(page).unwrap(),
                serde_json::Value::from(page.as_str())
            );
            assert_eq!(page.to_string(), page.as_str());
        }
    }

    #[test]
    fn config_fields_name_their_camel_case_wire_field() {
        let fields = [
            ConfigField::Port(18000),
            ConfigField::Sensitivity(1.5),
            ConfigField::HostLayout("ru".to_owned()),
            ConfigField::Autostart(true),
            ConfigField::StartMinimized(true),
        ];
        for field in fields {
            let value = serde_json::to_value(ClientMessage::set(field.clone())).unwrap();
            assert_eq!(value["field"], field.name());
            assert_eq!(value["value"], field.value());
        }
    }

    #[test]
    fn pairing_deny_defaults_to_no_reason_on_the_wire() {
        let message = ClientMessage::pairing_deny("request-1", None);
        let value = serde_json::to_value(message).unwrap();
        assert_eq!(value["kind"], "pairing_deny");
        assert_eq!(value["id"], "request-1");
    }

    #[test]
    fn unknown_server_kinds_are_bad_requests() {
        let error = parse_server_message(r#"{"proto":1,"kind":"invented"}"#).unwrap_err();
        assert_eq!(error.code, ErrorCode::BadRequest);
        assert!(error.message.contains("invented"));
    }
}
