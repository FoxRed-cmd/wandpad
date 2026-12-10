//! The bridge between the Host core's line protocol and the window.
//!
//! The bridge owns one connection: the version handshake, the live
//! subscription, revision filtering, typed command results and the core's
//! window commands. It is the only component that knows the wire format; the
//! GTK binary and the future view models consume [`HostState`] and
//! [`HostConnectionStatus`].
//!
//! ## Threading
//!
//! [`Bridge::spawn`] runs the connection on a background thread and returns a
//! cloneable [`BridgeHandle`] plus an [`std::sync::mpsc`] receiver of
//! [`BridgeEvent`]s. A GTK main loop drains the receiver with `try_recv` on an
//! idle/timer callback, so no UI code ever blocks on the socket. Commands are
//! sent from any thread; each returns a [`CommandTicket`] that can be polled or
//! waited on. Only one command is outstanding at a time, because the protocol
//! answers every command with exactly one `reply` or `error` line.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::protocol::{
    ClientMessage, ConfigField, ErrorCode, ServerMessage, WindowPage, parse_server_message,
};
use crate::state::{HostConnectionStatus, HostState};
use crate::transport::{ReadOutcome, Transport};

/// How long a command waits for its `reply` or `error`.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

/// What ended one bridge run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRunResult {
    /// The channel was missing or could not be reached.
    NotAvailable,
    /// The connection opened and then the Host went away.
    Ended,
    /// The Host refused the handshake or a message.
    Refused,
    /// The caller shut the bridge down.
    Cancelled,
}

/// The typed outcome of one command sent to the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandResult {
    /// The core accepted the command.
    Ok,
    /// The core refused it with a displayable code and its English sentence.
    Refused { code: String, message: String },
    /// The channel ended before a reply arrived.
    Stopped,
    /// There is no live connection to send the command on.
    NotAvailable,
    /// The core did not answer before the timeout.
    Timeout,
}

impl CommandResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }

    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Refused { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// The window commands the core addresses to this process.
///
/// The callbacks run on the bridge's background thread. A GTK implementation
/// must not touch GTK from here; queue the action for the main loop instead, or
/// pass `None` and consume [`BridgeEvent::WindowShow`] from the event receiver.
pub trait WindowCommandSink: Send {
    /// Show the window; `focus == false` asks for a raise without activation.
    fn show(&mut self, focus: bool);

    /// Bring one page to the front.
    fn navigate(&mut self, page: WindowPage);
}

/// Something the bridge reports to the window.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeEvent {
    /// The connection state changed.
    Connection(HostConnectionStatus),
    /// The projection changed; this is a complete, consistent copy.
    State(Box<HostState>),
    /// The core asked to show the window.
    WindowShow { focus: bool },
    /// The core asked to bring a page to the front.
    WindowNavigate { page: WindowPage },
    /// The run ended; the same value is returned by the join handle.
    Finished(HostRunResult),
}

/// The bridge's tunables.
#[derive(Debug, Clone, Copy)]
pub struct BridgeConfig {
    pub command_timeout: Duration,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            command_timeout: COMMAND_TIMEOUT,
        }
    }
}

/// A pending command's result.
pub struct CommandTicket {
    receiver: Receiver<CommandResult>,
}

impl CommandTicket {
    /// Wait for the result, returning [`CommandResult::Timeout`] after `timeout`.
    pub fn wait(&self, timeout: Duration) -> CommandResult {
        match self.receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => CommandResult::Timeout,
            Err(RecvTimeoutError::Disconnected) => CommandResult::Stopped,
        }
    }

    /// Take the result if it is already available.
    pub fn try_result(&self) -> Option<CommandResult> {
        self.receiver.try_recv().ok()
    }

    /// Wait with the bridge's default command timeout.
    pub fn wait_default(&self) -> CommandResult {
        self.wait(COMMAND_TIMEOUT)
    }
}

/// The sending half of a running bridge. Cloning is cheap and safe.
#[derive(Clone)]
pub struct BridgeHandle {
    actions: Sender<BridgeAction>,
    command_timeout: Duration,
}

impl BridgeHandle {
    fn request(&self, message: &ClientMessage, timeout: Duration) -> CommandTicket {
        let (sender, receiver) = mpsc::channel();
        let line = match message.to_line() {
            Ok(line) => line,
            Err(error) => {
                let _ = sender.send(CommandResult::Refused {
                    code: error.code.as_str().to_owned(),
                    message: error.message,
                });
                return CommandTicket { receiver };
            }
        };
        let action = BridgeAction::Command {
            line,
            ticket: sender,
            timeout,
        };
        if let Err(error) = self.actions.send(action) {
            let BridgeAction::Command { ticket, .. } = error.0 else {
                unreachable!("only commands are returned by a failed command send")
            };
            let _ = ticket.send(CommandResult::Stopped);
        }
        CommandTicket { receiver }
    }

    /// Change one setting. The core applies it, echoes `set_ack` and persists
    /// it after it settles.
    pub fn set(&self, field: ConfigField) -> CommandTicket {
        self.request(&ClientMessage::set(field), self.command_timeout)
    }

    /// Ask the core to restore the stored full-text grant, or open a new one.
    pub fn text_open(&self) -> CommandTicket {
        self.request(
            &ClientMessage::command(crate::protocol::Command::TextOpen),
            self.command_timeout,
        )
    }

    /// End the active Session immediately, with no confirmation.
    pub fn disconnect(&self) -> CommandTicket {
        self.request(
            &ClientMessage::command(crate::protocol::Command::Disconnect),
            self.command_timeout,
        )
    }

    /// Create (or replace) the one-time pairing offer.
    pub fn start_pairing(&self) -> CommandTicket {
        self.request(&ClientMessage::pairing_start(), self.command_timeout)
    }

    /// Cancel the live pairing offer and deny a waiting request.
    pub fn cancel_pairing(&self) -> CommandTicket {
        self.request(&ClientMessage::pairing_cancel(), self.command_timeout)
    }

    /// Approve the pending pairing request.
    pub fn approve_pairing(&self, id: &str) -> CommandTicket {
        self.request(&ClientMessage::pairing_approve(id), self.command_timeout)
    }

    /// Deny the pending pairing request with `denied_by_user`.
    pub fn deny_pairing(&self, id: &str) -> CommandTicket {
        self.request(
            &ClientMessage::pairing_deny(id, Some("denied_by_user".to_owned())),
            self.command_timeout,
        )
    }

    /// Deny the pending pairing request with a stable reason code or free text.
    pub fn deny_pairing_with(&self, id: &str, reason: Option<&str>) -> CommandTicket {
        self.request(
            &ClientMessage::pairing_deny(id, reason.map(str::to_owned)),
            self.command_timeout,
        )
    }

    /// Remove one saved Pairing and close its live Session.
    pub fn revoke_pairing(&self, id: &str) -> CommandTicket {
        self.request(&ClientMessage::pairing_revoke(id), self.command_timeout)
    }

    /// Allow the pending takeover request.
    pub fn allow_takeover(&self, id: &str) -> CommandTicket {
        self.request(&ClientMessage::takeover_allow(id), self.command_timeout)
    }

    /// Deny the pending takeover request without a reason.
    pub fn deny_takeover(&self, id: &str) -> CommandTicket {
        self.request(
            &ClientMessage::takeover_deny(id, None),
            self.command_timeout,
        )
    }

    /// Deny the pending takeover request with an English reason.
    pub fn deny_takeover_with(&self, id: &str, reason: Option<&str>) -> CommandTicket {
        self.request(
            &ClientMessage::takeover_deny(id, reason.map(str::to_owned)),
            self.command_timeout,
        )
    }

    /// Report whether this window is shown and not minimized.
    ///
    /// Best effort: the action is queued and never awaited, so a closing or
    /// busy core cannot block the live feed.
    pub fn report_visibility(&self, visible: bool) {
        let _ = self.actions.send(BridgeAction::Visibility(visible));
    }

    /// Ask the core to stop and wait briefly for its reply. The caller closes
    /// the window whether or not the reply arrived.
    pub fn quit(&self, timeout: Duration) -> CommandTicket {
        self.request(
            &ClientMessage::command(crate::protocol::Command::Quit),
            timeout,
        )
    }

    /// Stop the bridge loop without asking the core to quit.
    pub fn shutdown(&self) {
        let _ = self.actions.send(BridgeAction::Shutdown);
    }
}

/// A bridge started on its own thread.
pub struct SpawnedBridge {
    pub handle: BridgeHandle,
    pub events: Receiver<BridgeEvent>,
    pub join: JoinHandle<HostRunResult>,
}

/// The bridge entry point.
pub struct Bridge;

impl Bridge {
    /// Start the connection on a background thread.
    pub fn spawn(
        transport: Box<dyn Transport>,
        window: Option<Box<dyn WindowCommandSink>>,
        config: BridgeConfig,
    ) -> SpawnedBridge {
        let (event_sender, event_receiver) = mpsc::channel();
        let (action_sender, action_receiver) = mpsc::channel();
        let handle = BridgeHandle {
            actions: action_sender,
            command_timeout: config.command_timeout,
        };
        let join = thread::Builder::new()
            .name("wandpad-window-bridge".to_owned())
            .spawn(move || {
                Runner {
                    transport,
                    window,
                    events: event_sender,
                    actions: action_receiver,
                    state: HostState::new(),
                    phase: Phase::Greeting,
                    pending: VecDeque::new(),
                    in_flight: false,
                    deferred_visibility: None,
                }
                .run()
            })
            .expect("spawn the window bridge thread");
        SpawnedBridge {
            handle,
            events: event_receiver,
            join,
        }
    }
}

enum BridgeAction {
    Command {
        line: String,
        ticket: Sender<CommandResult>,
        timeout: Duration,
    },
    Visibility(bool),
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Greeting,
    Live,
}

struct PendingCommand {
    ticket: Sender<CommandResult>,
    message: String,
    timeout: Duration,
    deadline: Instant,
}

struct Runner {
    transport: Box<dyn Transport>,
    window: Option<Box<dyn WindowCommandSink>>,
    events: Sender<BridgeEvent>,
    actions: Receiver<BridgeAction>,
    state: HostState,
    phase: Phase,
    pending: VecDeque<PendingCommand>,
    in_flight: bool,
    deferred_visibility: Option<bool>,
}

impl Runner {
    fn run(mut self) -> HostRunResult {
        self.publish_connection(HostConnectionStatus::connecting());
        if self.transport.connect().is_err() {
            self.finish_connection(HostConnectionStatus::not_running());
            return self.finish(HostRunResult::NotAvailable);
        }

        if let Err(result) = self.send(&ClientMessage::hello()) {
            return self.finish(result);
        }

        loop {
            if self.drain_actions() {
                return self.finish(HostRunResult::Cancelled);
            }
            self.expire_command();
            if self.phase == Phase::Live
                && let Err(result) = self.send_next_command()
            {
                return result;
            }

            match self.transport.read_line() {
                Ok(ReadOutcome::Timeout) => continue,
                Ok(ReadOutcome::Closed) => {
                    self.resolve_all(CommandResult::Stopped);
                    self.finish_connection(HostConnectionStatus::stopped());
                    return self.finish(HostRunResult::Ended);
                }
                Err(_) => {
                    self.resolve_all(CommandResult::Stopped);
                    self.finish_connection(HostConnectionStatus::stopped());
                    return self.finish(HostRunResult::Ended);
                }
                Ok(ReadOutcome::Line(line)) => {
                    let message = match parse_server_message(&line) {
                        Ok(message) => message,
                        Err(error) => {
                            self.resolve_all(CommandResult::Stopped);
                            self.finish_connection(HostConnectionStatus::refused(
                                error.code.as_str(),
                                error.message,
                            ));
                            return self.finish(HostRunResult::Refused);
                        }
                    };

                    if let Some(result) = self.handle_message(message) {
                        return self.finish(result);
                    }
                }
            }
        }
    }

    /// Returns a terminal result when the message ended the run.
    fn handle_message(&mut self, message: ServerMessage) -> Option<HostRunResult> {
        match message {
            ServerMessage::HelloOk { proto } => {
                if self.phase != Phase::Greeting {
                    return None;
                }
                if proto != crate::protocol::PROTO_VERSION {
                    self.finish_connection(HostConnectionStatus::refused(
                        ErrorCode::ProtocolMismatch.as_str(),
                        format!(
                            "the Host speaks protocol {proto}; this window speaks version {}",
                            crate::protocol::PROTO_VERSION
                        ),
                    ));
                    return Some(HostRunResult::Refused);
                }
                self.phase = Phase::Live;
                self.publish_connection(HostConnectionStatus::connected());
                if let Err(result) = self.send(&ClientMessage::subscribe()) {
                    return Some(result);
                }
                if let Some(visible) = self.deferred_visibility.take() {
                    self.write_visibility(visible);
                }
                None
            }

            ServerMessage::Error {
                proto,
                code,
                message: text,
                ..
            } => {
                // A typed error belongs to the command this window just sent;
                // the connection stays open for the next decision.
                if self.resolve_command(CommandResult::Refused {
                    code: code.as_str().to_owned(),
                    message: text.clone(),
                }) {
                    return None;
                }
                // Only the typed code ends the feed; display prose never does.
                if code == ErrorCode::HostStopping {
                    self.finish_connection(HostConnectionStatus::stopped());
                    return Some(HostRunResult::Ended);
                }
                // Before the snapshot an error can only be the handshake.
                // After it, a refused command stays live and is displayed.
                if self.phase == Phase::Greeting
                    || !self.state.has_snapshot()
                    || is_connection_level(code)
                {
                    self.finish_connection(HostConnectionStatus::refused(code.as_str(), text));
                    return Some(HostRunResult::Refused);
                }
                self.apply(ServerMessage::Error {
                    proto,
                    code,
                    message: text,
                });
                None
            }

            ServerMessage::Reply { .. } => {
                self.resolve_command(CommandResult::Ok);
                None
            }

            // A field-level `set` is acknowledged with its accepted value, not
            // a plain reply. Resolve the pending command before applying the
            // echo so the UI can poll the ticket without blocking.
            ServerMessage::SetAck { .. } => {
                self.resolve_command(CommandResult::Ok);
                self.apply(message);
                None
            }

            ServerMessage::WindowShow { focus, .. } => {
                if let Some(window) = self.window.as_mut() {
                    window.show(focus);
                }
                let _ = self.events.send(BridgeEvent::WindowShow { focus });
                None
            }

            ServerMessage::WindowNavigate { page, .. } => {
                if let Some(window) = self.window.as_mut() {
                    window.navigate(page);
                }
                let _ = self.events.send(BridgeEvent::WindowNavigate { page });
                None
            }

            // During the greeting only the handshake answer is expected.
            _ if self.phase == Phase::Greeting => {
                self.finish_connection(HostConnectionStatus::refused(
                    "bad_request",
                    "the Host sent an unexpected handshake reply",
                ));
                Some(HostRunResult::Refused)
            }

            // The snapshot is the whole truth. Everything before it is stale
            // or repeated in it, so it is ignored rather than applied to an
            // empty projection. Window commands are handled above.
            message @ ServerMessage::Snapshot { .. } => {
                self.apply(message);
                None
            }
            _ if !self.state.has_snapshot() => None,

            message => {
                self.apply(message);
                None
            }
        }
    }

    fn apply(&mut self, message: ServerMessage) {
        if self.state.apply(&message) {
            let _ = self
                .events
                .send(BridgeEvent::State(Box::new(self.state.clone())));
        }
    }

    fn send(&mut self, message: &ClientMessage) -> Result<(), HostRunResult> {
        let line = message.to_line().map_err(|_| HostRunResult::Refused)?;
        self.transport.write_line(&line).map_err(|_| {
            self.resolve_all(CommandResult::Stopped);
            self.finish_connection(HostConnectionStatus::stopped());
            HostRunResult::Ended
        })
    }

    /// Drain queued actions. Returns `true` when the bridge must stop.
    fn drain_actions(&mut self) -> bool {
        loop {
            match self.actions.try_recv() {
                Ok(BridgeAction::Shutdown) => {
                    self.resolve_all(CommandResult::Stopped);
                    return true;
                }
                Ok(BridgeAction::Visibility(visible)) => {
                    if self.phase == Phase::Live {
                        self.write_visibility(visible);
                    } else {
                        // `window_visible` is allowed between hello and
                        // subscribe; keep the latest report for that moment.
                        self.deferred_visibility = Some(visible);
                    }
                }
                Ok(BridgeAction::Command {
                    line,
                    ticket,
                    timeout,
                }) => {
                    if self.phase != Phase::Live {
                        let _ = ticket.send(CommandResult::NotAvailable);
                        continue;
                    }
                    self.pending.push_back(PendingCommand {
                        ticket,
                        message: line,
                        timeout,
                        // Replaced with the real deadline when the command is
                        // actually written; a queued command's timeout starts
                        // then, not while it waits behind another command.
                        deadline: Instant::now(),
                    });
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    /// Write the next queued command when nothing is outstanding.
    fn send_next_command(&mut self) -> Result<(), HostRunResult> {
        if self.in_flight {
            return Ok(());
        }
        let Some(pending) = self.pending.front() else {
            return Ok(());
        };
        self.in_flight = true;
        let timeout = pending.timeout;
        if self.transport.write_line(&pending.message).is_err() {
            let pending = self.pending.pop_front().expect("front exists");
            let _ = pending.ticket.send(CommandResult::Stopped);
            self.in_flight = false;
            self.resolve_all(CommandResult::Stopped);
            self.finish_connection(HostConnectionStatus::stopped());
            return Err(HostRunResult::Ended);
        }
        if let Some(pending) = self.pending.front_mut() {
            pending.deadline = Instant::now() + timeout;
        }
        Ok(())
    }

    /// Resolve the command currently waiting for a reply.
    fn resolve_command(&mut self, result: CommandResult) -> bool {
        if !self.in_flight {
            return false;
        }
        if let Some(pending) = self.pending.pop_front() {
            let _ = pending.ticket.send(result);
        }
        self.in_flight = false;
        true
    }

    fn expire_command(&mut self) {
        if !self.in_flight {
            return;
        }
        let expired = self
            .pending
            .front()
            .is_some_and(|pending| Instant::now() >= pending.deadline);
        if expired {
            if let Some(pending) = self.pending.pop_front() {
                let _ = pending.ticket.send(CommandResult::Timeout);
            }
            self.in_flight = false;
        }
    }

    fn resolve_all(&mut self, result: CommandResult) {
        for pending in self.pending.drain(..) {
            let _ = pending.ticket.send(result.clone());
        }
        self.in_flight = false;
    }

    fn publish_connection(&self, status: HostConnectionStatus) {
        let _ = self.events.send(BridgeEvent::Connection(status));
    }

    /// Write one best-effort visibility report; a failure is left for the next
    /// read to report as a closed feed.
    fn write_visibility(&mut self, visible: bool) {
        if let Ok(line) = ClientMessage::window_visible(visible).to_line() {
            let _ = self.transport.write_line(&line);
        }
    }

    fn finish_connection(&self, status: HostConnectionStatus) {
        self.publish_connection(status);
    }

    fn finish(mut self, result: HostRunResult) -> HostRunResult {
        self.transport.close();
        let _ = self.events.send(BridgeEvent::Finished(result));
        result
    }
}

fn is_connection_level(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::ProtocolMismatch | ErrorCode::HandshakeRequired | ErrorCode::Forbidden
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_results_are_typed_and_comparable() {
        assert!(CommandResult::Ok.is_ok());
        let refused = CommandResult::Refused {
            code: "pairing_not_waiting".to_owned(),
            message: "gone".to_owned(),
        };
        assert_eq!(refused.code(), Some("pairing_not_waiting"));
        assert!(!refused.is_ok());
    }

    #[test]
    fn connection_level_codes_are_the_three_the_core_documents() {
        assert!(is_connection_level(ErrorCode::ProtocolMismatch));
        assert!(is_connection_level(ErrorCode::HandshakeRequired));
        assert!(is_connection_level(ErrorCode::Forbidden));
        assert!(!is_connection_level(ErrorCode::InvalidValue));
        assert!(!is_connection_level(ErrorCode::HostStopping));
    }
}
