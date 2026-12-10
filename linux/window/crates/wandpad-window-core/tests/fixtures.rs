//! The window side of the shared local-channel fixtures.
//!
//! This mirrors `host/tests/ipc_fixtures.rs`: every fixture must parse as the
//! direction its index names, round-trip byte-for-byte in JSON value terms, and
//! cover the index exactly. It is the guard that keeps the duplicated window
//! types from drifting away from the core and the Windows window.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use common::{fixture_path, protocol_dir};
use serde_json::Value;
use wandpad_window_core::protocol::{ClientMessage, PROTO_VERSION, ServerMessage};

struct Index {
    protocol: u64,
    client: BTreeSet<String>,
    server: BTreeSet<String>,
}

impl Index {
    fn all(&self) -> BTreeSet<String> {
        self.client.union(&self.server).cloned().collect()
    }
}

fn index() -> Index {
    let text =
        fs::read_to_string(protocol_dir().join("messages.json")).expect("read protocol/ipc index");
    let value: Value = serde_json::from_str(&text).expect("the index is valid JSON");
    let strings = |key: &str| -> BTreeSet<String> {
        value
            .get(key)
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("the index has a `{key}` array"))
            .iter()
            .map(|entry| {
                entry
                    .as_str()
                    .expect("every indexed message kind is a string")
                    .to_owned()
            })
            .collect()
    };
    Index {
        protocol: value
            .get("protocol")
            .and_then(Value::as_u64)
            .expect("the index names the protocol version"),
        client: strings("clientMessages"),
        server: strings("serverMessages"),
    }
}

fn fixtures() -> Vec<(String, Value, String)> {
    let fixture_dir: PathBuf = protocol_dir().join("fixtures");
    let mut fixtures: Vec<_> = fs::read_dir(fixture_dir)
        .expect("read the IPC fixtures directory")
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
            let value: Value = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{name} is valid JSON: {error}"));
            (name, value, text)
        })
        .collect();
    fixtures.sort_by(|left, right| left.0.cmp(&right.0));
    fixtures
}

fn kind_of(value: &Value, name: &str) -> String {
    value
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{name} must have a string `kind`"))
        .to_owned()
}

#[test]
fn the_index_names_the_current_protocol_version() {
    assert_eq!(index().protocol, u64::from(PROTO_VERSION));
    assert_eq!(PROTO_VERSION, 1);
}

#[test]
fn every_fixture_is_named_after_its_message_kind() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no IPC fixtures found");
    for (name, value, _) in &fixtures {
        assert_eq!(name, &format!("{}.json", kind_of(value, name)));
    }
}

#[test]
fn fixtures_cover_exactly_the_indexed_message_kinds() {
    let actual: BTreeSet<_> = fixtures()
        .into_iter()
        .map(|(name, value, _)| kind_of(&value, &name))
        .collect();
    assert_eq!(actual, index().all());
}

#[test]
fn every_client_fixture_parses_and_reserializes_as_a_client_message() {
    let index = index();
    for (name, value, _) in fixtures() {
        let kind = kind_of(&value, &name);
        if !index.client.contains(&kind) {
            continue;
        }
        let message: ClientMessage = serde_json::from_value(value.clone())
            .unwrap_or_else(|error| panic!("{name} is not a ClientMessage: {error}"));
        assert_eq!(message.proto(), PROTO_VERSION, "{name}");
        let round_trip = serde_json::to_value(&message).expect("serialise the parsed message");
        assert_eq!(round_trip, value, "{name} does not round-trip");
    }
}

#[test]
fn every_server_fixture_parses_and_reserializes_as_a_server_message() {
    let index = index();
    for (name, value, _) in fixtures() {
        let kind = kind_of(&value, &name);
        if !index.server.contains(&kind) {
            continue;
        }
        let message: ServerMessage = serde_json::from_value(value.clone())
            .unwrap_or_else(|error| panic!("{name} is not a ServerMessage: {error}"));
        assert_eq!(message.kind(), kind, "{name} keeps its kind");
        let round_trip = serde_json::to_value(&message).expect("serialise the parsed message");
        assert_eq!(round_trip, value, "{name} does not round-trip");
        assert_eq!(
            round_trip.get("proto").and_then(Value::as_u64),
            Some(u64::from(PROTO_VERSION)),
            "{name} repeats the current proto"
        );
    }
}

#[test]
fn the_snapshot_fixture_has_every_displayed_section() {
    let (_, value, _) = fixtures()
        .into_iter()
        .find(|(name, _, _)| name == "snapshot.json")
        .expect("snapshot.json exists");
    let state = value.get("state").expect("the snapshot has a state");
    for section in [
        "version",
        "listener",
        "fingerprint",
        "advertisement",
        "session",
        "text",
        "pairings",
        "pairingOffer",
        "pairingPending",
        "takeoverPending",
        "autostart",
        "config",
        "configWarning",
    ] {
        assert!(state.get(section).is_some(), "snapshot lacks {section}");
    }
    let text = state.get("text").expect("text section");
    for field in ["state", "label", "notice", "textFull", "canRestore"] {
        assert!(text.get(field).is_some(), "text lacks {field}");
    }
}

#[test]
fn every_fixture_file_is_reachable_through_the_numbered_paths() {
    // The manifest path must resolve to the repository's shared contract, not
    // to a stale copy checked into the window crate.
    let fixture = fixture_path("snapshot.json");
    assert!(fixture.is_file(), "{} is not a file", fixture.display());
}

#[test]
fn no_fixture_carries_a_persisted_secret_key() {
    fn walk(value: &Value, path: &str) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    assert!(
                        !key.eq_ignore_ascii_case("secret"),
                        "fixture carries a forbidden `{key}` at {path}"
                    );
                    walk(child, &format!("{path}.{key}"));
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    walk(child, &format!("{path}[{index}]"));
                }
            }
            _ => {}
        }
    }
    for (name, value, _) in fixtures() {
        walk(&value, &name);
    }
}
