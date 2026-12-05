//! Persist the Host identity as a create-only certificate/key pair.
//!
//! The files are written to siblings first and then published with a hard
//! link. `hard_link` is create-exclusive on both Unix and Windows, so a race
//! (or a false `exists()` result) can never replace an existing identity.
//! A partial pair is reported and never regenerated.
//!
//! On Unix both files are `0600`. Windows relies on `%APPDATA%\Wandpad`'s
//! per-user ACL inheritance; the bundled OS user profile owns that directory.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

use super::IdentityError;
use super::cert;
use super::fingerprint::Fingerprint;
use super::tls;

/// PEM file holding the self-signed certificate.
pub const CERT_FILE: &str = "identity.crt.pem";
/// PEM file holding the matching PKCS#8 private key.
pub const KEY_FILE: &str = "identity.key.pem";

/// Serialise first-run generation inside this process. The single-instance
/// lock narrows the window across processes; `hard_link` makes the publish
/// itself create-exclusive there.
static GENERATE_LOCK: Mutex<()> = Mutex::new(());

/// The certificate, private key and stable fingerprint loaded from disk.
#[derive(Debug)]
pub(crate) struct StoredIdentity {
    pub(crate) cert: CertificateDer<'static>,
    pub(crate) key: PrivateKeyDer<'static>,
    pub(crate) fingerprint: Fingerprint,
}

/// The three paths that travel together through load/generate.
pub(crate) struct IdentityPaths {
    pub(crate) directory: PathBuf,
    pub(crate) cert: PathBuf,
    pub(crate) key: PathBuf,
}

impl IdentityPaths {
    pub(crate) fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
            cert: directory.join(CERT_FILE),
            key: directory.join(KEY_FILE),
        }
    }
}

/// Load the identity from `directory`, generating it on the very first run.
pub(crate) fn load_or_generate(directory: &Path) -> Result<StoredIdentity, IdentityError> {
    // Keep same-process callers (including the concurrent-first-run test) from
    // generating twice; the hard-link publish protects other processes.
    let _guard = GENERATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let paths = IdentityPaths::new(directory);

    match (exists(&paths.cert)?, exists(&paths.key)?) {
        (true, true) => load(&paths),
        (false, false) => generate(&paths),
        (true, false) => Err(incomplete(&paths.cert, &paths.key)),
        (false, true) => Err(incomplete(&paths.key, &paths.cert)),
    }
}

/// Read both files, tighten their Unix mode and verify that they are a pair.
fn load(paths: &IdentityPaths) -> Result<StoredIdentity, IdentityError> {
    tighten_existing(&paths.cert)?;
    tighten_existing(&paths.key)?;

    let cert = CertificateDer::pem_file_iter(&paths.cert)
        .map_err(|error| {
            refusing(format!(
                "could not read the Host certificate {}: {error}",
                paths.cert.display()
            ))
        })?
        .next()
        .ok_or_else(|| {
            refusing(format!(
                "the Host certificate {} contains no certificate",
                paths.cert.display()
            ))
        })?
        .map_err(|error| {
            refusing(format!(
                "could not parse the Host certificate {}: {error}",
                paths.cert.display()
            ))
        })?;
    let key = PrivateKeyDer::from_pem_file(&paths.key).map_err(|error| {
        refusing(format!(
            "could not load the Host private key {}: {error}",
            paths.key.display()
        ))
    })?;

    let fingerprint = Fingerprint::of_certificate(&cert)?;
    tls::validate_pair(&cert, &key)?;
    Ok(StoredIdentity {
        cert,
        key,
        fingerprint,
    })
}

/// Generate a fresh pair and publish both files create-exclusively.
pub(crate) fn generate(paths: &IdentityPaths) -> Result<StoredIdentity, IdentityError> {
    fs::create_dir_all(&paths.directory).map_err(|error| {
        IdentityError::new(format!(
            "could not create the config directory {}: {error}",
            paths.directory.display()
        ))
    })?;

    let generated = cert::generate()?;
    let key_temp = write_temp(&paths.key, generated.key_pem.as_bytes()).map_err(|error| {
        IdentityError::new(format!(
            "could not write the Host private key {}: {error}",
            paths.key.display()
        ))
    })?;
    let cert_temp = match write_temp(&paths.cert, generated.cert_pem.as_bytes()) {
        Ok(path) => path,
        Err(error) => {
            let _ = fs::remove_file(&key_temp);
            return Err(IdentityError::new(format!(
                "could not write the Host certificate {}: {error}",
                paths.cert.display()
            )));
        }
    };

    let published = publish_pair(&key_temp, &paths.key, &cert_temp, &paths.cert);
    let _ = fs::remove_file(&key_temp);
    let _ = fs::remove_file(&cert_temp);
    published?;
    sync_directory(&paths.directory);

    Ok(StoredIdentity {
        cert: generated.cert_der,
        key: generated.key_der,
        fingerprint: generated.fingerprint,
    })
}

fn exists(path: &Path) -> Result<bool, IdentityError> {
    path.try_exists().map_err(|error| {
        refusing(format!(
            "could not inspect the Host identity file {}: {error}",
            path.display()
        ))
    })
}

fn incomplete(present: &Path, missing: &Path) -> IdentityError {
    refusing(format!(
        "Host identity is incomplete: {} exists but {} is missing",
        present.display(),
        missing.display()
    ))
}

/// Write `bytes` to a sibling temporary file with owner-only mode.
fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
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
            // A previous crashed run of this same process id left a sibling.
            fs::remove_file(&temporary)?;
            options.open(&temporary)?
        }
        result => result?,
    };

    let written = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(temporary)
}

/// Publish both files without ever replacing an existing destination.
///
/// If the second publish fails, the first file (which this call created) is
/// removed again so a failed first run does not leave a misleading half pair.
fn publish_pair(
    key_temp: &Path,
    key: &Path,
    cert_temp: &Path,
    cert: &Path,
) -> Result<(), IdentityError> {
    publish_new(key_temp, key).map_err(|error| publish_error(key, error))?;
    if let Err(error) = publish_new(cert_temp, cert) {
        let _ = fs::remove_file(key);
        return Err(publish_error(cert, error));
    }
    Ok(())
}

/// Create `destination` only when it does not already exist.
///
/// `hard_link` has create-exclusive semantics on both Unix and Windows. On
/// Windows the volume must support hard links (NTFS/ReFS); an unsupported
/// filesystem fails the first run instead of overwriting an identity.
fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(temporary, destination)
}

fn publish_error(destination: &Path, error: io::Error) -> IdentityError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        refusing(format!(
            "the Host identity file {} appeared while it was being created",
            destination.display()
        ))
    } else {
        refusing(format!(
            "could not publish the Host identity file {}: {error}",
            destination.display()
        ))
    }
}

/// Make an existing identity owner-only. On Unix a pre-existing `0644` file is
/// tightened rather than silently left readable; Windows has no comparable
/// POSIX mode and relies on `%APPDATA%` ACL inheritance.
fn tighten_existing(path: &Path) -> Result<(), IdentityError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let metadata = fs::metadata(path).map_err(|error| {
            refusing(format!(
                "could not inspect the Host identity file {}: {error}",
                path.display()
            ))
        })?;
        if metadata.permissions().mode() & 0o777 != 0o600 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|error| {
                refusing(format!(
                    "could not make the Host identity file {} owner-only: {error}",
                    path.display()
                ))
            })?;
        }
    }
    let _ = path;
    Ok(())
}

/// Flush the directory entry after publishing. Best effort: the pair is
/// already durable file-by-file and a failure here does not invalidate it.
fn sync_directory(directory: &Path) {
    #[cfg(unix)]
    if let Ok(directory) = fs::File::open(directory) {
        let _ = directory.sync_all();
    }
    let _ = directory;
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "identity".to_owned());
    path.with_file_name(format!("{name}.tmp.{}", std::process::id()))
}

/// One wording for every refusal to regenerate.
pub(crate) fn refusing(detail: impl fmt::Display) -> IdentityError {
    IdentityError::new(format!(
        "{detail}. Refusing to regenerate; restore both identity files or delete both to create a new identity."
    ))
}
