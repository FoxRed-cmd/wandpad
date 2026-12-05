//! The TLS 1.3 server configuration built from a Host identity.

use std::sync::Arc;

use p256::SecretKey;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::ParsedCertificate;

use super::IdentityError;
use super::store::refusing;

/// Build a TLS 1.3-only configuration with the given certificate and key.
pub(crate) fn server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> Result<Arc<ServerConfig>, IdentityError> {
    let mut config = ServerConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| IdentityError::new(format!("could not enable TLS 1.3: {error}")))?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .map_err(|error| {
            refusing(format!(
                "could not use the Host certificate and key: {error}"
            ))
        })?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Fail early when the stored certificate and key do not belong together.
///
/// Rustls would only discover the mismatch during a handshake, so compare the
/// P-256 public key from the certificate's SPKI with the stored private key.
pub(crate) fn validate_pair(
    cert: &CertificateDer<'static>,
    key: &PrivateKeyDer<'static>,
) -> Result<(), IdentityError> {
    let parsed = ParsedCertificate::try_from(cert)
        .map_err(|error| refusing(format!("the Host certificate is not valid X.509: {error}")))?;
    let cert_public = p256::PublicKey::from_public_key_der(
        parsed.subject_public_key_info().as_ref(),
    )
    .map_err(|error| {
        refusing(format!(
            "the Host certificate does not contain a P-256 public key: {error}"
        ))
    })?;
    let secret = match key {
        PrivateKeyDer::Pkcs8(key) => SecretKey::from_pkcs8_der(key.secret_pkcs8_der())
            .map_err(|error| refusing(format!("could not read the Host private key: {error}"))),
        PrivateKeyDer::Sec1(key) => SecretKey::from_sec1_der(key.secret_sec1_der())
            .map_err(|error| refusing(format!("could not read the Host private key: {error}"))),
        _ => {
            return Err(refusing(
                "the Host private key is not an ECDSA P-256 PKCS#8 or SEC1 key",
            ));
        }
    }?;

    if cert_public.to_encoded_point(false).as_bytes()
        != secret.public_key().to_encoded_point(false).as_bytes()
    {
        return Err(refusing(
            "the Host certificate and private key do not belong together",
        ));
    }
    Ok(())
}
