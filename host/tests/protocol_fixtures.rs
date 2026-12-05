//! The Host side of the shared protocol fixtures in `protocol/`.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;
use wandpad::proto::PROTO_VERSION;

fn protocol_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../protocol")
}

fn fixtures() -> Vec<(String, Value)> {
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
            let value: Value = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{name} is valid JSON: {error}"));
            (name, value)
        })
        .collect();
    fixtures.sort_by(|left, right| left.0.cmp(&right.0));
    fixtures
}

fn message_type(fixture: &(String, Value)) -> &str {
    let (name, value) = fixture;
    value
        .get("t")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{name} must have a string `t`"))
}

fn indexed_message_types() -> BTreeSet<String> {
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
fn every_fixture_is_named_after_its_message_type() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no protocol fixtures found");

    for fixture in &fixtures {
        let (name, _) = fixture;
        assert_eq!(name, &format!("{}.json", message_type(fixture)));
    }
}

#[test]
fn fixtures_cover_exactly_the_indexed_message_types() {
    let actual: BTreeSet<_> = fixtures()
        .iter()
        .map(|fixture| message_type(fixture).to_owned())
        .collect();

    assert_eq!(actual, indexed_message_types());
}

#[test]
fn hello_fixture_carries_the_current_protocol_version() {
    let (_, hello) = fixtures()
        .into_iter()
        .find(|(name, _)| name == "hello.json")
        .expect("hello.json exists");

    assert_eq!(hello.get("t").and_then(Value::as_str), Some("hello"));
    assert_eq!(
        hello.get("proto").and_then(Value::as_u64),
        Some(u64::from(PROTO_VERSION))
    );
}
