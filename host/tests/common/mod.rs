//! Shared helpers for the TLS and pairing integration tests.
//!
//! Each test file compiles its own copy of this module, so unused helpers are
//! expected in files that only need some of them.
#![allow(dead_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use rustls::pki_types::CertificateDer;
use sha2::Sha256;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wandpad::arbiter::Arbiter;
use wandpad::identity::HostIdentity;
use wandpad::input::{Command, FakeBackend, InputBackend};
use wandpad::net::{DisconnectHandle, Server};
use wandpad::pairing::{HostAdvertisement, PairSubmission, PairingManager};
use wandpad::proto::{self, Capability, Message};
use wandpad::session::SessionConfig;
use wandpad::status::StatusHandle;
use wandpad::text::TextState;

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub const DEADLINE: Duration = Duration::from_secs(10);
pub const STEP: Duration = Duration::from_millis(5);

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// A unique directory that is removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("wandpad-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the test directory");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn generate_identity(directory: &Path) -> HostIdentity {
    HostIdentity::load_or_generate(directory).expect("generate a test Host identity")
}

/// An advertisement for a test Host; the QR is never scanned in tests.
pub fn advertisement(port: u16) -> HostAdvertisement {
    HostAdvertisement {
        host: "127.0.0.1".to_owned(),
        port,
        fingerprint: "AA:BB".to_owned(),
        name: "desk".to_owned(),
    }
}

/// A pairing store in `directory`, empty until a test pairs.
pub fn pairing_manager(directory: &Path) -> Arc<PairingManager> {
    Arc::new(
        PairingManager::load(directory.join("pairings.toml"), advertisement(17321))
            .expect("load the test pairing store"),
    )
}

/// Create one approved pairing and return `(pairing_id, secret_hex)`.
pub fn issue_pairing(manager: &PairingManager) -> (String, String) {
    issue_pairing_named(manager, "test-client")
}

/// Create one approved pairing with a display name for the Host window.
pub fn issue_pairing_named(manager: &PairingManager, client_name: &str) -> (String, String) {
    let now = Instant::now();
    let offer = manager.start_pairing(now);
    let PairSubmission::Pending { id, .. } =
        manager.submit_pair(&offer.code, client_name, "127.0.0.1".parse().unwrap(), now)
    else {
        panic!("the test code was accepted");
    };
    let result = manager
        .approve(
            &id,
            vec![Capability::Mouse, Capability::Keyboard, Capability::Media],
            now,
        )
        .expect("approve the test pairing");
    (
        result.pairing_id.expect("pairing id"),
        result.secret.expect("pairing secret"),
    )
}

pub fn mac_hex(secret_hex: &str, nonce: &str) -> String {
    let secret = hex::decode(secret_hex).expect("hex secret");
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret).expect("HMAC key");
    mac.update(nonce.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Send `hello`, read `hello_ok` and then the `challenge`, answer `auth` and
/// expect `auth_ok`.
pub async fn authenticate(socket: &mut Ws, pairing_id: &str, secret_hex: &str) {
    const HELLO: &str = include_str!("../../../protocol/fixtures/hello.json");
    socket
        .send(WsMessage::Text(HELLO.to_owned().into()))
        .await
        .expect("send hello");
    let frame = socket
        .next()
        .await
        .expect("hello_ok")
        .expect("a valid frame");
    let WsMessage::Text(text) = frame else {
        panic!("expected a text hello_ok, got {frame:?}");
    };
    assert!(
        matches!(proto::decode(&text), Ok(Message::HelloOk(_))),
        "hello_ok comes before the challenge, got {text}"
    );
    let frame = socket
        .next()
        .await
        .expect("a challenge")
        .expect("a valid frame");
    let WsMessage::Text(text) = frame else {
        panic!("expected a text challenge, got {frame:?}");
    };
    let Message::Challenge(challenge) = proto::decode(&text).expect("decode the challenge") else {
        panic!("expected a challenge, got {text}");
    };
    let mac = mac_hex(secret_hex, &challenge.nonce);
    socket
        .send(WsMessage::Text(
            format!(r#"{{"t":"auth","pairing_id":"{pairing_id}","mac":"{mac}"}}"#).into(),
        ))
        .await
        .expect("send auth");
    let frame = socket
        .next()
        .await
        .expect("auth_ok")
        .expect("a valid frame");
    let WsMessage::Text(text) = frame else {
        panic!("expected auth_ok, got {frame:?}");
    };
    assert!(
        matches!(proto::decode(&text), Ok(Message::AuthOk(_))),
        "expected auth_ok, got {text}"
    );
}

/// A TLS 1.3 client configuration that trusts exactly `certificate`.
pub fn client_config(certificate: CertificateDer<'static>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(certificate)
        .expect("add the test Host certificate as the only root");

    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("the test client offers TLS 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

/// A TLS 1.2-only client (ring-backed, dev-only) to prove the Host refuses it.
#[cfg(not(windows))]
#[allow(deprecated)] // The test needs a TLS 1.2 provider; the Host does not use this.
pub fn tls12_client_config(certificate: CertificateDer<'static>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(certificate)
        .expect("add the test Host certificate as the only root");

    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS12])
    .expect("the ring client offers TLS 1.2")
    .with_root_certificates(roots)
    .with_no_client_auth();
    Arc::new(config)
}

/// Connect a real TLS WebSocket client with the given client configuration.
pub async fn connect(
    url: &str,
    config: Arc<rustls::ClientConfig>,
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let (socket, _) = tokio_tungstenite::connect_async_tls_with_config(
        url,
        None,
        false,
        Some(tokio_tungstenite::Connector::Rustls(config)),
    )
    .await?;
    Ok(socket)
}

/// Connect with a client that trusts the given certificate.
pub async fn connect_trusting(
    url: &str,
    certificate: CertificateDer<'static>,
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    connect(url, client_config(certificate)).await
}

/// A real Host listener sharing the test scaffolding used by every harness.
pub struct RunningHost {
    pub address: std::net::SocketAddr,
    pub status: StatusHandle,
    pub backend: Arc<dyn InputBackend>,
    /// Present for the default recording fake; `None` for a custom backend.
    fake: Option<Arc<FakeBackend>>,
    pub disconnects: DisconnectHandle,
    /// The in-memory pairing store the tests pair against.
    pub pairing: Arc<PairingManager>,
    /// The one-Session policy shared with the Host window.
    pub arbiter: Arc<Arbiter>,
    /// A pairing issued by [`RunningHost::start_paired`]; empty otherwise.
    pub pairing_id: String,
    pub secret: String,
    client_config: Arc<rustls::ClientConfig>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    _directory: Option<TempDir>,
}

impl RunningHost {
    /// Start a Host with a fresh identity owned by this value.
    pub async fn start(label: &str, config: SessionConfig) -> Self {
        let directory = TempDir::new(label);
        let identity = generate_identity(directory.path());
        let mut host = Self::start_with_identity(config, identity).await;
        host._directory = Some(directory);
        host
    }

    /// Start a Host with a fresh identity and a custom Input backend.
    pub async fn start_with_input(
        label: &str,
        config: SessionConfig,
        backend: Arc<dyn InputBackend>,
    ) -> Self {
        let directory = TempDir::new(label);
        let identity = generate_identity(directory.path());
        let mut host = Self::start_with_identity_and_input(config, identity, backend, None).await;
        host._directory = Some(directory);
        host
    }

    /// Start a Host with one approved Pairing, ready for `login`.
    pub async fn start_paired(label: &str, config: SessionConfig) -> Self {
        let mut host = Self::start(label, config).await;
        let (pairing_id, secret) = issue_pairing(&host.pairing);
        host.pairing_id = pairing_id;
        host.secret = secret;
        host
    }

    /// Start a Host whose backend can only inject mouse Commands.
    pub async fn start_mouse_only(label: &str, config: SessionConfig) -> Self {
        use wandpad::input::Capabilities;

        let directory = TempDir::new(label);
        let identity = generate_identity(directory.path());
        let mut host = Self::start_with_identity_and_backend(
            config,
            identity,
            FakeBackend::with_capabilities(Capabilities::MOUSE_ONLY),
        )
        .await;
        host._directory = Some(directory);
        host
    }

    /// Start a Host with an identity the caller already loaded.
    pub async fn start_with_identity(config: SessionConfig, identity: HostIdentity) -> Self {
        let fake = Arc::new(FakeBackend::new());
        Self::start_with_identity_and_input(config, identity, fake.clone(), Some(fake)).await
    }

    async fn start_with_identity_and_backend(
        config: SessionConfig,
        identity: HostIdentity,
        backend: FakeBackend,
    ) -> Self {
        let fake = Arc::new(backend);
        Self::start_with_identity_and_input(config, identity, fake.clone(), Some(fake)).await
    }

    async fn start_with_identity_and_input(
        config: SessionConfig,
        identity: HostIdentity,
        backend: Arc<dyn InputBackend>,
        fake: Option<Arc<FakeBackend>>,
    ) -> Self {
        let certificate = identity.certificate().clone();
        let client_config = client_config(certificate);
        let status = StatusHandle::new(0);
        // The status handle is the one live `text_full` source; seed the test
        // Host from the config the test asked for.
        if config.text_full.get() {
            status.set_text(TextState::Granted, None, true);
        }
        let pairing = Arc::new(PairingManager::in_memory(advertisement(0)));
        let server = Server::bind_with_status(
            ("127.0.0.1", 0),
            backend.clone(),
            None,
            config,
            status.clone(),
            identity,
            Arc::clone(&pairing),
        )
        .await
        .expect("bind the test Host");
        let address = server.local_addr().expect("read the bound address");
        let arbiter = server.arbiter();
        assert!(
            status.snapshot().listening,
            "binding the listener makes it listening"
        );
        assert_eq!(
            status.snapshot().port,
            address.port(),
            "status reports the actually bound port"
        );
        assert!(
            status.snapshot().identity_fingerprint.is_some(),
            "the running Host publishes its identity"
        );
        let disconnects = server.disconnect_handle();
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
                .expect("serve the test Host");
        });

        Self {
            address,
            status,
            backend,
            fake,
            disconnects,
            pairing,
            arbiter,
            pairing_id: String::new(),
            secret: String::new(),
            client_config,
            shutdown: Some(shutdown),
            task: Some(task),
            _directory: None,
        }
    }

    pub fn url(&self, scheme: &str) -> String {
        format!("{scheme}://{}/", self.address)
    }

    pub async fn connect(&self) -> Ws {
        connect(&self.url("wss"), self.client_config.clone())
            .await
            .expect("connect to the test Host")
    }

    /// Commands recorded by the default fake backend.
    pub fn commands(&self) -> Vec<Command> {
        self.fake
            .as_ref()
            .expect("this Host records Commands through the fake backend")
            .commands()
    }

    /// Pause the default fake backend after it records a Command.
    pub fn hold(&self) {
        self.fake
            .as_ref()
            .expect("this Host records Commands through the fake backend")
            .hold();
    }

    /// Resume the default fake backend.
    pub fn resume(&self) {
        self.fake
            .as_ref()
            .expect("this Host records Commands through the fake backend")
            .resume();
    }

    /// Run `hello` → `challenge` → `auth` with the issued Pairing.
    pub async fn login(&self, socket: &mut Ws) {
        authenticate(socket, &self.pairing_id, &self.secret).await;
    }

    /// Wait until a `pair` request reaches the Host window.
    pub async fn wait_for_pending(&self) {
        timeout(DEADLINE, async {
            loop {
                if self.pairing.pending().is_some() {
                    return;
                }
                sleep(STEP).await;
            }
        })
        .await
        .expect("the pairing request reaches the window");
    }

    /// Wait until a takeover request reaches the Host window.
    pub async fn wait_for_takeover(&self) -> wandpad::arbiter::TakeoverRequest {
        timeout(DEADLINE, async {
            loop {
                if let Some(request) = self.arbiter.pending() {
                    return request;
                }
                sleep(STEP).await;
            }
        })
        .await
        .expect("the takeover request reaches the Host window")
    }

    pub async fn wait_for_commands(&self, expected: usize) -> Vec<Command> {
        timeout(DEADLINE, async {
            loop {
                let commands = self.commands();
                if commands.len() >= expected {
                    return commands;
                }
                sleep(STEP).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "expected {expected} Commands, recorded {:?}",
                self.commands()
            )
        })
    }

    pub async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.task.take() {
            timeout(DEADLINE, task)
                .await
                .expect("the Host stops cleanly")
                .expect("the Host task does not panic");
        }
        assert!(
            !self.status.snapshot().listening,
            "a stopped Host is no longer listening"
        );
    }
}

impl Drop for RunningHost {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

/// A wrong certificate must fail certificate validation, not merely drop TCP.
pub fn assert_certificate_error(error: &WsError) {
    let text = error.to_string().to_lowercase();
    assert!(
        text.contains("certificate")
            || text.contains("unknownissuer")
            || text.contains("unknown issuer")
            || text.contains("invalid peer"),
        "expected a certificate validation failure, got: {error}"
    );
    assert!(
        !text.contains("connection reset") && !text.contains("unexpected eof"),
        "the Host must not be the one dropping the connection: {error}"
    );
}

/// A TLS version mismatch must be a protocol failure.
pub fn assert_protocol_error(error: &WsError) {
    let text = error.to_string().to_lowercase();
    assert!(
        text.contains("protocol")
            || text.contains("version")
            || text.contains("alert")
            || text.contains("tls"),
        "expected a TLS protocol failure, got: {error}"
    );
}
