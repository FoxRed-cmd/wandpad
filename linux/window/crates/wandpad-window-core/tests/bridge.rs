//! Behavioural tests for the bridge, driven by a fake transport.

mod common;

use std::sync::mpsc::Receiver;
use std::time::Duration;

use common::{
    fixture_with_revision, kind_of, parse_client, server_line, shared_window, spawn_with,
    wait_events,
};
use wandpad_window_core::bridge::{BridgeEvent, CommandResult, HostRunResult};
use wandpad_window_core::protocol::{ConfigField, WindowPage};
use wandpad_window_core::state::{HostConnectionState, HostState};

const WAIT: Duration = Duration::from_secs(2);

fn wait_state(
    events: &Receiver<BridgeEvent>,
    timeout: Duration,
    mut predicate: impl FnMut(&HostState) -> bool,
) -> HostState {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "timed out waiting for state");
        match events.recv_timeout(left) {
            Ok(BridgeEvent::State(state)) if predicate(&state) => return *state,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(error) => panic!("bridge ended while waiting for state: {error}"),
        }
    }
}

fn wait_connection(
    events: &Receiver<BridgeEvent>,
    timeout: Duration,
    state: HostConnectionState,
) -> wandpad_window_core::state::HostConnectionStatus {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "timed out waiting for {state:?}");
        match events.recv_timeout(left) {
            Ok(BridgeEvent::Connection(status)) if status.state == state => return status,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(error) => panic!("bridge ended while waiting for {state:?}: {error}"),
        }
    }
}

fn connect_and_snapshot(
    handle: &wandpad_window_core::bridge::BridgeHandle,
    peer: &common::ScriptedPeer,
    events: &Receiver<BridgeEvent>,
) {
    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", WAIT)
        .expect("subscribe written");
    peer.push_fixture("snapshot.json");
    wait_state(events, WAIT, |state| state.has_snapshot());
    let _ = handle;
}

fn stop(
    handle: wandpad_window_core::bridge::BridgeHandle,
    peer: common::ScriptedPeer,
    join: std::thread::JoinHandle<HostRunResult>,
) -> HostRunResult {
    handle.shutdown();
    peer.close();
    join.join().expect("bridge thread")
}

#[test]
fn the_bridge_sends_hello_then_subscribes() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    assert_eq!(peer.kinds()[0], "hello", "hello must be the first line");
    let hello = parse_client(&peer.written()[0]);
    assert_eq!(hello.proto(), 1);

    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", WAIT)
        .expect("subscribe written");
    assert_eq!(peer.kinds(), ["hello", "subscribe"]);
    assert_eq!(
        parse_client(&peer.written()[1]).proto(),
        1,
        "subscribe repeats the protocol version"
    );

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_successful_handshake_reaches_the_connected_state_and_a_snapshot() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    // The state event was the last thing the snapshot produced; assert its
    // content through a fresh read of the projection via another delta.
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        8,
    )));
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 8);
    assert_eq!(state.version(), Some("0.1.0"));
    assert_eq!(state.fingerprint(), Some("AA:BB:CC"));
    assert_eq!(state.session().unwrap().summary, "1 active Session");
    assert_eq!(state.pairings().len(), 1);
    assert_eq!(state.config().unwrap().port, 17321);
    assert!(state.listener().unwrap().listening);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn deltas_of_one_refresh_apply_and_strictly_older_ones_are_dropped() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    // One refresh: session, pairings and offer all carry revision 20.
    peer.push(server_line(&fixture_with_revision(
        "session_changed.json",
        20,
    )));
    peer.push(
        serde_json::json!({
            "proto": 1, "kind": "pairings_changed", "revision": 20,
            "pairings": [
                {"id": "pair-1", "name": "Phone A", "capabilities": ["mouse"], "connected": false},
                {"id": "pair-2", "name": "Phone B", "capabilities": ["keyboard"], "connected": true}
            ]
        })
        .to_string(),
    );
    peer.push(
        serde_json::json!({"proto": 1, "kind": "pairing_offer_changed", "revision": 20, "offer": null})
            .to_string(),
    );

    let state = wait_state(&spawned.events, WAIT, |state| {
        state.revision() == 20
            && state.pairings().len() == 2
            && state.pairing_offer().is_none()
            && state.session().unwrap().summary == "no active Session"
    });
    assert_eq!(state.revision(), 20);

    // A delta from before that refresh is stale.
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        19,
    )));
    std::thread::sleep(Duration::from_millis(60));
    peer.push(
        serde_json::json!({"proto": 1, "kind": "pairing_pending_changed", "revision": 21, "pending": null})
            .to_string(),
    );
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 21);
    assert!(
        !state.listener().unwrap().restart_required,
        "a strictly older delta must not be applied"
    );

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_snapshot_mid_stream_resynchronises_the_whole_state() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(server_line(&fixture_with_revision("snapshot.json", 40)));
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 40);
    assert_eq!(state.version(), Some("0.1.0"));

    // A delta older than the resync but newer than the first snapshot is now
    // stale and must not overwrite it.
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        20,
    )));
    std::thread::sleep(Duration::from_millis(60));
    peer.push(
        serde_json::json!({"proto": 1, "kind": "pairings_changed", "revision": 41, "pairings": []})
            .to_string(),
    );
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 41);
    assert!(!state.listener().unwrap().restart_required);
    assert!(state.pairings().is_empty());

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_delta_before_the_snapshot_is_ignored() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", WAIT)
        .expect("subscribe written");

    // A non-revisioned config_error can be written between hello_ok and the
    // snapshot; the snapshot stays the truth.
    peer.push_fixture("config_error.json");
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        99,
    )));
    peer.push_fixture("snapshot.json");

    let state = wait_state(&spawned.events, WAIT, |state| state.has_snapshot());
    assert_eq!(state.revision(), 7);
    assert!(state.config_error().is_none());
    assert!(!state.listener().unwrap().restart_required);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_command_reply_resolves_the_ticket_ok() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let ticket = spawned.handle.approve_pairing("request-1");
    let line = peer
        .wait_for_kind("pairing_approve", WAIT)
        .expect("pairing_approve written");
    assert!(line.contains("\"id\":\"request-1\""));
    peer.push(r#"{"proto":1,"kind":"reply","text":"pairing approved"}"#);

    assert_eq!(ticket.wait(WAIT), CommandResult::Ok);
    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_typed_refusal_is_returned_and_the_feed_stays_live() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let ticket = spawned.handle.revoke_pairing("gone");
    peer.wait_for_kind("pairing_revoke", WAIT)
        .expect("revoke written");
    peer.push(
        r#"{"proto":1,"kind":"error","code":"pairing_not_found","message":"that phone is no longer paired"}"#,
    );

    match ticket.wait(WAIT) {
        CommandResult::Refused { code, message } => {
            assert_eq!(code, "pairing_not_found");
            assert_eq!(message, "that phone is no longer paired");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }

    // The connection is still live for the next command.
    peer.push(server_line(&fixture_with_revision(
        "session_changed.json",
        21,
    )));
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 21);
    assert_eq!(state.session().unwrap().summary, "no active Session");

    let next = spawned.handle.cancel_pairing();
    peer.wait_for_kind("pairing_cancel", WAIT)
        .expect("cancel written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"pairing offer cancelled"}"#);
    assert_eq!(next.wait(WAIT), CommandResult::Ok);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_host_stopping_error_is_a_terminal_stop() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(
        r#"{"proto":1,"kind":"error","code":"host_stopping","message":"the Host is shutting down"}"#,
    );

    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Stopped);
    assert_eq!(status.code.as_deref(), Some("host_stopped"));
    assert!(status.offers_close());
    let finished = wait_events(&spawned.events, WAIT, |seen| {
        seen.iter()
            .any(|event| matches!(event, BridgeEvent::Finished(HostRunResult::Ended)))
    });
    assert!(
        finished
            .iter()
            .any(|event| matches!(event, BridgeEvent::Finished(HostRunResult::Ended)))
    );
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Ended);
}

#[test]
fn a_refused_command_after_the_snapshot_does_not_end_the_feed() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    // No pending command: this is an unsolicited error, displayed as state.
    peer.push(
        r#"{"proto":1,"kind":"error","code":"bad_request","message":"the Host is shutting down"}"#,
    );
    let state = wait_state(&spawned.events, WAIT, |state| {
        state.command_error().is_some()
    });
    assert_eq!(
        state.command_error().map(|notice| notice.code.as_str()),
        Some("bad_request")
    );

    // Prose that mentions shutting down must not stop the feed.
    peer.push(server_line(&fixture_with_revision(
        "session_changed.json",
        22,
    )));
    wait_state(&spawned.events, WAIT, |state| state.revision() == 22);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn window_show_and_navigate_reach_the_window_sink() {
    let (transport, peer) = common::scripted();
    let window = shared_window();
    let (spawned, peer) = spawn_with(transport, peer, Some(window.clone()));
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(r#"{"proto":1,"kind":"window_show","focus":true}"#);
    peer.push(r#"{"proto":1,"kind":"window_show","focus":false}"#);
    peer.push(r#"{"proto":1,"kind":"window_navigate","page":"pair"}"#);

    common::wait_until(WAIT, || {
        let window = window.lock().unwrap();
        (window.shows.len() == 2 && window.pages.len() == 1).then_some(())
    })
    .expect("window commands forwarded");
    let window = window.lock().unwrap();
    assert_eq!(window.shows, [true, false]);
    assert_eq!(window.pages, [WindowPage::Pair]);
    drop(window);

    let seen = wait_events(&spawned.events, WAIT, |seen| {
        seen.iter()
            .any(|event| matches!(event, BridgeEvent::WindowNavigate { .. }))
    });
    assert!(
        seen.iter()
            .any(|event| matches!(event, BridgeEvent::WindowShow { focus: false }))
    );

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn visibility_is_written_and_never_blocks_the_feed() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    spawned.handle.report_visibility(true);
    let line = peer
        .wait_for_kind("window_visible", WAIT)
        .expect("visibility written");
    assert!(line.contains("\"visible\":true"));

    // No reply is expected; the very next delta still arrives.
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        23,
    )));
    wait_state(&spawned.events, WAIT, |state| state.revision() == 23);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn every_window_command_serialises_exactly_as_the_core_expects() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);
    let handle = &spawned.handle;

    type Send = Box<
        dyn Fn(
            &wandpad_window_core::bridge::BridgeHandle,
        ) -> wandpad_window_core::bridge::CommandTicket,
    >;
    let cases: Vec<(Send, &str, &str)> = vec![
        (
            Box::new(|handle| handle.set(ConfigField::Port(18000))),
            "set",
            r#""field":"port","value":18000"#,
        ),
        (
            Box::new(|handle| handle.set(ConfigField::Sensitivity(1.5))),
            "set",
            r#""field":"sensitivity","value":1.5"#,
        ),
        (
            Box::new(|handle| handle.set(ConfigField::HostLayout("ru".to_owned()))),
            "set",
            r#""field":"hostLayout","value":"ru""#,
        ),
        (
            Box::new(|handle| handle.set(ConfigField::Autostart(true))),
            "set",
            r#""field":"autostart","value":true"#,
        ),
        (
            Box::new(|handle| handle.set(ConfigField::StartMinimized(false))),
            "set",
            r#""field":"startMinimized","value":false"#,
        ),
        (Box::new(|handle| handle.text_open()), "text_open", ""),
        (Box::new(|handle| handle.disconnect()), "disconnect", ""),
        (
            Box::new(|handle| handle.start_pairing()),
            "pairing_start",
            "",
        ),
        (
            Box::new(|handle| handle.cancel_pairing()),
            "pairing_cancel",
            "",
        ),
        (
            Box::new(|handle| handle.approve_pairing("request-1")),
            "pairing_approve",
            r#""id":"request-1""#,
        ),
        (
            Box::new(|handle| handle.deny_pairing("request-1")),
            "pairing_deny",
            r#""id":"request-1","reason":"denied_by_user""#,
        ),
        (
            Box::new(|handle| handle.deny_pairing_with("request-2", Some("not now"))),
            "pairing_deny",
            r#""id":"request-2","reason":"not now""#,
        ),
        (
            Box::new(|handle| handle.revoke_pairing("pair-1")),
            "pairing_revoke",
            r#""id":"pair-1""#,
        ),
        (
            Box::new(|handle| handle.allow_takeover("takeover-1")),
            "takeover_allow",
            r#""id":"takeover-1""#,
        ),
        (
            Box::new(|handle| handle.deny_takeover("takeover-1")),
            "takeover_deny",
            r#""id":"takeover-1""#,
        ),
        (
            Box::new(|handle| handle.deny_takeover_with("takeover-2", Some("not now"))),
            "takeover_deny",
            r#""id":"takeover-2","reason":"not now""#,
        ),
    ];

    for (send, kind, expected) in cases {
        let before = peer.written().len();
        let ticket = send(handle);
        peer.wait_for_count(before + 1, WAIT);
        let line = peer.written()[before].clone();
        assert_eq!(kind_of(&line), kind);
        assert!(line.contains(expected), "{kind} line was {line}");
        peer.push(r#"{"proto":1,"kind":"reply","text":"ok"}"#);
        assert_eq!(ticket.wait(WAIT), CommandResult::Ok, "{kind}");
    }

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_set_is_acknowledged_by_set_ack_and_updates_the_projection() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let ticket = spawned.handle.set(ConfigField::Port(18000));
    let line = peer.wait_for_kind("set", WAIT).expect("set written");
    assert!(line.contains(r#""field":"port","value":18000"#), "{line}");

    peer.push_fixture("set_ack.json");
    assert_eq!(ticket.wait(WAIT), CommandResult::Ok);
    let state = wait_state(&spawned.events, WAIT, |state| {
        state.config().is_some_and(|config| config.port == 18000)
    });
    assert_eq!(state.config().unwrap().port, 18000);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn one_command_is_outstanding_at_a_time() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let first = spawned.handle.start_pairing();
    let second = spawned.handle.cancel_pairing();

    peer.wait_for_kind("pairing_start", WAIT)
        .expect("first written");
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !peer.kinds().iter().any(|kind| kind == "pairing_cancel"),
        "the second command must wait for the first reply"
    );

    peer.push(r#"{"proto":1,"kind":"reply","text":"pairing offer created"}"#);
    assert_eq!(first.wait(WAIT), CommandResult::Ok);
    peer.wait_for_kind("pairing_cancel", WAIT)
        .expect("second written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"pairing offer cancelled"}"#);
    assert_eq!(second.wait(WAIT), CommandResult::Ok);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn quit_waits_for_the_hosts_reply_and_can_time_out() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let quit = spawned.handle.quit(WAIT);
    peer.wait_for_kind("quit", WAIT).expect("quit written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"quitting"}"#);
    assert_eq!(quit.wait(WAIT), CommandResult::Ok);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn quit_gives_up_when_no_reply_arrives() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let quit = spawned.handle.quit(Duration::from_millis(40));
    peer.wait_for_kind("quit", WAIT).expect("quit written");
    assert_eq!(quit.wait(WAIT), CommandResult::Timeout);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_missing_host_produces_not_available_without_hanging() {
    let spawned = wandpad_window_core::bridge::Bridge::spawn(
        Box::new(common::unavailable()),
        None,
        wandpad_window_core::bridge::BridgeConfig::default(),
    );
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Stopped);
    assert_eq!(status.code.as_deref(), Some("host_not_running"));
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::NotAvailable);
}

#[test]
fn a_channel_closed_before_the_greeting_is_ended() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    peer.close();
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Stopped);
    assert_eq!(status.code.as_deref(), Some("host_stopped"));
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Ended);
}

#[test]
fn a_protocol_mismatch_is_a_typed_refusal() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push(r#"{"proto":2,"kind":"hello_ok"}"#);
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Refused);
    assert_eq!(status.code.as_deref(), Some("protocol_mismatch"));
    assert!(status.message.unwrap().contains("protocol 2"));
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Refused);
    assert!(
        peer.written()
            .iter()
            .all(|line| kind_of(line) != "subscribe")
    );
}

#[test]
fn a_handshake_refusal_is_a_typed_refusal() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push(r#"{"proto":1,"kind":"error","code":"forbidden","message":"not the owner"}"#);
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Refused);
    assert_eq!(status.code.as_deref(), Some("forbidden"));
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Refused);
}

#[test]
fn a_second_handle_cannot_bypass_the_one_pending_command_rule() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    let clone = spawned.handle.clone();
    let first = spawned.handle.start_pairing();
    let second = clone.cancel_pairing();
    peer.wait_for_kind("pairing_start", WAIT)
        .expect("first written");
    std::thread::sleep(Duration::from_millis(50));
    assert!(!peer.kinds().iter().any(|kind| kind == "pairing_cancel"));

    peer.push(r#"{"proto":1,"kind":"reply","text":"ok"}"#);
    assert_eq!(first.wait(WAIT), CommandResult::Ok);
    peer.wait_for_kind("pairing_cancel", WAIT)
        .expect("second written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"ok"}"#);
    assert_eq!(second.wait(WAIT), CommandResult::Ok);

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn the_snapshot_state_carries_every_section_after_a_delta() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(server_line(&fixture_with_revision(
        "session_changed.json",
        8,
    )));
    let state = wait_state(&spawned.events, WAIT, |state| state.revision() == 8);
    assert_eq!(state.session().unwrap().count, 0);
    assert_eq!(state.pairings()[0].name, "Phone A");
    assert!(state.text().unwrap().text_full);
    assert_eq!(state.text().unwrap().state, "granted");
    assert_eq!(state.takeover_pending().unwrap().requester, "Phone B");
    assert!(state.autostart().unwrap().enabled);
    assert_eq!(state.autostart().unwrap().state.as_wire(), "settled");
    assert_eq!(state.config().unwrap().port, 17321);
    assert_eq!(state.advertisement().unwrap().host, "192.168.1.10");
    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn an_unexpected_handshake_reply_is_refused() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push(server_line(&fixture_with_revision(
        "listener_changed.json",
        1,
    )));
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Refused);
    assert_eq!(status.code.as_deref(), Some("bad_request"));
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Refused);
}

#[test]
fn a_closed_channel_produces_the_stopped_state() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.close();
    let status = wait_connection(&spawned.events, WAIT, HostConnectionState::Stopped);
    assert_eq!(status.code.as_deref(), Some("host_stopped"));
    assert!(status.offers_close());
    assert_eq!(spawned.join.join().unwrap(), HostRunResult::Ended);
}

#[test]
fn a_command_sent_after_the_feed_ended_is_stopped_or_not_available() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    spawned.handle.shutdown();
    let _ = spawned.join.join();
    let result = spawned
        .handle
        .start_pairing()
        .wait(Duration::from_millis(500));
    assert!(matches!(
        result,
        CommandResult::Stopped | CommandResult::NotAvailable
    ));
    drop(peer);
}

#[test]
fn the_event_stream_reports_every_connection_state() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);

    peer.wait_for_kind("hello", WAIT).expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", WAIT).expect("subscribed");
    peer.push_fixture("snapshot.json");

    let seen = wait_events(&spawned.events, WAIT, |seen| {
        seen.iter()
            .any(|event| matches!(event, BridgeEvent::State(state) if state.has_snapshot()))
    });
    let states: Vec<_> = seen
        .iter()
        .filter_map(|event| match event {
            BridgeEvent::Connection(status) => Some(status.state),
            _ => None,
        })
        .collect();
    assert_eq!(
        states,
        [
            HostConnectionState::Connecting,
            HostConnectionState::Connected
        ]
    );

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn the_bridge_never_parses_english_prose() {
    // A refusal code unknown to the projection still arrives as a message
    // string, and the feed stays live; only `host_stopping` ends it.
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(r#"{"proto":1,"kind":"error","code":"pairing_failed","message":"host_stopping"}"#);
    let state = wait_state(&spawned.events, WAIT, |state| {
        state.command_error().is_some()
    });
    assert_eq!(
        state.command_error().map(|notice| notice.code.as_str()),
        Some("pairing_failed")
    );

    stop(spawned.handle, peer, spawned.join);
}

#[test]
fn a_reply_without_a_pending_command_is_harmless() {
    let (transport, peer) = common::scripted();
    let (spawned, peer) = spawn_with(transport, peer, None);
    connect_and_snapshot(&spawned.handle, &peer, &spawned.events);

    peer.push(r#"{"proto":1,"kind":"reply","text":"unsolicited"}"#);
    peer.push(server_line(&fixture_with_revision(
        "session_changed.json",
        24,
    )));
    wait_state(&spawned.events, WAIT, |state| state.revision() == 24);

    stop(spawned.handle, peer, spawned.join);
}
