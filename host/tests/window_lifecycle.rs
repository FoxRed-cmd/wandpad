//! End-to-end lifecycle checks for the core owning the Host window (#28).
//!
//! The local channel and the core handles are real; only process spawning is
//! replaced by a fake launcher. That keeps the test deterministic and means it
//! needs no WinUI runtime, yet it still exercises the exact protocol lines and
//! the `StatusHandle` visible flag the notifier depends on.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wandpad::ipc::{self, Client};
use wandpad::ipc_protocol::{Command, PROTO_VERSION, ServerMessage, WindowPage};
use wandpad::live::HostHandles;
use wandpad::net::DisconnectHandle;
use wandpad::single_instance::Control;
use wandpad::status::StatusHandle;
use wandpad::window::{WindowLauncher, WindowManager, WindowProcess};

static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

fn unique_name() -> String {
    format!(
        "wandpad-window-test-{}-{}",
        std::process::id(),
        NEXT_NAME.fetch_add(1, Ordering::Relaxed)
    )
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "the condition was not met before the deadline"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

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
    launches: AtomicUsize,
    exited: Arc<AtomicBool>,
}

impl FakeLauncher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            path: PathBuf::from("stub").join(wandpad::window::WINDOW_EXE_NAME),
            pages: Mutex::new(Vec::new()),
            focuses: Mutex::new(Vec::new()),
            launches: AtomicUsize::new(0),
            exited: Arc::new(AtomicBool::new(false)),
        })
    }

    fn launches(&self) -> usize {
        self.launches.load(Ordering::SeqCst)
    }

    fn pages(&self) -> Vec<Option<WindowPage>> {
        self.pages.lock().expect("fake launcher lock").clone()
    }

    fn focuses(&self) -> Vec<bool> {
        self.focuses.lock().expect("fake launcher lock").clone()
    }
}

impl WindowLauncher for FakeLauncher {
    fn executable_path(&self) -> &Path {
        &self.path
    }

    fn spawn(&self, page: Option<WindowPage>, focus: bool) -> io::Result<Box<dyn WindowProcess>> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        self.pages.lock().expect("fake launcher lock").push(page);
        self.focuses.lock().expect("fake launcher lock").push(focus);
        Ok(Box::new(FakeChild {
            exited: Arc::clone(&self.exited),
        }))
    }
}

struct Started {
    name: String,
    status: StatusHandle,
    launcher: Arc<FakeLauncher>,
    #[allow(dead_code)]
    server: ipc::Server,
}

fn start() -> Started {
    let name = unique_name();
    let status = StatusHandle::new(17321);
    status.set_listening(17321);
    let control = Control::new();
    let (disconnects, _signals) = DisconnectHandle::new();
    let launcher = FakeLauncher::new();
    let window = WindowManager::new(
        status.clone(),
        Arc::clone(&control),
        Some(launcher.clone() as Arc<dyn WindowLauncher>),
    );
    let handles = HostHandles::new(status.clone(), control, disconnects).with_window(window);
    let server = ipc::Server::start(&name, handles).expect("start the local channel");
    Started {
        name,
        status,
        launcher,
        server,
    }
}

fn next(client: &mut Client) -> ServerMessage {
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set a bounded read");
    client.next_message().expect("a window command")
}

#[test]
fn a_show_with_no_window_starts_one_and_a_second_show_does_not_duplicate_it() {
    let started = start();

    assert_eq!(
        ipc::request(&started.name, Command::Show).expect("ask the Host"),
        "ok"
    );
    assert_eq!(started.launcher.launches(), 1);
    assert_eq!(started.launcher.pages(), vec![None]);
    assert_eq!(started.launcher.focuses(), vec![true]);

    ipc::request(&started.name, Command::Show).expect("ask again");
    assert_eq!(
        started.launcher.launches(),
        1,
        "a window that is still starting is not duplicated"
    );

    started.launcher.exited.store(true, Ordering::SeqCst);
    ipc::request(&started.name, Command::Show).expect("replace the window");
    assert_eq!(started.launcher.launches(), 2);
}

#[test]
fn a_pair_command_opens_a_new_window_on_the_pair_page() {
    let started = start();

    assert_eq!(
        ipc::request(&started.name, Command::Pair).expect("ask the Host"),
        "opening the Pair page"
    );
    assert_eq!(
        started.launcher.pages(),
        vec![Some(WindowPage::Pair)],
        "the page travels to the new window"
    );
}

#[test]
fn a_connected_window_is_focused_and_navigated_over_the_channel() {
    let started = start();
    let mut client = Client::connect_live(&started.name).expect("connect a window");
    client.subscribe().expect("receive the snapshot");
    assert!(started.launcher.launches() == 0);

    ipc::request(&started.name, Command::Show).expect("show the window");
    assert_eq!(
        next(&mut client),
        ServerMessage::WindowShow {
            proto: PROTO_VERSION,
            focus: true,
        }
    );
    assert_eq!(
        started.launcher.launches(),
        0,
        "an existing window is reused, not duplicated"
    );

    ipc::request(&started.name, Command::Pair).expect("open the Pair page");
    assert_eq!(
        next(&mut client),
        ServerMessage::WindowShow {
            proto: PROTO_VERSION,
            focus: true,
        }
    );
    assert_eq!(
        next(&mut client),
        ServerMessage::WindowNavigate {
            proto: PROTO_VERSION,
            page: WindowPage::Pair,
        }
    );
    assert_eq!(started.launcher.pages(), Vec::<Option<WindowPage>>::new());
}

#[test]
fn the_window_visibility_report_is_truthful_and_cleared_on_disconnect() {
    let started = start();
    let mut client = Client::connect_live(&started.name).expect("connect a window");
    client.subscribe().expect("receive the snapshot");
    assert!(!started.status.window_visible());

    client.report_visible(true).expect("report the window");
    wait_until(|| started.status.window_visible());

    client
        .report_visible(false)
        .expect("report the window hidden");
    wait_until(|| !started.status.window_visible());

    client
        .report_visible(true)
        .expect("report the window again");
    wait_until(|| started.status.window_visible());

    // A crashed window closes its pipe; the core must stop believing it is
    // visible or the notifier and the takeover prompt go silent forever.
    drop(client);
    wait_until(|| !started.status.window_visible());
}

#[test]
fn a_visibility_report_before_subscribe_is_still_cleaned_up_on_disconnect() {
    let started = start();
    let mut client = Client::connect(&started.name).expect("handshake");
    client.report_visible(true).expect("report the window");
    wait_until(|| started.status.window_visible());

    drop(client);
    wait_until(|| !started.status.window_visible());
}

#[test]
fn a_one_shot_client_never_receives_window_commands() {
    let started = start();
    let mut client = Client::connect(&started.name).expect("handshake");
    assert_eq!(
        client.command(Command::Show).expect("show"),
        "ok",
        "the CLI gets its reply, never a window command"
    );
    // A one-shot connection is not a window, so the manager started one.
    assert_eq!(started.launcher.launches(), 1);
}

#[test]
fn the_window_executable_override_names_the_stub() {
    let core = PathBuf::from("install").join("wandpad");
    let stub = PathBuf::from("stub").join("custom-window");
    let resolved =
        wandpad::window::resolve_window_executable(Some(stub.clone().into_os_string()), &core)
            .expect("the override resolves");
    assert_eq!(resolved, stub);
}
