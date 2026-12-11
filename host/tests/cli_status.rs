//! `wandpad status`/`pair`/`disconnect` talk to a running Host over the local
//! socket, not HTTP, and print exactly what the Host answered.

use std::process::Command;

use wandpad::identity::Fingerprint;
use wandpad::net::DisconnectHandle;
use wandpad::single_instance::{Control, IpcServer, TEST_SOCKET_NAME_ENV, socket_name};
use wandpad::status::StatusHandle;

fn run(name: &str, command: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg(command)
        .env(TEST_SOCKET_NAME_ENV, name)
        .output()
        .expect("run wandpad")
}

#[test]
fn status_reports_the_running_host_and_then_not_running() {
    // Isolate the test from a real Host that may be running for this user.
    let name = format!("{}-test-{}", socket_name(), std::process::id());
    let status = StatusHandle::new(17321);
    status.set_listening(17321);
    status.session_started();
    status.set_identity_fingerprint(Fingerprint::from_bytes([0xAA; 32]));
    let (disconnects, _signals) = DisconnectHandle::new();
    let server =
        IpcServer::start_with_disconnect(&name, status.clone(), Control::new(), disconnects)
            .expect("start a fake running Host");

    let output = run(&name, "status");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        format!("{}; advertising 127.0.0.1:17321", status.summary())
    );

    drop(server);

    let output = run(&name, "status");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not running"
    );
}

#[test]
fn pair_asks_the_running_host_to_open_the_pair_page() {
    let name = format!("{}-pair-test-{}", socket_name(), std::process::id());
    let status = StatusHandle::new(17321);
    let control = Control::new();
    let (disconnects, _signals) = DisconnectHandle::new();
    let server = IpcServer::start_with_disconnect(
        &name,
        status,
        std::sync::Arc::clone(&control),
        disconnects,
    )
    .expect("start a fake running Host");

    let output = run(&name, "pair");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "opening the Pair page"
    );
    assert!(control.take_pair_request());
    assert!(
        control.take_show_request(),
        "pairing also brings a hidden window back"
    );

    drop(server);
}

#[test]
fn pair_without_a_running_host_reports_not_running_and_fails() {
    let name = format!("{}-pair-absent-{}", socket_name(), std::process::id());

    let output = run(&name, "pair");

    assert!(!output.status.success(), "no Host means a non-zero exit");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not running"
    );
}

#[test]
fn disconnect_prints_the_host_reply_and_fails_without_a_host() {
    let name = format!("{}-disconnect-test-{}", socket_name(), std::process::id());
    let status = StatusHandle::new(17321);
    let (disconnects, mut signals) = DisconnectHandle::new();
    let server =
        IpcServer::start_with_disconnect(&name, status.clone(), Control::new(), disconnects)
            .expect("start a fake running Host");

    // Idle: never claim a Session was ended.
    let output = run(&name, "disconnect");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "no active Session"
    );
    assert!(signals.try_recv().is_err(), "no Session to signal");

    status.session_started();
    let output = run(&name, "disconnect");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "disconnected"
    );
    assert!(signals.try_recv().is_ok(), "the live Session is signalled");

    drop(server);

    let output = run(&name, "disconnect");
    assert!(!output.status.success(), "no Host means a non-zero exit");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not running"
    );
}
