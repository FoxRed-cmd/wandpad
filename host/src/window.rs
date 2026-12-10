//! The core's ownership of the Host window process.
//!
//! The core is the entry point (ADR-0006): the tray, a second launch and
//! `wandpad pair` all ask this module for the window. When a live window is
//! connected it gets a typed `window_show` (and possibly `window_navigate`)
//! message over the local channel. When no window is connected the module
//! starts the sibling window: `Wandpad.HostWindow.exe` (or the installer's
//! `window\Wandpad.HostWindow.exe` payload) on Windows and `wandpad-window`
//! beside the core on Linux (ADR-0008), always with `--page <page>`.
//!
//! Nothing here starts a window at core startup by itself; [`crate::cli`]
//! decides that a normal (not `--minimized`) launch should show one. A window
//! that is already connected is never duplicated: the manager tracks live
//! subscribers and also the child process it spawned.
//!
//! ## Test seams
//!
//! `WANDPAD_WINDOW_EXE` overrides the sibling window executable and
//! `WANDPAD_CORE_EXE` is the matching override the window reads to find the
//! core. Both are inert in production; tests point them at a stub. The
//! [`WindowLauncher`] trait lets unit and integration tests replace process
//! spawning entirely.
//!
//! The child is started with no console (`CREATE_NO_WINDOW` on Windows) and
//! inherits only the environment it needs; no Pairing secret or token is ever
//! passed on a command line.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;

use crate::ipc_protocol::{PROTO_VERSION, ServerMessage, WindowPage};
use crate::single_instance::Control;
use crate::status::StatusHandle;

/// The window executable shipped beside the core.
///
/// Windows runs the WinUI 3 window (ADR-0006/0007); Linux runs the GTK4
/// window (ADR-0008), which packages install beside the core binary.
#[cfg(windows)]
pub const WINDOW_EXE_NAME: &str = "Wandpad.HostWindow.exe";
/// The window executable shipped beside the core.
#[cfg(target_os = "linux")]
pub const WINDOW_EXE_NAME: &str = "wandpad-window";
#[cfg(not(any(windows, target_os = "linux")))]
compile_error!(
    "define WINDOW_EXE_NAME for this target instead of inheriting another platform's binary name"
);

/// The subdirectory of the install directory that carries the window payload.
///
/// The Windows installer keeps the several hundred self-contained .NET and
/// Windows App SDK files in their own folder so an uninstall can delete exactly
/// what it owns. A development or flat layout beside the core is still found
/// first. Linux packages install the window beside the core, so this folder is
/// only consulted on Windows.
pub const WINDOW_SUBDIR: &str = "window";

/// Test-only override of the window executable path.
pub const TEST_WINDOW_EXE_ENV: &str = "WANDPAD_WINDOW_EXE";

/// Test-only override the window reads to find the core executable.
///
/// The core itself does not read it; it is documented here because the two
/// halves of the lifecycle share one override vocabulary.
pub const TEST_CORE_EXE_ENV: &str = "WANDPAD_CORE_EXE";

/// How many pending window commands a subscriber may lag behind.
const COMMAND_CAPACITY: usize = 16;

/// A spawned window process, as the manager sees it.
pub trait WindowProcess: Send {
    /// Whether the process is gone, so a later request may spawn another.
    fn has_exited(&mut self) -> bool;
}

/// Starts the Host window. Replaced by a fake in tests.
pub trait WindowLauncher: Send + Sync {
    /// The executable a failure message should name.
    fn executable_path(&self) -> &Path;

    /// Start the window on `page`, or return why it could not be started.
    ///
    /// `focus` is false for the takeover raise: the process must appear
    /// without taking focus from the application the person is typing in.
    fn spawn(&self, page: Option<WindowPage>, focus: bool) -> io::Result<Box<dyn WindowProcess>>;
}

/// The manager shared by the IPC dispatch, the tray and the CLI.
#[derive(Clone)]
pub struct WindowManager {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<State>,
    commands: broadcast::Sender<ServerMessage>,
    control: Arc<Control>,
    status: StatusHandle,
    launcher: Option<Arc<dyn WindowLauncher>>,
}

struct State {
    connected: usize,
    child: Option<Box<dyn WindowProcess>>,
    last_error: Option<String>,
}

impl WindowManager {
    /// A manager that only delivers typed commands, with no process launcher.
    ///
    /// This is the fallback when no window executable could be resolved (and
    /// the manager the tests use): the core keeps answering the CLI and the
    /// Session, but a show request cannot start a process.
    pub fn headless(status: StatusHandle, control: Arc<Control>) -> Self {
        Self::new(status, control, None)
    }

    /// A manager with an explicit launcher; `None` disables spawning.
    pub fn new(
        status: StatusHandle,
        control: Arc<Control>,
        launcher: Option<Arc<dyn WindowLauncher>>,
    ) -> Self {
        let (commands, _) = broadcast::channel(COMMAND_CAPACITY);
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    connected: 0,
                    child: None,
                    last_error: None,
                }),
                commands,
                control,
                status,
                launcher,
            }),
        }
    }

    /// The typed show/navigate stream a live connection forwards to its window.
    pub fn subscribe_commands(&self) -> broadcast::Receiver<ServerMessage> {
        self.inner.commands.subscribe()
    }

    /// Show and, when `focus` is true, focus the window.
    ///
    /// The takeover prompt will pass `focus: false`; every current caller
    /// (tray Open, a second launch, `wandpad show`) passes `true`.
    pub fn request_show(&self, focus: bool) {
        self.inner.control.request_show();
        self.deliver_or_spawn(None, focus);
    }

    /// Show the window and bring one page to the front.
    pub fn request_page(&self, page: WindowPage) {
        if page == WindowPage::Pair {
            self.inner.control.request_pair();
        } else {
            self.inner.control.request_show();
        }
        self.deliver_or_spawn(Some(page), true);
    }

    /// Record the window's own visibility report.
    pub fn report_visible(&self, visible: bool) {
        self.inner.status.set_window_visible(visible);
    }

    /// Mark a live subscriber as a window. Dropping the lease cleans up.
    pub fn connect(&self) -> WindowLease {
        let mut state = self.lock();
        state.connected = state.connected.saturating_add(1);
        drop(state);
        WindowLease {
            manager: self.clone(),
        }
    }

    /// Whether at least one window subscriber is connected right now.
    pub fn is_connected(&self) -> bool {
        self.lock().connected > 0
    }

    /// The last spawn failure, for diagnostics and tests.
    pub fn last_error(&self) -> Option<String> {
        self.lock().last_error.clone()
    }

    fn deliver_or_spawn(&self, page: Option<WindowPage>, focus: bool) {
        if self.is_connected() {
            let _ = self.inner.commands.send(ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus,
            });
            if let Some(page) = page {
                let _ = self.inner.commands.send(ServerMessage::WindowNavigate {
                    proto: PROTO_VERSION,
                    page,
                });
            }
            return;
        }
        self.spawn(page, focus);
    }

    fn spawn(&self, page: Option<WindowPage>, focus: bool) {
        let Some(launcher) = &self.inner.launcher else {
            // No window executable was resolved; the core runs headless.
            return;
        };

        let mut state = self.lock();
        if state.connected > 0 {
            return;
        }
        if let Some(child) = state.child.as_mut()
            && !child.has_exited()
        {
            // The window we started is still booting; a second tray click must
            // not start another process.
            return;
        }
        state.child = None;

        match launcher.spawn(page, focus) {
            Ok(child) => {
                state.child = Some(child);
                state.last_error = None;
            }
            Err(error) => {
                let message = format!(
                    "could not start the Host window at {}: {error}",
                    launcher.executable_path().display()
                );
                state.last_error = Some(message.clone());
                drop(state);
                eprintln!("wandpad: {message}");
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().expect("window manager lock")
    }
}

/// A live window subscriber. Dropping it tells the notifier the window is gone.
pub struct WindowLease {
    manager: WindowManager,
}

impl Drop for WindowLease {
    fn drop(&mut self) {
        let mut state = self.manager.lock();
        state.connected = state.connected.saturating_sub(1);
        let last = state.connected == 0;
        drop(state);
        if last {
            // A crashed or closed window must not leave the notifier thinking
            // a visible window is still there.
            self.manager.inner.status.set_window_visible(false);
        }
    }
}

/// The production launcher: a sibling executable, started without a console.
pub struct ProcessLauncher {
    window_exe: PathBuf,
}

impl ProcessLauncher {
    /// Resolve the window beside this process's own executable, or in the
    /// installer's payload folder.
    pub fn for_current_core() -> io::Result<Self> {
        let core = std::env::current_exe()?;
        let window_exe =
            resolve_window_executable(std::env::var_os(TEST_WINDOW_EXE_ENV), core.as_path())?;
        Ok(Self { window_exe })
    }

    /// The resolved executable, for tests and diagnostics.
    pub fn executable(&self) -> &Path {
        &self.window_exe
    }
}

impl WindowLauncher for ProcessLauncher {
    fn executable_path(&self) -> &Path {
        &self.window_exe
    }

    fn spawn(&self, page: Option<WindowPage>, focus: bool) -> io::Result<Box<dyn WindowProcess>> {
        let mut command = Command::new(&self.window_exe);
        command
            .arg("--page")
            .arg(page.unwrap_or(WindowPage::Status).as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if !focus {
            // The window reads this and shows itself without activation, so a
            // takeover request never steals focus from the person's work.
            command.arg("--no-focus");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // The window is a GUI-subsystem app, but a test stub may not be;
            // never flash a console window when the core starts it.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let child = command.spawn()?;
        Ok(Box::new(ProcessWindow { child }))
    }
}

/// Resolve the window executable: the test override, otherwise a sibling of
/// the core executable named [`WINDOW_EXE_NAME`], otherwise (Windows only) the
/// same name in the installer's [`WINDOW_SUBDIR`] payload folder.
///
/// A flat layout is preferred so a developer's publish folder beside the core
/// keeps working; the packaged layout is the Windows installer's. Linux
/// packages install the window beside the core, so there is no payload folder
/// to search there. When neither exists the sibling path is returned, so a
/// failure message names the usual place.
pub fn resolve_window_executable(
    override_path: Option<OsString>,
    core_exe: &Path,
) -> io::Result<PathBuf> {
    if let Some(path) = override_path.filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let directory = core_exe.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the Host executable has no parent directory",
        )
    })?;
    let sibling = directory.join(WINDOW_EXE_NAME);
    if sibling.is_file() {
        return Ok(sibling);
    }
    #[cfg(windows)]
    {
        let packaged = directory.join(WINDOW_SUBDIR).join(WINDOW_EXE_NAME);
        if packaged.is_file() {
            return Ok(packaged);
        }
    }
    Ok(sibling)
}

struct ProcessWindow {
    child: Child,
}

impl WindowProcess for ProcessWindow {
    fn has_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

/// Whether a normal core launch should open the window.
///
/// `--minimized` (the login autostart) and the saved start-minimized setting
/// produce a core plus tray with no window process at all.
pub const fn opens_window_on_launch(hidden: bool) -> bool {
    !hidden
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    struct FakeChild {
        exited: Arc<AtomicBool>,
    }

    impl WindowProcess for FakeChild {
        fn has_exited(&mut self) -> bool {
            self.exited.load(Ordering::SeqCst)
        }
    }

    struct FakeLauncher {
        path: PathBuf,
        pages: Mutex<Vec<Option<WindowPage>>>,
        focuses: Mutex<Vec<bool>>,
        exited: Arc<AtomicBool>,
        launches: AtomicUsize,
        fail: AtomicBool,
    }

    impl FakeLauncher {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                path: PathBuf::from("stub").join(WINDOW_EXE_NAME),
                pages: Mutex::new(Vec::new()),
                focuses: Mutex::new(Vec::new()),
                exited: Arc::new(AtomicBool::new(false)),
                launches: AtomicUsize::new(0),
                fail: AtomicBool::new(false),
            })
        }

        fn pages(&self) -> Vec<Option<WindowPage>> {
            self.pages.lock().expect("fake launcher lock").clone()
        }

        fn focuses(&self) -> Vec<bool> {
            self.focuses.lock().expect("fake launcher lock").clone()
        }

        fn launches(&self) -> usize {
            self.launches.load(Ordering::SeqCst)
        }
    }

    impl WindowLauncher for FakeLauncher {
        fn executable_path(&self) -> &Path {
            &self.path
        }

        fn spawn(
            &self,
            page: Option<WindowPage>,
            focus: bool,
        ) -> io::Result<Box<dyn WindowProcess>> {
            self.launches.fetch_add(1, Ordering::SeqCst);
            if self.fail.load(Ordering::SeqCst) {
                return Err(io::Error::other("the stub failed to start"));
            }
            self.pages.lock().expect("fake launcher lock").push(page);
            self.focuses.lock().expect("fake launcher lock").push(focus);
            Ok(Box::new(FakeChild {
                exited: Arc::clone(&self.exited),
            }))
        }
    }

    fn manager(launcher: Arc<FakeLauncher>) -> (WindowManager, StatusHandle) {
        let status = StatusHandle::new(17321);
        let manager = WindowManager::new(
            status.clone(),
            Control::new(),
            Some(launcher as Arc<dyn WindowLauncher>),
        );
        (manager, status)
    }

    fn next_command(receiver: &mut broadcast::Receiver<ServerMessage>) -> ServerMessage {
        receiver.try_recv().expect("a window command")
    }

    #[test]
    fn a_show_with_no_window_starts_one_exactly_once() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));

        manager.request_show(true);
        manager.request_show(true);

        assert_eq!(launcher.launches(), 1, "one window process, not two");
        assert_eq!(launcher.pages(), vec![None]);
        assert_eq!(launcher.focuses(), vec![true]);
    }

    #[test]
    fn a_no_focus_raise_starts_a_window_without_focus() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));

        manager.request_show(false);

        assert_eq!(launcher.launches(), 1);
        assert_eq!(
            launcher.focuses(),
            vec![false],
            "a takeover raise must not activate the new window"
        );
    }

    #[test]
    fn a_no_focus_raise_of_a_connected_window_does_not_request_focus() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));
        let mut commands = manager.subscribe_commands();
        let lease = manager.connect();

        manager.request_show(false);

        assert_eq!(launcher.launches(), 0);
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: false,
            }
        );
        drop(lease);
    }

    #[test]
    fn a_window_that_has_exited_is_replaced_on_the_next_request() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));

        manager.request_show(true);
        launcher.exited.store(true, Ordering::SeqCst);
        manager.request_show(true);

        assert_eq!(launcher.launches(), 2);
    }

    #[test]
    fn a_connected_window_is_told_to_show_and_focus_instead_of_spawning() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));
        let mut commands = manager.subscribe_commands();
        let lease = manager.connect();

        manager.request_show(true);

        assert_eq!(launcher.launches(), 0, "no second window process");
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: true,
            }
        );
        drop(lease);
    }

    #[test]
    fn a_pair_request_navigates_a_connected_window_and_spawns_on_pair_otherwise() {
        let launcher = FakeLauncher::new();
        let (manager, _status) = manager(Arc::clone(&launcher));

        manager.request_page(WindowPage::Pair);
        assert_eq!(launcher.pages(), vec![Some(WindowPage::Pair)]);

        let mut commands = manager.subscribe_commands();
        let lease = manager.connect();
        manager.request_page(WindowPage::Pair);
        assert_eq!(launcher.launches(), 1, "the connected window is reused");
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: true,
            }
        );
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowNavigate {
                proto: PROTO_VERSION,
                page: WindowPage::Pair,
            }
        );
        drop(lease);
    }

    #[test]
    fn a_failed_spawn_is_reported_and_can_be_retried() {
        let launcher = FakeLauncher::new();
        launcher.fail.store(true, Ordering::SeqCst);
        let (manager, _status) = manager(Arc::clone(&launcher));

        manager.request_show(true);
        let error = manager.last_error().expect("the failure is recorded");
        assert!(error.contains(WINDOW_EXE_NAME), "{error}");
        assert!(error.contains("stub failed"), "{error}");

        launcher.fail.store(false, Ordering::SeqCst);
        manager.request_show(true);
        assert_eq!(launcher.launches(), 2);
        assert!(manager.last_error().is_none(), "a success clears it");
    }

    #[test]
    fn the_last_window_leaving_clears_the_visible_flag() {
        let launcher = FakeLauncher::new();
        let (manager, status) = manager(Arc::clone(&launcher));

        let lease = manager.connect();
        manager.report_visible(true);
        assert!(status.window_visible());

        drop(lease);
        assert!(!status.window_visible());
    }

    #[test]
    fn a_headless_manager_never_spawns_and_still_delivers_commands() {
        let status = StatusHandle::new(17321);
        let manager = WindowManager::headless(status, Control::new());
        let mut commands = manager.subscribe_commands();
        let lease = manager.connect();

        manager.request_show(true);
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: true,
            }
        );

        manager.request_page(WindowPage::Settings);
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowShow {
                proto: PROTO_VERSION,
                focus: true,
            }
        );
        assert_eq!(
            next_command(&mut commands),
            ServerMessage::WindowNavigate {
                proto: PROTO_VERSION,
                page: WindowPage::Settings,
            }
        );
        drop(lease);
    }

    // Windows path semantics: on Unix the backslashes are ordinary filename
    // characters and the sibling parent is empty, so this layout assertion
    // only makes sense on Windows.
    #[cfg(windows)]
    #[test]
    fn the_window_executable_is_the_override_or_a_sibling() {
        let core = Path::new(r"C:\Program Files\Wandpad\wandpad.exe");
        assert_eq!(
            resolve_window_executable(None, core).expect("resolve the sibling"),
            PathBuf::from(r"C:\Program Files\Wandpad\Wandpad.HostWindow.exe")
        );
        assert_eq!(
            resolve_window_executable(Some(OsString::from(r"D:\stub\window.exe")), core)
                .expect("use the override"),
            PathBuf::from(r"D:\stub\window.exe")
        );
        assert_eq!(
            resolve_window_executable(Some(OsString::new()), core).expect("empty override"),
            PathBuf::from(r"C:\Program Files\Wandpad\Wandpad.HostWindow.exe")
        );
    }

    /// A throwaway directory holding either the flat or the packaged layout.
    struct InstallDir(PathBuf);

    impl InstallDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "wandpad-window-resolve-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary install directory");
            Self(path)
        }

        fn core(&self) -> PathBuf {
            let exe = self.0.join("wandpad.exe");
            std::fs::write(&exe, b"core").expect("write the core stub");
            exe
        }

        fn window(&self, directory: &Path) -> PathBuf {
            std::fs::create_dir_all(directory).expect("create the window directory");
            let exe = directory.join(WINDOW_EXE_NAME);
            std::fs::write(&exe, b"window").expect("write the window stub");
            exe
        }
    }

    impl Drop for InstallDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_window_executable_sits_beside_the_core() {
        let install = InstallDir::new("sibling");
        let sibling = install.window(&install.0);

        assert_eq!(
            resolve_window_executable(None, &install.core()).expect("resolve the sibling"),
            sibling
        );
    }

    #[test]
    fn the_window_executable_name_is_the_platform_window() {
        // The Linux packages install the GTK window beside the core, and the
        // window-side launcher looks for `wandpad` beside itself.
        #[cfg(windows)]
        assert_eq!(WINDOW_EXE_NAME, "Wandpad.HostWindow.exe");
        #[cfg(target_os = "linux")]
        assert_eq!(WINDOW_EXE_NAME, "wandpad-window");
    }

    #[test]
    fn the_window_executable_override_wins_over_the_sibling() {
        let install = InstallDir::new("override");
        install.window(&install.0);
        let stub = install.0.join("stub-window");

        assert_eq!(
            resolve_window_executable(Some(OsString::from(&stub)), &install.core())
                .expect("use the override"),
            stub
        );
        assert_eq!(
            resolve_window_executable(Some(OsString::new()), &install.core())
                .expect("an empty override falls back to the sibling"),
            install.0.join(WINDOW_EXE_NAME)
        );
    }

    // The payload folder is the Windows installer's layout. Linux installs the
    // window beside the core, so its resolver never searches a subdirectory.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_install_does_not_search_a_window_subdirectory() {
        let install = InstallDir::new("linux-payload");
        install.window(&install.0.join(WINDOW_SUBDIR));

        assert_eq!(
            resolve_window_executable(None, &install.core()).expect("resolve the sibling"),
            install.0.join(WINDOW_EXE_NAME),
            "a stray window/ payload is not a Linux install"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_installer_payload_is_found_in_its_subdirectory() {
        let install = InstallDir::new("packaged");
        let window = install.window(&install.0.join(WINDOW_SUBDIR));

        assert_eq!(
            resolve_window_executable(None, &install.core()).expect("resolve the payload"),
            window
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_flat_window_beside_the_core_wins_over_the_payload_subdirectory() {
        let install = InstallDir::new("flat");
        let sibling = install.window(&install.0);
        install.window(&install.0.join(WINDOW_SUBDIR));

        assert_eq!(
            resolve_window_executable(None, &install.core()).expect("resolve the sibling"),
            sibling
        );
    }

    // A real spawn of a stub, so the exact command line the window receives is
    // pinned: `--page <page>` always and `--no-focus` only for a raise that
    // must not activate the window.
    #[cfg(unix)]
    #[test]
    fn a_real_spawn_passes_the_page_and_no_focus_arguments() {
        use std::os::unix::fs::PermissionsExt;

        let install = InstallDir::new("argv");
        let log = install.0.join("argv.log");
        let window = install.0.join("window-stub");
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n", log.display());
        std::fs::write(&window, script).expect("write the window stub");
        std::fs::set_permissions(&window, std::fs::Permissions::from_mode(0o755))
            .expect("make the stub executable");

        let launcher = ProcessLauncher { window_exe: window };
        let spawn = |page, focus| {
            let mut child = launcher.spawn(page, focus).expect("start the stub");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !child.has_exited() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the stub exits after writing its arguments"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };

        spawn(Some(WindowPage::Pair), false);
        spawn(None, true);
        spawn(Some(WindowPage::Settings), true);

        let lines = std::fs::read_to_string(&log).expect("read the recorded arguments");
        assert_eq!(
            lines.lines().collect::<Vec<_>>(),
            vec!["--page pair --no-focus", "--page status", "--page settings"],
            "the window gets the page, and only a no-focus raise gets --no-focus"
        );
    }

    #[test]
    fn a_normal_launch_opens_the_window_and_a_minimized_one_does_not() {
        assert!(crate::window::opens_window_on_launch(false));
        assert!(!crate::window::opens_window_on_launch(true));
    }
}
