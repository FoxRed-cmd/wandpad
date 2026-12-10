//! The Clients page's projection, driven only by core state and deltas.

use std::path::PathBuf;

use wandpad_window_core::bridge::CommandResult;
use wandpad_window_core::protocol::{Capability, PairingView, ServerMessage};
use wandpad_window_core::state::HostState;
use wandpad_window_core::viewmodels::clients::ClientsViewModel;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../protocol/ipc/fixtures")
        .join(name)
}

fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).unwrap_or_else(|error| panic!("read {name}: {error}"))
}

fn snapshot_message(revision: u64) -> ServerMessage {
    let mut message: ServerMessage = serde_json::from_str(&fixture_text("snapshot.json")).unwrap();
    if let ServerMessage::Snapshot {
        revision: current, ..
    } = &mut message
    {
        *current = revision;
    }
    message
}

fn snapshot_state() -> HostState {
    let mut state = HostState::new();
    assert!(state.apply(&snapshot_message(7)));
    state
}

fn delta(name: &str, revision: u64) -> ServerMessage {
    let value: serde_json::Value = serde_json::from_str(&fixture_text(name)).unwrap();
    let mut value = value;
    value["revision"] = serde_json::Value::from(revision);
    serde_json::from_value(value).unwrap()
}

fn view() -> ClientsViewModel {
    let mut view = ClientsViewModel::new();
    view.apply_state(&snapshot_state());
    view
}

#[test]
fn a_snapshot_lists_every_pairing_with_labels_and_connected_state() {
    let view = view();
    assert!(view.has_pairings());
    assert!(!view.is_empty());

    let entry = &view.entries()[0];
    assert_eq!(entry.id, "pair-1");
    assert_eq!(entry.name, "Phone A");
    assert!(entry.connected);
    assert_eq!(entry.state_label(), "Connected");
    assert_eq!(entry.capabilities, ["pointer", "keyboard"]);
    assert_eq!(entry.capability_summary(), "pointer, keyboard");
}

#[test]
fn a_pairings_delta_replaces_the_rows_and_tracks_live_connection_state() {
    let mut view = view();
    let mut state = snapshot_state();
    assert!(state.apply(&delta("pairings_changed.json", 12)));
    view.apply_state(&state);

    let entry = &view.entries()[0];
    assert_eq!(entry.id, "pair-1");
    assert!(
        !entry.connected,
        "the delta says the phone is not connected"
    );
    assert_eq!(entry.state_label(), "Paired");
    assert_eq!(
        entry.capabilities,
        ["pointer", "keyboard", "media"],
        "every capability label comes from the shared formatter"
    );
}

#[test]
fn an_empty_list_has_a_clear_explanation() {
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::PairingsChanged {
        proto: 1,
        revision: 13,
        pairings: Vec::new(),
    }));
    let mut view = ClientsViewModel::new();
    view.apply_state(&state);

    assert!(view.is_empty());
    assert!(!view.has_pairings());
    assert!(view.entries().is_empty());
    assert_eq!(view.empty_state_title(), "No paired Clients yet");
    assert!(
        view.empty_state_text()
            .contains("after it is paired from the Pair page")
    );
}

#[test]
fn revoke_is_two_step_and_confirm_takes_exactly_one_pairing() {
    let mut view = view();

    assert!(view.request_revoke("pair-1"));
    assert_eq!(view.pending_revoke_id(), Some("pair-1"));
    assert_eq!(
        view.pending_revoke().map(|pairing| pairing.name.as_str()),
        Some("Phone A")
    );

    assert_eq!(view.confirm_revoke(), Some("pair-1".to_owned()));
    assert_eq!(view.pending_revoke_id(), None);
    assert_eq!(
        view.confirm_revoke(),
        None,
        "a confirmation is never sent twice"
    );
}

#[test]
fn cancelling_revoke_changes_nothing() {
    let mut view = view();
    assert!(view.request_revoke("pair-1"));
    view.cancel_revoke();

    assert_eq!(view.pending_revoke_id(), None);
    assert!(!view.has_pending_revoke());
    assert_eq!(view.confirm_revoke(), None);
}

#[test]
fn a_revoke_for_an_unknown_pairing_is_refused_locally() {
    let mut view = view();
    assert!(!view.request_revoke("pair-does-not-exist"));
    assert_eq!(view.pending_revoke_id(), None);
}

#[test]
fn a_pending_revoke_is_cleared_when_the_pairing_disappears() {
    let mut view = view();
    assert!(view.request_revoke("pair-1"));
    assert!(view.has_pending_revoke());

    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::PairingsChanged {
        proto: 1,
        revision: 14,
        pairings: Vec::new(),
    }));
    view.apply_state(&state);

    assert!(view.is_empty());
    assert_eq!(
        view.pending_revoke_id(),
        None,
        "the confirmation must not outlive the Pairing"
    );
    assert_eq!(view.confirm_revoke(), None);
}

#[test]
fn pairings_with_no_capabilities_say_so() {
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::PairingsChanged {
        proto: 1,
        revision: 15,
        pairings: vec![PairingView {
            id: "pair-2".to_owned(),
            name: "Phone C".to_owned(),
            capabilities: Vec::<Capability>::new(),
            connected: false,
        }],
    }));
    let mut view = ClientsViewModel::new();
    view.apply_state(&state);

    let entry = &view.entries()[0];
    assert!(entry.capabilities.is_empty());
    assert_eq!(entry.capability_summary(), "No capabilities");
}

#[test]
fn a_refused_revoke_is_shown_from_its_code() {
    let mut view = view();
    view.record_result(CommandResult::Refused {
        code: "pairing_not_found".to_owned(),
        message: "that Pairing is no longer saved".to_owned(),
    });

    assert!(view.has_failure());
    assert_eq!(
        view.failure().map(|notice| notice.code.as_str()),
        Some("pairing_not_found")
    );
    assert!(view.failure_text().unwrap().contains("no longer paired"));

    view.record_result(CommandResult::Ok);
    assert!(!view.has_failure());
}

#[test]
fn commands_without_a_live_host_and_timeouts_become_failures() {
    let mut view = view();
    view.record_result(CommandResult::NotAvailable);
    assert_eq!(
        view.failure().map(|notice| notice.code.as_str()),
        Some("host_not_running")
    );

    view.record_result(CommandResult::Timeout);
    assert_eq!(
        view.failure_text().as_deref(),
        Some("The Host did not answer in time.")
    );

    view.clear_failure();
    assert!(!view.has_failure());
}
