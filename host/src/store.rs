//! Atomic, owner-only file writes shared by the config, identity and pairing
//! stores.
//!
//! Two publish patterns live here because the stores differ:
//!
//! - Mutable files (config, pairings) are written to a sibling temporary file,
//!   flushed with `fsync`, then atomically replaced. A crash leaves either the
//!   old or the new contents, never a half-written file.
//! - Immutable files (the Host identity) are published with a hard link, which
//!   is create-exclusive on Unix and Windows, so an existing identity can never
//!   be replaced.
//!
//! On Unix temporary files are created with mode `0600`; Windows relies on the
//! per-user `%APPDATA%` ACL.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Write `bytes` to `path`, creating its directory and replacing the file
/// atomically.
pub(crate) fn write_private_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = write_temp(path, bytes)?;
    if let Err(error) = replace_file(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    sync_directory(path.parent());
    Ok(())
}

/// Write `bytes` to a unique sibling temporary file with owner-only mode.
///
/// The caller publishes or removes the returned path.
pub(crate) fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = temporary_path(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The mode is applied at creation time; the process umask cannot
        // widen it.
        options.mode(0o600);
    }
    let mut file = match options.open(&temporary) {
        // A previous crash can leave a temporary file behind.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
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
            // Belt and braces: an existing file is tightened too.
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

/// Replace `destination` with `temporary`.
#[cfg(not(windows))]
pub(crate) fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(temporary, destination)
}

/// Replace the destination atomically.
///
/// `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` is the Windows primitive for
/// an atomic replace; a plain rename cannot overwrite an existing file.
#[cfg(windows)]
pub(crate) fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    let source = wide(temporary);
    let target = wide(destination);
    // SAFETY: both pointers are NUL-terminated UTF-16 strings that live for
    // the duration of the call.
    let replaced = unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if replaced == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Create `destination` only when it does not already exist.
///
/// `hard_link` has create-exclusive semantics on both Unix and Windows. On
/// Windows the volume must support hard links (NTFS/ReFS); an unsupported
/// filesystem fails the first run instead of overwriting the file.
pub(crate) fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(temporary, destination)
}

/// Flush the directory entry after publishing. Best effort: the file itself is
/// already durable and a failure here does not invalidate it.
pub(crate) fn sync_directory(directory: Option<&Path>) {
    #[cfg(unix)]
    if let Some(directory) = directory
        && let Ok(handle) = fs::File::open(directory)
    {
        let _ = handle.sync_all();
    }
    let _ = directory;
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wandpad".to_owned());
    path.with_file_name(format!("{name}.tmp.{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("wandpad-store-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the test directory");
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_atomic_write_creates_the_file_with_the_bytes() {
        let dir = TempDir::new();
        let path = dir.file("store.toml");

        write_private_atomic(&path, b"version = 1\n").expect("write");

        assert_eq!(fs::read_to_string(&path).expect("read"), "version = 1\n");
    }

    #[test]
    fn an_atomic_write_replaces_an_existing_file() {
        let dir = TempDir::new();
        let path = dir.file("store.toml");
        fs::write(&path, "old").expect("seed the file");

        write_private_atomic(&path, b"new").expect("replace");

        assert_eq!(fs::read_to_string(&path).expect("read"), "new");
    }

    #[test]
    fn an_atomic_write_creates_a_missing_directory() {
        let dir = TempDir::new();
        let path = dir.0.join("nested").join("store.toml");

        write_private_atomic(&path, b"x").expect("write");

        assert!(path.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn an_atomic_write_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let path = dir.file("store.toml");

        write_private_atomic(&path, b"secret").expect("write");

        let mode = fs::metadata(&path)
            .expect("stat the store")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "store mode was {mode:o}");
    }

    #[test]
    fn publish_new_never_replaces_an_existing_file() {
        let dir = TempDir::new();
        let temporary = dir.file("new.tmp");
        let destination = dir.file("identity");
        fs::write(&temporary, "first").expect("write temp");
        publish_new(&temporary, &destination).expect("publish");
        // The published destination is a hard link to the temporary inode, so
        // drop the temporary before writing the next candidate.
        fs::remove_file(&temporary).expect("remove the published temporary");
        fs::write(&temporary, "second").expect("write second temp");

        let error = publish_new(&temporary, &destination).expect_err("must not replace");

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&destination).expect("read"), "first");
        let _ = fs::remove_file(&temporary);
    }
}
