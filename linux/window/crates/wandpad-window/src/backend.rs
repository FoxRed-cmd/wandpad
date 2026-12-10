//! The background owner of the Host connection.
//!
//! `HostStartup::start` blocks on the local channel and calls its sink from the
//! thread that runs it, so it lives here on a worker thread. The GTK main loop
//! only sees [`UiEvent`]s through an `mpsc` receiver, which it drains on a
//! short timer. Commands travel the other way through [`StartupCommands`]; no
//! UI callback ever waits on the socket.
//!
//! The supervisor keeps the `HostStartup` alive between attempts: when an
//! attempt ends or fails it waits for the Status page's "Start Host" action and
//! runs a fresh attempt with the same sink.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use wandpad_window_core::bridge::{Bridge, BridgeConfig, SpawnedBridge, WindowCommandSink};
use wandpad_window_core::protocol::WindowPage;
use wandpad_window_core::startup::{
    HostStartup, HostStateSink, ProcessLauncher, RetryPolicy, StartupClock, StartupCommands,
    SystemStartupClock,
};
use wandpad_window_core::state::{HostConnectionStatus, HostState};
use wandpad_window_core::transport::{SocketTransport, Transport};

/// Something the background Host connection reports to the main loop.
#[derive(Debug)]
pub enum UiEvent {
    /// The connection changed; a terminal state shows the unavailable card.
    Connection(HostConnectionStatus),
    /// The projection changed; this is a complete, consistent copy.
    State(Box<HostState>),
    /// The core asked this process to show or wake its window.
    WindowShow { focus: bool },
    /// The core asked for one page.
    WindowNavigate(WindowPage),
}

/// The handle the GTK shell keeps for one background Host connection.
pub struct Backend {
    /// The main-loop side of the event stream.
    pub events: Receiver<UiEvent>,
    /// Commands bound to whichever connection is current.
    pub commands: StartupCommands,
    /// The supervisor's cancellation flag; set when the window closes.
    pub cancel: Arc<AtomicBool>,
    /// Asking for a fresh attempt after the previous one ended.
    pub start: Sender<()>,
}

/// Start the Host supervisor on its own thread.
pub fn spawn() -> Backend {
    let (event_sender, event_receiver) = mpsc::channel();
    let (start_sender, start_receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));

    let factory_sender = event_sender.clone();
    let factory = Box::new(move || -> SpawnedBridge {
        let transport: Box<dyn Transport> = Box::new(SocketTransport::for_current_user());
        Bridge::spawn(
            transport,
            Some(Box::new(EventWindow {
                sender: factory_sender.clone(),
            })),
            BridgeConfig::default(),
        )
    });

    let startup = HostStartup::new(
        Box::new(EventSink {
            sender: event_sender,
        }),
        factory,
        Box::new(ProcessLauncher::for_window()),
        Box::new(SystemStartupClock::new()) as Box<dyn StartupClock>,
        RetryPolicy::default(),
    );
    let commands = startup.commands();
    let cancel = Arc::clone(&cancelled);

    thread::Builder::new()
        .name("wandpad-window-host".to_owned())
        .spawn(move || supervise(startup, start_receiver, cancelled))
        .expect("spawn the Host supervisor thread");

    Backend {
        events: event_receiver,
        commands,
        cancel,
        start: start_sender,
    }
}

fn supervise(mut startup: HostStartup, start: Receiver<()>, cancelled: Arc<AtomicBool>) {
    loop {
        startup.start(&cancelled);
        if cancelled.load(Ordering::SeqCst) {
            return;
        }

        // The attempt ended (stopped, refused or failed to start). Keep the
        // projection visible and wait for Start Host; do not spin.
        loop {
            match start.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => break,
                Err(RecvTimeoutError::Timeout) => {
                    if cancelled.load(Ordering::SeqCst) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
    }
}

struct EventSink {
    sender: Sender<UiEvent>,
}

impl HostStateSink for EventSink {
    fn apply_state(&mut self, state: HostState) {
        let _ = self.sender.send(UiEvent::State(Box::new(state)));
    }

    fn apply_connection(&mut self, status: HostConnectionStatus) {
        let _ = self.sender.send(UiEvent::Connection(status));
    }
}

/// Forwards the core's window commands to the main loop.
struct EventWindow {
    sender: Sender<UiEvent>,
}

impl WindowCommandSink for EventWindow {
    fn show(&mut self, focus: bool) {
        let _ = self.sender.send(UiEvent::WindowShow { focus });
    }

    fn navigate(&mut self, page: WindowPage) {
        let _ = self.sender.send(UiEvent::WindowNavigate(page));
    }
}
