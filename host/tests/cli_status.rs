//! `wandpad status` talks to a running Host over the local socket, not HTTP.

use std::process::Command;

use wandpad::identity::Fingerprint;
use wandpad::single_instance::{Control, IpcServer, TEST_SOCKET_NAME_ENV, socket_name};
use wandpad::status::StatusHandle;

#[test]
fn status_reports_the_running_host_and_then_not_running() {
    // Isolate the test from a real Host that may be running for this user.
    let name = format!("{}-test-{}", socket_name(), std::process::id());
    let status = StatusHandle::new(17321, false);
    status.set_listening(17321);
    status.session_started();
    status.set_identity_fingerprint(Fingerprint::from_bytes([0xAA; 32]));
    let server =
        IpcServer::start(&name, status.clone(), Control::new()).expect("start a fake running Host");

    let output = Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg("status")
        .env(TEST_SOCKET_NAME_ENV, &name)
        .output()
        .expect("run wandpad status");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        status.summary()
    );

    drop(server);

    let output = Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg("status")
        .env(TEST_SOCKET_NAME_ENV, &name)
        .output()
        .expect("run wandpad status without a Host");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not running"
    );
}
