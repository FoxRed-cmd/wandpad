//! The takeover consent projection, driven only by core state and deltas.

use std::path::PathBuf;

use wandpad_window_core::bridge::CommandResult;
use wandpad_window_core::protocol::{ServerMessage, TakeoverDecision};
use wandpad_window_core::state::HostState;
use wandpad_window_core::viewmodels::takeover::{TakeoverAction, TakeoverViewModel};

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

fn state_with_decision(id: &str, allowed: bool, reason: Option<&str>) -> HostState {
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::TakeoverDecided {
        proto: 1,
        revision: 17,
        id: id.to_owned(),
        client_name: "Phone B".to_owned(),
        allowed,
        reason: reason.map(str::to_owned),
    }));
    state
}

fn pending_view() -> TakeoverViewModel {
    let mut view = TakeoverViewModel::new();
    view.apply_state(&snapshot_state());
    view
}

#[test]
fn a_snapshot_names_the_pending_request() {
    let view = pending_view();
    let pending = view.pending().expect("the fixture has a pending takeover");

    assert!(view.has_pending());
    assert_eq!(view.pending_id(), Some("takeover-1"));
    assert_eq!(pending.requester, "Phone B");
    assert_eq!(pending.active_client, "Phone A");
    assert_eq!(pending.remote, "192.168.1.11");
    assert_eq!(pending.expires_in_secs, 29);
    assert_eq!(pending.expires_at_unix_ms, 1_765_000_030_000);
    assert!(!view.has_decision());
}

#[test]
fn a_live_delta_replaces_and_then_clears_the_pending_request() {
    let mut view = TakeoverViewModel::new();
    let mut state = snapshot_state();
    assert!(state.apply(&delta("takeover_pending_changed.json", 16)));
    view.apply_state(&state);
    assert_eq!(view.pending_id(), Some("takeover-1"));

    assert!(state.apply(&ServerMessage::TakeoverPendingChanged {
        proto: 1,
        revision: 18,
        pending: None,
    }));
    view.apply_state(&state);
    assert!(!view.has_pending());
    assert_eq!(view.pending_id(), None);
}

#[test]
fn allow_and_deny_carry_the_request_id() {
    let view = pending_view();

    assert_eq!(
        view.allow(),
        Some(TakeoverAction::Allow {
            id: "takeover-1".to_owned()
        })
    );
    assert_eq!(
        view.deny(None),
        Some(TakeoverAction::Deny {
            id: "takeover-1".to_owned(),
            reason: None,
        })
    );
    assert_eq!(
        view.deny(Some("not now")),
        Some(TakeoverAction::Deny {
            id: "takeover-1".to_owned(),
            reason: Some("not now".to_owned()),
        })
    );

    let empty = TakeoverViewModel::new();
    assert_eq!(empty.allow(), None);
    assert_eq!(empty.deny(None), None);
}

#[test]
fn a_decision_is_announced_once_by_request_id() {
    let mut view = TakeoverViewModel::new();
    let state = state_with_decision(
        "takeover-1",
        false,
        Some("the Host denied the takeover request"),
    );
    view.apply_state(&state);

    assert!(view.has_decision());
    assert!(
        !view.has_pending(),
        "the decision clears the pending request"
    );
    assert_eq!(
        view.decision().map(|decision| decision.id.as_str()),
        Some("takeover-1")
    );
    assert_eq!(
        view.decision().map(|decision| decision.allowed),
        Some(false)
    );

    let notice = view
        .take_decision_notice()
        .expect("the first decision is new");
    assert_eq!(notice.id, "takeover-1");
    assert!(!notice.allowed);
    assert_eq!(notice.text, "the Host denied the takeover request");
    assert_eq!(
        view.take_decision_notice(),
        None,
        "the decision is announced once"
    );

    // The core repeats its last decision with every refresh; that must not
    // produce a second notice.
    view.apply_state(&state);
    assert_eq!(view.take_decision_notice(), None);
}

#[test]
fn allowed_and_expired_decisions_keep_the_cores_reason() {
    let mut view = TakeoverViewModel::new();
    view.apply_state(&state_with_decision(
        "takeover-1",
        true,
        Some("taken over by Phone B"),
    ));
    let allowed = view.take_decision_notice().expect("allowed notice");
    assert!(allowed.allowed);
    assert_eq!(allowed.text, "taken over by Phone B");

    let mut view = TakeoverViewModel::new();
    view.apply_state(&state_with_decision(
        "takeover-1",
        false,
        Some("the takeover request expired"),
    ));
    assert!(!view.has_pending(), "expiry clears the pending request");
    let expired = view.take_decision_notice().expect("expired notice");
    assert!(!expired.allowed);
    assert_eq!(expired.id, "takeover-1");
    assert_eq!(expired.text, "the takeover request expired");
}

#[test]
fn a_new_decision_replaces_the_last_one() {
    let mut view = TakeoverViewModel::new();
    view.apply_state(&state_with_decision("takeover-1", false, Some("denied")));
    assert_eq!(
        view.take_decision_notice().map(|notice| notice.id),
        Some("takeover-1".to_owned())
    );

    view.apply_state(&state_with_decision("takeover-2", true, Some("allowed")));
    assert_eq!(
        view.decision().map(|decision| decision.id.as_str()),
        Some("takeover-2")
    );
    assert_eq!(
        view.take_decision_notice().map(|notice| notice.id),
        Some("takeover-2".to_owned())
    );
}

#[test]
fn a_refused_command_is_kept_as_text_and_cleared_by_success() {
    let mut view = pending_view();
    view.record_result(CommandResult::Refused {
        code: "takeover_not_waiting".to_owned(),
        message: "the takeover request is no longer waiting".to_owned(),
    });

    assert!(view.has_failure());
    assert_eq!(
        view.failure().map(|notice| notice.code.as_str()),
        Some("takeover_not_waiting")
    );
    assert!(
        view.failure_text().unwrap().contains("no longer waiting"),
        "a known code uses the window's wording"
    );

    view.record_result(CommandResult::Ok);
    assert!(!view.has_failure());
    assert_eq!(view.failure_text(), None);
}

#[test]
fn a_missing_connection_and_a_timeout_are_honest_failures() {
    let mut view = pending_view();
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

#[test]
fn a_later_request_can_follow_a_decision_without_losing_it() {
    // The core is the only place that pairs a pending request with its
    // decision. This guards the projection's own bookkeeping: applying a new
    // pending delta after a decision leaves both facts truthful.
    let mut state = state_with_decision("takeover-1", false, Some("denied"));
    let mut view = TakeoverViewModel::new();
    view.apply_state(&state);
    assert!(!view.has_pending());

    assert!(state.apply(&ServerMessage::TakeoverPendingChanged {
        proto: 1,
        revision: 20,
        pending: Some(wandpad_window_core::protocol::TakeoverPendingView {
            id: "takeover-2".to_owned(),
            requester: "Phone C".to_owned(),
            active_client: "Phone A".to_owned(),
            remote: "192.168.1.12".to_owned(),
            expires_in_secs: 30,
            expires_at_unix_ms: 1_765_000_040_000,
        }),
    }));
    view.apply_state(&state);
    assert_eq!(view.pending_id(), Some("takeover-2"));
    assert_eq!(
        view.decision(),
        Some(&TakeoverDecision {
            id: "takeover-1".to_owned(),
            client_name: "Phone B".to_owned(),
            allowed: false,
            reason: Some("denied".to_owned()),
        })
    );
}
