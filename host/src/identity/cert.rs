//! Generate the self-signed ECDSA P-256 identity.

use p256::ecdsa::SigningKey as P256SigningKey;
use p256::ecdsa::signature::Signer;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use rand_core::RngCore;
use rcgen::{
    CertificateParams, DnType, PublicKeyData, SerialNumber, SignatureAlgorithm, SigningKey,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use super::IdentityError;
use super::fingerprint::Fingerprint;

/// The one ECDSA P-256 key used to sign the Host certificate.
///
/// It is backed by RustCrypto rather than a C crypto library, so the Host
/// builds for the Windows target from any CI runner and the TLS provider in
/// [`rustls_pure`] validates the same curve.
struct HostSigningKey {
    signing: P256SigningKey,
    public: Vec<u8>,
}

impl HostSigningKey {
    fn generate() -> Self {
        let signing = P256SigningKey::random(&mut rand_core::OsRng);
        let public = signing
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec();
        Self { signing, public }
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

/// A freshly generated certificate/key pair, ready to publish.
pub(crate) struct GeneratedIdentity {
    pub(crate) cert_der: CertificateDer<'static>,
    pub(crate) cert_pem: String,
    pub(crate) key_der: PrivateKeyDer<'static>,
    pub(crate) key_pem: String,
    pub(crate) fingerprint: Fingerprint,
}

/// Generate a new self-signed Host identity.
pub(crate) fn generate() -> Result<GeneratedIdentity, IdentityError> {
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

    let key = HostSigningKey::generate();
    let cert = params.self_signed(&key).map_err(|error| {
        IdentityError::new(format!("could not generate the Host certificate: {error}"))
    })?;

    let key_pem = key.to_pkcs8_pem()?;
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_pkcs8_der()?));
    let cert_der = cert.der().clone();
    let fingerprint = Fingerprint::of_certificate(&cert_der)?;

    Ok(GeneratedIdentity {
        cert_der,
        cert_pem: cert.pem(),
        key_der,
        key_pem,
        fingerprint,
    })
}
