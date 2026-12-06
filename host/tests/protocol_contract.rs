//! The typed Host side of the shared protocol contract in `protocol/`.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use wandpad::proto::{self, CloseDecision, Message, PROTO_VERSION, ProtocolError, Rejection};

fn protocol_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../protocol")
}

fn fixture_texts() -> Vec<(String, String)> {
    let mut fixtures: Vec<_> = fs::read_dir(protocol_dir().join("fixtures"))
        .expect("read protocol fixtures directory")
        .map(|entry| entry.expect("read fixture entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .map(|path| {
            let name = path
                .file_name()
                .expect("fixture has a file name")
                .to_string_lossy()
                .into_owned();
            let text = fs::read_to_string(&path).expect("read fixture");
            (name, text)
        })
        .collect();
    fixtures.sort_by(|left, right| left.0.cmp(&right.0));
    fixtures
}

fn indexed_message_types() -> Vec<String> {
    let text = fs::read_to_string(protocol_dir().join("messages.json"))
        .expect("read protocol/messages.json");
    let index: Value = serde_json::from_str(&text).expect("protocol/messages.json is valid JSON");
    index
        .get("messages")
        .and_then(Value::as_array)
        .expect("protocol/messages.json has a `messages` array")
        .iter()
        .map(|value| {
            value
                .as_str()
                .expect("every indexed message type is a string")
                .to_owned()
        })
        .collect()
}

#[test]
fn typed_message_types_match_the_shared_index() {
    assert_eq!(
        proto::MESSAGE_TYPES,
        indexed_message_types().as_slice(),
        "the typed models and protocol/messages.json must list the same types"
    );
}

#[test]
fn hello_negotiates_protocol_version_one() {
    let hello = proto::decode(
        &fs::read_to_string(protocol_dir().join("fixtures/hello.json")).expect("read hello.json"),
    )
    .expect("hello fixture decodes");

    let Message::Hello(hello) = hello else {
        panic!("hello fixture decodes as a hello message");
    };
    assert_eq!(hello.proto, PROTO_VERSION);
    assert_eq!(proto::negotiate_version(hello.proto), Ok(()));
}

#[test]
fn a_different_major_asks_the_user_to_update_wandpad() {
    let mismatch = proto::negotiate_version(PROTO_VERSION + 1).expect_err("major mismatch");
    assert_eq!(mismatch.ours, PROTO_VERSION);
    assert_eq!(mismatch.theirs, PROTO_VERSION + 1);

    let reason = mismatch.reason();
    assert!(reason.contains("update Wandpad"), "reason was: {reason}");
    assert!(
        reason.contains(&(PROTO_VERSION + 1).to_string()),
        "reason was: {reason}"
    );
    assert!(
        reason.contains(&PROTO_VERSION.to_string()),
        "reason was: {reason}"
    );
}

#[test]
fn unknown_message_types_produce_a_typed_error_without_panicking() {
    let error = proto::decode(r#"{"t":"hologram","beam":true}"#).expect_err("unknown type");
    assert_eq!(
        error,
        ProtocolError::UnknownMessageType("hologram".to_owned())
    );
}

#[test]
fn malformed_envelopes_produce_a_typed_error_without_panicking() {
    let malformed = [
        "",
        "not json",
        "[]",
        "null",
        r#"{}"#,
        r#"{"t":42}"#,
        r#"{"t":"move"}"#,
        r#"{"t":"move","dx":"left","dy":0}"#,
        r#"{"t":"button","b":"thumbs","down":true}"#,
    ];

    for frame in malformed {
        let error = proto::decode(frame).expect_err(frame);
        assert!(
            matches!(error, ProtocolError::MalformedEnvelope(_)),
            "{frame} produced {error:?}"
        );
    }
}

#[test]
fn protocol_failures_produce_valid_error_messages() {
    let failures = [
        proto::decode(r#"{"t":"hologram"}"#).expect_err("unknown type"),
        proto::decode(r#"{"t":"move"}"#).expect_err("malformed move"),
        proto::decode("not json").expect_err("malformed envelope"),
    ];

    for failure in failures {
        let error = failure.to_error_message();
        assert!(!error.code.is_empty(), "error code must not be empty");
        assert!(!error.message.is_empty(), "error message must not be empty");

        let frame = Message::Error(error).encode();
        assert!(
            matches!(proto::decode(&frame), Ok(Message::Error(_))),
            "error message decodes back: {frame}"
        );
    }
}

#[test]
fn rejected_decode_failures_produce_an_error_and_a_close_decision() {
    let failures = [
        proto::decode(r#"{"t":"hologram","beam":true}"#).expect_err("unknown type"),
        proto::decode(r#"{"t":"move"}"#).expect_err("malformed move"),
        proto::decode("not json").expect_err("malformed envelope"),
    ];

    for failure in failures {
        let rejection = Rejection::from(failure);
        assert_eq!(rejection.close, CloseDecision::AfterError);
        assert!(!rejection.error.code.is_empty());
        assert!(!rejection.error.message.is_empty());

        let frame = Message::Error(rejection.error).encode();
        assert!(matches!(proto::decode(&frame), Ok(Message::Error(_))));
    }
}

#[test]
fn a_different_major_produces_an_update_wandpad_error_and_a_close_decision() {
    let mismatch = proto::negotiate_version(PROTO_VERSION + 1).expect_err("major mismatch");
    let rejection = Rejection::from(mismatch);

    assert_eq!(rejection.close, CloseDecision::AfterError);
    assert_eq!(rejection.error.code, "version_mismatch");
    assert!(
        rejection.error.message.contains("update Wandpad"),
        "error was: {}",
        rejection.error.message
    );
    assert!(
        rejection
            .error
            .message
            .contains(&(PROTO_VERSION + 1).to_string()),
        "error was: {}",
        rejection.error.message
    );

    let frame = Message::Error(rejection.error).encode();
    assert!(matches!(proto::decode(&frame), Ok(Message::Error(_))));
}

#[test]
fn unknown_fields_are_ignored_so_new_fields_do_not_break_old_parsers() {
    let frame = json!({
        "t": "hello",
        "proto": 1,
        "client_name": "Pixel 9",
        "version": "0.1.0",
        "platform": "android",
        "future_field": {"nested": ["anything"]}
    })
    .to_string();

    let message = proto::decode(&frame).expect("unknown fields are tolerated");
    assert!(matches!(message, Message::Hello(_)));
    assert_eq!(message.type_name(), "hello");
}

#[test]
fn media_actions_round_trip_the_shared_fixture_and_every_action() {
    let text =
        fs::read_to_string(protocol_dir().join("fixtures/media.json")).expect("read media.json");
    let Message::Media(fixture) = proto::decode(&text).expect("media fixture decodes") else {
        panic!("media fixture is a media message");
    };
    assert_eq!(fixture.action, proto::MediaAction::PlayPause);

    for (action, wire) in [
        (proto::MediaAction::PlayPause, "play_pause"),
        (proto::MediaAction::Next, "next"),
        (proto::MediaAction::Prev, "prev"),
        (proto::MediaAction::VolumeUp, "volume_up"),
        (proto::MediaAction::VolumeDown, "volume_down"),
        (proto::MediaAction::Mute, "mute"),
    ] {
        let frame = Message::Media(proto::Media { action }).encode();
        assert_eq!(frame, format!(r#"{{"t":"media","action":"{wire}"}}"#));
        let Message::Media(decoded) = proto::decode(&frame).expect("media frame decodes") else {
            panic!("{frame} decodes as media");
        };
        assert_eq!(decoded.action, action);
    }
}

#[test]
fn every_fixture_round_trips_through_typed_messages() {
    for (name, text) in fixture_texts() {
        let original: Value =
            serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name} is JSON: {error}"));

        let message =
            proto::decode(&text).unwrap_or_else(|error| panic!("{name} decodes: {error}"));
        let encoded = message.encode();
        let encoded_value: Value = serde_json::from_str(&encoded)
            .unwrap_or_else(|error| panic!("{name} re-encodes as JSON: {error}"));

        assert_eq!(encoded_value, original, "{name} round-trips unchanged");

        let decoded_again =
            proto::decode(&encoded).unwrap_or_else(|error| panic!("{name} decodes twice: {error}"));
        assert_eq!(decoded_again, message, "{name} decodes stably");
    }
}
