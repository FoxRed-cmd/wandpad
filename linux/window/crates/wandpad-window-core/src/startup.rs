//! The window-side startup state machine and the core launcher.
//!
//! A window opened on its own first tries the Host channel. When no core is
//! answering it launches the sibling `wandpad` with `--minimized
//! --from-window` (so the new core does not open a second window and a racing
//! second core does not ask for one), then retries with bounded backoff. A
//! running core that refuses or stops is shown as it is, never relaunched; the
//! caller's "Start Host" action calls [`HostStartup::start`] again.
//!
//! Every clock and process interaction is a trait so the retry tests use a fake
//! clock, fake launcher and fake process and never spawn a real core.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bridge::{BridgeEvent, BridgeHandle, HostRunResult, SpawnedBridge};
use crate::protocol::ConfigField;
use crate::state::{HostConnectionStatus, HostState};

/// The core executable's file name.
#[cfg(windows)]
pub const CORE_FILE_NAME: &str = "wandpad.exe";
#[cfg(target_os = "linux")]
pub const CORE_FILE_NAME: &str = "wandpad";
#[cfg(not(any(windows, target_os = "linux")))]
compile_error!(
    "define CORE_FILE_NAME for this target instead of inheriting another platform's binary name"
);

/// Test-only override of the core executable path.
pub const OVERRIDE_VARIABLE: &str = "WANDPAD_CORE_EXE";

/// The arguments that keep a window-launched core quiet and windowless.
pub const LAUNCH_ARGUMENTS: [&str; 2] = ["--minimized", "--from-window"];

/// A core process the startup state machine can observe.
pub trait CoreProcess: Send {
    /// Whether the process has already gone.
    fn has_exited(&mut self) -> bool;
}

/// Starts the core when the window is opened on its own.
pub trait CoreLauncher: Send {
    /// The path a user-facing failure must name.
    fn executable_path(&self) -> &Path;

    /// Start the core, or return a user-readable failure.
    fn launch(&self) -> io::Result<Box<dyn CoreProcess>>;
}

/// Time and waiting, replaceable so retry tests stay deterministic.
pub trait StartupClock: Send {
    /// A monotonic instant, in duration form.
    fn now(&self) -> Duration;

    /// Wait for `delay`.
    fn delay(&mut self, delay: Duration);
}

/// The real clock.
#[derive(Debug)]
pub struct SystemStartupClock {
    origin: Instant,
}

impl SystemStartupClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemStartupClock {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupClock for SystemStartupClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn delay(&mut self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

/// How long and how often to retry the channel while the core starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub initial_delay: Duration,
    pub maximum_delay: Duration,
    pub budget: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_millis(100),
            maximum_delay: Duration::from_secs(1),
            budget: Duration::from_secs(10),
        }
    }
}

impl RetryPolicy {
    /// The next delay, doubled up to the ceiling.
    pub fn next(&self, current: Duration) -> Duration {
        let doubled = current.saturating_mul(2);
        doubled.min(self.maximum_delay)
    }
}

/// Resolve the core executable a window started on its own should launch.
///
/// `WANDPAD_CORE_EXE` is an absolute test/developer override. Otherwise the
/// core is `wandpad` beside the window executable, or one directory up in the
/// packaged layout where the window lives in a `window` payload folder. When
/// neither exists the usual sibling path is returned so a failure names it.
pub fn resolve_core_executable(
    override_path: Option<&Path>,
    base_directory: Option<&Path>,
) -> PathBuf {
    resolve_core(
        override_path,
        base_directory,
        std::env::var_os(OVERRIDE_VARIABLE).map(PathBuf::from),
    )
}

fn resolve_core(
    override_path: Option<&Path>,
    base_directory: Option<&Path>,
    environment_override: Option<PathBuf>,
) -> PathBuf {
    let configured = override_path
        .map(Path::to_path_buf)
        .or(environment_override)
        .filter(|path| !path.as_os_str().is_empty());
    if let Some(configured) = configured {
        return std::path::absolute(&configured).unwrap_or(configured);
    }

    let directory = base_directory.map(Path::to_path_buf).unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
    });
    let sibling = directory.join(CORE_FILE_NAME);
    if sibling.is_file() {
        return sibling;
    }
    if let Some(parent) = directory.parent() {
        let packaged = parent.join(CORE_FILE_NAME);
        if packaged.is_file() {
            return packaged;
        }
    }
    sibling
}

/// The production launcher for the sibling core.
#[derive(Debug, Clone)]
pub struct ProcessLauncher {
    path: PathBuf,
}

impl ProcessLauncher {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The launcher for the window's packaged layout.
    pub fn for_window() -> Self {
        Self::new(resolve_core_executable(None, None))
    }
}

impl CoreLauncher for ProcessLauncher {
    fn executable_path(&self) -> &Path {
        &self.path
    }

    fn launch(&self) -> io::Result<Box<dyn CoreProcess>> {
        if !self.path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "the Host executable was not found at {}",
                    self.path.display()
                ),
            ));
        }
        let mut command = Command::new(&self.path);
        command
            .args(LAUNCH_ARGUMENTS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(directory) = self.path.parent() {
            command.current_dir(directory);
        }
        let child = command.spawn()?;
        Ok(Box::new(SystemCoreProcess { child }))
    }
}

struct SystemCoreProcess {
    child: Child,
}

impl CoreProcess for SystemCoreProcess {
    fn has_exited(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(Some(_)) => true,
            // A reaped process cannot be polled; treat it as gone.
            Err(_) => true,
            Ok(None) => false,
        }
    }
}

/// The consumer of the states a startup attempt produces.
pub trait HostStateSink: Send {
    fn apply_state(&mut self, state: HostState);
    fn apply_connection(&mut self, status: HostConnectionStatus);
}

/// Commands that can be sent through whichever connection is current.
#[derive(Clone, Default)]
pub struct StartupCommands {
    current: Arc<Mutex<Option<BridgeHandle>>>,
}

impl StartupCommands {
    fn current(&self) -> Option<BridgeHandle> {
        self.current.lock().ok().and_then(|slot| slot.clone())
    }

    /// End the Session through the current connection, if any.
    ///
    /// Returns the ticket for the core's reply, so the caller can poll it from
    /// its main loop instead of blocking a UI thread.
    pub fn disconnect(&self) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.disconnect())
    }

    /// Change one setting through the current connection, if any.
    ///
    /// The core applies the field, echoes `set_ack` and persists it after it
    /// settles; this only sends the intention. Returns the ticket for the
    /// core's reply so the caller never blocks a UI thread.
    pub fn set(&self, field: ConfigField) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.set(field))
    }

    /// Ask the core to restore the stored full-text grant, or open a new one,
    /// through the current connection.
    ///
    /// Returns the ticket for the core's reply so the caller can poll it from
    /// its main loop instead of blocking a UI thread.
    pub fn text_open(&self) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.text_open())
    }

    /// Ask the core for a new one-time pairing offer through the current
    /// connection.
    ///
    /// Returns the ticket for the core's reply, so the caller can poll it from
    /// its main loop instead of blocking a UI thread.
    pub fn start_pairing(&self) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.start_pairing())
    }

    /// Cancel the live pairing offer and deny a waiting request.
    pub fn cancel_pairing(&self) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.cancel_pairing())
    }

    /// Approve the pending pairing request with its id.
    pub fn approve_pairing(&self, id: &str) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.approve_pairing(id))
    }

    /// Deny the pending pairing request with its id and an optional reason.
    pub fn deny_pairing_with(
        &self,
        id: &str,
        reason: Option<&str>,
    ) -> Option<crate::bridge::CommandTicket> {
        self.current()
            .map(|handle| handle.deny_pairing_with(id, reason))
    }

    /// Ask the core to stop through the current connection, if any.
    pub fn quit(&self, timeout: Duration) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.quit(timeout))
    }

    /// Allow a pending takeover through the current connection, if any.
    ///
    /// Returns the ticket for the core's reply so the caller can poll it from
    /// its main loop instead of blocking a UI thread.
    pub fn allow_takeover(&self, id: &str) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.allow_takeover(id))
    }

    /// Deny a pending takeover through the current connection, if any.
    ///
    /// `reason` is the text the requester receives; `None` lets the core use
    /// its own denial reason. Returns the reply ticket instead of waiting.
    pub fn deny_takeover_with(
        &self,
        id: &str,
        reason: Option<&str>,
    ) -> Option<crate::bridge::CommandTicket> {
        self.current()
            .map(|handle| handle.deny_takeover_with(id, reason))
    }

    /// Remove one saved Pairing through the current connection, if any.
    ///
    /// Returns the ticket for the core's reply so the caller can poll it from
    /// its main loop instead of blocking a UI thread.
    pub fn revoke_pairing(&self, id: &str) -> Option<crate::bridge::CommandTicket> {
        self.current().map(|handle| handle.revoke_pairing(id))
    }

    /// Report this window's visibility through the current connection.
    pub fn report_visibility(&self, visible: bool) {
        if let Some(handle) = self.current() {
            handle.report_visibility(visible);
        }
    }
}

impl crate::viewmodels::pairing::PairingCommands for StartupCommands {
    fn start_pairing(&self) -> Option<crate::bridge::CommandTicket> {
        StartupCommands::start_pairing(self)
    }

    fn cancel_pairing(&self) -> Option<crate::bridge::CommandTicket> {
        StartupCommands::cancel_pairing(self)
    }

    fn approve_pairing(&self, id: &str) -> Option<crate::bridge::CommandTicket> {
        StartupCommands::approve_pairing(self, id)
    }

    fn deny_pairing_with(
        &self,
        id: &str,
        reason: Option<&str>,
    ) -> Option<crate::bridge::CommandTicket> {
        StartupCommands::deny_pairing_with(self, id, reason)
    }
}

/// The window-side startup state machine.
pub struct HostStartup {
    sink: Box<dyn HostStateSink>,
    factory: Box<dyn FnMut() -> SpawnedBridge + Send>,
    launcher: Box<dyn CoreLauncher>,
    clock: Box<dyn StartupClock>,
    policy: RetryPolicy,
    status: HostConnectionStatus,
    commands: StartupCommands,
}

impl HostStartup {
    pub fn new(
        sink: Box<dyn HostStateSink>,
        factory: Box<dyn FnMut() -> SpawnedBridge + Send>,
        launcher: Box<dyn CoreLauncher>,
        clock: Box<dyn StartupClock>,
        policy: RetryPolicy,
    ) -> Self {
        Self {
            sink,
            factory,
            launcher,
            clock,
            policy,
            status: HostConnectionStatus::connecting(),
            commands: StartupCommands::default(),
        }
    }

    /// The current displayable state (including transient ones suppressed from
    /// the sink).
    pub fn status(&self) -> &HostConnectionStatus {
        &self.status
    }

    /// The expected core executable, named in a failure.
    pub fn core_executable_path(&self) -> &Path {
        self.launcher.executable_path()
    }

    /// A cloneable command channel bound to the current connection.
    pub fn commands(&self) -> StartupCommands {
        self.commands.clone()
    }

    /// Run one startup attempt, then keep the connection until it ends.
    ///
    /// `cancelled` stops the retry loop without turning it into a start
    /// failure; the last truthful state (usually StartingCore) is returned.
    pub fn start(&mut self, cancelled: &AtomicBool) -> HostConnectionStatus {
        self.publish(HostConnectionStatus::connecting());
        let first = self.connect_once(cancelled);
        if cancelled.load(Ordering::SeqCst) {
            return self.status.clone();
        }
        if first != HostRunResult::NotAvailable {
            // An existing Host answered, refused us, or ended: the bridge has
            // already published the state to display.
            return self.status.clone();
        }
        self.start_core_and_retry(cancelled)
    }

    fn connect_once(&mut self, cancelled: &AtomicBool) -> HostRunResult {
        let SpawnedBridge {
            handle,
            events,
            join,
        } = (self.factory)();
        *self.commands.current.lock().expect("command slot") = Some(handle.clone());

        loop {
            if cancelled.load(Ordering::SeqCst) {
                handle.shutdown();
                break;
            }
            match events.recv_timeout(Duration::from_millis(25)) {
                Ok(BridgeEvent::Connection(status)) => self.publish(status),
                Ok(BridgeEvent::State(state)) => self.sink.apply_state(*state),
                // The bridge forwards these to its own window sink; startup
                // only consumes the state stream.
                Ok(BridgeEvent::WindowShow { .. } | BridgeEvent::WindowNavigate { .. }) => {}
                Ok(BridgeEvent::Finished(_)) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        *self.commands.current.lock().expect("command slot") = None;
        match join.join() {
            Ok(ended) => ended,
            Err(_) => HostRunResult::Ended,
        }
    }

    fn start_core_and_retry(&mut self, cancelled: &AtomicBool) -> HostConnectionStatus {
        let executable = self.launcher.executable_path().to_path_buf();
        let mut process = match self.launcher.launch() {
            Ok(process) => process,
            Err(error) => {
                self.publish(HostConnectionStatus::start_failed(
                    executable.display().to_string(),
                    format!(
                        "could not start the Host at {}: {error}",
                        executable.display()
                    ),
                ));
                return self.status.clone();
            }
        };

        self.publish(HostConnectionStatus::starting_core(
            executable.display().to_string(),
        ));
        let deadline = self.clock.now() + self.policy.budget;
        let mut delay = self.policy.initial_delay;

        while !cancelled.load(Ordering::SeqCst) && self.clock.now() < deadline {
            self.clock.delay(delay);
            if cancelled.load(Ordering::SeqCst) {
                return self.status.clone();
            }

            let result = self.connect_once(cancelled);
            if cancelled.load(Ordering::SeqCst) {
                return self.status.clone();
            }
            if result != HostRunResult::NotAvailable {
                return self.status.clone();
            }
            if process.has_exited() {
                self.publish(HostConnectionStatus::start_failed(
                    executable.display().to_string(),
                    format!(
                        "the Host at {} stopped before its channel appeared",
                        executable.display()
                    ),
                ));
                return self.status.clone();
            }
            delay = self.policy.next(delay);
        }

        if cancelled.load(Ordering::SeqCst) {
            return self.status.clone();
        }
        self.publish(HostConnectionStatus::start_failed(
            executable.display().to_string(),
            format!(
                "the Host at {} did not answer within {} seconds",
                executable.display(),
                self.policy.budget.as_secs_f64()
            ),
        ));
        self.status.clone()
    }

    /// Store and forward a state, suppressing the transient "looking for the
    /// Host" and "nothing on the channel" states so the window does not flash.
    fn publish(&mut self, status: HostConnectionStatus) {
        self.status = status.clone();
        if status.state == crate::state::HostConnectionState::Connecting {
            return;
        }
        if status.state == crate::state::HostConnectionState::Stopped
            && status.code.as_deref() == Some(crate::state::codes::HOST_NOT_RUNNING)
        {
            return;
        }
        self.sink.apply_connection(status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_directory(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "wandpad-core-resolve-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn the_installer_payload_layout_walks_up_to_the_install_directory() {
        let install = unique_directory("packaged");
        let window = install.join("window");
        std::fs::create_dir_all(&window).unwrap();
        std::fs::write(install.join(CORE_FILE_NAME), "").unwrap();

        assert_eq!(
            resolve_core(None, Some(&window), None),
            install.join(CORE_FILE_NAME)
        );
        let _ = std::fs::remove_dir_all(install);
    }

    #[test]
    fn a_flat_sibling_core_wins_over_the_install_directory() {
        let install = unique_directory("flat");
        let window = install.join("window");
        std::fs::create_dir_all(&window).unwrap();
        std::fs::write(install.join(CORE_FILE_NAME), "").unwrap();
        std::fs::write(window.join(CORE_FILE_NAME), "").unwrap();

        assert_eq!(
            resolve_core(None, Some(&window), None),
            window.join(CORE_FILE_NAME)
        );
        let _ = std::fs::remove_dir_all(install);
    }

    #[test]
    fn with_no_core_anywhere_the_usual_sibling_path_is_reported() {
        let install = unique_directory("missing");
        let window = install.join("window");
        std::fs::create_dir_all(&window).unwrap();

        assert_eq!(
            resolve_core(None, Some(&window), None),
            window.join(CORE_FILE_NAME)
        );
        let _ = std::fs::remove_dir_all(install);
    }

    #[test]
    fn the_override_always_wins_and_is_made_absolute() {
        let install = unique_directory("override");
        let window = install.join("window");
        std::fs::create_dir_all(&window).unwrap();
        std::fs::write(install.join(CORE_FILE_NAME), "").unwrap();

        let override_path = Path::new("/stub/wandpad");
        assert_eq!(
            resolve_core(Some(override_path), Some(&window), None),
            override_path
        );
        let _ = std::fs::remove_dir_all(install);
    }

    #[test]
    fn an_environment_override_wins_and_an_empty_one_is_ignored() {
        let install = unique_directory("env-override");
        let window = install.join("window");
        std::fs::create_dir_all(&window).unwrap();
        std::fs::write(window.join(CORE_FILE_NAME), "").unwrap();

        assert_eq!(
            resolve_core(None, Some(&window), Some(PathBuf::from("/env/wandpad"))),
            PathBuf::from("/env/wandpad")
        );
        assert_eq!(
            resolve_core(None, Some(&window), Some(PathBuf::new())),
            window.join(CORE_FILE_NAME)
        );
        let _ = std::fs::remove_dir_all(install);
    }

    #[test]
    fn consent_and_revoke_commands_are_absent_without_a_connection_and_do_not_block() {
        let commands = StartupCommands::default();
        assert!(commands.allow_takeover("takeover-1").is_none());
        assert!(
            commands
                .deny_takeover_with("takeover-1", Some("the Host denied it"))
                .is_none()
        );
        assert!(commands.revoke_pairing("pair-1").is_none());
    }

    #[test]
    fn the_retry_delay_doubles_up_to_the_ceiling() {
        let policy = RetryPolicy {
            initial_delay: Duration::from_millis(100),
            maximum_delay: Duration::from_millis(400),
            budget: Duration::from_secs(1),
        };
        let delays = [
            policy.next(Duration::from_millis(100)),
            policy.next(Duration::from_millis(200)),
            policy.next(Duration::from_millis(400)),
            policy.next(Duration::from_millis(900)),
        ];
        assert_eq!(
            delays,
            [
                Duration::from_millis(200),
                Duration::from_millis(400),
                Duration::from_millis(400),
                Duration::from_millis(400),
            ]
        );
    }

    #[test]
    fn the_default_retry_budget_matches_the_windows_policy() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.initial_delay, Duration::from_millis(100));
        assert_eq!(policy.maximum_delay, Duration::from_secs(1));
        assert_eq!(policy.budget, Duration::from_secs(10));
    }

    #[test]
    fn pairing_commands_are_no_ops_without_a_connection() {
        let commands = StartupCommands::default();
        assert!(commands.start_pairing().is_none());
        assert!(commands.cancel_pairing().is_none());
        assert!(commands.approve_pairing("request-1").is_none());
        assert!(commands.deny_pairing_with("request-1", None).is_none());
    }

    #[test]
    fn startup_commands_implement_the_pairing_command_trait() {
        // The view model takes a trait object; the window passes these.
        fn accepts(_: std::sync::Arc<dyn crate::viewmodels::pairing::PairingCommands>) {}
        accepts(std::sync::Arc::new(StartupCommands::default()));
    }
}
