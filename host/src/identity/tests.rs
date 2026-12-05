use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::server::ParsedCertificate;
use sha2::{Digest, Sha256};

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

fn temporary_files(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .expect("read the identity directory")
        .map(|entry| entry.expect("directory entry").file_name())
        .filter_map(|name| {
            let name = name.to_string_lossy().into_owned();
            name.contains(".tmp.").then_some(name)
        })
        .collect()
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

#[cfg(unix)]
#[test]
fn loading_tightens_a_previously_permissive_identity() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
    for name in [CERT_FILE, KEY_FILE] {
        let path = dir.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod 0644");
    }

    HostIdentity::load_or_generate(dir.path()).expect("load the identity");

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
    for missing in [KEY_FILE, CERT_FILE] {
        let dir = TempDir::new();
        let first = HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
        let certificate = first.certificate().clone();
        drop(first);

        fs::remove_file(dir.path().join(missing)).expect("remove one identity file");

        let error = HostIdentity::load_or_generate(dir.path())
            .expect_err("a missing file must not regenerate the identity");
        assert!(
            error.message().contains("Host identity is incomplete"),
            "error was: {error}"
        );
        assert!(
            error.message().contains("Refusing to regenerate"),
            "error was: {error}"
        );
        let remaining = if missing == KEY_FILE {
            CERT_FILE
        } else {
            KEY_FILE
        };
        assert!(
            dir.path().join(remaining).is_file(),
            "the remaining file is kept"
        );
        if missing == KEY_FILE {
            let reread = CertificateDer::pem_file_iter(dir.path().join(CERT_FILE))
                .expect("reread the certificate")
                .next()
                .expect("one certificate")
                .expect("valid certificate");
            assert_eq!(reread, certificate, "the certificate was not replaced");
        }
    }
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
        error.message().contains("Refusing to regenerate"),
        "error was: {error}"
    );
    assert_eq!(
        fs::read_to_string(cert_path).expect("reread the corrupt certificate"),
        "not a certificate",
        "the existing file is untouched"
    );
}

#[test]
fn a_certificate_and_key_from_different_identities_are_rejected() {
    let first_dir = TempDir::new();
    let first =
        HostIdentity::load_or_generate(first_dir.path()).expect("generate the first identity");
    let first_cert =
        fs::read(first_dir.path().join(CERT_FILE)).expect("read the first certificate");
    drop(first);

    let second_dir = TempDir::new();
    let second =
        HostIdentity::load_or_generate(second_dir.path()).expect("generate the second identity");
    let second_key = fs::read(second_dir.path().join(KEY_FILE)).expect("read the second key");
    drop(second);

    let mixed = TempDir::new();
    let cert_path = mixed.path().join(CERT_FILE);
    let key_path = mixed.path().join(KEY_FILE);
    fs::write(&cert_path, &first_cert).expect("write the first certificate");
    fs::write(&key_path, &second_key).expect("write the second key");

    let error = HostIdentity::load_or_generate(mixed.path())
        .expect_err("a mismatched pair must not be accepted");

    assert!(
        error.message().contains("do not belong together"),
        "error was: {error}"
    );
    assert!(
        error.message().contains("Refusing to regenerate"),
        "error was: {error}"
    );
    assert_eq!(
        fs::read(&cert_path).expect("reread the certificate"),
        first_cert
    );
    assert_eq!(fs::read(&key_path).expect("reread the key"), second_key);
}

#[test]
fn a_concurrent_first_run_generates_exactly_one_identity() {
    let dir = Arc::new(TempDir::new());
    let barrier = Arc::new(Barrier::new(2));

    let (first, second) = std::thread::scope(|scope| {
        let first = {
            let dir = Arc::clone(&dir);
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                HostIdentity::load_or_generate(dir.path())
            })
        };
        let second = {
            let dir = Arc::clone(&dir);
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                HostIdentity::load_or_generate(dir.path())
            })
        };
        (
            first.join().expect("first thread"),
            second.join().expect("second thread"),
        )
    });

    let first = first.expect("the winner generates");
    let second = second.expect("the loser loads the same identity");
    assert_eq!(first.fingerprint(), second.fingerprint());
    assert_eq!(first.certificate(), second.certificate());
    assert!(dir.path().join(CERT_FILE).is_file());
    assert!(dir.path().join(KEY_FILE).is_file());
    assert!(
        temporary_files(dir.path()).is_empty(),
        "no temporary files are left behind"
    );
}

#[test]
fn a_destination_that_already_exists_is_never_overwritten() {
    let dir = TempDir::new();
    let paths = store::IdentityPaths::new(dir.path());
    fs::create_dir_all(&paths.directory).expect("create the directory");
    fs::write(&paths.key, "existing key").expect("write an existing key");

    let error = store::generate(&paths).expect_err("generation must refuse an existing key");

    assert!(
        error
            .message()
            .contains("appeared while it was being created"),
        "error was: {error}"
    );
    assert!(
        error.message().contains("Refusing to regenerate"),
        "error was: {error}"
    );
    assert_eq!(
        fs::read_to_string(&paths.key).expect("reread the key"),
        "existing key",
        "the existing key is untouched"
    );
    assert!(
        !paths.cert.exists(),
        "a failed first run does not leave the other half behind"
    );
    assert!(
        temporary_files(dir.path()).is_empty(),
        "a failed first run leaves no temporary files"
    );
}

#[test]
fn the_fingerprint_is_the_sha256_of_the_certificate_spki() {
    let dir = TempDir::new();
    let identity = HostIdentity::load_or_generate(dir.path()).expect("generate the identity");
    let parsed = ParsedCertificate::try_from(identity.certificate()).expect("certificate parses");
    let expected = Sha256::digest(parsed.subject_public_key_info().as_ref());

    assert_eq!(identity.fingerprint().as_bytes(), expected.as_slice());
    assert_eq!(identity.fingerprint().hex().len(), 64);
    assert_eq!(identity.fingerprint().colon_hex().matches(':').count(), 31);
}
