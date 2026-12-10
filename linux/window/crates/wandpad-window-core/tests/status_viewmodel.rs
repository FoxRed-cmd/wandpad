//! The Status page's projection, driven only by core state and deltas.

use std::path::PathBuf;

use wandpad_window_core::protocol::{
    AutostartStateName, AutostartView, ErrorCode, ListenerState, Notice, PortSource, ServerMessage,
    SessionState, TextStateView, WindowPage,
};
use wandpad_window_core::state::{HostConnectionStatus, HostState};
use wandpad_window_core::viewmodels::status::StatusViewModel;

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

fn connected_view() -> StatusViewModel {
    let mut view = StatusViewModel::new();
    view.apply_state(snapshot_state());
    view.apply_connection(HostConnectionStatus::connected());
    view
}

fn text_view(
    state: &str,
    label: &str,
    text_full: bool,
    can_restore: bool,
    notice: Option<Notice>,
) -> TextStateView {
    TextStateView {
        state: state.to_owned(),
        label: label.to_owned(),
        notice,
        text_full,
        can_restore,
    }
}

fn apply_text(view: &mut StatusViewModel, text: TextStateView) {
    view.apply_state(snapshot_state());
    assert!(view.apply_message(&ServerMessage::TextChanged {
        proto: 1,
        revision: 11,
        text,
    }));
}

#[test]
fn a_snapshot_populates_every_status_value() {
    let view = connected_view();

    assert!(view.has_snapshot());
    assert!(view.is_connected());
    assert_eq!(view.host_version(), Some("0.1.0"));
    assert_eq!(view.port(), 17321);
    assert_eq!(view.configured_port(), 17321);
    assert!(view.is_listening());
    assert!(!view.restart_required());
    assert_eq!(view.fingerprint(), Some("AA:BB:CC"));
    assert!(view.has_fingerprint());
    assert_eq!(view.session_summary(), "1 active Session");
    assert_eq!(view.active_client(), Some("Phone A"));
    assert_eq!(view.text_label(), "granted");
    assert_eq!(view.text_state_code(), "granted");
    assert!(view.text_full());
    assert!(!view.show_text_action());
    assert!(!view.show_full_text_notice());
    assert!(view.config_warning().is_none());
    assert!(!view.has_config_warning());
}

#[test]
fn live_deltas_replace_listener_session_text_autostart_and_config_warning() {
    let mut view = connected_view();

    assert!(view.apply_message(&fixture_delta("listener_changed.json", 8)));
    assert!(view.restart_required());
    assert_eq!(view.port(), 17321, "the live port stays what is bound");
    assert_eq!(view.configured_port(), 18000);

    assert!(view.apply_message(&fixture_delta("session_changed.json", 9)));
    assert_eq!(view.session_summary(), "no active Session");
    assert_eq!(view.active_client(), None);
    assert_eq!(view.session_count(), 0);

    assert!(view.apply_message(&fixture_delta("text_changed.json", 11)));
    assert_eq!(view.text_state_code(), "restore_failed");
    assert!(!view.text_full());
    assert!(view.can_restore());
    assert!(view.show_text_action());
    assert!(view.show_full_text_notice());
    assert!(view.text_banner_text().unwrap().contains("Restore failed"));

    let autostart = fixture_delta("autostart_changed.json", 12);
    assert!(view.apply_message(&autostart));
    assert_eq!(
        view.autostart().map(|autostart| autostart.state),
        Some(AutostartStateName::Failed)
    );
    assert!(view.has_autostart_failure());

    assert!(view.apply_message(&fixture_delta("config_warning_changed.json", 20)));
    assert!(view.has_config_warning());
    assert!(view.config_warning_text().unwrap().contains("not valid"));

    assert!(view.apply_message(&ServerMessage::ConfigWarningChanged {
        proto: 1,
        revision: 21,
        warning: None,
    }));
    assert!(!view.has_config_warning(), "a cleared warning disappears");
}

#[test]
fn a_changed_port_keeps_the_live_port_visible_while_restart_is_required() {
    let mut view = connected_view();
    view.apply_message(&fixture_delta("listener_changed.json", 8));

    assert_eq!(view.port(), 17321);
    assert_eq!(view.configured_port(), 18000);
    assert!(view.restart_required());
    assert_eq!(view.connection_code(), None);
}

#[test]
fn a_port_override_is_reported_alongside_the_live_port() {
    let listener = ListenerState {
        port: 17321,
        listening: true,
        configured_port: 18000,
        port_source: PortSource::Override,
        restart_required: false,
        override_port: Some(19000),
    };
    let mut state = snapshot_state();
    assert!(state.apply(&ServerMessage::ListenerChanged {
        proto: 1,
        revision: 8,
        listener,
    }));
    let mut view = StatusViewModel::new();
    view.apply_state(state);
    view.apply_connection(HostConnectionStatus::connected());

    assert!(view.uses_port_override());
    assert_eq!(view.override_port(), Some(19000));
    assert_eq!(view.port(), 17321);
    assert_eq!(view.listener_port_source(), Some(PortSource::Override));
}

#[test]
fn a_needs_grant_state_offers_a_grant_action_and_a_banner() {
    let mut view = connected_view();
    apply_text(
        &mut view,
        text_view(
            "needs_grant",
            "needs grant",
            false,
            false,
            Some(Notice::plain(
                "text_needs_grant",
                "Desktop permission is required",
            )),
        ),
    );

    assert!(view.show_full_text_notice());
    assert!(view.show_text_action());
    assert_eq!(view.text_action_label(), Some("Grant"));
    assert!(view.text_banner_text().unwrap().contains("permission"));
}

#[test]
fn a_restore_failed_state_offers_a_restore_action() {
    let mut view = connected_view();
    apply_text(
        &mut view,
        text_view(
            "restore_failed",
            "restore failed",
            false,
            true,
            Some(Notice::plain(
                "text_restore_failed",
                "the restore token expired",
            )),
        ),
    );

    assert!(view.show_text_action());
    assert_eq!(view.text_action_label(), Some("Restore"));
    assert!(view.show_full_text_notice());
}

#[test]
fn granted_native_and_clipboard_states_hide_the_action() {
    for (state, label, text_full) in [
        ("granted", "granted", true),
        ("native", "native", true),
        ("clipboard", "clipboard", true),
    ] {
        let mut view = connected_view();
        apply_text(&mut view, text_view(state, label, text_full, false, None));

        assert!(!view.show_text_action(), "{state}");
        assert_eq!(view.text_action_label(), None, "{state}");
        assert!(!view.show_full_text_notice(), "{state}");
        assert!(view.text_banner_text().is_none(), "{state}");
    }
}

#[test]
fn a_text_full_state_with_a_notice_still_shows_the_banner_without_an_action() {
    let mut view = connected_view();
    apply_text(
        &mut view,
        text_view(
            "clipboard",
            "clipboard",
            true,
            false,
            Some(Notice::plain("text_clipboard", "Clipboard path")),
        ),
    );

    assert!(view.show_full_text_notice());
    assert!(!view.show_text_action());
}

#[test]
fn unavailable_stopped_refused_and_start_failed_connections_are_rendered_typed() {
    let mut view = StatusViewModel::new();
    view.apply_state(snapshot_state());

    view.apply_connection(HostConnectionStatus::not_running());
    assert!(view.is_host_stopped());
    assert!(view.is_host_unavailable());
    assert!(view.offers_close());
    assert_eq!(view.connection_code(), Some("host_not_running"));
    assert_eq!(view.connection_message(), None);

    view.apply_connection(HostConnectionStatus::stopped());
    assert!(view.is_host_stopped());
    assert!(view.is_host_unavailable());
    assert_eq!(view.connection_code(), Some("host_stopped"));

    view.apply_connection(HostConnectionStatus::refused(
        "protocol_mismatch",
        "the Host speaks another version",
    ));
    assert!(view.is_connection_refused());
    assert!(view.is_host_unavailable());
    assert_eq!(view.connection_code(), Some("protocol_mismatch"));
    assert_eq!(
        view.connection_message(),
        Some("the Host speaks another version")
    );

    view.apply_connection(HostConnectionStatus::start_failed(
        "/usr/bin/wandpad",
        "could not start the Host at /usr/bin/wandpad: not found",
    ));
    assert!(view.is_start_failed());
    assert!(view.is_host_unavailable());
    assert_eq!(view.core_path(), Some("/usr/bin/wandpad"));
    assert!(view.offers_close());
}

#[test]
fn transient_connections_are_problems_but_do_not_offer_to_close() {
    for status in [
        HostConnectionStatus::connecting(),
        HostConnectionStatus::starting_core("/usr/bin/wandpad"),
    ] {
        let mut view = StatusViewModel::new();
        view.apply_connection(status);
        assert!(view.is_connection_problem());
        assert!(!view.is_host_unavailable());
        assert!(!view.offers_close());
    }
}

#[test]
fn a_config_error_is_displayed_and_cleared_by_a_set_ack() {
    let mut view = connected_view();
    assert!(view.apply_message(&ServerMessage::ConfigError {
        proto: 1,
        field: Some("port".to_owned()),
        code: ErrorCode::ConfigWriteFailed,
        message: "access denied".to_owned(),
    }));
    assert!(view.has_config_error());
    assert_eq!(
        view.config_error().map(|notice| notice.code.as_str()),
        Some("config_write_failed")
    );
    assert!(view.config_error_text().unwrap().contains("save"));

    let ack = fixture_delta("set_ack.json", 0);
    assert!(view.apply_message(&ack));
    assert!(!view.has_config_error());
}

#[test]
fn an_autostart_failure_message_is_exposed() {
    let mut view = connected_view();
    view.apply_message(&ServerMessage::AutostartChanged {
        proto: 1,
        revision: 30,
        autostart: AutostartView {
            enabled: false,
            state: AutostartStateName::Failed,
            message: Some("systemctl said no".to_owned()),
        },
    });

    assert_eq!(view.autostart_failure_message(), Some("systemctl said no"));
    assert!(view.has_autostart_failure());
}

#[test]
fn messages_do_not_require_a_connection_to_update_the_projection() {
    let mut view = StatusViewModel::new();
    view.apply_connection(HostConnectionStatus::connecting());
    assert!(view.apply_message(&snapshot_message(7)));
    assert!(view.has_snapshot());
    assert_eq!(view.host_version(), Some("0.1.0"));
}

#[test]
fn the_connection_and_page_defaults_are_honest() {
    let view = StatusViewModel::new();
    assert!(!view.has_snapshot());
    assert!(view.is_connecting());
    assert_eq!(view.host_version(), None);
    assert_eq!(view.port(), 0);
    assert_eq!(view.text_label(), "");
    assert_eq!(WindowPage::default(), WindowPage::Status);
    let session = SessionState {
        count: 0,
        summary: "no active Session".to_owned(),
        active_client: None,
        active_pairing_id: None,
    };
    assert!(session.active_client.is_none());
}
