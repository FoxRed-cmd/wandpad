//! The Host's stable TLS identity.
//!
//! On first run the Host generates a self-signed ECDSA P-256 certificate and
//! stores it beside the config with owner-only permissions. The SHA-256
//! fingerprint of the certificate's SubjectPublicKeyInfo is the Host identity
//! the Client pins (`docs/spec.md` §4).
//!
//! An existing identity is never regenerated: a missing, unreadable or
//! mismatched key/certificate pair is a user-facing error. Replacing an
//! identity is therefore always a deliberate action (delete both files).

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p256::ecdsa::SigningKey as P256SigningKey;
use p256::ecdsa::signature::Signer;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use rand_core::RngCore;
use rcgen::{
    CertificateParams, DnType, PublicKeyData, SerialNumber, SignatureAlgorithm, SigningKey,
};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::ParsedCertificate;
use sha2::{Digest, Sha256};

/// PEM file holding the self-signed certificate.
pub const CERT_FILE: &str = "identity.crt.pem";
/// PEM file holding the matching PKCS#8 private key.
pub const KEY_FILE: &str = "identity.key.pem";

/// The SHA-256 digest of a certificate's SubjectPublicKeyInfo (SPKI).
///
/// This is the same value OkHttp calls a `sha256/` certificate pin, rendered as
/// uppercase colon-separated hex for people.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Hash one DER-encoded SubjectPublicKeyInfo.
    pub fn of_spki(spki_der: &[u8]) -> Self {
        Self(Sha256::digest(spki_der).into())
    }

    /// Hash the SPKI of a DER-encoded certificate.
    pub fn of_certificate(cert: &CertificateDer<'_>) -> Result<Self, IdentityError> {
        let parsed = ParsedCertificate::try_from(cert).map_err(|error| {
            IdentityError::new(format!("certificate is not valid X.509: {error}"))
        })?;
        Ok(Self::of_spki(parsed.subject_public_key_info().as_ref()))
    }

    /// Uppercase hex without separators.
    pub fn hex(self) -> String {
        let mut text = String::with_capacity(64);
        for byte in self.0 {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02X}");
        }
        text
    }

    /// Uppercase hex with a colon between every byte.
    pub fn colon_hex(self) -> String {
        self.hex()
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).expect("hex is ASCII"))
            .collect::<Vec<_>>()
            .join(":")
    }

    /// The raw digest bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.colon_hex())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Fingerprint")
            .field(&self.hex())
            .finish()
    }
}

/// The single ECDSA P-256 key used to sign the Host certificate.
///
/// It is backed by RustCrypto rather than a C crypto library, so the Host
/// builds for the Windows target from any CI runner and the TLS provider in
/// [`rustls_pure`] validates the same curve.
struct HostSigningKey {
    signing: P256SigningKey,
    public: Vec<u8>,
}

impl HostSigningKey {
    fn generate() -> Result<Self, IdentityError> {
        let signing = P256SigningKey::random(&mut rand_core::OsRng);
        let public = signing
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec();
        Ok(Self { signing, public })
    }

    fn to_pkcs8_pem(&self) -> Result<String, IdentityError> {
        self.signing
            .to_pkcs8_pem(LineEnding::LF)
            .map(|pem| pem.to_string())
            .map_err(|error| IdentityError::new(format!("could not encode the Host key: {error}")))
    }

    fn to_pkcs8_der(&self) -> Result<Vec<u8>, IdentityError> {
        self.signing
            .to_pkcs8_der()
            .map(|der| der.as_bytes().to_vec())
            .map_err(|error| IdentityError::new(format!("could not encode the Host key: {error}")))
    }
}

impl PublicKeyData for HostSigningKey {
    fn der_bytes(&self) -> &[u8] {
        &self.public
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

impl SigningKey for HostSigningKey {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        let signature: p256::ecdsa::Signature = self.signing.sign(message);
        Ok(signature.to_der().as_bytes().to_vec())
    }
}

/// The certificate, private key and stable fingerprint served by the Host.
#[derive(Debug)]
pub struct HostIdentity {
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    fingerprint: Fingerprint,
}

impl HostIdentity {
    /// Load the identity from `directory`, generating it on the very first run.
    ///
    /// A half-written or unreadable identity is never silently replaced.
    pub fn load_or_generate(directory: &Path) -> Result<Self, IdentityError> {
        let cert_path = directory.join(CERT_FILE);
        let key_path = directory.join(KEY_FILE);

        match (cert_path.exists(), key_path.exists()) {
            (true, true) => Self::load(&cert_path, &key_path),
            (false, false) => Self::generate(directory, &cert_path, &key_path),
            (true, false) => Err(IdentityError::new(format!(
                "Host identity is incomplete: {} exists but {} is missing. \
                 Refusing to regenerate; restore the key or delete both files to create a new identity.",
                cert_path.display(),
                key_path.display()
            ))),
            (false, true) => Err(IdentityError::new(format!(
                "Host identity is incomplete: {} exists but {} is missing. \
                 Refusing to regenerate; restore the certificate or delete both files to create a new identity.",
                key_path.display(),
                cert_path.display()
            ))),
        }
    }

    fn load(cert_path: &Path, key_path: &Path) -> Result<Self, IdentityError> {
        let cert = CertificateDer::pem_file_iter(cert_path)
            .map_err(|error| {
                IdentityError::new(format!(
                    "could not read the Host certificate {}: {error}",
                    cert_path.display()
                ))
            })?
            .next()
            .ok_or_else(|| {
                IdentityError::new(format!(
                    "the Host certificate {} contains no certificate. \
                     Refusing to regenerate; delete both identity files to create a new identity.",
                    cert_path.display()
                ))
            })?
            .map_err(|error| {
                IdentityError::new(format!(
                    "could not parse the Host certificate {}: {error}. \
                     Refusing to regenerate; restore the certificate or delete both files to create a new identity.",
                    cert_path.display()
                ))
            })?;
        let key = PrivateKeyDer::from_pem_file(key_path).map_err(|error| {
            IdentityError::new(format!(
                "could not load the Host private key {}: {error}. \
                 Refusing to regenerate; restore the key or delete both files to create a new identity.",
                key_path.display()
            ))
        })?;
        let fingerprint = Fingerprint::of_certificate(&cert)?;
        Ok(Self {
            cert,
            key,
            fingerprint,
        })
    }

    fn generate(
        directory: &Path,
        cert_path: &Path,
        key_path: &Path,
    ) -> Result<Self, IdentityError> {
        fs::create_dir_all(directory).map_err(|error| {
            IdentityError::new(format!(
                "could not create the config directory {}: {error}",
                directory.display()
            ))
        })?;

        let mut params = CertificateParams::new(vec![
            "localhost".to_owned(),
            "127.0.0.1".to_owned(),
            "::1".to_owned(),
        ])
        .map_err(|error| {
            IdentityError::new(format!("could not build certificate parameters: {error}"))
        })?;
        params
            .distinguished_name
            .push(DnType::CommonName, "Wandpad Host");
        let mut serial = [0u8; 20];
        rand_core::OsRng.fill_bytes(&mut serial);
        // Keep the DER INTEGER positive.
        serial[0] &= 0x7f;
        params.serial_number = Some(SerialNumber::from_slice(&serial));

        let key = HostSigningKey::generate()?;
        let cert = params.self_signed(&key).map_err(|error| {
            IdentityError::new(format!("could not generate the Host certificate: {error}"))
        })?;

        let key_pem = key.to_pkcs8_pem()?;
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_pkcs8_der()?));
        let cert_der = cert.der().clone();
        let fingerprint = Fingerprint::of_certificate(&cert_der)?;

        write_new_private_file(key_path, key_pem.as_bytes()).map_err(|error| {
            IdentityError::new(format!(
                "could not write the Host private key {}: {error}",
                key_path.display()
            ))
        })?;
        if let Err(error) = write_new_private_file(cert_path, cert.pem().as_bytes()) {
            // Keep the key: the next run reports an incomplete identity instead
            // of silently generating a different one.
            return Err(IdentityError::new(format!(
                "could not write the Host certificate {}: {error}",
                cert_path.display()
            )));
        }

        Ok(Self {
            cert: cert_der,
            key: key_der,
            fingerprint,
        })
    }

    /// The stable identity the Client pins.
    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    /// The certificate served during the TLS handshake.
    pub fn certificate(&self) -> &CertificateDer<'static> {
        &self.cert
    }

    /// A TLS 1.3-only server configuration using this identity.
    pub fn server_config(&self) -> Result<Arc<ServerConfig>, IdentityError> {
        let mut config = ServerConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|error| IdentityError::new(format!("could not enable TLS 1.3: {error}")))?
            .with_no_client_auth()
            .with_single_cert(vec![self.cert.clone()], self.key.clone_key())
            .map_err(|error| {
                IdentityError::new(format!(
                    "could not use the Host certificate and key: {error}. \
                     Refusing to regenerate; check that the files belong together."
                ))
            })?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}

/// Write a new file that must not already exist, atomically.
///
/// The bytes go to a sibling temporary file first and are then published with
/// a hard link (Unix) or rename (Windows), so an existing identity is never
/// overwritten and a crash cannot leave a partial destination file.
fn write_new_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = temporary_path(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = match options.open(&temporary) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            fs::remove_file(&temporary)?;
            options.open(&temporary)?
        }
        result => result?,
    };
    file.write_all(bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }

    if let Err(error) = publish_new(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let _ = fs::remove_file(&temporary);
    Ok(())
}

#[cfg(unix)]
fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    // `hard_link` creates the destination only if it does not exist. Both
    // paths live in the same directory, so this cannot cross filesystems.
    fs::hard_link(temporary, destination)
}

#[cfg(windows)]
fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    // Unlike Unix `rename`, the Windows primitive refuses an existing target.
    fs::rename(temporary, destination)
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "identity".to_owned());
    path.with_file_name(format!("{name}.tmp.{}", std::process::id()))
}

/// A Host identity could not be loaded, generated or used; the message is
/// user-facing and must not suggest silent regeneration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityError {
    message: String,
}

impl IdentityError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The human-readable reason.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for IdentityError {}

#[cfg(test)]
mod tests {
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("wandpad-identity-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn first_run_generates_a_stable_identity_that_persists_across_restarts() {
        let dir = TempDir::new();

        let first = HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
        let fingerprint = first.fingerprint();
        let certificate = first.certificate().clone();
        drop(first);

        let second = HostIdentity::load_or_generate(dir.path()).expect("load the identity");

        assert_eq!(second.fingerprint(), fingerprint);
        assert_eq!(second.certificate(), &certificate);
        assert!(dir.path().join(CERT_FILE).is_file());
        assert!(dir.path().join(KEY_FILE).is_file());
    }

    #[cfg(unix)]
    #[test]
    fn the_private_key_and_certificate_are_owner_only_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        HostIdentity::load_or_generate(dir.path()).expect("generate the identity");

        for name in [CERT_FILE, KEY_FILE] {
            let path = dir.path().join(name);
            let mode = fs::metadata(&path)
                .expect("stat the identity file")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{name} mode was {mode:o}");
        }
    }

    #[test]
    fn an_incomplete_identity_is_an_error_and_is_never_regenerated() {
        let dir = TempDir::new();
        let first = HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
        let cert = first.certificate().clone();
        drop(first);

        fs::remove_file(dir.path().join(KEY_FILE)).expect("remove the key");

        let error = HostIdentity::load_or_generate(dir.path())
            .expect_err("a missing key must not regenerate the identity");
        assert!(
            error.message().contains("Refusing to regenerate"),
            "error was: {error}"
        );
        assert!(
            dir.path().join(CERT_FILE).is_file(),
            "the remaining certificate is kept"
        );
        let remaining = CertificateDer::pem_file_iter(dir.path().join(CERT_FILE))
            .expect("reread the certificate")
            .next()
            .expect("one certificate")
            .expect("valid certificate");
        assert_eq!(remaining, cert, "the certificate was not replaced");
    }

    #[test]
    fn a_corrupt_identity_is_reported_and_not_overwritten() {
        let dir = TempDir::new();
        let cert_path = dir.path().join(CERT_FILE);
        let key_path = dir.path().join(KEY_FILE);
        fs::write(&cert_path, "not a certificate").expect("write a corrupt certificate");
        fs::write(&key_path, "not a key").expect("write a corrupt key");

        let error = HostIdentity::load_or_generate(dir.path()).expect_err("corrupt identity fails");

        assert!(
            error.message().contains("Refusing to regenerate")
                || error.message().contains("could not parse"),
            "error was: {error}"
        );
        assert_eq!(
            fs::read_to_string(cert_path).expect("reread the corrupt certificate"),
            "not a certificate",
            "the existing file is untouched"
        );
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_certificate_spki() {
        let dir = TempDir::new();
        let identity = HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
        let parsed =
            ParsedCertificate::try_from(identity.certificate()).expect("certificate parses");
        let expected = Sha256::digest(parsed.subject_public_key_info().as_ref());

        assert_eq!(identity.fingerprint().as_bytes(), expected.as_slice());
        assert_eq!(identity.fingerprint().hex().len(), 64);
        assert_eq!(identity.fingerprint().colon_hex().matches(':').count(), 31);
    }
}
