//! Start the Host at login: Windows HKCU and a systemd user unit.
//!
//! The Settings checkbox calls [`set_enabled`] immediately, so enabling or
//! disabling is a real, idempotent system change; the saved
//! [`crate::config::Config::autostart`] is only the remembered state. Both
//! entries always pass `--minimized`, because an autostart at login must not
//! pop the window in the user's face.
//!
//! The generators are pure functions and every system call goes through
//! [`CommandRunner`], so the tests never touch the real session. Linux uses
//! `systemctl --user enable` without `--now`; the service starts on the next
//! login, not while the test runs.

use std::io;
use std::path::{Path, PathBuf};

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

/// The systemd user unit that starts the Host minimized.
pub fn systemd_unit(executable: &Path) -> String {
    let executable = systemd_argument(&executable.to_string_lossy());
    format!(
        "[Unit]\n\
         Description=Wandpad Host\n\
         After=graphical-session.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={executable} --minimized\n\
         Restart=on-failure\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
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
    runner
        .run("systemctl", &["--user", "enable", UNIT_NAME])
        .map_err(|error| format!("could not enable {UNIT_NAME}: {error}"))
}

/// Disable the Linux unit and remove its file.
///
/// Missing units are fine: the call is idempotent and never fails just because
/// autostart was already off.
#[cfg(target_os = "linux")]
pub fn remove(config_home: &Path, runner: &dyn CommandRunner) -> Result<(), String> {
    // `disable` reports a missing unit as an error on some systemd versions;
    // removing the file is what actually makes the next login quiet.
    let _ = runner.run("systemctl", &["--user", "disable", UNIT_NAME]);
    match std::fs::remove_file(unit_path(config_home)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not remove the autostart unit: {error}")),
    }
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

/// Apply the requested autostart state to the real system.
///
/// Called only from the Settings checkbox, never from a test; tests use
/// [`install`], [`remove`] and the pure generators with a temporary root.
pub fn set_enabled(enabled: bool, executable: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let config_home = crate::config::config_home();
        if enabled {
            install(executable, &config_home, &RealRunner)
        } else {
            remove(&config_home, &RealRunner)
        }
    }
    #[cfg(windows)]
    {
        set_windows(enabled, executable)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (enabled, executable);
        Ok(())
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
    }

    #[cfg(target_os = "linux")]
    impl FakeRunner {
        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("calls lock").clone()
        }
    }

    #[cfg(target_os = "linux")]
    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> io::Result<()> {
            let mut call = vec![program.to_owned()];
            call.extend(args.iter().map(|argument| (*argument).to_owned()));
            self.calls.lock().expect("calls lock").push(call);
            Ok(())
        }
    }

    #[test]
    fn the_systemd_unit_starts_the_host_minimized() {
        let unit = systemd_unit(Path::new("/opt/wandpad/wandpad"));

        assert!(unit.contains("[Service]"), "{unit}");
        assert!(
            unit.contains("ExecStart=/opt/wandpad/wandpad --minimized"),
            "{unit}"
        );
        assert!(unit.contains("WantedBy=default.target"), "{unit}");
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

    #[cfg(target_os = "linux")]
    #[test]
    fn install_writes_the_user_unit_and_enables_without_now() {
        let dir = TempDir::new();
        let runner = FakeRunner::default();
        let executable = Path::new("/opt/wandpad/wandpad");

        install(executable, &dir.0, &runner).expect("install autostart");

        let unit = std::fs::read_to_string(unit_path(&dir.0)).expect("read the unit");
        assert_eq!(unit, systemd_unit(executable));
        assert_eq!(
            runner.calls(),
            vec![vec![
                "systemctl".to_owned(),
                "--user".to_owned(),
                "enable".to_owned(),
                UNIT_NAME.to_owned()
            ]]
        );
        assert!(
            !runner.calls()[0].iter().any(|argument| argument == "--now"),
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

        assert_eq!(runner.calls().len(), 2, "enable is attempted again");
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
        assert_eq!(
            runner.calls().last().expect("the disable call"),
            &vec![
                "systemctl".to_owned(),
                "--user".to_owned(),
                "disable".to_owned(),
                UNIT_NAME.to_owned()
            ]
        );

        remove(&dir.0, &runner).expect("removing again is fine");
    }
}
