//! Restore-token persistence for the RemoteDesktop portal grant.
//!
//! The token is a secret-ish capability: anyone who can read it could try to
//! restore the Host's keyboard grant. It therefore lives in the Host config
//! directory (`$XDG_CONFIG_HOME/wandpad/` / `%APPDATA%\Wandpad`) in its own
//! file, is written through a sibling temporary file and renamed into place,
//! and carries mode `0600` on Unix. The config directory may be `0700` or
//! `0755`; the file itself is never group- or world-readable.
//!
//! A missing or empty file means "no token": the Host simply asks for a
//! grant. An unreadable file is reported without panicking; the caller treats
//! it as no token and shows the normal re-grant state.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// File name inside the Host config directory.
pub const TOKEN_FILE_NAME: &str = "text-restore-token";

/// A sane upper bound; real portal tokens are much shorter.
const MAX_TOKEN_BYTES: usize = 4096;

/// The persisted portal restore token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenStore {
    path: PathBuf,
}

impl TokenStore {
    /// The token beside the Host config.
    pub fn in_config_dir() -> Self {
        Self::at(crate::config::config_dir().join(TOKEN_FILE_NAME))
    }

    /// A store at an explicit path (tests and unusual layouts).
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file the token is read from and written to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read the token, or `None` when the Host has never been granted.
    pub fn load(&self) -> Result<Option<String>, TokenError> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(TokenError::new(format!(
                    "could not read the full text restore token {}: {error}",
                    self.path.display()
                )));
            }
        };
        let text = String::from_utf8(bytes).map_err(|_| {
            TokenError::new(format!(
                "the full text restore token {} is not valid UTF-8",
                self.path.display()
            ))
        })?;
        let token = text.trim();
        if token.is_empty() {
            return Ok(None);
        }
        if !is_well_formed(token) {
            return Err(TokenError::new(format!(
                "the full text restore token {} is malformed",
                self.path.display()
            )));
        }
        Ok(Some(token.to_owned()))
    }

    /// Persist a freshly issued token with owner-only permissions.
    pub fn save(&self, token: &str) -> Result<(), TokenError> {
        let token = token.trim();
        if !is_well_formed(token) {
            return Err(TokenError::new(
                "refusing to persist an empty or malformed full text restore token",
            ));
        }
        let parent = self.path.parent().ok_or_else(|| {
            TokenError::new(format!(
                "the token path {} has no parent directory",
                self.path.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(|error| {
            TokenError::new(format!(
                "could not create the config directory {}: {error}",
                parent.display()
            ))
        })?;

        let temporary = self
            .path
            .with_file_name(format!("{TOKEN_FILE_NAME}.tmp.{}", std::process::id()));
        let write = || -> io::Result<()> {
            let mut file = crate::config::create_private_file(&temporary)?;
            file.write_all(token.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            crate::config::tighten_permissions(&file)?;
            Ok(())
        };
        if let Err(error) = write() {
            let _ = fs::remove_file(&temporary);
            return Err(TokenError::new(format!(
                "could not write the full text restore token {}: {error}",
                temporary.display()
            )));
        }
        if let Err(error) = crate::config::replace_file(&temporary, &self.path) {
            let _ = fs::remove_file(&temporary);
            return Err(TokenError::new(format!(
                "could not replace the full text restore token {}: {error}",
                self.path.display()
            )));
        }
        Ok(())
    }

    /// Forget the stored token (for example when the portal issues none).
    pub fn clear(&self) -> Result<(), TokenError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(TokenError::new(format!(
                "could not remove the full text restore token {}: {error}",
                self.path.display()
            ))),
        }
    }
}

fn is_well_formed(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_BYTES && !token.chars().any(char::is_control)
}

/// A token could not be read, written or removed; the message is user-facing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenError {
    message: String,
}

impl TokenError {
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

impl fmt::Display for TokenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TokenError {}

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
                env::temp_dir().join(format!("wandpad-token-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }

        fn store(&self) -> TokenStore {
            TokenStore::at(self.0.join(TOKEN_FILE_NAME))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_token_is_none_not_an_error() {
        let dir = TempDir::new();

        assert_eq!(dir.store().load().expect("a missing token is fine"), None);
    }

    #[test]
    fn a_token_round_trips() {
        let dir = TempDir::new();
        let store = dir.store();

        store.save("abc123+/=").expect("save the token");

        assert_eq!(
            store.load().expect("load the token"),
            Some("abc123+/=".to_owned())
        );
        assert_eq!(
            fs::read_to_string(store.path()).expect("read the token"),
            "abc123+/=\n",
            "the file is a single line"
        );
    }

    #[test]
    fn saving_replaces_an_older_token() {
        let dir = TempDir::new();
        let store = dir.store();
        store.save("first").expect("save the first token");

        store.save("second").expect("replace the token");

        assert_eq!(
            store.load().expect("load the token"),
            Some("second".to_owned())
        );
    }

    #[test]
    fn clearing_removes_the_token_and_is_idempotent() {
        let dir = TempDir::new();
        let store = dir.store();
        store.save("token").expect("save the token");

        store.clear().expect("clear the token");
        store.clear().expect("clearing again is fine");

        assert_eq!(store.load().expect("load the token"), None);
    }

    #[test]
    fn an_empty_file_is_no_token() {
        let dir = TempDir::new();
        let store = dir.store();
        fs::write(store.path(), "\n  \n").expect("write an empty token file");

        assert_eq!(store.load().expect("empty is not an error"), None);
    }

    #[test]
    fn an_invalid_token_file_is_reported_without_panicking() {
        let dir = TempDir::new();
        let store = dir.store();
        fs::write(store.path(), [0xff, 0xfe, 0x00]).expect("write invalid UTF-8");

        let error = store.load().expect_err("invalid UTF-8 is an error");

        assert!(error.message().contains("not valid UTF-8"), "{error}");
        assert!(error.message().contains(TOKEN_FILE_NAME), "{error}");
    }

    #[test]
    fn empty_or_control_character_tokens_are_not_persisted() {
        let dir = TempDir::new();
        let store = dir.store();

        for token in ["", "   ", "line\nbreak", "null\0byte"] {
            assert!(store.save(token).is_err(), "{token:?} must be rejected");
        }
        assert!(!store.path().exists(), "nothing was written");
    }

    #[cfg(unix)]
    #[test]
    fn the_token_file_is_owner_only_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let store = dir.store();

        store.save("secret-token").expect("save the token");

        let mode = fs::metadata(store.path())
            .expect("stat the token")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "token mode was {mode:o}");
    }

    #[cfg(unix)]
    #[test]
    fn saving_tightens_a_previously_permissive_token() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let store = dir.store();
        fs::write(store.path(), "old\n").expect("write a permissive token");
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o644)).expect("chmod 0644");

        store.save("new").expect("replace the token");

        let mode = fs::metadata(store.path())
            .expect("stat the token")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "token mode was {mode:o}");
    }
}
