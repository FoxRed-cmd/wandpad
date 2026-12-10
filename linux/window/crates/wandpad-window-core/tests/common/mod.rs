#![allow(dead_code)]

//! Test doubles shared by the GTK-free integration tests.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use wandpad_window_core::bridge::{
    Bridge, BridgeConfig, BridgeEvent, SpawnedBridge, WindowCommandSink,
};
use wandpad_window_core::protocol::{
    ClientMessage, ServerMessage, WindowPage, parse_server_message,
};
use wandpad_window_core::startup::{CoreLauncher, CoreProcess, StartupClock};
use wandpad_window_core::state::{HostConnectionStatus, HostState};
use wandpad_window_core::transport::{ReadOutcome, Transport, TransportError};

pub fn protocol_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../protocol/ipc")
}

pub fn fixture_path(name: &str) -> PathBuf {
    protocol_dir().join("fixtures").join(name)
}

pub fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|error| panic!("read fixture {name}: {error}"))
}

pub fn fixture_message(name: &str) -> ServerMessage {
    parse_server_message(fixture_text(name).trim_end()).unwrap_or_else(|error| {
        panic!("parse fixture {name}: {error}");
    })
}

pub fn fixture_with_revision(name: &str, revision: u64) -> ServerMessage {
    let mut value: serde_json::Value = serde_json::from_str(&fixture_text(name)).unwrap();
    value["revision"] = serde_json::Value::from(revision);
    serde_json::from_value(value).unwrap()
}

pub fn server_line(message: &ServerMessage) -> String {
    serde_json::to_string(message).expect("serialise a test server message")
}

pub fn fixture(name: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(&fixture_text(name))
        .unwrap_or_else(|error| panic!("fixture {name} is valid JSON: {error}"));
    serde_json::to_string(&value).expect("a fixture is one JSON line")
}

pub fn kind_of(line: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("a written line is JSON ({error}): {line}"));
    value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("a written line has a kind: {line}"))
        .to_owned()
}

pub fn parse_client(line: &str) -> ClientMessage {
    serde_json::from_str(line).unwrap_or_else(|error| panic!("parse client line: {error}"))
}

/// A fake line transport with a test-controlled peer.
pub fn scripted() -> (ScriptedTransport, ScriptedPeer) {
    let channel = Arc::new(ScriptedChannel::default());
    (
        ScriptedTransport {
            channel: Arc::clone(&channel),
            connect_error: None,
        },
        ScriptedPeer { channel },
    )
}

/// A fake transport whose connect fails, as a missing Host socket does.
pub fn unavailable() -> ScriptedTransport {
    ScriptedTransport {
        channel: Arc::new(ScriptedChannel::default()),
        connect_error: Some(io::ErrorKind::NotFound),
    }
}

#[derive(Default)]
struct ScriptedChannel {
    incoming: Mutex<VecDeque<String>>,
    written: Mutex<Vec<String>>,
    closed: AtomicBool,
    condvar: Condvar,
}

pub struct ScriptedTransport {
    channel: Arc<ScriptedChannel>,
    connect_error: Option<io::ErrorKind>,
}

pub struct ScriptedPeer {
    channel: Arc<ScriptedChannel>,
}

impl ScriptedPeer {
    pub fn push(&self, line: impl Into<String>) {
        let line = line.into();
        let line = line.trim_end_matches(['\n', '\r']).to_owned();
        self.channel
            .incoming
            .lock()
            .expect("incoming lock")
            .push_back(line);
        self.channel.condvar.notify_all();
    }

    pub fn push_fixture(&self, name: &str) {
        self.push(fixture(name));
    }

    pub fn close(&self) {
        self.channel.closed.store(true, Ordering::SeqCst);
        self.channel.condvar.notify_all();
    }

    pub fn written(&self) -> Vec<String> {
        self.channel.written.lock().expect("written lock").clone()
    }

    pub fn kinds(&self) -> Vec<String> {
        self.written().iter().map(|line| kind_of(line)).collect()
    }

    pub fn wait_for_kind(&self, kind: &str, timeout: Duration) -> Option<String> {
        wait_until(timeout, || {
            self.written()
                .into_iter()
                .find(|line| kind_of(line) == kind)
        })
    }

    pub fn wait_for_count(&self, count: usize, timeout: Duration) {
        wait_until(timeout, || (self.written().len() >= count).then_some(()))
            .unwrap_or_else(|| panic!("expected at least {count} lines, saw {:?}", self.kinds()));
    }
}

impl Transport for ScriptedTransport {
    fn connect(&mut self) -> Result<(), TransportError> {
        match self.connect_error {
            Some(kind) => Err(TransportError::Connect(io::Error::new(
                kind,
                "there is no Host channel by that name",
            ))),
            None => Ok(()),
        }
    }

    fn read_line(&mut self) -> Result<ReadOutcome, TransportError> {
        let mut incoming = self.channel.incoming.lock().expect("incoming lock");
        let deadline = Instant::now() + Duration::from_millis(10);
        loop {
            if let Some(line) = incoming.pop_front() {
                return Ok(ReadOutcome::Line(line));
            }
            if self.channel.closed.load(Ordering::SeqCst) {
                return Ok(ReadOutcome::Closed);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(ReadOutcome::Timeout);
            }
            let (next, _) = self
                .channel
                .condvar
                .wait_timeout(incoming, deadline - now)
                .expect("wait for a scripted line");
            incoming = next;
        }
    }

    fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        self.channel
            .written
            .lock()
            .expect("written lock")
            .push(line.trim_end_matches(['\n', '\r']).to_owned());
        self.channel.condvar.notify_all();
        Ok(())
    }

    fn close(&mut self) {
        self.channel.closed.store(true, Ordering::SeqCst);
        self.channel.condvar.notify_all();
    }
}

/// A window command sink that records what the bridge forwarded.
#[derive(Default)]
pub struct RecordingWindow {
    pub shows: Vec<bool>,
    pub pages: Vec<WindowPage>,
}

impl WindowCommandSink for RecordingWindow {
    fn show(&mut self, focus: bool) {
        self.shows.push(focus);
    }

    fn navigate(&mut self, page: WindowPage) {
        self.pages.push(page);
    }
}

pub type SharedWindow = Arc<Mutex<RecordingWindow>>;

pub fn shared_window() -> SharedWindow {
    Arc::new(Mutex::new(RecordingWindow::default()))
}

struct SharedWindowSink(SharedWindow);

impl WindowCommandSink for SharedWindowSink {
    fn show(&mut self, focus: bool) {
        self.0.lock().expect("window lock").show(focus);
    }

    fn navigate(&mut self, page: WindowPage) {
        self.0.lock().expect("window lock").navigate(page);
    }
}

/// Spawn a bridge with an explicit peer and optional window sink.
pub fn spawn_with(
    transport: ScriptedTransport,
    peer: ScriptedPeer,
    window: Option<SharedWindow>,
) -> (SpawnedBridge, ScriptedPeer) {
    let window =
        window.map(|window| Box::new(SharedWindowSink(window)) as Box<dyn WindowCommandSink>);
    let spawned = Bridge::spawn(Box::new(transport), window, BridgeConfig::default());
    (spawned, peer)
}

/// The next bridge event, or a panic naming what did arrive.
pub fn next_event(
    events: &std::sync::mpsc::Receiver<BridgeEvent>,
    timeout: Duration,
) -> BridgeEvent {
    events
        .recv_timeout(timeout)
        .unwrap_or_else(|error| panic!("expected a bridge event: {error}"))
}

/// Collect events until `done` returns true, or panic on timeout.
pub fn wait_events(
    events: &std::sync::mpsc::Receiver<BridgeEvent>,
    timeout: Duration,
    mut done: impl FnMut(&[BridgeEvent]) -> bool,
) -> Vec<BridgeEvent> {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            panic!("timed out waiting for bridge events; saw {seen:?}");
        }
        match events.recv_timeout(left) {
            Ok(event) => {
                seen.push(event);
                if done(&seen) {
                    return seen;
                }
            }
            Err(error) => panic!("timed out waiting for bridge events: {error}; saw {seen:?}"),
        }
    }
}

pub fn wait_until<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[derive(Default)]
pub struct RecordingSink {
    pub states: Vec<HostState>,
    pub connections: Vec<HostConnectionStatus>,
    pub status: HostConnectionStatus,
}

#[derive(Clone, Default)]
pub struct SharedSink(pub Arc<Mutex<RecordingSink>>);

impl SharedSink {
    pub fn connection_states(&self) -> Vec<HostConnectionStatus> {
        self.0.lock().expect("sink lock").connections.clone()
    }

    pub fn states(&self) -> Vec<HostState> {
        self.0.lock().expect("sink lock").states.clone()
    }

    pub fn status(&self) -> HostConnectionStatus {
        self.0.lock().expect("sink lock").status.clone()
    }
}

struct SharedSinkAdapter(SharedSink);

impl wandpad_window_core::startup::HostStateSink for SharedSinkAdapter {
    fn apply_state(&mut self, state: HostState) {
        self.0.0.lock().expect("sink lock").states.push(state);
    }

    fn apply_connection(&mut self, status: HostConnectionStatus) {
        let mut sink = self.0.0.lock().expect("sink lock");
        sink.status = status.clone();
        sink.connections.push(status);
    }
}

pub fn recording_sink() -> (
    SharedSink,
    Box<dyn wandpad_window_core::startup::HostStateSink>,
) {
    let shared = SharedSink::default();
    let adapter = SharedSinkAdapter(shared.clone());
    (shared, Box::new(adapter))
}

/// A launcher whose behaviour the test sets.
pub struct FakeLauncher {
    pub path: PathBuf,
    pub failure: Option<(io::ErrorKind, String)>,
    pub exited: Arc<AtomicBool>,
    pub launches: Arc<AtomicUsize>,
}

impl FakeLauncher {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            failure: None,
            exited: Arc::new(AtomicBool::new(false)),
            launches: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn launch_count(&self) -> usize {
        self.launches.load(Ordering::SeqCst)
    }
}

impl CoreLauncher for FakeLauncher {
    fn executable_path(&self) -> &Path {
        &self.path
    }

    fn launch(&self) -> io::Result<Box<dyn CoreProcess>> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        if let Some((kind, message)) = &self.failure {
            return Err(io::Error::new(*kind, message.clone()));
        }
        Ok(Box::new(FakeProcess {
            exited: Arc::clone(&self.exited),
        }))
    }
}

struct FakeProcess {
    exited: Arc<AtomicBool>,
}

impl CoreProcess for FakeProcess {
    fn has_exited(&mut self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }
}

/// A deterministic clock that advances only when the startup machine waits.
pub struct FakeClock {
    now: Duration,
    delays: Arc<Mutex<Vec<Duration>>>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl FakeClock {
    pub fn new() -> Self {
        Self {
            now: Duration::ZERO,
            delays: Arc::new(Mutex::new(Vec::new())),
            cancel: None,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.now
    }

    /// A handle to the delays recorded so far, usable after the clock moves.
    pub fn delays(&self) -> Arc<Mutex<Vec<Duration>>> {
        Arc::clone(&self.delays)
    }
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupClock for FakeClock {
    fn now(&self) -> Duration {
        self.now
    }

    fn delay(&mut self, delay: Duration) {
        self.delays.lock().expect("delays lock").push(delay);
        self.now += delay;
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}
