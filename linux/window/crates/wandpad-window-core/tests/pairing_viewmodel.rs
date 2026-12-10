//! The Pair page's projection, driven only by core state and deltas.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use wandpad_window_core::bridge::{CommandResult, CommandTicket};
use wandpad_window_core::protocol::{PairingOfferView, ServerMessage};
use wandpad_window_core::state::HostState;
use wandpad_window_core::viewmodels::pairing::{PairingCommands, PairingViewModel};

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

fn fixture_delta(name: &str, revision: u64) -> ServerMessage {
    let value: serde_json::Value = serde_json::from_str(&fixture_text(name)).unwrap();
    let mut value = value;
    value["revision"] = serde_json::Value::from(revision);
    serde_json::from_value(value).unwrap()
}

fn view_of(state: &HostState) -> PairingViewModel {
    let mut view = PairingViewModel::new();
    view.apply_state(state);
    view
}

fn decided(id: &str, approved: bool, reason_code: &str, reason: Option<&str>) -> ServerMessage {
    ServerMessage::PairingDecided {
        proto: 1,
        revision: 20,
        id: id.to_owned(),
        client_name: "Phone B".to_owned(),
        approved,
        reason_code: reason_code.to_owned(),
        reason: reason.map(str::to_owned),
    }
}

#[test]
fn a_snapshot_offer_shows_its_code_uri_and_manual_address() {
    let view = view_of(&snapshot_state());

    assert!(view.has_offer());
    assert_eq!(view.code(), "123456");
    assert_eq!(view.code_display(), "123 456");
    assert!(view.uri().starts_with("wandpad://pair?"));
    assert_eq!(view.host(), "192.168.1.10");
    assert_eq!(view.port(), 17321);
    assert_eq!(view.manual_address(), "192.168.1.10:17321");
    assert!(view.has_manual_address());
    assert_eq!(
        view.expires_at_unix_ms(),
        view.offer().unwrap().expires_at_unix_ms
    );
}

#[test]
fn a_pairing_offer_changed_delta_replaces_the_offer() {
    let mut state = snapshot_state();
    assert!(state.apply(&fixture_delta("pairing_offer_changed.json", 13)));

    let view = view_of(&state);
    assert!(view.has_offer());
    assert_eq!(view.code(), "123456");
    assert_eq!(view.expires_at_unix_ms(), 1_765_000_120_000);
    assert_eq!(view.manual_address(), "192.168.1.10:17321");
}

#[test]
fn the_countdown_is_derived_from_the_cores_absolute_expiry() {
    let mut view = view_of(&snapshot_state());
    let expiry = view.expires_at_unix_ms();

    assert_eq!(view.tick(expiry - 120_000), 120);
    assert_eq!(view.tick(expiry - 60_500), 61, "partial seconds round up");
    assert_eq!(view.tick(expiry - 1_000), 1);
    assert!(view.has_live_offer());
    assert!(!view.is_expired());

    assert_eq!(view.tick(expiry), 0);
    assert!(view.is_expired());
    assert!(!view.has_live_offer());

    assert_eq!(
        view.tick(expiry + 5_000),
        0,
        "the countdown never goes below zero"
    );
    assert!(view.is_expired());
}

#[test]
fn without_an_offer_the_manual_path_falls_back_to_the_advertisement() {
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::PairingOfferChanged {
        proto: 1,
        revision: 20,
        offer: None,
    }));

    let view = view_of(&state);
    assert!(!view.has_offer());
    assert!(!view.has_live_offer());
    assert_eq!(view.code(), "");
    assert_eq!(view.code_display(), "");
    assert_eq!(view.uri(), "");
    assert_eq!(view.manual_address(), "192.168.1.10:17321");
    assert!(view.has_manual_address());
}

#[test]
fn an_offer_without_an_address_falls_back_to_the_advertisement() {
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::PairingOfferChanged {
        proto: 1,
        revision: 20,
        offer: Some(PairingOfferView {
            uri: "wandpad://pair?token=one-time".to_owned(),
            code: "654321".to_owned(),
            code_display: "654 321".to_owned(),
            host: String::new(),
            port: 0,
            expires_in_secs: 120,
            expires_at_unix_ms: 1_765_000_120_000,
        }),
    }));

    let view = view_of(&state);
    assert_eq!(view.host(), "192.168.1.10");
    assert_eq!(view.port(), 17321);
    assert_eq!(view.manual_address(), "192.168.1.10:17321");
    assert_eq!(view.code_display(), "654 321");
}

#[test]
fn a_snapshot_carries_the_pending_pairing_request() {
    let view = view_of(&snapshot_state());

    assert!(view.has_pending());
    let pending = view.pending().expect("the fixture has a pending request");
    assert_eq!(pending.id, "request-1");
    assert_eq!(pending.client_name, "Phone B");
    assert_eq!(pending.remote, "192.168.1.11");
}

#[test]
fn an_approved_decision_names_the_phone_and_is_deduped() {
    let mut state = snapshot_state();
    assert!(state.apply(&fixture_delta("pairing_decided.json", 15)));

    let mut view = view_of(&state);
    assert!(view.has_decision());
    let notice = view.decision().expect("a decision").clone();
    assert_eq!(notice.code, "approved");
    assert_eq!(notice.client_name, "Phone B");
    assert_eq!(
        view.decision_notice_text().as_deref(),
        Some("“Phone B” is now paired.")
    );
    assert!(
        !view.has_pending(),
        "the decision clears the waiting request"
    );

    // The same decision arriving in a repeated state projection is the same
    // notice, not a fresh one.
    view.apply_state(&state);
    assert_eq!(view.decision().cloned(), Some(notice));
}

#[test]
fn a_denial_carries_the_reason_code_and_the_wording_for_the_phone() {
    let mut state = snapshot_state();
    assert!(state.apply(&decided(
        "request-1",
        false,
        "denied_by_user",
        Some("the Host denied the pairing request"),
    )));

    let view = view_of(&state);
    let notice = view.decision().expect("a decision");
    assert_eq!(notice.code, "denied_by_user");
    assert_eq!(
        view.decision_notice_text().as_deref(),
        Some("The pairing request from “Phone B” was denied. The phone was told why.")
    );
}

#[test]
fn a_cancelled_or_expired_decision_uses_the_window_wording() {
    for (reason_code, expected) in [
        ("cancelled", "The pairing request was cancelled."),
        (
            "expired",
            "The pairing request expired before it was answered.",
        ),
    ] {
        let mut state = snapshot_state();
        assert!(state.apply(&decided("request-1", false, reason_code, None)));

        let view = view_of(&state);
        assert_eq!(view.decision().expect("a decision").code, reason_code);
        assert_eq!(view.decision_notice_text().as_deref(), Some(expected));
    }
}

#[test]
fn an_unknown_decision_reason_falls_back_to_the_cores_sentence() {
    let mut state = snapshot_state();
    assert!(state.apply(&decided(
        "request-1",
        false,
        "future_reason",
        Some("the core explains why"),
    )));

    let view = view_of(&state);
    assert_eq!(view.decision().expect("a decision").code, "future_reason");
    assert_eq!(
        view.decision_notice_text().as_deref(),
        Some("the core explains why")
    );
}

#[test]
fn a_refused_command_becomes_a_typed_failure_with_window_wording() {
    let mut view = view_of(&snapshot_state());

    view.apply_command_result(&CommandResult::Refused {
        code: "pairing_offer_expired".to_owned(),
        message: "the pairing offer expired".to_owned(),
    });

    assert!(view.has_failure());
    assert_eq!(
        view.failure().map(|notice| notice.code.as_str()),
        Some("pairing_offer_expired")
    );
    assert_eq!(
        view.failure_text().as_deref(),
        Some("The pairing offer expired. Create a new code.")
    );

    view.apply_command_result(&CommandResult::Ok);
    assert!(!view.has_failure());
    assert_eq!(view.failure_text(), None);
}

#[test]
fn an_unknown_command_failure_keeps_the_cores_sentence() {
    let mut view = view_of(&snapshot_state());
    view.apply_command_result(&CommandResult::Refused {
        code: "future_code".to_owned(),
        message: "the core explains itself".to_owned(),
    });

    assert_eq!(
        view.failure_text().as_deref(),
        Some("the core explains itself")
    );
}

#[test]
fn new_code_cancel_allow_and_deny_are_sent_to_the_core() {
    let recorder = Arc::new(RecordingCommands::default());
    let mut view = PairingViewModel::with_commands(recorder.clone() as Arc<dyn PairingCommands>);
    view.apply_state(&snapshot_state());

    assert!(view.new_code().is_none(), "the recorder has no connection");
    assert!(view.cancel().is_none());
    assert!(view.approve("request-1").is_none());
    assert!(view.deny("request-1", None).is_none());

    assert_eq!(recorder.starts.load(Ordering::SeqCst), 1);
    assert_eq!(recorder.cancels.load(Ordering::SeqCst), 1);
    assert_eq!(
        recorder.approved.lock().unwrap().as_deref(),
        Some("request-1")
    );
    assert_eq!(
        recorder.denied.lock().unwrap().as_deref(),
        Some("request-1")
    );
    assert_eq!(
        recorder.reason.lock().unwrap().as_deref(),
        Some("denied_by_user"),
        "an absent reason defaults to denied_by_user"
    );

    view.deny("request-1", Some("   "));
    assert_eq!(
        recorder.reason.lock().unwrap().as_deref(),
        Some("denied_by_user"),
        "a blank reason also defaults to denied_by_user"
    );

    view.deny("request-1", Some("the Host is at lunch"));
    assert_eq!(
        recorder.reason.lock().unwrap().as_deref(),
        Some("the Host is at lunch"),
        "free-text reasons travel verbatim"
    );
}

#[derive(Default)]
struct RecordingCommands {
    starts: AtomicUsize,
    cancels: AtomicUsize,
    approved: Mutex<Option<String>>,
    denied: Mutex<Option<String>>,
    reason: Mutex<Option<String>>,
}

impl PairingCommands for RecordingCommands {
    fn start_pairing(&self) -> Option<CommandTicket> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        None
    }

    fn cancel_pairing(&self) -> Option<CommandTicket> {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        None
    }

    fn approve_pairing(&self, id: &str) -> Option<CommandTicket> {
        *self.approved.lock().unwrap() = Some(id.to_owned());
        None
    }

    fn deny_pairing_with(&self, id: &str, reason: Option<&str>) -> Option<CommandTicket> {
        *self.denied.lock().unwrap() = Some(id.to_owned());
        *self.reason.lock().unwrap() = reason.map(str::to_owned);
        None
    }
}
