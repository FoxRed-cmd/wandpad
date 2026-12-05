//! Shared helpers for the TLS integration tests.
//!
//! Each test file compiles its own copy of this module, so unused helpers are
//! expected in files that only need some of them.
#![allow(dead_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustls::pki_types::CertificateDer;
use tokio::net::TcpStream;
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Error as WsError;
use wandpad::identity::HostIdentity;

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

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

pub fn assert_tls_error(error: &WsError) {
    let text = error.to_string().to_lowercase();
    assert!(
        text.contains("tls")
            || text.contains("certificate")
            || text.contains("protocol")
            || text.contains("handshake")
            || text.contains("io error")
            || text.contains("connection reset")
            || text.contains("unexpected eof")
            || text.contains("peer"),
        "expected a TLS handshake failure, got: {error}"
    );
}
