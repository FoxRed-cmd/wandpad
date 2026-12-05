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
//!
//! The module is split by reason to change: [`fingerprint`] hashes, [`cert`]
//! generates, [`store`] owns file publication and [`tls`] builds the server
//! configuration.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

mod cert;
mod fingerprint;
mod store;
mod tls;

pub use fingerprint::Fingerprint;
pub use store::{CERT_FILE, KEY_FILE};

use store::StoredIdentity;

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
    /// A half-written, unreadable or mismatched identity is never silently
    /// replaced.
    pub fn load_or_generate(directory: &Path) -> Result<Self, IdentityError> {
        let StoredIdentity {
            cert,
            key,
            fingerprint,
        } = store::load_or_generate(directory)?;
        Ok(Self {
            cert,
            key,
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
        tls::server_config(self.cert.clone(), self.key.clone_key())
    }
}

/// A Host identity could not be loaded, generated or used; the message is
/// user-facing and must not suggest silent regeneration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityError {
    message: String,
}

impl IdentityError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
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
mod tests;
