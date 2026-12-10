//! Shared test fixtures for the `text` module.
//!
//! The restore token, its file permissions and the controller's token
//! handling all need a real directory, so the temp-directory helper lives in
//! one place instead of being copied into two test modules.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::token::{TOKEN_FILE_NAME, TokenStore};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// A unique directory that is removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("wandpad-text-test-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the temp directory");
        Self(path)
    }

    /// The directory itself.
    #[cfg(target_os = "linux")]
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }

    /// The token store inside this directory.
    pub(crate) fn store(&self) -> TokenStore {
        TokenStore::at(self.0.join(TOKEN_FILE_NAME))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
