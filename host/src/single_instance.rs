//! Single instance and the tiny command channel shared with `wandpad status`.
//!
//! Exclusivity is owned by an OS-level lock file held for the process
//! lifetime. A second `wandpad` cannot take the lock, so it connects to the
//! running Host's local socket and asks it to show the window instead. That
//! works on Linux and Windows; a named pipe alone is not exclusive because it
//! can be created with an unlimited number of instances.
//!
//! The local socket name is scoped to the OS user, so two users on one machine
//! have separate channels and cannot send each other `show`/`status`.
//!
//! `wandpad status` uses the same channel, so it works without any HTTP or web
//! surface. Requests are served on short-lived worker threads with read/write
//! timeouts, so a client that connects and sends nothing cannot block the
//! accept loop or shutdown.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fs4::{FileExt, TryLockError};
use interprocess::local_socket::{
    GenericNamespaced, ListenerNonblockingMode, ListenerOptions, Stream, prelude::*,
};

use crate::config::config_dir;
use crate::status::StatusHandle;

/// Prefix of the local socket name; the OS user identity is appended.
const SOCKET_PREFIX: &str = "wandpad-host-v1";
/// Test-only override of the local socket name.
///
/// Integration tests use it to run a fake Host beside a real one. It is not a
/// supported production setting: the lock file, not the socket name, is the
/// single-instance authority.
pub const TEST_SOCKET_NAME_ENV: &str = "WANDPAD_INSTANCE_NAME";
/// How long a peer may take to send a request or read the reply.
const IPC_TIMEOUT: Duration = Duration::from_millis(250);

/// Requests understood by the running Host.
pub const REQUEST_SHOW: &str = "show";
/// Asks for the one-line Host state.
pub const REQUEST_STATUS: &str = "status";
/// Ends the active Session immediately.
pub const REQUEST_DISCONNECT: &str = "disconnect";
/// Opens the Pair page and shows the window.
pub const REQUEST_PAIR: &str = "pair";

/// The per-user local socket name shared by every launch of the Host.
///
/// `TEST_SOCKET_NAME_ENV` overrides it, which lets the CLI integration test
/// run beside a real Host without sharing its channel.
pub fn socket_name() -> String {
    if let Some(name) = std::env::var_os(TEST_SOCKET_NAME_ENV).filter(|name| !name.is_empty()) {
        return name.to_string_lossy().into_owned();
    }
    format!("{SOCKET_PREFIX}-{}", user_identity())
}

#[cfg(unix)]
fn user_identity() -> String {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }.to_string()
}

#[cfg(windows)]
fn user_identity() -> String {
    let name = std::env::var("USERNAME").unwrap_or_else(|_| "unknown".to_owned());
    let user: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if user.is_empty() {
        "unknown".to_owned()
    } else {
        user
    }
}

#[cfg(not(any(unix, windows)))]
fn user_identity() -> String {
    "unknown".to_owned()
}

/// State shared by the IPC thread and the window.
///
/// The IPC thread sets a show request; the window drains it on the next pass
/// (including a logic pass while hidden) and asks the viewport to become
/// visible and focused.
#[derive(Default)]
pub struct Control {
    show_requested: AtomicBool,
    pair_requested: AtomicBool,
    quit_requested: AtomicBool,
    waker: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Control {
    /// A fresh control channel.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Ask the window to show itself and wake it if it is hidden.
    pub fn request_show(&self) {
        self.show_requested.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// Take one pending show request, if any.
    pub fn take_show_request(&self) -> bool {
        self.show_requested.swap(false, Ordering::SeqCst)
    }

    /// Ask the window to open the Pair page and wake it if hidden.
    pub fn request_pair(&self) {
        self.pair_requested.store(true, Ordering::SeqCst);
        self.show_requested.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// Take one pending Pair-page request, if any.
    pub fn take_pair_request(&self) -> bool {
        self.pair_requested.swap(false, Ordering::SeqCst)
    }

    /// Ask the process to quit fully (tray Quit, or a future CLI).
    pub fn request_quit(&self) {
        self.quit_requested.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// Take one pending quit request, if any.
    pub fn take_quit_request(&self) -> bool {
        self.quit_requested.swap(false, Ordering::SeqCst)
    }

    /// Let the window register how to schedule a repaint.
    pub fn attach_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        *self.waker.lock().expect("control waker lock") = Some(Box::new(waker));
        self.wake();
    }

    fn wake(&self) {
        if let Some(waker) = self.waker.lock().expect("control waker lock").as_ref() {
            waker();
        }
    }
}

/// The process-lifetime exclusive lock that guarantees one Host per user.
pub struct InstanceLock {
    _file: File,
}

/// The lock file used by this user.
pub fn lock_path() -> io::Result<PathBuf> {
    config_dir()
        .map(|directory| directory.join("wandpad.lock"))
        .map_err(io::Error::other)
}

/// Try to become the one Host for this user.
///
/// `Ok(None)` means another Host already holds the lock. The lock is released
/// when the returned value is dropped (or the process exits).
pub fn acquire_instance_lock() -> io::Result<Option<InstanceLock>> {
    acquire_lock_at(&lock_path()?)
}

fn acquire_lock_at(path: &Path) -> io::Result<Option<InstanceLock>> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }

    match FileExt::try_lock(&file) {
        Ok(()) => Ok(Some(InstanceLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// The listening side of the single-instance channel.
pub struct IpcServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Start the channel with a handle to the live Sessions, so
    /// `wandpad disconnect` ends them through the same path as the footer.
    pub fn start_with_disconnect(
        name: &str,
        status: StatusHandle,
        control: Arc<Control>,
        disconnects: crate::net::DisconnectHandle,
    ) -> io::Result<Self> {
        let socket_name = name.to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new()
            .name(socket_name)
            .nonblocking(ListenerNonblockingMode::Accept)
            .create_sync()?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("wandpad-ipc".to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok(stream) => {
                            // A client is served on its own short-lived thread,
                            // so a silent one cannot stall other requests.
                            let status = status.clone();
                            let control = Arc::clone(&control);
                            let disconnects = disconnects.clone();
                            let _ = thread::Builder::new()
                                .name("wandpad-ipc-client".to_owned())
                                .spawn(move || {
                                    serve_connection(stream, &status, &control, &disconnects);
                                });
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?;

        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // The accept loop is nonblocking and only ever sleeps for 20 ms,
            // so this join is bounded. Clients run on detached workers.
            let _ = thread.join();
        }
    }
}

fn serve_connection(
    mut stream: Stream,
    status: &StatusHandle,
    control: &Control,
    disconnects: &crate::net::DisconnectHandle,
) {
    let _ = stream.set_recv_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_send_timeout(Some(IPC_TIMEOUT));

    let mut line = String::new();
    {
        let mut reader = BufReader::new(&mut stream);
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }

    let response = match line.trim() {
        REQUEST_SHOW => {
            control.request_show();
            "ok".to_owned()
        }
        REQUEST_STATUS => status.summary(),
        REQUEST_PAIR => {
            control.request_pair();
            "opening the Pair page".to_owned()
        }
        REQUEST_DISCONNECT => {
            // An idle Host must not claim a Session was ended.
            if status.is_active() {
                disconnects.disconnect_all();
                "disconnected".to_owned()
            } else {
                "no active Session".to_owned()
            }
        }
        other => format!("unknown request: {other}"),
    };

    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(b"\n");
    let _ = stream.flush();
}

/// Send one request to a running Host.
///
/// An error means no Host is listening on the name (or the channel failed).
pub fn request(name: &str, message: &str) -> io::Result<String> {
    let socket_name = name.to_ns_name::<GenericNamespaced>()?;
    let mut stream = Stream::connect(socket_name)?;
    stream.set_send_timeout(Some(IPC_TIMEOUT))?;
    stream.set_recv_timeout(Some(IPC_TIMEOUT))?;
    stream.write_all(message.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;

    let mut response = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut response)?;
    Ok(response.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;

    static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

    fn unique_name() -> String {
        format!(
            "wandpad-test-{}-{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn unique_lock_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "wandpad-lock-test-{}-{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn start(name: &str) -> (IpcServer, StatusHandle, Arc<Control>, Arc<AtomicUsize>) {
        let (server, status, control, wakes, _disconnects, _signals) = start_full(name);
        (server, status, control, wakes)
    }

    type Started = (
        IpcServer,
        StatusHandle,
        Arc<Control>,
        Arc<AtomicUsize>,
        crate::net::DisconnectHandle,
        tokio::sync::broadcast::Receiver<()>,
    );

    fn start_full(name: &str) -> Started {
        let status = StatusHandle::new(17321);
        status.set_listening(17321);
        let control = Control::new();
        let wakes = Arc::new(AtomicUsize::new(0));
        let wake_counter = Arc::clone(&wakes);
        control.attach_waker(move || {
            wake_counter.fetch_add(1, Ordering::SeqCst);
        });
        let (disconnect, signals) = crate::net::DisconnectHandle::new();
        let disconnects = disconnect;
        let server = IpcServer::start_with_disconnect(
            name,
            status.clone(),
            Arc::clone(&control),
            disconnects.clone(),
        )
        .expect("start the single-instance server");
        (server, status, control, wakes, disconnects, signals)
    }

    #[test]
    fn a_pair_request_opens_the_pair_page_and_wakes_the_window() {
        let name = unique_name();
        let (server, _status, control, wakes, _disconnects, _signals) = start_full(&name);
        let before = wakes.load(Ordering::SeqCst);

        let response = request(&name, REQUEST_PAIR).expect("ask the running Host");

        assert_eq!(response, "opening the Pair page");
        assert!(control.take_pair_request(), "the Pair page is requested");
        assert!(
            control.take_show_request(),
            "pairing also brings the window back"
        );
        assert_eq!(wakes.load(Ordering::SeqCst), before + 1);
        drop(server);
    }

    #[test]
    fn a_disconnect_request_ends_the_live_session() {
        let name = unique_name();
        let (server, status, _control, _wakes, _disconnects, mut signals) = start_full(&name);
        status.session_started();

        let response = request(&name, REQUEST_DISCONNECT).expect("ask the running Host");

        assert_eq!(response, "disconnected");
        assert!(
            signals.try_recv().is_ok(),
            "the running Sessions receive the disconnect signal"
        );
        drop(server);
    }

    #[test]
    fn an_idle_disconnect_does_not_claim_a_session_was_ended() {
        let name = unique_name();
        let (server, _status, _control, _wakes, _disconnects, mut signals) = start_full(&name);

        let response = request(&name, REQUEST_DISCONNECT).expect("ask the running Host");

        assert_eq!(response, "no active Session");
        assert!(
            signals.try_recv().is_err(),
            "no Session exists to disconnect"
        );
        drop(server);
    }

    #[test]
    fn status_returns_the_shared_state_without_a_web_server() {
        let name = unique_name();
        let (server, status, _control, _wakes) = start(&name);
        status.session_started();

        let response = request(&name, REQUEST_STATUS).expect("ask the running Host");

        assert_eq!(
            response,
            "running on port 17321; 1 active Session; full text unavailable"
        );
        drop(server);
    }

    #[test]
    fn a_show_request_is_consumed_once_and_wakes_the_window() {
        let name = unique_name();
        let (server, _status, control, wakes) = start(&name);
        let before = wakes.load(Ordering::SeqCst);

        let response = request(&name, REQUEST_SHOW).expect("ask the running Host");
        assert_eq!(response, "ok");
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            before + 1,
            "the window is woken"
        );
        assert!(
            control.take_show_request(),
            "the window consumes the show request"
        );
        assert!(
            !control.take_show_request(),
            "a show request is consumed exactly once"
        );

        drop(server);
    }

    #[test]
    fn a_show_request_before_a_waker_is_attached_is_not_lost() {
        let control = Control::new();
        control.request_show();

        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        control.attach_waker(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });

        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert!(control.take_show_request());
    }

    #[cfg(unix)]
    #[test]
    fn a_second_listener_for_the_same_name_is_rejected() {
        let name = unique_name();
        let (server, _status, _control, _wakes) = start(&name);

        // Unix abstract sockets are exclusive. On Windows the named pipe is
        // not, which is why the lock file is the real single-instance claim.
        let (second_disconnects, _second_signals) = crate::net::DisconnectHandle::new();
        let second = IpcServer::start_with_disconnect(
            &name,
            StatusHandle::new(17321),
            Control::new(),
            second_disconnects,
        );

        assert!(second.is_err(), "only one IPC listener may own the name");
        drop(server);
    }

    #[test]
    fn only_one_instance_lock_per_user_path() {
        let path = unique_lock_path();
        let first = acquire_lock_at(&path)
            .expect("acquire the lock")
            .expect("the first claim succeeds");
        assert!(
            acquire_lock_at(&path).expect("try the lock").is_none(),
            "a second Host must not take the lock"
        );

        drop(first);

        assert!(
            acquire_lock_at(&path)
                .expect("try the lock again")
                .is_some(),
            "the lock is released with its holder"
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn the_socket_name_is_scoped_to_the_os_user() {
        let name = socket_name();

        assert!(name.starts_with(SOCKET_PREFIX));
        assert!(
            name.len() > SOCKET_PREFIX.len() + 1,
            "the user identity is part of the name: {name}"
        );
        #[cfg(unix)]
        assert!(
            name.ends_with(&user_identity()),
            "Unix names end with the uid: {name}"
        );
    }

    #[test]
    fn a_request_without_a_running_host_fails() {
        let name = unique_name();

        assert!(request(&name, REQUEST_STATUS).is_err());
    }

    #[test]
    fn an_unknown_request_gets_a_readable_answer() {
        let name = unique_name();
        let (server, _status, control, wakes) = start(&name);
        let before = wakes.load(Ordering::SeqCst);

        let response = request(&name, "nonsense").expect("ask the running Host");

        assert_eq!(response, "unknown request: nonsense");
        assert_eq!(wakes.load(Ordering::SeqCst), before);
        assert!(!control.take_show_request());
        drop(server);
    }

    #[test]
    fn a_silent_client_does_not_block_status_or_shutdown() {
        let name = unique_name();
        let (server, _status, _control, _wakes) = start(&name);

        let socket_name = name
            .as_str()
            .to_ns_name::<GenericNamespaced>()
            .expect("the test name is valid");
        let _silent = Stream::connect(socket_name).expect("connect but send nothing");

        let asked = Instant::now();
        let response = request(&name, REQUEST_STATUS).expect("status still works");
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "a silent client delayed status for {:?}",
            asked.elapsed()
        );
        assert!(response.starts_with("running on port 17321"));

        let dropped = Instant::now();
        drop(server);
        assert!(
            dropped.elapsed() < Duration::from_secs(1),
            "a silent client delayed shutdown for {:?}",
            dropped.elapsed()
        );
    }

    #[test]
    fn requests_are_serialized_across_threads() {
        let name = unique_name();
        let (server, status, _control, _wakes) = start(&name);
        status.session_started();
        let expected = status.summary();
        let seen = Arc::new(Mutex::new(Vec::new()));

        let threads: Vec<_> = (0..4)
            .map(|_| {
                let name = name.clone();
                let seen = Arc::clone(&seen);
                thread::spawn(move || {
                    let response = request(&name, REQUEST_STATUS).expect("status works");
                    seen.lock().expect("seen lock").push(response);
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("status thread finishes");
        }

        let seen = seen.lock().expect("seen lock");
        assert_eq!(seen.len(), 4);
        assert!(seen.iter().all(|response| *response == expected));
        drop(server);
    }
}
