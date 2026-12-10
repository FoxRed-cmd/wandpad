//! The Settings page's projection and the full-text banner, driven only by the
//! core's accepted state and typed echoes.

use std::path::PathBuf;

use wandpad_window_core::protocol::{
    AutostartStateName, AutostartView, ConfigField, ErrorCode, ListenerState, Notice, PortSource,
    ServerMessage, TextStateView,
};
use wandpad_window_core::state::HostState;
use wandpad_window_core::viewmodels::settings::SettingsViewModel;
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

fn state_from_snapshot() -> HostState {
    let mut state = HostState::new();
    assert!(state.apply(&snapshot_message(7)));
    state
}

fn edited_snapshot(edit: impl FnOnce(&mut serde_json::Value)) -> HostState {
    let mut value: serde_json::Value =
        serde_json::from_str(&fixture_text("snapshot.json")).unwrap();
    edit(&mut value["state"]);
    value["revision"] = serde_json::Value::from(7);
    let message: ServerMessage = serde_json::from_value(value).unwrap();
    let mut state = HostState::new();
    assert!(state.apply(&message));
    state
}

fn delta(name: &str, revision: u64) -> ServerMessage {
    let mut value: serde_json::Value = serde_json::from_str(&fixture_text(name)).unwrap();
    value["revision"] = serde_json::Value::from(revision);
    serde_json::from_value(value).unwrap()
}

fn view_from(state: HostState) -> SettingsViewModel {
    let mut view = SettingsViewModel::new();
    view.apply_state(state);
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

fn status_view_with_text(text: TextStateView) -> StatusViewModel {
    let mut view = StatusViewModel::new();
    view.apply_state(state_from_snapshot());
    assert!(view.apply_message(&ServerMessage::TextChanged {
        proto: 1,
        revision: 11,
        text,
    }));
    view
}

#[test]
fn a_snapshot_populates_every_setting_and_the_live_port() {
    let view = view_from(state_from_snapshot());

    assert!(view.has_snapshot());
    assert_eq!(view.port(), 17321);
    assert_eq!(view.live_port(), 17321);
    assert_eq!(view.configured_port(), 17321);
    assert!(view.is_listening());
    assert!(!view.restart_required());
    assert_eq!(view.sensitivity(), 1.0);
    assert_eq!(view.host_layout(), "us");
    assert!(view.autostart_enabled());
    assert_eq!(view.autostart_state(), AutostartStateName::Settled);
    assert!(!view.autostart_applying());
    assert!(view.autostart_settled());
    assert!(!view.has_autostart_failure());
    assert!(!view.start_minimized());
    assert_eq!(view.host_layouts().len(), 7);
}

#[test]
fn displayed_values_change_only_from_the_cores_own_echo() {
    let mut view = view_from(state_from_snapshot());

    let edit = view.edit_port(18000).expect("a changed port is one set");
    assert_eq!(edit, ConfigField::Port(18000));
    assert_eq!(
        view.port(),
        17321,
        "the submitted value is never shown optimistically"
    );

    assert!(view.apply_message(&delta("set_ack.json", 0)));
    assert_eq!(view.port(), 18000);
    assert_eq!(view.sensitivity(), 1.0);
    assert!(
        view.edit_port(18000).is_none(),
        "a value the core already holds writes nothing"
    );
}

#[test]
fn each_edit_produces_exactly_one_field_level_set() {
    let view = view_from(state_from_snapshot());

    let cases = [
        (view.edit_port(18001), "port", ConfigField::Port(18001)),
        (
            view.edit_sensitivity(1.5),
            "sensitivity",
            ConfigField::Sensitivity(1.5),
        ),
        (
            view.edit_host_layout("ru"),
            "hostLayout",
            ConfigField::HostLayout("ru".to_owned()),
        ),
        (
            view.edit_autostart(false),
            "autostart",
            ConfigField::Autostart(false),
        ),
        (
            view.edit_start_minimized(true),
            "startMinimized",
            ConfigField::StartMinimized(true),
        ),
    ];

    for (edit, name, expected) in cases {
        assert_eq!(edit, Some(expected), "{name}");
        assert_eq!(edit.unwrap().name(), name);
    }
}

#[test]
fn locally_impossible_values_are_never_sent_and_never_displayed() {
    let view = view_from(state_from_snapshot());

    assert!(view.edit_port(0).is_none());
    assert!(view.edit_sensitivity(f64::NAN).is_none());
    assert!(view.edit_sensitivity(f64::INFINITY).is_none());
    assert!(view.edit_host_layout("").is_none());

    assert_eq!(view.port(), 17321);
    assert_eq!(view.sensitivity(), 1.0);
    assert_eq!(view.host_layout(), "us");
}

#[test]
fn a_rejected_set_shows_the_typed_error_and_keeps_the_last_accepted_value() {
    let mut view = view_from(state_from_snapshot());
    assert_eq!(view.edit_port(0), None);
    assert_eq!(view.port(), 17321);

    assert!(view.apply_message(&ServerMessage::Error {
        proto: 1,
        code: ErrorCode::InvalidValue,
        message: "the port must be between 1 and 65535".to_owned(),
    }));

    assert_eq!(view.error_code(), Some("invalid_value"));
    assert_eq!(
        view.error_message(),
        Some("the port must be between 1 and 65535")
    );
    assert_eq!(view.error_field(), None);
    assert_eq!(view.port(), 17321);
}

#[test]
fn a_config_write_failure_is_tied_to_the_field_and_keeps_the_new_value() {
    let mut view = view_from(state_from_snapshot());
    assert!(view.apply_message(&delta("set_ack.json", 0)));
    assert_eq!(view.port(), 18000);

    assert!(view.apply_message(&fixture_config_error()));

    assert_eq!(view.error_code(), Some("config_write_failed"));
    assert_eq!(view.error_field(), Some("port"));
    assert!(view.error_message().unwrap().contains("access denied"));
    assert!(
        view.error_text().unwrap().contains("could not save"),
        "the window explains a failed file write"
    );
    assert_eq!(view.port(), 18000, "the in-memory value is still accepted");
}

fn fixture_config_error() -> ServerMessage {
    serde_json::from_str(&fixture_text("config_error.json")).unwrap()
}

#[test]
fn a_changed_port_keeps_the_live_port_visible_and_marks_a_restart() {
    let mut state = state_from_snapshot();
    assert!(state.apply(&delta("listener_changed.json", 8)));
    assert!(state.apply(&delta("config_changed.json", 9)));
    let view = view_from(state);

    assert!(view.restart_required());
    assert_eq!(view.live_port(), 17321);
    assert_eq!(view.configured_port(), 18000);
    assert_eq!(view.port(), 18000);
}

#[test]
fn a_port_override_is_reported_as_this_run_only() {
    let listener = ListenerState {
        port: 17321,
        listening: true,
        configured_port: 18000,
        port_source: PortSource::Override,
        restart_required: false,
        override_port: Some(19000),
    };
    let mut state = state_from_snapshot();
    assert!(state.apply(&ServerMessage::ListenerChanged {
        proto: 1,
        revision: 8,
        listener,
    }));
    let view = view_from(state);

    assert!(view.uses_port_override());
    assert_eq!(view.port_source(), Some(PortSource::Override));
    assert_eq!(view.override_port(), Some(19000));
    assert_eq!(view.live_port(), 17321);
}

#[test]
fn an_unknown_layout_is_appended_instead_of_blanked() {
    let mut state = state_from_snapshot();
    assert!(state.apply(&ServerMessage::ConfigChanged {
        proto: 1,
        revision: 9,
        config: wandpad_window_core::protocol::ConfigView {
            port: 17321,
            sensitivity: 1.0,
            host_layout: "dv".to_owned(),
            autostart: true,
            start_minimized: false,
        },
    }));
    let view = view_from(state);

    assert_eq!(view.host_layout(), "dv");
    let layouts = view.host_layouts();
    assert_eq!(layouts.len(), 8);
    assert_eq!(layouts.last().map(String::as_str), Some("dv"));
    assert!(layouts.contains(&"us".to_owned()));
    assert!(layouts.contains(&"se".to_owned()));
}

#[test]
fn autostart_applying_then_failed_reverts_the_switch_and_keeps_the_reason() {
    let state = edited_snapshot(|state| {
        state["autostart"]["enabled"] = serde_json::Value::from(false);
        state["autostart"]["state"] = serde_json::Value::from("settled");
        state["config"]["autostart"] = serde_json::Value::from(false);
    });
    let mut view = view_from(state);

    let edit = view
        .edit_autostart(true)
        .expect("a changed choice is one set");
    assert_eq!(edit, ConfigField::Autostart(true));
    assert!(!view.autostart_enabled());

    // The core accepts the new value in memory and echoes it.
    assert!(view.apply_message(&ServerMessage::SetAck {
        proto: 1,
        field: "autostart".to_owned(),
        value: serde_json::Value::from(true),
        config: wandpad_window_core::protocol::ConfigView {
            port: 17321,
            sensitivity: 1.0,
            host_layout: "us".to_owned(),
            autostart: true,
            start_minimized: false,
        },
    }));

    assert!(view.apply_message(&ServerMessage::AutostartChanged {
        proto: 1,
        revision: 12,
        autostart: AutostartView {
            enabled: true,
            state: AutostartStateName::Applying,
            message: None,
        },
    }));
    assert!(view.autostart_enabled());
    assert!(view.autostart_applying());
    assert!(!view.has_autostart_failure());

    assert!(view.apply_message(&ServerMessage::AutostartChanged {
        proto: 1,
        revision: 13,
        autostart: AutostartView {
            enabled: false,
            state: AutostartStateName::Failed,
            message: Some("could not write the HKCU Run value: access denied".to_owned()),
        },
    }));

    assert!(!view.autostart_enabled(), "the switch reverts");
    assert!(!view.autostart_applying());
    assert!(view.has_autostart_failure());
    assert!(
        view.autostart_failure_message()
            .unwrap()
            .contains("access denied")
    );
    assert_eq!(view.autostart_state(), AutostartStateName::Failed);
    assert!(!view.autostart_enabled());
}

#[test]
fn config_changed_replaces_the_plain_values() {
    let mut view = view_from(state_from_snapshot());
    assert!(view.apply_message(&delta("config_changed.json", 19)));

    assert_eq!(view.port(), 18000);
    assert_eq!(view.sensitivity(), 1.25);
    assert_eq!(view.host_layout(), "ru");
    assert!(view.start_minimized());
    assert!(
        view.autostart_enabled(),
        "autostart reads its own core section so a failure can revert it"
    );
}

#[test]
fn a_slider_draft_sends_nothing_and_commits_once() {
    let mut view = view_from(state_from_snapshot());

    view.draft_sensitivity(1.5);
    view.draft_sensitivity(2.0);
    assert_eq!(view.sensitivity(), 1.0, "a draft is not a displayed value");
    assert!(view.has_sensitivity_draft());

    assert_eq!(
        view.commit_sensitivity(),
        Some(ConfigField::Sensitivity(2.0))
    );
    assert!(!view.has_sensitivity_draft());
    assert!(view.commit_sensitivity().is_none());
    assert_eq!(view.sensitivity(), 1.0);

    view.draft_sensitivity(f64::NAN);
    assert_eq!(view.commit_sensitivity(), None);
}

#[test]
fn all_five_full_text_states_produce_the_right_label_notice_and_action() {
    struct Case {
        state: &'static str,
        label: &'static str,
        text_full: bool,
        can_restore: bool,
        notice_code: Option<&'static str>,
        banner: bool,
        action: Option<&'static str>,
    }

    let cases = [
        Case {
            state: "needs_grant",
            label: "needs grant",
            text_full: false,
            can_restore: false,
            notice_code: Some("text_needs_grant"),
            banner: true,
            action: Some("Grant"),
        },
        Case {
            state: "granted",
            label: "granted",
            text_full: true,
            can_restore: false,
            notice_code: None,
            banner: false,
            action: None,
        },
        Case {
            state: "restore_failed",
            label: "restore failed",
            text_full: false,
            can_restore: true,
            notice_code: Some("text_restore_failed"),
            banner: true,
            action: Some("Restore"),
        },
        Case {
            state: "native",
            label: "native",
            text_full: true,
            can_restore: false,
            notice_code: None,
            banner: false,
            action: None,
        },
        Case {
            state: "clipboard",
            label: "clipboard",
            text_full: true,
            can_restore: false,
            notice_code: None,
            banner: false,
            action: None,
        },
    ];

    for case in cases {
        let notice = case
            .notice_code
            .map(|code| Notice::plain(code, "core fallback"));
        let text = text_view(
            case.state,
            case.label,
            case.text_full,
            case.can_restore,
            notice,
        );

        let mut settings = view_from(state_from_snapshot());
        settings.apply_message(&ServerMessage::TextChanged {
            proto: 1,
            revision: 11,
            text: text.clone(),
        });
        assert_eq!(settings.text_state_code(), case.state);
        assert_eq!(settings.text_label(), case.label);
        assert_eq!(settings.text_full(), case.text_full);
        assert_eq!(settings.show_text_action(), case.action.is_some());
        assert_eq!(settings.text_action_label(), case.action);
        if case.notice_code.is_some() {
            assert!(settings.text_notice_text().is_some(), "{}", case.state);
        } else {
            assert!(settings.text_notice_text().is_none(), "{}", case.state);
        }

        let status = status_view_with_text(text);
        assert_eq!(
            status.show_full_text_notice(),
            case.banner,
            "{}",
            case.state
        );
        assert_eq!(status.show_text_action(), case.action.is_some());
        assert_eq!(status.text_action_label(), case.action, "{}", case.state);
    }
}

#[test]
fn text_full_updates_live_from_text_changed() {
    let mut view = view_from(state_from_snapshot());
    assert_eq!(view.text_state_code(), "granted");
    assert!(view.text_full());
    assert!(view.text_explanation().unwrap().contains("grant is active"));

    assert!(view.apply_message(&delta("text_changed.json", 11)));

    assert_eq!(view.text_state_code(), "restore_failed");
    assert!(!view.text_full());
    assert!(view.can_restore());
    assert_eq!(view.text_action_label(), Some("Restore"));
    assert!(view.text_notice_text().unwrap().contains("Restore failed"));
}

#[test]
fn a_recorded_autostart_failure_is_visible_without_an_edit() {
    let mut view = view_from(state_from_snapshot());
    assert!(view.apply_message(&delta("autostart_changed.json", 12)));

    assert_eq!(view.autostart_state(), AutostartStateName::Failed);
    assert!(!view.autostart_enabled());
    assert!(
        view.autostart_failure_message()
            .unwrap()
            .contains("access denied")
    );
    assert!(!view.autostart_settled());
}
