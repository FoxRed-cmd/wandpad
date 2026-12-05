//! The real TLS seam: a rustls WebSocket client against the TLS-only Host.
//!
//! These tests use the actual listener and handshake, not a mocked transport:
//! a matching pinned identity connects, a different certificate is rejected,
//! TLS 1.2 is refused, plaintext never reaches the Session, and the identity
//! survives a Host restart.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::identity::HostIdentity;
use wandpad::input::FakeBackend;
use wandpad::net::Server;
use wandpad::session::SessionConfig;
use wandpad::status::StatusHandle;

mod common;

use common::{TempDir, Ws, generate_identity};

const HELLO: &str = include_str!("../../protocol/fixtures/hello.json");
const DEADLINE: Duration = Duration::from_secs(10);

struct RunningHost {
    address: std::net::SocketAddr,
    status: StatusHandle,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl RunningHost {
    async fn start(directory: &TempDir, identity: HostIdentity) -> Self {
        let status = StatusHandle::new(0, false);
        let server = Server::bind_with_status(
            ("127.0.0.1", 0),
            Arc::new(FakeBackend::new()),
            SessionConfig::default(),
            status.clone(),
            identity,
        )
        .await
        .expect("bind the TLS Host");
        let address = server.local_addr().expect("bound address");
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
                .expect("serve the TLS Host");
        });
        let _ = directory;
        Self {
            address,
            status,
            shutdown,
            task,
        }
    }

    fn url(&self, scheme: &str) -> String {
        format!("{scheme}://{}/", self.address)
    }

    async fn stop(self) {
        let _ = self.shutdown.send(());
        timeout(DEADLINE, self.task)
            .await
            .expect("the Host stops cleanly")
            .expect("the Host task does not panic");
        assert!(
            !self.status.snapshot().listening,
            "a stopped Host is no longer listening"
        );
    }
}

async fn hello(socket: &mut Ws) {
    socket
        .send(WsMessage::Text(HELLO.to_owned().into()))
        .await
        .expect("send hello");
    let frame = timeout(DEADLINE, socket.next())
        .await
        .expect("hello is answered")
        .expect("the connection stays open")
        .expect("a valid frame");
    assert!(matches!(frame, WsMessage::Text(_)));
}

#[tokio::test]
async fn a_client_with_the_pinned_identity_completes_the_session() {
    let directory = TempDir::new("tls-match");
    let identity = generate_identity(directory.path());
    let certificate = identity.certificate().clone();
    let host = RunningHost::start(&directory, identity).await;
    let mut socket = common::connect_trusting(&host.url("wss"), certificate)
        .await
        .expect("the matching identity connects");

    hello(&mut socket).await;

    let MaybeTlsStream::Rustls(tls) = socket.get_ref() else {
        panic!("the test client connected without TLS");
    };
    assert_eq!(
        tls.get_ref().1.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3),
        "the Host negotiates TLS 1.3"
    );

    drop(socket);
    host.stop().await;
}

#[tokio::test]
async fn a_client_that_trusts_a_different_certificate_is_rejected() {
    let directory = TempDir::new("tls-mismatch");
    let identity = generate_identity(directory.path());
    let host = RunningHost::start(&directory, identity).await;

    let other_directory = TempDir::new("tls-mismatch-other");
    let other = generate_identity(other_directory.path());
    let wrong_certificate = other.certificate().clone();

    let error = timeout(
        DEADLINE,
        common::connect_trusting(&host.url("wss"), wrong_certificate),
    )
    .await
    .expect("the handshake finishes")
    .expect_err("a different Host identity must not connect");
    common::assert_tls_error(&error);

    host.stop().await;
}

#[cfg(not(windows))]
#[tokio::test]
async fn a_tls_1_2_client_is_refused() {
    let directory = TempDir::new("tls-12");
    let identity = generate_identity(directory.path());
    let certificate = identity.certificate().clone();
    let host = RunningHost::start(&directory, identity).await;

    let tls12 = common::tls12_client_config(certificate);
    let error = timeout(DEADLINE, common::connect(&host.url("wss"), tls12))
        .await
        .expect("the handshake finishes")
        .expect_err("TLS 1.2 must be refused");
    common::assert_tls_error(&error);

    host.stop().await;
}

#[tokio::test]
async fn a_plaintext_client_cannot_complete_a_session() {
    let directory = TempDir::new("tls-plaintext");
    let identity = generate_identity(directory.path());
    let host = RunningHost::start(&directory, identity).await;

    let attempt = timeout(DEADLINE, tokio_tungstenite::connect_async(host.url("ws")))
        .await
        .expect("the plaintext attempt finishes");

    assert!(
        attempt.is_err(),
        "a plaintext WebSocket must not reach the Session"
    );
    assert_eq!(
        host.status.snapshot().active_sessions,
        0,
        "no Session was started"
    );

    host.stop().await;
}

#[tokio::test]
async fn a_silent_tcp_connection_does_not_block_a_real_client() {
    let directory = TempDir::new("tls-slow-client");
    let identity = generate_identity(directory.path());
    let certificate = identity.certificate().clone();
    let host = RunningHost::start(&directory, identity).await;

    // Open TCP and never start a TLS handshake.
    let _silent = tokio::net::TcpStream::connect(host.address)
        .await
        .expect("open a silent TCP connection");
    sleep(Duration::from_millis(50)).await;

    let mut socket = timeout(
        Duration::from_secs(2),
        common::connect_trusting(&host.url("wss"), certificate),
    )
    .await
    .expect("a silent connection must not block the next one")
    .expect("the real client still connects");
    hello(&mut socket).await;

    drop(socket);
    drop(_silent);
    host.stop().await;
}

#[tokio::test]
async fn the_same_identity_is_served_after_a_host_restart() {
    let directory = TempDir::new("tls-restart");
    let first = generate_identity(directory.path());
    let fingerprint = first.fingerprint();
    let certificate = first.certificate().clone();
    let host = RunningHost::start(&directory, first).await;
    let mut socket = common::connect_trusting(&host.url("wss"), certificate.clone())
        .await
        .expect("the first Host accepts the pinned identity");
    hello(&mut socket).await;
    drop(socket);
    host.stop().await;

    let restarted = generate_identity(directory.path());
    assert_eq!(
        restarted.fingerprint(),
        fingerprint,
        "the Host identity is stable across restarts"
    );
    let host = RunningHost::start(&directory, restarted).await;
    let mut socket = common::connect_trusting(&host.url("wss"), certificate)
        .await
        .expect("the restarted Host still serves the pinned identity");
    hello(&mut socket).await;

    // Let the heartbeat/tick loop observe the connection before teardown.
    sleep(Duration::from_millis(10)).await;
    drop(socket);
    host.stop().await;
}
