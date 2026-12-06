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

/// Wire `error.code` values.
pub mod error_code {
    /// The frame was not valid JSON for protocol 1.
    pub const BAD_MESSAGE: &str = "bad_message";
    /// The envelope named an unknown message type.
    pub const UNKNOWN_TYPE: &str = "unknown_type";
    /// The frame exceeded the Session's message limit.
    pub const FRAME_TOO_LARGE: &str = "frame_too_large";
    /// The first frame was not `hello`.
    pub const EXPECTED_HELLO: &str = "expected_hello";
    /// After `hello`, the Client sent neither `pair` nor `auth`.
    pub const EXPECTED_AUTH: &str = "expected_auth";
    /// The Pairing did not include this Command's Capability.
    pub const CAPABILITY_DENIED: &str = "capability_denied";
    /// The peer speaks a different protocol major.
    pub const VERSION_MISMATCH: &str = "version_mismatch";
    /// The Client sent a message the active Session does not accept.
    pub const UNEXPECTED_MESSAGE: &str = "unexpected_message";
    /// No `hello` arrived before the handshake deadline.
    pub const HANDSHAKE_TIMEOUT: &str = "handshake_timeout";
    /// A `text` Command is longer than the Host accepts in one frame. This is
    /// a recoverable per-Command error: the Session stays open.
    pub const TEXT_TOO_LONG: &str = "text_too_long";
    /// The Host could not realize a Command; the Session stays open.
    pub const INJECTION_FAILED: &str = "injection_failed";
}

/// Define the wire message enum, its type-name list and its type lookup from a
/// single declaration. Adding a message means adding one line to the invocation
/// below; the enum variant, `MESSAGE_TYPES` and `type_name` all follow.
macro_rules! message_enum {
    ($($variant:ident($payload:ty) => $name:literal),* $(,)?) => {
        /// Every message type in protocol 1, in the order used by
        /// `protocol/messages.json`.
        pub const MESSAGE_TYPES: &[&str] = &[$($name),*];

        /// One protocol 1 wire message.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "t")]
        pub enum Message {
            $(
                #[serde(rename = $name)]
                $variant($payload),
            )*
        }

        impl Message {
            /// The wire `t` value for this message.
            pub fn type_name(&self) -> &'static str {
                match self {
                    $(Self::$variant(_) => $name,)*
                }
            }

            /// Encode this message as one JSON text frame.
            ///
            /// These plain data models can always be serialised; the call
            /// cannot fail in practice.
            pub fn encode(&self) -> String {
                serde_json::to_string(self)
                    .expect("protocol messages always serialise as JSON")
            }
        }
    };
}

/// A capability granted to a Pairing (spec section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Mouse,
    Keyboard,
    Media,
}

impl Capability {
    /// The lower-case name shown in the Host window.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mouse => "mouse",
            Self::Keyboard => "keyboard",
            Self::Media => "media",
        }
    }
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

impl MediaAction {
    /// Every action with its exact `action` wire value, in protocol order.
    ///
    /// The contract tests and the Session parser use this one table so the six
    /// `(action, wire)` pairs are not repeated in three places.
    pub const WIRE: [(&'static str, Self); 6] = [
        ("play_pause", Self::PlayPause),
        ("next", Self::Next),
        ("prev", Self::Prev),
        ("volume_up", Self::VolumeUp),
        ("volume_down", Self::VolumeDown),
        ("mute", Self::Mute),
    ];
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
    /// What the chosen input backend can inject. Absent from older Hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<Capability>>,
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

/// H→C: the Host's full-text capability changed while the Session is open.
///
/// `hello_ok` carries the value at handshake time; this message keeps the
/// Client truthful when a grant is made, denied, lost or suspended by the
/// lock screen. The field is `v` so the payload stays a single boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFullUpdate {
    pub v: bool,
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

/// A stable code for why a Session was evicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvictionReason {
    /// Another Client took over after the Host window allowed it.
    Takeover,
    /// The same Pairing reconnected and superseded its stale Session.
    Reconnected,
}

/// H→C: another Client took the Session over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evicted {
    pub reason: String,
    /// The typed cause; `reason` is only for display.
    pub reason_code: EvictionReason,
}

/// A stable code for a `busy` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusyReason {
    /// Another Session owns the Host; a takeover may be requested.
    InUse,
    /// A takeover request is waiting for the Host window.
    Waiting,
    /// The request was denied, rate-limited or timed out.
    Denied,
}

/// H→C: the Host already has a Session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Busy {
    pub reason: String,
    /// The typed state the Client shows; `reason` is only for display.
    pub reason_code: BusyReason,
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

message_enum! {
    Auth(Auth) => "auth",
    AuthFail(AuthFail) => "auth_fail",
    AuthOk(AuthOk) => "auth_ok",
    Busy(Busy) => "busy",
    Button(Button) => "button",
    Bye(Bye) => "bye",
    Challenge(Challenge) => "challenge",
    Error(Error) => "error",
    Evicted(Evicted) => "evicted",
    Hello(Hello) => "hello",
    HelloOk(HelloOk) => "hello_ok",
    Key(Key) => "key",
    Media(Media) => "media",
    Move(Move) => "move",
    Pair(Pair) => "pair",
    PairResult(PairResult) => "pair_result",
    Ping(Ping) => "ping",
    Pong(Pong) => "pong",
    Scroll(Scroll) => "scroll",
    Takeover(Takeover) => "takeover",
    Text(Text) => "text",
    TextFull(TextFullUpdate) => "text_full",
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
/// A mismatch carries an explicit close decision; the transport sends the
/// error and closes the connection.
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

/// A decoding failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// The frame was not the expected JSON envelope or a known message was
    /// missing or had the wrong field types.
    MalformedEnvelope(String),
    /// The envelope named a message type this build does not implement.
    UnknownMessageType(String),
}

impl ProtocolError {
    /// The wire `error` message to send to the peer for this failure.
    pub fn to_error_message(&self) -> Error {
        match self {
            Self::MalformedEnvelope(reason) => Error {
                code: error_code::BAD_MESSAGE.to_owned(),
                message: format!("malformed envelope: {reason}"),
            },
            Self::UnknownMessageType(type_name) => Error {
                code: error_code::UNKNOWN_TYPE.to_owned(),
                message: format!("unknown message type: {type_name}"),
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
        }
    }
}

impl std::error::Error for ProtocolError {}

/// What the transport must do after the protocol boundary rejects a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    /// Send the accompanying `error` frame, then close the connection.
    AfterError,
}

/// A rejected frame as the protocol boundary reports it: the wire `error` to
/// send and the explicit decision to close the connection afterwards.
///
/// The protocol layer only makes the decision; the transport performs the
/// send and the close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// The wire `error` frame to send to the peer.
    pub error: Error,
    /// The transport must send [`Rejection::error`] and then close.
    pub close: CloseDecision,
}

impl From<ProtocolError> for Rejection {
    fn from(failure: ProtocolError) -> Self {
        Self {
            error: failure.to_error_message(),
            close: CloseDecision::AfterError,
        }
    }
}

impl From<VersionMismatch> for Rejection {
    fn from(mismatch: VersionMismatch) -> Self {
        Self {
            error: Error {
                code: error_code::VERSION_MISMATCH.to_owned(),
                message: mismatch.reason(),
            },
            close: CloseDecision::AfterError,
        }
    }
}
