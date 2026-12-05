//! `wandpad status` talks to a running Host over the local socket, not HTTP.

use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc;

use wandpad::single_instance::{IpcServer, SOCKET_NAME};
use wandpad::status::StatusHandle;

#[test]
fn status_reports_the_running_host_and_then_not_running() {
    let status = StatusHandle::new(17321, false);
    status.set_listening(17321);
    status.session_started();
    let (control, _requests) = mpsc::channel();
    let server = IpcServer::start(SOCKET_NAME, status.clone(), control, Arc::new(|| {}))
        .expect("start a fake running Host");

    let output = Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg("status")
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
        .output()
        .expect("run wandpad status without a Host");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "not running"
    );
}
