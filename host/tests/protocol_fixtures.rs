//! The Host side of the shared protocol fixtures in `protocol/fixtures`.

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

const PROTO_VERSION: u64 = 1;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../protocol/fixtures")
}

fn fixtures() -> Vec<(String, Value)> {
    let mut fixtures: Vec<_> = fs::read_dir(fixtures_dir())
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

#[test]
fn every_fixture_carries_a_message_type() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no protocol fixtures found");

    for (name, value) in &fixtures {
        let message_type = value.get("t").and_then(Value::as_str).unwrap_or_default();
        assert!(
            !message_type.is_empty(),
            "{name} must have a non-empty string `t`"
        );
    }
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
        Some(PROTO_VERSION)
    );
}
