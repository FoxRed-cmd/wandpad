//! Command-to-inject measurement through the real WebSocket endpoint.
//!
//! The fake backend is used deliberately: it keeps OS and desktop scheduling
//! out of the measurement, so the number describes the Host's own queue,
//! decode and dispatch path. The Host prints the Session's p50/p95 on exit;
//! run this test with `--nocapture` to read them for `docs/m0.md`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::identity::HostIdentity;
use wandpad::input::{Command, FakeBackend};
use wandpad::net::Server;
use wandpad::session::SessionConfig;

mod common;

const MOVES: usize = 500;

#[tokio::test]
async fn a_scripted_burst_is_measured_from_queue_to_backend_return() {
    let directory = common::TempDir::new("latency-harness");
    let identity = HostIdentity::load_or_generate(directory.path()).expect("generate identity");
    let certificate = identity.certificate().clone();
    let client_config = common::client_config(certificate);
    let backend = Arc::new(FakeBackend::new());
    let pairing = common::pairing_manager(directory.path());
    let (pairing_id, secret) = common::issue_pairing(&pairing);
    let server = Server::bind(
        ("127.0.0.1", 0),
        backend.clone(),
        SessionConfig::default(),
        identity,
        pairing,
    )
    .await
    .expect("bind the Host");
    let address = server.local_addr().expect("bound address");
    let (shutdown, stopped) = oneshot::channel();
    let host = tokio::spawn(async move {
        server
            .serve(async move {
                let _ = stopped.await;
            })
            .await
            .expect("serve the Host");
    });

    let mut socket = common::connect(&format!("wss://{address}/"), client_config)
        .await
        .expect("connect");
    common::authenticate(&mut socket, &pairing_id, &secret).await;

    // One Command per millisecond keeps the Host roughly caught up. Adjacent
    // motion may still coalesce under scheduler jitter, so the exact sample
    // count is not an assertion; the printed p50/p95 and the ~MOVES samples
    // are the measurement.
    for index in 0..MOVES {
        let dx = if index % 2 == 0 { 1.0 } else { -1.0 };
        socket
            .send(WsMessage::Text(
                format!(r#"{{"t":"move","dx":{dx},"dy":0.0}}"#).into(),
            ))
            .await
            .expect("send move");
        sleep(Duration::from_millis(1)).await;

        // A 1 ms cadence is not guaranteed on every desktop: Windows rounds
        // each sleep up, so this burst can take longer than the Host's 4 s
        // silence timeout. Keep the Session alive the way a real Client does.
        if index % 100 == 99 {
            socket
                .send(WsMessage::Text(
                    format!(r#"{{"t":"ping","id":{index},"ts":0}}"#).into(),
                ))
                .await
                .expect("send keepalive ping");
        }
    }
    for frame in [
        r#"{"t":"button","b":"left","down":true}"#,
        r#"{"t":"button","b":"left","down":false}"#,
        r#"{"t":"scroll","dx":0.0,"dy":2.0,"finish":true}"#,
    ] {
        socket
            .send(WsMessage::Text(frame.to_owned().into()))
            .await
            .expect("send command");
    }

    timeout(Duration::from_secs(5), async {
        loop {
            let commands = backend.commands();
            // Wait for the trailing scroll as well as the burst: sending `bye`
            // while it is still queued would drop it before injection.
            let scrolled = commands.iter().any(|command| {
                matches!(command, Command::Scroll { dy, .. } if (*dy - 2.0).abs() < f64::EPSILON)
            });
            if commands.len() >= MOVES / 2 && scrolled {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the burst reaches the backend");

    socket
        .send(WsMessage::Text(
            r#"{"t":"bye","code":"done","message":"leaving"}"#.to_owned().into(),
        ))
        .await
        .expect("send bye");
    let _ = timeout(Duration::from_secs(5), socket.next()).await;
    drop(socket);

    let _ = shutdown.send(());
    let _ = timeout(Duration::from_secs(5), host).await;

    let commands = backend.commands();
    assert!(
        commands.len() >= MOVES / 2,
        "got {} Commands",
        commands.len()
    );
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::Scroll { dy, .. } if (*dy - 2.0).abs() < f64::EPSILON
    )));
}
