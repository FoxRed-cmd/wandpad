//! Core-owned settings with the settle-based debounce.
//!
//! The Host window never writes `config.toml`; it sends field-level `set`
//! commands. [`ConfigHandle`] applies a value in memory immediately, publishes
//! the accepted value, and a worker writes the file only after the value has
//! been quiet for [`SETTLE`]. A write failure is published as a typed
//! [`ConfigEvent::SaveFailed`] instead of being reported as success.
//!
//! The handle is also the single source for the `--port` run override: the
//! override is visible in the snapshot but is never written to the file.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::config::Config;

/// How long the core waits for more edits before writing the config file.
pub const SETTLE: Duration = Duration::from_millis(250);

/// One accepted field-level setting change.
///
/// The wire spelling is `{"field":"port","value":18000}`; fields are
/// `camelCase` (`hostLayout`, `startMinimized`) like every other IPC field. The
/// serde tag/content pair keeps the parser and the docs in sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "camelCase")]
pub enum ConfigField {
    /// The saved TCP port. A live change needs a restart.
    Port(u16),
    /// Pointer sensitivity, applied by the Client.
    Sensitivity(f64),
    /// Host keyboard layout; a live change needs a restart.
    HostLayout(String),
    /// Remember the autostart choice and apply it to the system.
    Autostart(bool),
    /// Start with the window hidden.
    StartMinimized(bool),
}

impl ConfigField {
    /// The stable name used by the echo and by tests.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Port(_) => "port",
            Self::Sensitivity(_) => "sensitivity",
            Self::HostLayout(_) => "hostLayout",
            Self::Autostart(_) => "autostart",
            Self::StartMinimized(_) => "startMinimized",
        }
    }

    /// The accepted value as JSON, for the `set_ack` echo.
    pub fn value_json(&self) -> serde_json::Value {
        match self {
            Self::Port(value) => serde_json::json!(value),
            Self::Sensitivity(value) => serde_json::json!(value),
            Self::HostLayout(value) => serde_json::json!(value),
            Self::Autostart(value) | Self::StartMinimized(value) => serde_json::json!(value),
        }
    }

    fn apply(&self, config: &mut Config) {
        match self {
            Self::Port(value) => config.port = *value,
            Self::Sensitivity(value) => config.sensitivity = *value,
            Self::HostLayout(value) => config.host_layout = value.clone(),
            Self::Autostart(value) => config.autostart = *value,
            Self::StartMinimized(value) => config.start_minimized = *value,
        }
    }

    /// Refuse a value the core cannot represent, before touching the state.
    pub fn validate(&self) -> Result<(), SetError> {
        match self {
            Self::Port(0) => Err(SetError::invalid("the port must be between 1 and 65535")),
            Self::Sensitivity(value) if !value.is_finite() || *value <= 0.0 || *value > 10.0 => {
                Err(SetError::invalid(
                    "sensitivity must be a finite value greater than 0 and at most 10",
                ))
            }
            Self::HostLayout(value)
                if value.is_empty()
                    || value.len() > 32
                    || !value
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') =>
            {
                Err(SetError::invalid(
                    "hostLayout must be a short lower-case layout name",
                ))
            }
            _ => Ok(()),
        }
    }
}

/// A `set` the core refused. The IPC layer maps it to a typed error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetError {
    /// The user-facing reason.
    pub message: String,
}

impl SetError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// A config change other surfaces may project.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigEvent {
    /// The field was accepted in memory.
    Changed {
        /// What was accepted.
        field: ConfigField,
        /// The whole accepted config, so a client never has to merge.
        config: Config,
    },
    /// The config warning text changed (for example it was cleared).
    WarningChanged,
    /// The debounced write failed; the value is still in memory.
    SaveFailed {
        /// The field whose write failed, if known.
        field: Option<String>,
        /// The user-facing reason.
        message: String,
    },
}

struct State {
    config: Config,
    persisted: Config,
    path: Option<PathBuf>,
    warning: Option<String>,
    port_override: Option<u16>,
    dirty: bool,
    revision: u64,
    last_change: Instant,
    last_field: Option<ConfigField>,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    changed: broadcast::Sender<ConfigEvent>,
    /// Serialises the debounced worker and a synchronous `flush`.
    writing: Mutex<()>,
}

/// A cloneable, core-owned settings handle.
pub struct ConfigHandle {
    shared: Arc<Shared>,
    settle: Duration,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Clone for ConfigHandle {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            settle: self.settle,
            // Only the original handle owns the worker; clones share the state.
            worker: Mutex::new(None),
        }
    }
}

impl ConfigHandle {
    /// Wrap the startup config; `path` is `None` for a disposable test handle.
    pub fn new(
        config: Config,
        path: Option<PathBuf>,
        warning: Option<String>,
        port_override: Option<u16>,
    ) -> Self {
        Self::with_settle(config, path, warning, port_override, SETTLE)
    }

    /// Like [`ConfigHandle::new`] with a test-controlled settle interval.
    pub fn with_settle(
        config: Config,
        path: Option<PathBuf>,
        warning: Option<String>,
        port_override: Option<u16>,
        settle: Duration,
    ) -> Self {
        let (changed, _) = broadcast::channel(32);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                persisted: config.clone(),
                config,
                path,
                warning,
                port_override,
                dirty: false,
                revision: 0,
                last_change: Instant::now(),
                last_field: None,
                stop: false,
            }),
            wake: Condvar::new(),
            changed,
            writing: Mutex::new(()),
        });
        let worker = if shared.state.lock().expect("config state").path.is_some() {
            let worker_shared = Arc::clone(&shared);
            Some(
                thread::Builder::new()
                    .name("wandpad-config-save".to_owned())
                    .spawn(move || run_worker(worker_shared, settle))
                    .expect("spawn the config worker"),
            )
        } else {
            None
        };
        Self {
            shared,
            settle,
            worker: Mutex::new(worker),
        }
    }

    /// A config that never touches the disk, for tests and the legacy CLI
    /// wrapper.
    pub fn memory(config: Config) -> Self {
        Self::new(config, None, None, None)
    }

    /// The accepted settings.
    pub fn config(&self) -> Config {
        self.shared
            .state
            .lock()
            .expect("config state")
            .config
            .clone()
    }

    /// The startup warning for a malformed config file, if any.
    pub fn warning(&self) -> Option<String> {
        self.shared
            .state
            .lock()
            .expect("config state")
            .warning
            .clone()
    }

    /// The `--port` value for this run; never written by [`ConfigHandle::set`].
    pub fn port_override(&self) -> Option<u16> {
        self.shared
            .state
            .lock()
            .expect("config state")
            .port_override
    }

    /// Observe accepted changes, warning changes and write failures.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<ConfigEvent> {
        self.shared.changed.subscribe()
    }

    /// Apply one field in memory and schedule the debounced write.
    pub fn set(&self, field: ConfigField) -> Result<Config, SetError> {
        field.validate()?;
        let config = {
            let mut state = self.shared.state.lock().expect("config state");
            field.apply(&mut state.config);
            state.revision = state.revision.wrapping_add(1);
            state.dirty = true;
            state.last_change = Instant::now();
            state.last_field = Some(field.clone());
            state.config.clone()
        };
        self.shared.wake.notify_all();
        let _ = self.shared.changed.send(ConfigEvent::Changed {
            field,
            config: config.clone(),
        });
        Ok(config)
    }

    /// Replace the config warning (for example after the file was fixed).
    pub fn set_warning(&self, warning: Option<String>) {
        self.shared.state.lock().expect("config state").warning = warning;
        let _ = self.shared.changed.send(ConfigEvent::WarningChanged);
    }

    /// Write any pending value now. Called on Quit, not on every edit.
    pub fn flush(&self) {
        let (config, path, revision) = {
            let state = self.shared.state.lock().expect("config state");
            (state.config.clone(), state.path.clone(), state.revision)
        };
        let Some(path) = path else {
            return;
        };
        let _writing = self.shared.writing.lock().expect("config write lock");
        match config.save_to(&path) {
            Ok(()) => {
                let mut state = self.shared.state.lock().expect("config state");
                state.persisted = config;
                state.dirty = state.revision != revision;
            }
            Err(error) => {
                let field = self
                    .shared
                    .state
                    .lock()
                    .expect("config state")
                    .last_field
                    .as_ref()
                    .map(|field| field.name().to_owned());
                let _ = self.shared.changed.send(ConfigEvent::SaveFailed {
                    field,
                    message: error.to_string(),
                });
            }
        }
    }

    /// Stop the debounce worker. Safe to call more than once.
    pub fn shutdown(&self) {
        {
            let mut state = self.shared.state.lock().expect("config state");
            state.stop = true;
        }
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.lock().expect("config worker").take() {
            let _ = worker.join();
        }
    }

    /// The settle interval this handle uses, for diagnostics and tests.
    pub fn settle(&self) -> Duration {
        self.settle
    }
}

fn run_worker(shared: Arc<Shared>, settle: Duration) {
    loop {
        let (config, path, revision, field) = {
            let mut state = shared.state.lock().expect("config state");
            loop {
                if state.stop {
                    return;
                }
                if !state.dirty {
                    state = shared.wake.wait(state).expect("config condvar");
                    continue;
                }
                let elapsed = state.last_change.elapsed();
                if elapsed < settle {
                    let (guard, _) = shared
                        .wake
                        .wait_timeout(state, settle - elapsed)
                        .expect("config condvar");
                    state = guard;
                    continue;
                }
                state.dirty = false;
                break;
            }
            (
                state.config.clone(),
                state.path.clone(),
                state.revision,
                state
                    .last_field
                    .as_ref()
                    .map(|field| field.name().to_owned()),
            )
        };

        let Some(path) = path else {
            let mut state = shared.state.lock().expect("config state");
            state.persisted = config;
            state.dirty = state.revision != revision;
            continue;
        };

        let _writing = shared.writing.lock().expect("config write lock");
        match config.save_to(&path) {
            Ok(()) => {
                let mut state = shared.state.lock().expect("config state");
                state.persisted = config;
                state.dirty = state.revision != revision;
            }
            Err(error) => {
                // Keep the accepted value in memory; a later set or the Quit
                // flush retries. The failure must reach the client, though.
                let mut state = shared.state.lock().expect("config state");
                state.dirty = false;
                drop(state);
                let _ = shared.changed.send(ConfigEvent::SaveFailed {
                    field,
                    message: error.to_string(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "wandpad-settings-test-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the test directory");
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

    fn handle(dir: &TempDir) -> ConfigHandle {
        ConfigHandle::with_settle(
            Config::default(),
            Some(dir.file()),
            None,
            None,
            Duration::from_millis(20),
        )
    }

    fn wait_for(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if condition() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("condition was not met before the deadline");
    }

    #[test]
    fn a_set_is_accepted_in_memory_and_echoed() {
        let handle = ConfigHandle::memory(Config::default());
        let mut events = handle.subscribe_changes();

        let accepted = handle
            .set(ConfigField::Sensitivity(1.75))
            .expect("accept the value");

        assert_eq!(accepted.sensitivity, 1.75);
        assert_eq!(handle.config().sensitivity, 1.75);
        assert_eq!(
            events.try_recv().expect("the change event"),
            ConfigEvent::Changed {
                field: ConfigField::Sensitivity(1.75),
                config: accepted,
            }
        );
    }

    #[test]
    fn a_burst_of_drags_becomes_one_late_write() {
        let dir = TempDir::new();
        let handle = handle(&dir);

        for value in 1..=20 {
            handle
                .set(ConfigField::Sensitivity(value as f64 / 10.0))
                .expect("accept a drag frame");
        }
        assert!(!dir.file().exists(), "nothing is written during a drag");

        wait_for(|| {
            Config::load_from(&dir.file())
                .map(|config| (config.sensitivity - 2.0).abs() < f64::EPSILON)
                .unwrap_or(false)
        });
        handle.shutdown();
    }

    #[test]
    fn a_write_failure_is_published_not_swallowed() {
        let dir = TempDir::new();
        // A directory at the file path makes the atomic replace fail.
        fs::create_dir_all(dir.file()).expect("create a directory at the file path");
        let handle = handle(&dir);
        let mut events = handle.subscribe_changes();

        handle
            .set(ConfigField::Port(18000))
            .expect("accept in memory");

        let mut failure = None;
        wait_for(|| {
            while let Ok(event) = events.try_recv() {
                if let ConfigEvent::SaveFailed { message, .. } = event {
                    failure = Some(message);
                }
            }
            failure.is_some()
        });
        assert!(
            failure.expect("a failure message").contains("config.toml"),
            "the path is part of the error"
        );
        assert_eq!(
            handle.config().port,
            18000,
            "the in-memory value survives a failed write"
        );
        handle.shutdown();
    }

    #[test]
    fn invalid_values_are_refused_before_they_touch_the_state() {
        let handle = ConfigHandle::memory(Config::default());

        assert!(handle.set(ConfigField::Port(0)).is_err());
        assert!(handle.set(ConfigField::Sensitivity(f64::NAN)).is_err());
        assert!(handle.set(ConfigField::HostLayout(String::new())).is_err());
        assert_eq!(handle.config(), Config::default());
    }

    #[test]
    fn a_port_override_is_never_written() {
        let dir = TempDir::new();
        let handle = ConfigHandle::with_settle(
            Config::default(),
            Some(dir.file()),
            None,
            Some(18000),
            Duration::from_millis(20),
        );

        handle
            .set(ConfigField::Port(19000))
            .expect("accept a saved port");

        wait_for(|| dir.file().exists());
        let saved = Config::load_from(&dir.file()).expect("read the saved config");
        assert_eq!(saved.port, 19000, "the explicit set is persisted");
        assert_eq!(handle.port_override(), Some(18000));
        handle.shutdown();
    }
}
