//! The Host's persisted settings.
//!
//! The file is TOML at `$XDG_CONFIG_HOME/wandpad/config.toml` on Linux and
//! `%APPDATA%\Wandpad\config.toml` on Windows (see `docs/spec.md` §4).
//! Missing fields fall back to the defaults, so a partial or older file keeps
//! working. A malformed file is reported, never a panic: the caller decides
//! whether to start with defaults and show the error.

use std::env;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The default TCP port from `docs/spec.md` §5.
pub const DEFAULT_PORT: u16 = 17321;
/// The neutral pointer sensitivity.
pub const DEFAULT_SENSITIVITY: f64 = 1.0;
/// The default Host layout used for keycode fallback.
pub const DEFAULT_HOST_LAYOUT: &str = "us";

/// The settings persisted between Host runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// TCP port the WebSocket listener binds to.
    pub port: u16,
    /// Pointer sensitivity applied by the Host, 1.0 is neutral.
    pub sensitivity: f64,
    /// Host keyboard layout for the keycode text fallback.
    pub host_layout: String,
    /// Start the Host with the login session.
    ///
    /// Only the setting lives here for now; the HKCU/systemd wiring is a
    /// separate slice (`#17`).
    pub autostart: bool,
    /// Start with the window hidden while the listener keeps running.
    pub start_minimized: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            sensitivity: DEFAULT_SENSITIVITY,
            host_layout: DEFAULT_HOST_LAYOUT.to_owned(),
            autostart: false,
            start_minimized: false,
        }
    }
}

impl Config {
    /// Read the Host config, or return defaults when it does not exist yet.
    pub fn load() -> Result<Self, ConfigError> {
        Self::load_from(&Self::path())
    }

    /// Read settings from `path`.
    ///
    /// A missing file is not an error; a malformed file is.
    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| {
                ConfigError::new(format!(
                    "{} is not valid Host config: {error}",
                    path.display()
                ))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(ConfigError::new(format!(
                "could not read {}: {error}",
                path.display()
            ))),
        }
    }

    /// Persist the settings to the Host config path.
    pub fn save(&self) -> Result<(), ConfigError> {
        self.save_to(&Self::path())
    }

    /// Persist the settings to `path`, creating its directory if needed.
    ///
    /// The write goes to a sibling temporary file first and is then renamed
    /// over the destination, so a crash cannot leave a half-written config.
    /// On Unix the file is created with mode `0600` (the config will hold the
    /// pairing secret); Windows inherits the private ACL of the user's
    /// `%APPDATA%` directory.
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let parent = path.parent().ok_or_else(|| {
            ConfigError::new(format!("{} has no parent directory", path.display()))
        })?;
        fs::create_dir_all(parent).map_err(|error| {
            ConfigError::new(format!(
                "could not create the config directory {}: {error}",
                parent.display()
            ))
        })?;

        let text = toml::to_string_pretty(self)
            .map_err(|error| ConfigError::new(format!("could not encode Host config: {error}")))?;
        let temporary = temporary_path(path);

        let write = || -> io::Result<()> {
            let mut file = create_private_file(&temporary)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            tighten_permissions(&file)?;
            Ok(())
        };
        if let Err(error) = write() {
            let _ = fs::remove_file(&temporary);
            return Err(ConfigError::new(format!(
                "could not write {}: {error}",
                temporary.display()
            )));
        }

        if let Err(error) = replace_file(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(ConfigError::new(format!(
                "could not replace {}: {error}",
                path.display()
            )));
        }
        Ok(())
    }

    /// The Host config file path for this platform.
    pub fn path() -> PathBuf {
        config_dir().join("config.toml")
    }
}

/// Create the temporary config file, requesting owner-only access on Unix.
pub(crate) fn create_private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The mode is applied at creation time; the process umask cannot
        // widen it.
        options.mode(0o600);
    }
    match options.open(path) {
        // A previous crash can leave a temporary file behind.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            fs::remove_file(path)?;
            options.open(path)
        }
        result => result,
    }
}

/// Make sure an existing file is owner-only too (belt and braces).
#[cfg(unix)]
pub(crate) fn tighten_permissions(file: &fs::File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
pub(crate) fn tighten_permissions(_file: &fs::File) -> io::Result<()> {
    Ok(())
}

/// Rename `temporary` over `destination`.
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

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.toml".to_owned());
    path.with_file_name(format!("{name}.tmp.{}", std::process::id()))
}

/// `$XDG_CONFIG_HOME/wandpad` or `%APPDATA%\Wandpad`.
pub fn config_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = env::var_os("APPDATA")
        && !appdata.is_empty()
    {
        return PathBuf::from(appdata).join("Wandpad");
    }

    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("wandpad");
    }

    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("wandpad")
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|home| !home.is_empty()))
        .map(PathBuf::from)
}

/// A config file could not be read or written; the message is user-facing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    message: String,
}

impl ConfigError {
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

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    /// A unique, empty directory per test; removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("wandpad-config-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join("config.toml")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn defaults_match_the_spec() {
        let config = Config::default();
        assert_eq!(config.port, 17321);
        assert_eq!(config.sensitivity, 1.0);
        assert_eq!(config.host_layout, "us");
        assert!(!config.autostart);
        assert!(!config.start_minimized);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let dir = TempDir::new();
        let path = dir.file();
        let config = Config {
            port: 18000,
            sensitivity: 1.75,
            host_layout: "ru".to_owned(),
            autostart: true,
            start_minimized: true,
        };

        config.save_to(&path).expect("save the settings");
        assert_eq!(Config::load_from(&path).expect("load the settings"), config);
    }

    #[test]
    fn saving_creates_the_config_directory() {
        let dir = TempDir::new();
        let path = dir.0.join("nested").join("wandpad").join("config.toml");

        Config::default().save_to(&path).expect("save the settings");

        assert!(path.is_file());
    }

    #[test]
    fn a_missing_file_is_the_default_config() {
        let dir = TempDir::new();

        assert_eq!(
            Config::load_from(&dir.file()).expect("a missing file is fine"),
            Config::default()
        );
    }

    #[test]
    fn a_partial_file_keeps_the_missing_defaults() {
        let dir = TempDir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, "port = 19000\n").expect("write a partial config");

        let config = Config::load_from(&path).expect("a partial file is fine");
        assert_eq!(config.port, 19000);
        assert_eq!(config.sensitivity, DEFAULT_SENSITIVITY);
        assert_eq!(config.host_layout, DEFAULT_HOST_LAYOUT);
        assert!(!config.autostart);
        assert!(!config.start_minimized);
    }

    #[test]
    fn a_malformed_file_is_reported_not_panicked() {
        let dir = TempDir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, "port = not-a-number\n").expect("write a malformed config");

        let error = Config::load_from(&path).expect_err("malformed TOML is an error");
        assert!(
            error.message().contains("not valid Host config"),
            "error was: {error}"
        );
        assert!(
            error.message().contains("config.toml"),
            "the path is included: {error}"
        );
    }

    #[test]
    fn saving_over_an_existing_file_keeps_the_new_values() {
        let dir = TempDir::new();
        let path = dir.file();
        let mut config = Config::default();
        config.save_to(&path).expect("save the first version");

        config.port = 20000;
        config.sensitivity = 0.5;
        config.save_to(&path).expect("overwrite the settings");

        assert_eq!(Config::load_from(&path).expect("reload"), config);
    }

    #[cfg(unix)]
    #[test]
    fn the_config_file_is_owner_only_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let path = dir.file();
        Config::default().save_to(&path).expect("save the settings");

        let mode = fs::metadata(&path)
            .expect("stat the config")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "config mode was {mode:o}");
    }

    #[cfg(unix)]
    #[test]
    fn saving_tightens_a_previously_permissive_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let path = dir.file();
        fs::write(&path, "port = 17321\n").expect("write a permissive config");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod 0644");

        Config::default().save_to(&path).expect("save the settings");

        let mode = fs::metadata(&path)
            .expect("stat the config")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "config mode was {mode:o}");
    }

    #[test]
    fn an_empty_file_uses_defaults() {
        let dir = TempDir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, "").expect("write an empty config");

        assert_eq!(
            Config::load_from(&path).expect("empty is valid"),
            Config::default()
        );
    }
}
