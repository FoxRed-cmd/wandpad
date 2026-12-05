//! The Host identity as a certificate public-key digest.

use std::fmt;

use rustls::pki_types::CertificateDer;
use rustls::server::ParsedCertificate;
use sha2::{Digest, Sha256};

use super::IdentityError;

/// The SHA-256 digest of a certificate's SubjectPublicKeyInfo (SPKI).
///
/// This is the same value OkHttp calls a `sha256/` certificate pin, rendered as
/// uppercase colon-separated hex for people.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Build a fingerprint from raw digest bytes (for example a persisted pin).
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Hash one DER-encoded SubjectPublicKeyInfo.
    pub(crate) fn of_spki(spki_der: &[u8]) -> Self {
        Self(Sha256::digest(spki_der).into())
    }

    /// Hash the SPKI of a DER-encoded certificate.
    pub(crate) fn of_certificate(cert: &CertificateDer<'_>) -> Result<Self, IdentityError> {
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
