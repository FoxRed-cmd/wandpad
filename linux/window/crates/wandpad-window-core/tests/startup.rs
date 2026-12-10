//! Startup and launcher behaviour with a fake clock, launcher and processes.

mod common;

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{
    FakeClock, FakeLauncher, ScriptedPeer, ScriptedTransport, SharedSink, recording_sink, scripted,
    unavailable,
};
use wandpad_window_core::bridge::{Bridge, BridgeConfig, SpawnedBridge};
use wandpad_window_core::protocol::ConfigField;
use wandpad_window_core::startup::{HostStartup, RetryPolicy};
use wandpad_window_core::state::HostConnectionState;
use wandpad_window_core::transport::Transport;

type Factory = Box<dyn FnMut() -> SpawnedBridge + Send>;

fn factory(transports: Vec<Box<dyn Transport>>) -> Factory {
    let mut queue: VecDeque<Box<dyn Transport>> = transports.into();
    Box::new(move || {
        let transport = queue
            .pop_front()
            .expect("the startup machine must not connect more often than the test scripted");
        Bridge::spawn(transport, None, BridgeConfig::default())
    })
}

fn build(
    transports: Vec<Box<dyn Transport>>,
    launcher: FakeLauncher,
    clock: FakeClock,
    policy: RetryPolicy,
) -> (HostStartup, SharedSink) {
    let (sink, boxed) = recording_sink();
    let startup = HostStartup::new(
        boxed,
        factory(transports),
        Box::new(launcher),
        Box::new(clock),
        policy,
    );
    (startup, sink)
}

fn closing_core() -> (ScriptedTransport, ScriptedPeer) {
    let (transport, peer) = scripted();
    peer.push_fixture("hello_ok.json");
    peer.push_fixture("snapshot.json");
    peer.close();
    (transport, peer)
}

#[test]
fn no_core_starts_it_and_then_connects() {
    let (closing, _peer) = closing_core();
    let (startup, sink) = build(
        vec![Box::new(unavailable()), Box::new(closing)],
        FakeLauncher::new("/stub/wandpad"),
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;
    let cancel = AtomicBool::new(false);

    let final_status = startup.start(&cancel);

    assert_eq!(final_status.state, HostConnectionState::Stopped);
    assert_eq!(final_status.code.as_deref(), Some("host_stopped"));
    assert!(final_status.offers_close());

    let connections = sink.connection_states();
    assert!(
        connections
            .iter()
            .any(|status| status.state == HostConnectionState::StartingCore),
        "the window says it is starting the Host: {connections:?}"
    );
    assert!(
        connections
            .iter()
            .any(|status| status.state == HostConnectionState::Connected),
        "the window connected once the core answered: {connections:?}"
    );

    let status = sink.status();
    assert_eq!(status.state, HostConnectionState::Stopped);
    assert_eq!(status.code.as_deref(), Some("host_stopped"));
    assert!(!sink.states().is_empty(), "the snapshot reached the sink");
}

#[test]
fn the_launcher_is_used_exactly_once_by_one_start() {
    let (closing, _peer) = closing_core();
    let launcher = FakeLauncher::new("/stub/wandpad");
    let launches = Arc::clone(&launcher.launches);
    let (startup, _sink) = build(
        vec![Box::new(unavailable()), Box::new(closing)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;

    startup.start(&AtomicBool::new(false));

    assert_eq!(launches.load(Ordering::SeqCst), 1);
    assert_eq!(
        startup.core_executable_path().to_string_lossy(),
        "/stub/wandpad"
    );
}

#[test]
fn a_core_that_cannot_start_names_the_expected_path() {
    let mut launcher = FakeLauncher::new("/stub/wandpad");
    launcher.failure = Some((
        io::ErrorKind::NotFound,
        "the Host executable was not found at /stub/wandpad".to_owned(),
    ));
    let (startup, sink) = build(
        vec![Box::new(unavailable())],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;

    let final_status = startup.start(&AtomicBool::new(false));

    assert_eq!(final_status.state, HostConnectionState::StartFailed);
    assert_eq!(final_status.code.as_deref(), Some("host_start_failed"));
    assert_eq!(final_status.core_path.as_deref(), Some("/stub/wandpad"));
    let message = final_status.message.as_deref().expect("a failure message");
    assert!(
        message.contains("/stub/wandpad"),
        "the failure must name the expected executable: {message}"
    );
    assert!(final_status.offers_close());
    assert_eq!(sink.status().state, HostConnectionState::StartFailed);
}

#[test]
fn a_core_that_exits_during_startup_fails_with_its_path() {
    let mut launcher = FakeLauncher::new("/stub/wandpad");
    launcher.exited = Arc::new(AtomicBool::new(true));
    let (startup, sink) = build(
        vec![Box::new(unavailable()), Box::new(unavailable())],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;

    let final_status = startup.start(&AtomicBool::new(false));

    assert_eq!(final_status.state, HostConnectionState::StartFailed);
    let message = final_status.message.as_deref().expect("a failure message");
    assert!(
        message.contains("Host") && message.contains("stopped"),
        "{message}"
    );
    assert!(message.contains("/stub/wandpad"), "{message}");
    assert!(final_status.core_path.as_deref() == Some("/stub/wandpad"));
    assert_eq!(sink.status().state, HostConnectionState::StartFailed);
}

#[test]
fn a_host_that_stops_after_connecting_is_reported_stopped_without_launching() {
    let (closing, _peer) = closing_core();
    let launcher = FakeLauncher::new("/stub/wandpad");
    let launches = Arc::clone(&launcher.launches);
    let (startup, sink) = build(
        vec![Box::new(closing)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;

    let final_status = startup.start(&AtomicBool::new(false));

    assert_eq!(
        launches.load(Ordering::SeqCst),
        0,
        "a live core is never relaunched"
    );
    assert_eq!(final_status.state, HostConnectionState::Stopped);
    assert_eq!(final_status.code.as_deref(), Some("host_stopped"));
    assert!(sink.status().offers_close());
    assert!(
        !sink
            .connection_states()
            .iter()
            .any(|status| status.state == HostConnectionState::StartingCore),
        "an existing Host must not flash the start state"
    );
}

#[test]
fn a_running_core_that_refuses_is_shown_as_is_and_not_relaunched() {
    let (transport, peer) = scripted();
    peer.push(r#"{"proto":2,"kind":"hello_ok"}"#);
    let launcher = FakeLauncher::new("/stub/wandpad");
    let launches = Arc::clone(&launcher.launches);
    let (startup, sink) = build(
        vec![Box::new(transport)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let mut startup = startup;

    let final_status = startup.start(&AtomicBool::new(false));

    assert_eq!(final_status.state, HostConnectionState::Refused);
    assert_eq!(final_status.code.as_deref(), Some("protocol_mismatch"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    assert_eq!(sink.status().state, HostConnectionState::Refused);
}

#[test]
fn retrying_is_bounded_and_the_delay_grows() {
    let transports: Vec<Box<dyn Transport>> = (0..8)
        .map(|_| Box::new(unavailable()) as Box<dyn Transport>)
        .collect();
    let clock = FakeClock::new();
    let delays = clock.delays();
    let policy = RetryPolicy {
        initial_delay: Duration::from_millis(100),
        maximum_delay: Duration::from_millis(400),
        budget: Duration::from_secs(1),
    };
    let (startup, sink) = build(
        transports,
        FakeLauncher::new("/stub/wandpad"),
        clock,
        policy,
    );
    let mut startup = startup;

    let final_status = startup.start(&AtomicBool::new(false));

    assert_eq!(final_status.state, HostConnectionState::StartFailed);
    assert_eq!(sink.status().state, HostConnectionState::StartFailed);
    assert_eq!(sink.status().code.as_deref(), Some("host_start_failed"));

    let delays = delays.lock().unwrap().clone();
    assert!(!delays.is_empty());
    assert!(
        delays
            .iter()
            .all(|delay| *delay <= Duration::from_millis(400))
    );
    assert!(
        delays.windows(2).all(|pair| pair[0] <= pair[1]),
        "the delay must not shrink: {delays:?}"
    );
    let elapsed: Duration = delays.iter().sum();
    assert!(elapsed <= Duration::from_millis(1500));
}

#[test]
fn cancellation_stops_retrying_without_a_start_failure() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut clock = FakeClock::new();
    clock.cancel = Some(Arc::clone(&cancel));
    let launcher = FakeLauncher::new("/stub/wandpad");
    let launches = Arc::clone(&launcher.launches);
    let (startup, sink) = build(
        vec![Box::new(unavailable()), Box::new(unavailable())],
        launcher,
        clock,
        RetryPolicy::default(),
    );
    let mut startup = startup;

    let final_status = startup.start(&cancel);

    assert_eq!(launches.load(Ordering::SeqCst), 1);
    assert_eq!(final_status.state, HostConnectionState::StartingCore);
    assert_ne!(final_status.state, HostConnectionState::StartFailed);
    assert_eq!(sink.status().state, HostConnectionState::StartingCore);
    assert!(
        !sink.status().offers_close(),
        "starting is transient, not dead"
    );
}

#[test]
fn commands_pass_through_the_current_connection() {
    let (transport, peer) = scripted();
    let launcher = FakeLauncher::new("/stub/wandpad");
    let (startup, sink) = build(
        vec![Box::new(transport)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let commands = startup.commands();
    let mut startup = startup;
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_cancel = Arc::clone(&cancel);
    let runner = std::thread::spawn(move || startup.start(&thread_cancel));

    peer.wait_for_kind("hello", Duration::from_secs(2))
        .expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", Duration::from_secs(2))
        .expect("subscribe written");
    peer.push_fixture("snapshot.json");

    common::wait_until(Duration::from_secs(2), || {
        (sink.status().state == HostConnectionState::Connected).then_some(())
    })
    .expect("startup reports connected");

    let disconnect = commands.disconnect().expect("a live connection");
    peer.wait_for_kind("disconnect", Duration::from_secs(2))
        .expect("disconnect written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"disconnected"}"#);
    assert_eq!(
        disconnect.wait(Duration::from_secs(2)),
        wandpad_window_core::bridge::CommandResult::Ok
    );

    commands.report_visibility(true);
    let visibility = peer
        .wait_for_kind("window_visible", Duration::from_secs(2))
        .expect("visibility written");
    assert!(visibility.contains("\"visible\":true"));

    let quit = commands
        .quit(Duration::from_secs(2))
        .expect("a live connection");
    peer.wait_for_kind("quit", Duration::from_secs(2))
        .expect("quit written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"quitting"}"#);
    assert_eq!(
        quit.wait(Duration::from_secs(2)),
        wandpad_window_core::bridge::CommandResult::Ok
    );

    peer.close();
    let final_status = runner.join().expect("startup thread");
    assert_eq!(final_status.state, HostConnectionState::Stopped);
}

#[test]
fn the_full_text_action_passes_through_the_current_connection() {
    let (transport, peer) = scripted();
    let launcher = FakeLauncher::new("/stub/wandpad");
    let (startup, _sink) = build(
        vec![Box::new(transport)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let commands = startup.commands();
    assert!(
        commands.text_open().is_none(),
        "no action before a connection exists"
    );

    let mut startup = startup;
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_cancel = Arc::clone(&cancel);
    let runner = std::thread::spawn(move || startup.start(&thread_cancel));

    peer.wait_for_kind("hello", Duration::from_secs(2))
        .expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", Duration::from_secs(2))
        .expect("subscribe written");
    peer.push_fixture("snapshot.json");
    common::wait_until(Duration::from_secs(2), || {
        peer.written()
            .iter()
            .any(|line| common::kind_of(line) == "subscribe")
            .then_some(())
    })
    .expect("the connection is live");

    let ticket = commands.text_open().expect("a live connection");
    peer.wait_for_kind("text_open", Duration::from_secs(2))
        .expect("text_open written");
    peer.push(r#"{"proto":1,"kind":"reply","text":"ok"}"#);
    assert_eq!(
        ticket.wait(Duration::from_secs(2)),
        wandpad_window_core::bridge::CommandResult::Ok
    );

    peer.close();
    let _ = runner.join();
}

#[test]
fn a_setting_change_passes_through_the_current_connection() {
    let (transport, peer) = scripted();
    let launcher = FakeLauncher::new("/stub/wandpad");
    let (startup, _sink) = build(
        vec![Box::new(transport)],
        launcher,
        FakeClock::new(),
        RetryPolicy::default(),
    );
    let commands = startup.commands();
    assert!(
        commands.set(ConfigField::Port(18001)).is_none(),
        "no setting is sent before a connection exists"
    );

    let mut startup = startup;
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_cancel = Arc::clone(&cancel);
    let runner = std::thread::spawn(move || startup.start(&thread_cancel));

    peer.wait_for_kind("hello", Duration::from_secs(2))
        .expect("hello written");
    peer.push_fixture("hello_ok.json");
    peer.wait_for_kind("subscribe", Duration::from_secs(2))
        .expect("subscribe written");
    peer.push_fixture("snapshot.json");
    common::wait_until(Duration::from_secs(2), || {
        peer.written()
            .iter()
            .any(|line| common::kind_of(line) == "subscribe")
            .then_some(())
    })
    .expect("the connection is live");

    let ticket = commands
        .set(ConfigField::Port(18001))
        .expect("a live connection");
    let line = peer
        .wait_for_kind("set", Duration::from_secs(2))
        .expect("set written");
    assert!(line.contains(r#""field":"port""#), "{line}");
    assert!(line.contains("\"value\":18001"), "{line}");
    peer.push_fixture("set_ack.json");
    assert_eq!(
        ticket.wait(Duration::from_secs(2)),
        wandpad_window_core::bridge::CommandResult::Ok
    );

    peer.close();
    let _ = runner.join();
}

#[test]
fn the_status_starts_as_connecting_and_the_path_is_available_before_start() {
    let (startup, _sink) = build(
        vec![Box::new(unavailable())],
        FakeLauncher::new("/stub/wandpad"),
        FakeClock::new(),
        RetryPolicy::default(),
    );
    assert_eq!(startup.status().state, HostConnectionState::Connecting);
    assert_eq!(startup.status().code.as_deref(), Some("host_connecting"));
    assert_eq!(
        startup.core_executable_path().to_string_lossy(),
        "/stub/wandpad"
    );
}
