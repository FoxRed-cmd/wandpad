//! Typed models for wire protocol 1.
//!
//! The wire format is one JSON object per WebSocket text frame with a string
//! `t` discriminator (`docs/spec.md`, section 5). Parsing is deliberately
//! forgiving about fields this build does not know: newer peers may add fields
//! without breaking older parsers. Unknown *message types* are a different
//! matter and are reported as [`ProtocolError::UnknownMessageType`].

use std::fmt;

use serde::{Deserialize, Serialize};

/// The protocol major version this build speaks.
pub const PROTO_VERSION: u16 = 1;

/// Every message type in protocol 1, in the order used by
/// `protocol/messages.json`.
pub const MESSAGE_TYPES: &[&str] = &[
    "auth",
    "auth_fail",
    "auth_ok",
    "busy",
    "button",
    "bye",
    "challenge",
    "error",
    "evicted",
    "hello",
    "hello_ok",
    "key",
    "media",
    "move",
    "pair",
    "pair_result",
    "ping",
    "pong",
    "scroll",
    "takeover",
    "text",
];

/// A capability granted to a Pairing (spec section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Mouse,
    Keyboard,
    Media,
}

/// Mouse buttons understood by the `button` Command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// A media action understood by the `media` Command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    PlayPause,
    Next,
    Prev,
    VolumeUp,
    VolumeDown,
    Mute,
}

/// C→H: the first frame of a Session, carrying the Client's protocol version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub proto: u16,
    pub client_name: String,
    pub version: String,
    pub platform: String,
}

/// H→C: the Host accepted `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloOk {
    pub host_name: String,
    pub version: String,
    pub text_full: bool,
}

/// H→C: the Host asks the Client to prove the stored pairing secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Challenge {
    pub host_name: String,
    pub version: String,
    pub nonce: String,
    pub text_full: bool,
}

/// C→H: one-time pairing token from the QR code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub token: String,
    pub client_name: String,
}

/// H→C: the outcome of a pairing attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<Capability>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// C→H: the Client's HMAC answer to a `challenge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    pub pairing_id: String,
    pub mac: String,
}

/// H→C: the pairing secret matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthOk {
    pub capabilities: Vec<Capability>,
    pub host_name: String,
    pub text_full: bool,
}

/// H→C: the pairing secret did not match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthFail {
    pub reason: String,
}

/// C→H: relative pointer motion. Fractional and negative deltas are expected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub dx: f64,
    pub dy: f64,
}

/// C→H: a mouse button transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub b: MouseButton,
    pub down: bool,
}

/// C→H: relative scroll motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scroll {
    pub dx: f64,
    pub dy: f64,
    pub finish: bool,
}

/// C→H: an evdev-style key transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub code: u32,
    pub down: bool,
}

/// C→H: a UTF-8 string to type on the Host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
}

/// C→H: a media key press.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    pub action: MediaAction,
}

/// C→H: heartbeat request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub id: u64,
    pub ts: u64,
}

/// H→C: heartbeat answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pong {
    pub id: u64,
    pub ts: u64,
}

/// C→H: ask to take over an occupied Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Takeover {
    pub request: bool,
}

/// H→C: another Client took the Session over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evicted {
    pub reason: String,
}

/// H→C: the Host already has a Session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Busy {
    pub reason: String,
}

/// Either direction: a protocol-level failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Error {
    pub code: String,
    pub message: String,
}

/// Either direction: an orderly Session end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bye {
    pub code: String,
    pub message: String,
}

/// One protocol 1 wire message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Message {
    Auth(Auth),
    AuthFail(AuthFail),
    AuthOk(AuthOk),
    Busy(Busy),
    Button(Button),
    Bye(Bye),
    Challenge(Challenge),
    Error(Error),
    Evicted(Evicted),
    Hello(Hello),
    HelloOk(HelloOk),
    Key(Key),
    Media(Media),
    Move(Move),
    Pair(Pair),
    PairResult(PairResult),
    Ping(Ping),
    Pong(Pong),
    Scroll(Scroll),
    Takeover(Takeover),
    Text(Text),
}

impl Message {
    /// The wire `t` value for this message.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Auth(_) => "auth",
            Self::AuthFail(_) => "auth_fail",
            Self::AuthOk(_) => "auth_ok",
            Self::Busy(_) => "busy",
            Self::Button(_) => "button",
            Self::Bye(_) => "bye",
            Self::Challenge(_) => "challenge",
            Self::Error(_) => "error",
            Self::Evicted(_) => "evicted",
            Self::Hello(_) => "hello",
            Self::HelloOk(_) => "hello_ok",
            Self::Key(_) => "key",
            Self::Media(_) => "media",
            Self::Move(_) => "move",
            Self::Pair(_) => "pair",
            Self::PairResult(_) => "pair_result",
            Self::Ping(_) => "ping",
            Self::Pong(_) => "pong",
            Self::Scroll(_) => "scroll",
            Self::Takeover(_) => "takeover",
            Self::Text(_) => "text",
        }
    }

    /// Encode this message as one JSON text frame.
    pub fn encode(&self) -> Result<String, ProtocolError> {
        serde_json::to_string(self).map_err(|error| ProtocolError::Serialization(error.to_string()))
    }
}

/// Decode one JSON text frame into a typed message.
///
/// Unknown fields are ignored so that newer peers can add data without
/// breaking older parsers. Unknown message types and malformed envelopes are
/// reported as errors, never panics.
pub fn decode(frame: &str) -> Result<Message, ProtocolError> {
    let value: serde_json::Value = serde_json::from_str(frame)
        .map_err(|error| ProtocolError::MalformedEnvelope(error.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| ProtocolError::MalformedEnvelope("envelope is not a JSON object".into()))?;
    let type_name = object
        .get("t")
        .ok_or_else(|| ProtocolError::MalformedEnvelope("envelope has no `t`".into()))?
        .as_str()
        .ok_or_else(|| ProtocolError::MalformedEnvelope("`t` is not a string".into()))?;

    if !MESSAGE_TYPES.contains(&type_name) {
        return Err(ProtocolError::UnknownMessageType(type_name.to_owned()));
    }

    serde_json::from_value(value)
        .map_err(|error| ProtocolError::MalformedEnvelope(error.to_string()))
}

/// The result of comparing protocol majors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionMismatch {
    /// The version this build speaks.
    pub ours: u16,
    /// The version the peer announced.
    pub theirs: u16,
}

impl VersionMismatch {
    /// A message suitable for showing to the user, then closing the Session.
    pub fn reason(&self) -> String {
        format!(
            "incompatible protocol version {} (this build speaks {}); update Wandpad",
            self.theirs, self.ours
        )
    }
}

impl fmt::Display for VersionMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.reason())
    }
}

impl std::error::Error for VersionMismatch {}

/// Negotiate the protocol major from a peer's `hello`.
///
/// Detection only: closing the connection is the Session loop's job.
pub fn negotiate_version(theirs: u16) -> Result<(), VersionMismatch> {
    if theirs == PROTO_VERSION {
        Ok(())
    } else {
        Err(VersionMismatch {
            ours: PROTO_VERSION,
            theirs,
        })
    }
}

/// A decoding or encoding failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// The frame was not the expected JSON envelope or a known message was
    /// missing or had the wrong field types.
    MalformedEnvelope(String),
    /// The envelope named a message type this build does not implement.
    UnknownMessageType(String),
    /// A message could not be serialised. This indicates a bug in the models,
    /// not bad input.
    Serialization(String),
}

impl ProtocolError {
    /// The wire `error` message to send to the peer for this failure.
    pub fn to_error_message(&self) -> Error {
        match self {
            Self::MalformedEnvelope(reason) => Error {
                code: "bad_message".to_owned(),
                message: format!("malformed envelope: {reason}"),
            },
            Self::UnknownMessageType(type_name) => Error {
                code: "unknown_type".to_owned(),
                message: format!("unknown message type: {type_name}"),
            },
            Self::Serialization(reason) => Error {
                code: "internal".to_owned(),
                message: format!("serialisation failed: {reason}"),
            },
        }
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedEnvelope(reason) => write!(formatter, "malformed envelope: {reason}"),
            Self::UnknownMessageType(type_name) => {
                write!(formatter, "unknown message type: {type_name}")
            }
            Self::Serialization(reason) => write!(formatter, "serialisation failed: {reason}"),
        }
    }
}

impl std::error::Error for ProtocolError {}
