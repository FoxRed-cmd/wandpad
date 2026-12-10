//! The `wandpad` binary: the version flag, and the Linux lifecycle where a
//! normal launch starts the core plus a separate window process while
//! `--minimized` starts only the core.

use std::process::Command;

#[test]
fn version_prints_a_version_and_exits_zero() {
    let output = Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg("--version")
        .output()
        .expect("run wandpad --version");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        concat!("wandpad ", env!("CARGO_PKG_VERSION"))
    );
}

/// The real core and its window launcher, with a stub window executable.
///
/// The local channel, the lock file and the config directory are isolated by
/// `WANDPAD_INSTANCE_NAME` and a temporary `XDG_CONFIG_HOME`; the window is a
/// shell script that records its argv and exits, so no GTK application ever
/// starts. The window executable is a Unix shell script, hence the `unix` gate.
#[cfg(unix)]
mod lifecycle {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use wandpad::ipc::Client;
    use wandpad::ipc_protocol::Command as WindowCommand;
    use wandpad::single_instance::TEST_SOCKET_NAME_ENV;

    const BIN: &str = env!("CARGO_BIN_EXE_wandpad");
    const DEADLINE: Duration = Duration::from_secs(15);
    const STEP: Duration = Duration::from_millis(25);

    static NEXT: AtomicU64 = AtomicU64::new(0);

    /// One isolated core: channel name, config directory and stub window.
    struct Fixture {
        dir: PathBuf,
        name: String,
    }

    impl Fixture {
        fn new(label: &str) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("wandpad-cli-{label}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("wandpad")).expect("create the test config directory");
            Self {
                dir,
                name: format!("wandpad-cli-{label}-{}-{id}", std::process::id()),
            }
        }

        fn window_log(&self) -> PathBuf {
            self.dir.join("window-argv.log")
        }

        fn stderr_log(&self) -> PathBuf {
            self.dir.join("core-stderr.log")
        }

        fn config_file(&self) -> PathBuf {
            self.dir.join("wandpad").join("config.toml")
        }

        /// A stub window that records its argv and exits.
        fn stub_window(&self) -> PathBuf {
            let path = self.dir.join("wandpad-window");
            let script = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n",
                self.window_log().display()
            );
            fs::write(&path, script).expect("write the window stub");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .expect("make the window stub executable");
            path
        }

        /// The core command with this fixture's isolated environment.
        fn command(&self, window_exe: Option<&Path>) -> Command {
            let mut command = Command::new(BIN);
            command
                .env(TEST_SOCKET_NAME_ENV, &self.name)
                .env("XDG_CONFIG_HOME", &self.dir)
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={}", self.dir.join("no-bus").display()),
                )
                .env("WANDPAD_TEST_WINDOW_ARGV", self.window_log());
            match window_exe {
                Some(path) => {
                    command.env("WANDPAD_WINDOW_EXE", path);
                }
                None => {
                    command.env_remove("WANDPAD_WINDOW_EXE");
                }
            }
            command
        }

        fn argv(&self) -> Vec<String> {
            fs::read_to_string(self.window_log())
                .map(|text| text.lines().map(str::to_owned).collect())
                .unwrap_or_default()
        }

        fn wait_for_argv(&self, count: usize) -> Vec<String> {
            let deadline = Instant::now() + DEADLINE;
            loop {
                let argv = self.argv();
                if argv.len() >= count {
                    return argv;
                }
                assert!(
                    Instant::now() < deadline,
                    "expected {count} window launches, recorded {argv:?}"
                );
                std::thread::sleep(STEP);
            }
        }

        fn wait_for_stderr(&self, needle: &str) -> String {
            let deadline = Instant::now() + DEADLINE;
            loop {
                let text = fs::read_to_string(self.stderr_log()).unwrap_or_default();
                if text.contains(needle) {
                    return text;
                }
                assert!(
                    Instant::now() < deadline,
                    "the core never warned about {needle:?}; stderr was {text:?}"
                );
                std::thread::sleep(STEP);
            }
        }

        fn status(&self) -> std::process::Output {
            self.command(None)
                .arg("status")
                .output()
                .expect("run wandpad status")
        }

        /// Wait until the core answers `status` on the isolated channel.
        fn wait_for_host(&self) {
            let deadline = Instant::now() + DEADLINE;
            loop {
                let output = self.status();
                let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                if output.status.success() && text != "not running" {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "the core never answered status; last reply was {text:?}"
                );
                std::thread::sleep(STEP);
            }
        }

        /// Start the core; a live guard kills it if the test fails.
        fn start(&self, args: &[&str], window_exe: Option<&Path>) -> Core {
            let stderr = fs::File::create(self.stderr_log()).expect("create the stderr file");
            let child = self
                .command(window_exe)
                .args(args)
                .args(["--input", "fake", "--port", "0"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(stderr))
                .spawn()
                .expect("start the core");
            let core = Core { child };
            self.wait_for_host();
            core
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    struct Core {
        child: Child,
    }

    impl Core {
        /// Quit through the local channel and wait for a clean exit.
        fn quit(self, fixture: &Fixture) {
            let mut client = Client::connect_live(&fixture.name).expect("connect to the core");
            assert_eq!(
                client.command(WindowCommand::Quit).expect("quit the core"),
                "quitting"
            );
            let deadline = Instant::now() + DEADLINE;
            let mut this = self;
            loop {
                if let Some(status) = this.child.try_wait().expect("poll the core") {
                    assert!(status.success(), "the core exits cleanly: {status}");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "the core did not stop after quit"
                );
                std::thread::sleep(STEP);
            }
        }
    }

    impl Drop for Core {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn a_normal_launch_opens_the_window_and_a_minimized_launch_does_not() {
        let normal = Fixture::new("normal");
        let core = normal.start(&[], Some(&normal.stub_window()));
        assert_eq!(
            normal.wait_for_argv(1),
            vec!["--page status"],
            "a normal launch starts the window on Status"
        );
        core.quit(&normal);

        let minimized = Fixture::new("minimized");
        let core = minimized.start(&["--minimized"], Some(&minimized.stub_window()));
        assert!(
            minimized.argv().is_empty(),
            "--minimized starts the core and tray only"
        );
        core.quit(&minimized);
    }

    #[test]
    fn the_saved_start_minimized_setting_also_skips_the_window() {
        let fixture = Fixture::new("start-minimized");
        let config = wandpad::config::Config {
            start_minimized: true,
            ..Default::default()
        };
        fs::write(
            fixture.config_file(),
            toml::to_string(&config).expect("serialize config"),
        )
        .expect("write the test config");

        let core = fixture.start(&[], Some(&fixture.stub_window()));
        assert!(
            fixture.argv().is_empty(),
            "start-minimized leaves the core and tray with no window"
        );
        core.quit(&fixture);
    }

    #[test]
    fn a_second_launch_and_pair_open_the_window_through_the_core() {
        let fixture = Fixture::new("reopen");
        let core = fixture.start(&[], Some(&fixture.stub_window()));
        assert_eq!(fixture.wait_for_argv(1), vec!["--page status"]);

        // A second normal launch loses the instance lock and asks the core to
        // show; the core starts a window because none is connected.
        let second = fixture
            .command(None)
            .args(["--input", "fake"])
            .output()
            .expect("run a second wandpad");
        assert!(second.status.success());
        assert!(
            String::from_utf8_lossy(&second.stdout).contains("already running; showing the window"),
            "the second launch asks the running Host to show: {}",
            String::from_utf8_lossy(&second.stdout)
        );
        assert_eq!(
            fixture.wait_for_argv(2),
            vec!["--page status", "--page status"]
        );

        // The previous stub exits immediately; the manager may still consider
        // it booting for a moment, so repeat the request until it is reaped.
        let deadline = Instant::now() + DEADLINE;
        while fixture.argv().len() < 3 {
            let pair = fixture
                .command(None)
                .arg("pair")
                .output()
                .expect("run wandpad pair");
            assert!(pair.status.success());
            assert_eq!(
                String::from_utf8_lossy(&pair.stdout).trim(),
                "opening the Pair page"
            );
            assert!(
                Instant::now() < deadline,
                "pair never opened the window; recorded {:?}",
                fixture.argv()
            );
            std::thread::sleep(STEP);
        }
        assert_eq!(
            fixture.wait_for_argv(3),
            vec!["--page status", "--page status", "--page pair"],
            "pair opens the window on the Pair page"
        );

        core.quit(&fixture);
    }

    #[test]
    fn a_missing_window_executable_is_a_warning_and_the_core_keeps_answering() {
        let fixture = Fixture::new("missing");
        let missing = fixture.dir.join("no-such-window");
        let core = fixture.start(&[], Some(&missing));

        let stderr = fixture.wait_for_stderr("could not start the Host window");
        assert!(
            stderr.contains(&*missing.to_string_lossy()),
            "the warning names the expected executable: {stderr}"
        );

        // The core, the CLI and the Session are unaffected by the failure.
        let status = fixture.status();
        assert!(status.status.success());
        assert!(
            String::from_utf8_lossy(&status.stdout).contains("running on port"),
            "the core still answers status: {}",
            String::from_utf8_lossy(&status.stdout)
        );

        core.quit(&fixture);
    }

    #[test]
    fn disconnect_ends_only_the_session_and_quit_stops_the_core() {
        let fixture = Fixture::new("disconnect");
        let core = fixture.start(&["--minimized"], Some(&fixture.stub_window()));

        let disconnect = fixture
            .command(None)
            .arg("disconnect")
            .output()
            .expect("run wandpad disconnect");
        assert!(disconnect.status.success());
        assert_eq!(
            String::from_utf8_lossy(&disconnect.stdout).trim(),
            "no active Session"
        );
        assert!(
            fixture.status().status.success(),
            "disconnect leaves the core running"
        );

        core.quit(&fixture);
    }
}
