//! Start the Host at login: Windows HKCU and a systemd user unit.
//!
//! The Settings checkbox calls [`set_enabled`] immediately, so enabling or
//! disabling is a real, idempotent system change; the saved
//! [`crate::config::Config::autostart`] is only the remembered state. Both
//! entries always pass `--minimized`, because an autostart at login must not
//! pop the window in the user's face.
//!
//! On Linux the unit is `PartOf`/`After`/`WantedBy=graphical-session.target`:
//! the desktop session starts that target after the compositor is up and the
//! user manager has imported `WAYLAND_DISPLAY`/`DISPLAY`. A compositor that
//! never starts `graphical-session.target` (some bare wlroots setups) will not
//! autostart; the limitation is documented in `docs/m0.md`.
//!
//! The generators are pure functions and every system call goes through
//! [`CommandRunner`], so the tests never touch the real session. Linux uses
//! `systemctl --user enable` without `--now`; the service starts on the next
//! login, not while the test runs.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;

/// The systemd user unit name.
pub const UNIT_NAME: &str = "wandpad.service";
/// The HKCU key Windows runs at login.
pub const WINDOWS_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The value name inside [`WINDOWS_RUN_KEY`].
pub const WINDOWS_VALUE_NAME: &str = "Wandpad";

/// Runs one external command. Tests substitute a recording fake.
pub trait CommandRunner {
    /// Run `program` with `args`; a non-zero exit is an error.
    fn run(&self, program: &str, args: &[&str]) -> io::Result<()>;
}

/// The real system runner.
pub struct RealRunner;

impl CommandRunner for RealRunner {
    fn run(&self, program: &str, args: &[&str]) -> io::Result<()> {
        let output = std::process::Command::new(program).args(args).output()?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{program} exited with {}",
                output.status
            )))
        }
    }
}

/// Quote one systemd `ExecStart` argument when it needs quoting.
fn systemd_argument(argument: &str) -> String {
    let needs_quotes = argument
        .chars()
        .any(|character| character.is_whitespace() || matches!(character, '"' | '\'' | '\\'));
    if needs_quotes {
        let escaped = argument.replace('\\', r"\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        argument.to_owned()
    }
}

/// The executable an autostart entry points at.
///
/// An AppImage runs from `/tmp/.mount_*`, which disappears when it exits;
/// `$APPIMAGE` names the stable artifact the autostart entry must use instead.
/// It falls back to the running executable, then to the bare program name.
pub fn executable() -> PathBuf {
    executable_from(std::env::var_os("APPIMAGE"), std::env::current_exe().ok())
}

fn executable_from(appimage: Option<std::ffi::OsString>, current: Option<PathBuf>) -> PathBuf {
    appimage
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or(current)
        .unwrap_or_else(|| PathBuf::from("wandpad"))
}

/// The systemd user unit that starts the Host minimized.
///
/// `graphical-session.target` is the session manager's marker that the
/// compositor exists. `PartOf` stops the Host when the session ends, and
/// `WantedBy` makes `enable` start it with the next graphical login. Compositors
/// that never start that target are a documented limitation.
pub fn systemd_unit(executable: &Path) -> String {
    let executable = systemd_argument(&executable.to_string_lossy());
    format!(
        "[Unit]\n\
         Description=Wandpad Host\n\
         After=graphical-session.target\n\
         PartOf=graphical-session.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={executable} --minimized\n\
         Restart=on-failure\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n"
    )
}

/// The HKCU Run value: a quoted executable plus `--minimized`.
pub fn windows_run_value(executable: &Path) -> String {
    format!("\"{}\" --minimized", executable.display())
}

/// `$XDG_CONFIG_HOME/systemd/user/wandpad.service`.
pub fn unit_path(config_home: &Path) -> PathBuf {
    config_home.join("systemd").join("user").join(UNIT_NAME)
}

/// Validate the generated unit without enabling anything.
///
/// `systemd-analyze` is not installed everywhere (and a headless CI has no
/// user manager); a missing tool is not a reason to refuse autostart. Any
/// other failure is also advisory here: the generated file is small and
/// deterministic, and blocking the setting on a transient analyzer problem
/// would be worse than the warning it represents.
#[cfg(target_os = "linux")]
fn verify_unit(path: &Path, runner: &dyn CommandRunner) {
    let unit = path.to_string_lossy();
    let _ = runner.run("systemd-analyze", &["--user", "verify", &unit]);
}

/// Install the Linux unit and enable it for the next login.
///
/// Safe to call again: the unit is replaced with the same bytes and
/// `systemctl enable` is a no-op when it is already enabled. It never passes
/// `--now`, so the current session is untouched.
#[cfg(target_os = "linux")]
pub fn install(
    executable: &Path,
    config_home: &Path,
    runner: &dyn CommandRunner,
) -> Result<(), String> {
    let path = unit_path(config_home);
    crate::store::write_private_atomic(&path, systemd_unit(executable).as_bytes())
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    // The user manager must see the new/updated unit before `enable` looks at
    // its [Install] section.
    runner
        .run("systemctl", &["--user", "daemon-reload"])
        .map_err(|error| format!("could not reload the user manager: {error}"))?;
    verify_unit(&path, runner);
    runner
        .run("systemctl", &["--user", "enable", UNIT_NAME])
        .map_err(|error| format!("could not enable {UNIT_NAME}: {error}"))
}

/// Remove dangling `*.wants`/`*.requires` links for the unit.
///
/// Used when the unit file is already absent: `systemctl disable` cannot read
/// `[Install]` then, but a stale enable symlink would still be a lie.
#[cfg(target_os = "linux")]
fn remove_dangling_links(config_home: &Path) -> bool {
    let user_dir = config_home.join("systemd").join("user");
    let Ok(entries) = std::fs::read_dir(&user_dir) else {
        return false;
    };
    let mut removed = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !(name.ends_with(".wants") || name.ends_with(".requires")) {
            continue;
        }
        let link = path.join(UNIT_NAME);
        if link.exists() || link.is_symlink() {
            removed |= std::fs::remove_file(&link).is_ok();
        }
    }
    removed
}

/// Disable the Linux unit and remove its file.
///
/// Missing units are fine: the call is idempotent and never fails just because
/// autostart was already off. A failed `disable` is surfaced instead of being
/// reported as success, and the unit file is only deleted after the disable
/// succeeded.
#[cfg(target_os = "linux")]
pub fn remove(config_home: &Path, runner: &dyn CommandRunner) -> Result<(), String> {
    let path = unit_path(config_home);
    let changed = if path.exists() {
        runner
            .run("systemctl", &["--user", "disable", UNIT_NAME])
            .map_err(|error| format!("could not disable {UNIT_NAME}: {error}"))?;
        std::fs::remove_file(&path)
            .map_err(|error| format!("could not remove the autostart unit: {error}"))?;
        true
    } else {
        // The unit file is already gone; clear any stale enable link directly.
        remove_dangling_links(config_home)
    };
    if changed {
        runner
            .run("systemctl", &["--user", "daemon-reload"])
            .map_err(|error| format!("could not reload the user manager: {error}"))?;
    }
    Ok(())
}

/// Set the Windows HKCU Run value.
///
/// Creating and deleting are both idempotent: enabling twice writes the same
/// command, and disabling an already-absent value succeeds.
#[cfg(windows)]
pub fn set_windows(enabled: bool, executable: &Path) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let (key, _) = current_user
            .create_subkey(WINDOWS_RUN_KEY)
            .map_err(|error| format!("could not open the HKCU Run key: {error}"))?;
        key.set_value(WINDOWS_VALUE_NAME, &windows_run_value(executable))
            .map_err(|error| format!("could not write the HKCU Run value: {error}"))?;
        return Ok(());
    }

    let key = match current_user.open_subkey_with_flags(WINDOWS_RUN_KEY, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("could not open the HKCU Run key: {error}")),
    };
    match key.delete_value(WINDOWS_VALUE_NAME) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not delete the HKCU Run value: {error}")),
    }
}

/// Bring the real system entry in line with `enabled`.
///
/// Shared by the Settings checkbox and the Host-startup reconciliation, so a
/// pre-#17 `autostart = true` config gets its missing unit installed and a
/// `false` config gets a stale entry removed. It is idempotent on both paths.
pub fn reconcile(
    enabled: bool,
    executable: &Path,
    config_home: &Path,
    runner: &dyn CommandRunner,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if enabled {
            install(executable, config_home, runner)
        } else {
            remove(config_home, runner)
        }
    }
    #[cfg(windows)]
    {
        let _ = (config_home, runner);
        set_windows(enabled, executable)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (enabled, executable, config_home, runner);
        Err("autostart is not supported on this platform".to_owned())
    }
}

/// Apply the requested autostart state to the real system.
///
/// Called only from the Settings checkbox and the startup reconciliation,
/// never from a test; tests use [`reconcile`], [`install`], [`remove`] and the
/// pure generators with a temporary root.
pub fn set_enabled(enabled: bool, executable: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let config_home = crate::config::config_home().map_err(|error| error.to_string())?;
        reconcile(enabled, executable, &config_home, &RealRunner)
    }
    #[cfg(windows)]
    {
        set_windows(enabled, executable)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (enabled, executable);
        Err("autostart is not supported on this platform".to_owned())
    }
}

/// The phase the background autostart application is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartPhase {
    /// Nothing has been applied yet in this run.
    Idle,
    /// A background system change is running.
    Applying,
    /// The last change reached the system.
    Settled,
    /// The last change failed; `message` explains why.
    Failed,
}

/// One immutable autostart view for the local channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartState {
    /// The remembered choice (also persisted in the config).
    pub enabled: bool,
    /// Where the background change is.
    pub phase: AutostartPhase,
    /// The failure text, when `phase` is [`AutostartPhase::Failed`].
    pub message: Option<String>,
}

/// A background autostart change a subscriber may push without polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartEvent {
    /// The change started.
    Applying { enabled: bool },
    /// The change reached the system.
    Settled { enabled: bool },
    /// The change failed.
    Failed { enabled: bool, message: String },
}

pub type Applier = dyn Fn(bool) -> Result<(), String> + Send + Sync;

/// The previous value and the callback that restores it after a failure.
type Rollback = (bool, Arc<dyn Fn(bool) + Send + Sync>);

struct AutostartShared {
    state: Mutex<AutostartState>,
    changes: broadcast::Sender<AutostartEvent>,
    applier: Arc<Applier>,
}

/// The core's background owner of the real autostart entry.
///
/// The window must never call [`set_enabled`] itself: `executable()` points at
/// the core process, not the window. The handle applies in the background and
/// publishes progress, success and failure so the snapshot is never a guess.
#[derive(Clone)]
pub struct AutostartHandle {
    shared: Arc<AutostartShared>,
}

impl AutostartHandle {
    /// A handle that uses `applier` to make the real change.
    pub fn new(applier: Arc<Applier>) -> Self {
        let (changes, _) = broadcast::channel(16);
        Self {
            shared: Arc::new(AutostartShared {
                state: Mutex::new(AutostartState {
                    enabled: false,
                    phase: AutostartPhase::Idle,
                    message: None,
                }),
                changes,
                applier,
            }),
        }
    }

    /// A handle that changes the real per-user entry for this process.
    pub fn system() -> Self {
        Self::new(Arc::new(|enabled| {
            let executable = executable();
            set_enabled(enabled, &executable)
        }))
    }

    /// A handle that records nothing; used by the legacy CLI wrapper and tests.
    pub fn noop() -> Self {
        Self::new(Arc::new(|_| Ok(())))
    }

    /// The current remembered choice and progress.
    pub fn state(&self) -> AutostartState {
        self.shared
            .state
            .lock()
            .expect("autostart state lock")
            .clone()
    }

    /// Observe progress, success and failure.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<AutostartEvent> {
        self.shared.changes.subscribe()
    }

    /// Apply `enabled` in the background and publish every phase change.
    pub fn apply(&self, enabled: bool) {
        self.apply_inner(enabled, None);
    }

    /// Apply a window-initiated change. On failure the remembered value reverts
    /// to `previous` before `rollback` runs, so the switch never shows a login
    /// entry that could not be written.
    pub fn apply_with_rollback(
        &self,
        enabled: bool,
        previous: bool,
        rollback: Arc<dyn Fn(bool) + Send + Sync>,
    ) {
        self.apply_inner(enabled, Some((previous, rollback)));
    }

    fn apply_inner(&self, enabled: bool, rollback: Option<Rollback>) {
        {
            let mut state = self.shared.state.lock().expect("autostart state lock");
            state.enabled = enabled;
            state.phase = AutostartPhase::Applying;
            state.message = None;
        }
        let _ = self
            .shared
            .changes
            .send(AutostartEvent::Applying { enabled });

        let shared = Arc::clone(&self.shared);
        let _ = std::thread::Builder::new()
            .name("wandpad-autostart-apply".to_owned())
            .spawn(move || {
                let outcome = (shared.applier)(enabled);
                let event = match outcome {
                    Ok(()) => {
                        let mut state = shared.state.lock().expect("autostart state lock");
                        state.enabled = enabled;
                        state.phase = AutostartPhase::Settled;
                        state.message = None;
                        AutostartEvent::Settled { enabled }
                    }
                    Err(message) => {
                        let reverted = rollback.as_ref().map(|(previous, _)| *previous);
                        let shown = reverted.unwrap_or(enabled);
                        {
                            let mut state = shared.state.lock().expect("autostart state lock");
                            state.enabled = shown;
                            state.phase = AutostartPhase::Failed;
                            state.message = Some(message.clone());
                        }
                        if let Some((previous, rollback)) = rollback.as_ref() {
                            rollback(*previous);
                        }
                        AutostartEvent::Failed {
                            enabled: shown,
                            message,
                        }
                    }
                };
                let _ = shared.changes.send(event);
            });
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use std::sync::Mutex;

    use super::*;

    #[cfg(target_os = "linux")]
    struct TempDir(PathBuf);

    #[cfg(target_os = "linux")]
    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "wandpad-autostart-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    #[derive(Default)]
    struct FakeRunner {
        calls: Mutex<Vec<Vec<String>>>,
        fail: Option<&'static str>,
    }

    #[cfg(target_os = "linux")]
    impl FakeRunner {
        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("calls lock").clone()
        }

        fn failing_on(program: &'static str) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                fail: Some(program),
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> io::Result<()> {
            let mut call = vec![program.to_owned()];
            call.extend(args.iter().map(|argument| (*argument).to_owned()));
            self.calls.lock().expect("calls lock").push(call);
            if self.fail == Some(program) {
                return Err(io::Error::other("the fake command failed"));
            }
            Ok(())
        }
    }

    #[test]
    fn the_systemd_unit_starts_after_the_graphical_session() {
        let unit = systemd_unit(Path::new("/opt/wandpad/wandpad"));

        assert!(unit.contains("[Service]"), "{unit}");
        assert!(
            unit.contains("ExecStart=/opt/wandpad/wandpad --minimized"),
            "{unit}"
        );
        assert!(unit.contains("After=graphical-session.target"), "{unit}");
        assert!(unit.contains("PartOf=graphical-session.target"), "{unit}");
        assert!(unit.contains("WantedBy=graphical-session.target"), "{unit}");
        assert!(!unit.contains("WantedBy=default.target"), "{unit}");
        assert!(unit.contains("Description=Wandpad"), "{unit}");
    }

    #[test]
    fn the_systemd_unit_quotes_a_path_with_spaces() {
        let unit = systemd_unit(Path::new("/opt/Wandpad Host/wandpad"));

        assert!(
            unit.contains("ExecStart=\"/opt/Wandpad Host/wandpad\" --minimized"),
            "{unit}"
        );
    }

    #[test]
    fn the_packaged_unit_is_the_generated_unit_for_the_installed_path() {
        assert_eq!(
            include_str!("../../packaging/linux/wandpad.service"),
            systemd_unit(Path::new("/usr/bin/wandpad")),
            "the shipped unit must stay byte-identical to the Settings-generated one"
        );
    }

    #[test]
    fn the_windows_entry_lives_in_the_per_user_run_key() {
        assert_eq!(
            WINDOWS_RUN_KEY,
            r"Software\Microsoft\Windows\CurrentVersion\Run"
        );
        assert_eq!(WINDOWS_VALUE_NAME, "Wandpad");
    }

    #[test]
    fn the_linux_unit_lives_under_the_systemd_user_directory() {
        assert_eq!(
            unit_path(Path::new("/home/me/.config")),
            Path::new("/home/me/.config/systemd/user/wandpad.service")
        );
    }

    #[test]
    fn the_windows_run_value_quotes_the_executable() {
        assert_eq!(
            windows_run_value(Path::new(r"C:\Program Files\Wandpad\wandpad.exe")),
            r#""C:\Program Files\Wandpad\wandpad.exe" --minimized"#
        );
    }

    #[test]
    fn an_appimage_autostart_entry_points_at_the_artifact() {
        assert_eq!(
            executable_from(
                Some("/home/me/Wandpad.AppImage".into()),
                Some(PathBuf::from("/tmp/.mount_wandpadABC/wandpad")),
            ),
            PathBuf::from("/home/me/Wandpad.AppImage")
        );
        assert_eq!(
            executable_from(None, Some(PathBuf::from("/usr/bin/wandpad"))),
            PathBuf::from("/usr/bin/wandpad")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install_reloads_validates_and_enables_without_now() {
        let dir = TempDir::new();
        let runner = FakeRunner::default();
        let executable = Path::new("/opt/wandpad/wandpad");

        install(executable, &dir.0, &runner).expect("install autostart");

        let unit = std::fs::read_to_string(unit_path(&dir.0)).expect("read the unit");
        assert_eq!(unit, systemd_unit(executable));
        let calls = runner.calls();
        assert_eq!(
            calls[0],
            vec![
                "systemctl".to_owned(),
                "--user".to_owned(),
                "daemon-reload".to_owned()
            ]
        );
        assert_eq!(
            calls[1],
            vec![
                "systemd-analyze".to_owned(),
                "--user".to_owned(),
                "verify".to_owned(),
                unit_path(&dir.0).to_string_lossy().into_owned()
            ]
        );
        assert_eq!(
            calls[2],
            vec![
                "systemctl".to_owned(),
                "--user".to_owned(),
                "enable".to_owned(),
                UNIT_NAME.to_owned()
            ]
        );
        assert!(
            !calls.iter().flatten().any(|argument| argument == "--now"),
            "enabling must not start the service now"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install_is_idempotent() {
        let dir = TempDir::new();
        let runner = FakeRunner::default();
        let executable = Path::new("/opt/wandpad/wandpad");

        install(executable, &dir.0, &runner).expect("first install");
        install(executable, &dir.0, &runner).expect("second install");

        assert_eq!(
            runner
                .calls()
                .iter()
                .filter(|call| call[2] == "enable")
                .count(),
            2,
            "enable is attempted again"
        );
        assert_eq!(
            std::fs::read_to_string(unit_path(&dir.0)).expect("read the unit"),
            systemd_unit(executable)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn remove_disables_and_deletes_the_unit_idempotently() {
        let dir = TempDir::new();
        let runner = FakeRunner::default();
        install(Path::new("/opt/wandpad/wandpad"), &dir.0, &runner).expect("install");

        remove(&dir.0, &runner).expect("remove autostart");
        assert!(!unit_path(&dir.0).exists());
        let calls = runner.calls();
        assert!(calls.contains(&vec![
            "systemctl".to_owned(),
            "--user".to_owned(),
            "disable".to_owned(),
            UNIT_NAME.to_owned()
        ]));
        assert_eq!(
            calls.last().expect("the reload call"),
            &vec![
                "systemctl".to_owned(),
                "--user".to_owned(),
                "daemon-reload".to_owned()
            ]
        );

        remove(&dir.0, &runner).expect("removing again is fine");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_disable_is_surfaced_and_keeps_the_unit_file() {
        let dir = TempDir::new();
        let path = unit_path(&dir.0);
        std::fs::create_dir_all(path.parent().expect("unit directory")).expect("create parents");
        std::fs::write(&path, systemd_unit(Path::new("/opt/wandpad/wandpad")))
            .expect("write the unit");
        let runner = FakeRunner::failing_on("systemctl");

        let error = remove(&dir.0, &runner).expect_err("the disable failure is surfaced");

        assert!(error.contains("could not disable"), "{error}");
        assert!(path.exists(), "a failed disable must not delete the file");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_unit_clears_a_stale_enable_link() {
        let dir = TempDir::new();
        let wants = dir.0.join("systemd/user/graphical-session.target.wants");
        std::fs::create_dir_all(&wants).expect("create the wants directory");
        let link = wants.join(UNIT_NAME);
        std::fs::write(&link, "").expect("create the stale link");
        let runner = FakeRunner::default();

        remove(&dir.0, &runner).expect("remove the stale link");

        assert!(!link.exists());
        assert!(
            runner.calls().iter().any(|call| call[2] == "daemon-reload"),
            "the user manager is told the link is gone"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reconcile_installs_when_true_and_removes_when_false() {
        let dir = TempDir::new();
        let runner = FakeRunner::default();
        let executable = Path::new("/opt/wandpad/wandpad");

        reconcile(true, executable, &dir.0, &runner).expect("install from config");
        assert!(unit_path(&dir.0).is_file());

        reconcile(false, executable, &dir.0, &runner).expect("remove from config");
        assert!(!unit_path(&dir.0).exists());
    }
}
