//! Session state: routing, heartbeat, backpressure, capability gating and
//! release-all.
//!
//! This module is transport-free on purpose: [`Session::on_text`] takes one
//! wire frame and returns what the connection must do next. The WebSocket
//! server in [`crate::net`] owns the socket, timers and real time; the
//! `hello`/`challenge`/`auth` handshake lives in [`crate::auth`].

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::input::{Capabilities, Command};
use crate::proto::{self, CloseDecision, Error, Message, MouseButton, Pong, Rejection};
use crate::status::TextFull;

/// The longest single `text` Command the Host accepts.
///
/// The portal types one keysym per character with the documented 2 ms pause,
/// so 1024 characters take about two seconds. Without a bound a pasted novel
/// would hold the injection worker for minutes; the Client gets a clear
/// `text_too_long` error instead and the Session stays open. Pings, pongs and
/// a disconnect stay responsive because they never wait for the text.
///
/// The Client's `MAX_TEXT_CODE_POINTS` (`keyboard/TextField.kt`) mirrors this
/// value; protocol 1 has no shared fixture for the limit.
pub const MAX_TEXT_CHARS: usize = 1024;

/// Tunables for one Session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Name advertised in `challenge`/`auth_ok`.
    pub host_name: String,
    /// Host version advertised in `challenge`.
    pub version: String,
    /// The Host's live full-text capability. Every advertisement
    /// (`hello_ok`, `challenge`, `auth_ok`, mid-Session `text_full`) reads
    /// this one value at send time.
    pub text_full: TextFull,
    /// What the chosen input backend can inject.
    pub capabilities: Capabilities,
    /// How often the connection checks for silence.
    pub heartbeat_interval: Duration,
    /// Silence after which the Session is considered dead.
    pub silence_timeout: Duration,
    /// How many `Move` Commands may wait for the Input backend.
    pub motion_capacity: usize,
    /// Largest text frame accepted from the Client.
    pub max_message_bytes: usize,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            host_name: "wandpad".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            text_full: TextFull::new(false),
            capabilities: Capabilities::ALL,
            heartbeat_interval: Duration::from_secs(1),
            silence_timeout: Duration::from_secs(4),
            motion_capacity: 256,
            max_message_bytes: 64 * 1024,
        }
    }
}

/// What the connection must do after one frame or tick.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Send this message and keep reading.
    Reply(Message),
    /// Send this error and keep the Session open.
    ///
    /// Used for a per-Command failure the Client can recover from by
    /// changing the Command, such as an over-limit `text`.
    Error(Error),
    /// Nothing to send.
    Continue,
    /// Send the error, then close the connection.
    Reject(Rejection),
    /// End the Session in an orderly way (the Client sent `bye`).
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Key(u32),
    Button(MouseButton),
}

/// A Session's protocol state, independent of the transport.
#[derive(Debug)]
pub struct Session {
    config: SessionConfig,
    queue: CommandQueueHandle,
    held: Vec<Held>,
    last_seen: Instant,
    granted: Capabilities,
}

impl Session {
    /// A Session that already proved a pairing secret and may send `granted`.
    pub fn authenticated(config: SessionConfig, now: Instant, granted: Capabilities) -> Self {
        let queue = CommandQueueHandle::new(config.motion_capacity);
        Self {
            config,
            queue,
            held: Vec::new(),
            last_seen: now,
            granted,
        }
    }

    /// A cloneable handle to the same bounded queue the transport injects from.
    pub fn commands(&self) -> CommandQueueHandle {
        self.queue.clone()
    }

    /// Feed one text frame received at `now`.
    pub fn on_text(&mut self, frame: &str, now: Instant) -> Step {
        if frame.len() > self.config.max_message_bytes {
            return Step::Reject(rejection(
                proto::error_code::FRAME_TOO_LARGE,
                format!(
                    "frame is {} bytes; the limit is {}",
                    frame.len(),
                    self.config.max_message_bytes
                ),
            ));
        }

        let message = match proto::decode(frame) {
            Ok(message) => message,
            Err(error) => return Step::Reject(Rejection::from(error)),
        };

        if let Some((allowed, capability)) = required_capability(&message, self.granted)
            && !allowed
        {
            return Step::Reject(rejection(
                proto::error_code::CAPABILITY_DENIED,
                format!("this Pairing does not include the {capability} Capability"),
            ));
        }

        match message {
            Message::Move(movement) => self.queue.push(Command::Move {
                dx: movement.dx,
                dy: movement.dy,
            }),
            Message::Button(button) => {
                self.set_held(Held::Button(button.b), button.down);
                self.queue.push(Command::Button {
                    button: button.b,
                    down: button.down,
                });
            }
            Message::Scroll(scroll) => self.queue.push(Command::Scroll {
                dx: scroll.dx,
                dy: scroll.dy,
                finish: scroll.finish,
            }),
            Message::Key(key) => {
                self.set_held(Held::Key(key.code), key.down);
                self.queue.push(Command::Key {
                    code: key.code,
                    down: key.down,
                });
            }
            Message::Text(text) => {
                let characters = text.text.chars().count();
                if characters > MAX_TEXT_CHARS {
                    // A shorter text can succeed, so this is a per-Command
                    // failure like `injection_failed`, not a protocol error.
                    return Step::Error(Error {
                        code: proto::error_code::TEXT_TOO_LONG.to_owned(),
                        message: format!(
                            "text is {characters} characters; the limit is {MAX_TEXT_CHARS}"
                        ),
                    });
                }
                self.queue.push(Command::Text { text: text.text });
            }
            Message::Media(media) => self.queue.push(Command::Media {
                action: media.action,
            }),
            Message::Ping(ping) => {
                self.last_seen = now;
                return Step::Reply(Message::Pong(Pong {
                    id: ping.id,
                    ts: ping.ts,
                }));
            }
            Message::Pong(_) => self.last_seen = now,
            Message::Bye(_) => return Step::Close,
            unexpected => {
                return Step::Reject(rejection(
                    proto::error_code::UNEXPECTED_MESSAGE,
                    format!(
                        "unexpected message type from the Client: {}",
                        unexpected.type_name()
                    ),
                ));
            }
        }

        Step::Continue
    }

    /// Binary frames are outside the JSON text protocol.
    pub fn on_binary(&mut self) -> Step {
        Step::Reject(rejection(
            proto::error_code::BAD_MESSAGE,
            "binary frames are not part of protocol 1",
        ))
    }

    /// True when the Session has been silent for at least the timeout.
    pub fn timed_out(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_seen) >= self.config.silence_timeout
    }

    /// Drain Commands produced by frames so far.
    pub fn take_commands(&mut self) -> Vec<Command> {
        self.queue.drain()
    }

    /// Release every held key and button, newest first.
    pub fn release_all(&mut self) -> Vec<Command> {
        let releases = self
            .held
            .iter()
            .rev()
            .map(|held| match held {
                Held::Key(code) => Command::Key {
                    code: *code,
                    down: false,
                },
                Held::Button(button) => Command::Button {
                    button: *button,
                    down: false,
                },
            })
            .collect();
        self.held.clear();
        releases
    }

    /// An authenticated Session is always active; the transport builds it only
    /// after `auth_ok`.
    pub fn is_active(&self) -> bool {
        true
    }

    fn set_held(&mut self, held: Held, down: bool) {
        if down {
            if !self.held.contains(&held) {
                self.held.push(held);
            }
        } else {
            self.held.retain(|current| *current != held);
        }
    }
}

fn rejection(code: &str, message: impl Into<String>) -> Rejection {
    Rejection {
        error: Error {
            code: code.to_owned(),
            message: message.into(),
        },
        close: CloseDecision::AfterError,
    }
}

/// A Command together with the instant it entered the injection queue.
///
/// The injection worker measures command-to-inject from `received` to the
/// backend call returning, so queueing time is part of the measurement.
#[derive(Debug, Clone)]
pub struct TimedCommand {
    /// When the Command was queued for injection.
    pub received: Instant,
    /// The Command itself.
    pub command: Command,
}

/// Buffers Commands between the socket reader and the injection worker.
///
/// Motion is best effort: adjacent `Move` Commands coalesce, and once the
/// motion budget is exhausted the oldest queued motion is dropped. Keys,
/// buttons, text, scroll and media are never dropped.
#[derive(Debug)]
struct CommandQueue {
    commands: VecDeque<TimedCommand>,
    motion_capacity: usize,
}

impl CommandQueue {
    fn new(motion_capacity: usize) -> Self {
        Self {
            commands: VecDeque::new(),
            motion_capacity,
        }
    }

    fn push(&mut self, command: Command, received: Instant) {
        let Command::Move { dx, dy } = command else {
            // Keys, buttons, text, scroll and media are never dropped.
            self.commands.push_back(TimedCommand { received, command });
            return;
        };

        if let Some(TimedCommand {
            command:
                Command::Move {
                    dx: queued_dx,
                    dy: queued_dy,
                },
            // Keep the earliest arrival: a coalesced motion represents the
            // whole wait, so latency must not look better than it was.
            ..
        }) = self.commands.back_mut()
        {
            *queued_dx += dx;
            *queued_dy += dy;
            return;
        }

        let queued_motion = self
            .commands
            .iter()
            .filter(|queued| matches!(queued.command, Command::Move { .. }))
            .count();
        if queued_motion >= self.motion_capacity {
            self.drop_oldest_motion();
        }
        self.commands.push_back(TimedCommand {
            received,
            command: Command::Move { dx, dy },
        });
    }

    fn drain(&mut self) -> Vec<TimedCommand> {
        self.commands.drain(..).collect()
    }

    fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    fn drop_oldest_motion(&mut self) {
        if let Some(index) = self
            .commands
            .iter()
            .position(|queued| matches!(queued.command, Command::Move { .. }))
        {
            self.commands.remove(index);
        }
    }
}

/// A cloneable handle to the bounded [`CommandQueue`].
///
/// The socket reader pushes Commands in wire order; a separate injection
/// worker drains them, so the queue can actually grow under load.
#[derive(Debug, Clone)]
pub struct CommandQueueHandle {
    inner: Arc<QueueInner>,
}

#[derive(Debug)]
struct QueueInner {
    queue: Mutex<CommandQueue>,
    wake: Notify,
    closed: AtomicBool,
    /// Set when an evicted Session must not inject anything still queued.
    discarded: AtomicBool,
}

impl CommandQueueHandle {
    fn new(motion_capacity: usize) -> Self {
        Self {
            inner: Arc::new(QueueInner {
                queue: Mutex::new(CommandQueue::new(motion_capacity)),
                wake: Notify::new(),
                closed: AtomicBool::new(false),
                discarded: AtomicBool::new(false),
            }),
        }
    }

    /// Queue one Command, preserving wire order.
    pub fn push(&self, command: Command) {
        let received = Instant::now();
        self.inner
            .queue
            .lock()
            .expect("command queue lock")
            .push(command, received);
        self.inner.wake.notify_one();
    }

    /// Take everything queued so far, oldest first.
    pub fn drain(&self) -> Vec<Command> {
        self.drain_timed()
            .into_iter()
            .map(|timed| timed.command)
            .collect()
    }

    /// Take everything queued so far, oldest first, with arrival instants for
    /// the command-to-inject measurement.
    pub fn drain_timed(&self) -> Vec<TimedCommand> {
        self.inner.queue.lock().expect("command queue lock").drain()
    }

    /// Stop accepting work. The worker exits once the queue is empty.
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.wake.notify_one();
    }

    /// Stop the worker and throw away everything still queued.
    ///
    /// Used when an evicted Session tears down: its pre-Allow input must not
    /// reach the desktop after the new owner is admitted. A batch already
    /// taken by the worker may still finish, but the caller waits for the
    /// worker to exit before admitting the new Session.
    pub fn abort(&self) {
        self.inner.queue.lock().expect("command queue lock").drain();
        self.inner.discarded.store(true, Ordering::SeqCst);
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.wake.notify_one();
    }

    /// Whether [`CommandQueueHandle::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// Whether [`CommandQueueHandle::abort`] threw the pending work away.
    pub fn is_discarded(&self) -> bool {
        self.inner.discarded.load(Ordering::SeqCst)
    }

    /// Resolve when there is work to drain or the queue has been closed.
    pub async fn wait_for_work(&self) {
        loop {
            if self.inner.closed.load(Ordering::SeqCst)
                || !self
                    .inner
                    .queue
                    .lock()
                    .expect("command queue lock")
                    .is_empty()
            {
                return;
            }
            self.inner.wake.notified().await;
        }
    }
}

/// The Capability a Command message needs, and whether the Pairing has it.
fn required_capability(message: &Message, granted: Capabilities) -> Option<(bool, &'static str)> {
    match message {
        Message::Move(_) | Message::Button(_) | Message::Scroll(_) => {
            Some((granted.mouse, "mouse"))
        }
        Message::Key(_) | Message::Text(_) => Some((granted.keyboard, "keyboard")),
        Message::Media(_) => Some((granted.media, "media")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::MediaAction;

    fn config() -> SessionConfig {
        SessionConfig {
            host_name: "desk".to_owned(),
            version: "0.1.0".to_owned(),
            text_full: TextFull::from(true),
            ..SessionConfig::default()
        }
    }

    #[test]
    fn an_overlong_text_command_is_reported_and_the_session_stays_open() {
        let (mut session, now) = started();
        let at_limit = "x".repeat(MAX_TEXT_CHARS);
        assert_eq!(
            session.on_text(&format!(r#"{{"t":"text","text":"{at_limit}"}}"#), now),
            Step::Continue
        );

        let too_long = "x".repeat(MAX_TEXT_CHARS + 1);
        let Step::Error(error) =
            session.on_text(&format!(r#"{{"t":"text","text":"{too_long}"}}"#), now)
        else {
            panic!("an overlong text is reported without closing");
        };
        assert_eq!(error.code, "text_too_long");
        assert!(error.message.contains("1024"));

        // The Session is intact: the next Command still reaches the queue.
        assert_eq!(
            session.on_text(r#"{"t":"key","code":30,"down":true}"#, now),
            Step::Continue
        );
        assert_eq!(
            session.take_commands(),
            vec![
                Command::Text { text: at_limit },
                Command::Key {
                    code: 30,
                    down: true
                },
            ]
        );
    }

    fn started() -> (Session, Instant) {
        let now = Instant::now();
        let session = Session::authenticated(config(), now, Capabilities::ALL);
        (session, now)
    }

    fn movement(dx: f64) -> Command {
        Command::Move { dx, dy: 0.0 }
    }

    fn key(code: u32) -> Command {
        Command::Key { code, down: true }
    }

    #[test]
    fn defaults_are_one_second_and_four_seconds() {
        let config = SessionConfig::default();
        assert_eq!(config.heartbeat_interval, Duration::from_secs(1));
        assert_eq!(config.silence_timeout, Duration::from_secs(4));
    }

    #[test]
    fn a_command_outside_the_pairing_capabilities_is_rejected_and_closes() {
        let now = Instant::now();
        let mut session = Session::authenticated(config(), now, Capabilities::MOUSE_ONLY);

        let Step::Reject(rejection) = session.on_text(r#"{"t":"key","code":30,"down":true}"#, now)
        else {
            panic!("a keyboard Command must be rejected");
        };
        assert_eq!(rejection.error.code, "capability_denied");
        assert!(rejection.error.message.contains("keyboard"));
        assert!(rejection.error.message.contains("Capability"));
    }

    #[test]
    fn media_without_the_capability_is_rejected_and_closes() {
        let now = Instant::now();
        let mut session = Session::authenticated(
            config(),
            now,
            Capabilities {
                mouse: true,
                keyboard: true,
                media: false,
            },
        );

        let Step::Reject(rejection) = session.on_text(r#"{"t":"media","action":"mute"}"#, now)
        else {
            panic!("a media Command must be rejected");
        };
        assert_eq!(rejection.error.code, "capability_denied");
        assert!(rejection.error.message.contains("media"));
        assert!(rejection.error.message.contains("Capability"));
    }

    #[test]
    fn every_media_action_is_queued_once_in_wire_order() {
        let (mut session, now) = started();
        let cases = [
            (
                r#"{"t":"media","action":"play_pause"}"#,
                MediaAction::PlayPause,
            ),
            (r#"{"t":"media","action":"next"}"#, MediaAction::Next),
            (r#"{"t":"media","action":"prev"}"#, MediaAction::Prev),
            (
                r#"{"t":"media","action":"volume_up"}"#,
                MediaAction::VolumeUp,
            ),
            (
                r#"{"t":"media","action":"volume_down"}"#,
                MediaAction::VolumeDown,
            ),
            (r#"{"t":"media","action":"mute"}"#, MediaAction::Mute),
        ];

        for (frame, _) in cases {
            assert_eq!(session.on_text(frame, now), Step::Continue, "{frame}");
        }

        let expected: Vec<_> = cases
            .iter()
            .map(|(_, action)| Command::Media { action: *action })
            .collect();
        assert_eq!(session.take_commands(), expected);
    }

    #[test]
    fn a_malformed_frame_is_rejected_with_bad_message() {
        let (mut session, now) = started();

        let Step::Reject(rejection) = session.on_text("not json", now) else {
            panic!("malformed frame is rejected");
        };
        assert_eq!(rejection.error.code, "bad_message");
    }

    #[test]
    fn commands_are_queued_in_wire_order() {
        let (mut session, now) = started();

        for frame in [
            r#"{"t":"move","dx":3.5,"dy":-1.25}"#,
            r#"{"t":"button","b":"left","down":true}"#,
            r#"{"t":"scroll","dx":0.0,"dy":12.5,"finish":false}"#,
            r#"{"t":"key","code":30,"down":true}"#,
            r#"{"t":"text","text":"hi"}"#,
            r#"{"t":"media","action":"play_pause"}"#,
        ] {
            assert_eq!(session.on_text(frame, now), Step::Continue, "{frame}");
        }

        assert_eq!(
            session.take_commands(),
            vec![
                Command::Move { dx: 3.5, dy: -1.25 },
                Command::Button {
                    button: MouseButton::Left,
                    down: true
                },
                Command::Scroll {
                    dx: 0.0,
                    dy: 12.5,
                    finish: false
                },
                Command::Key {
                    code: 30,
                    down: true
                },
                Command::Text {
                    text: "hi".to_owned()
                },
                Command::Media {
                    action: MediaAction::PlayPause
                },
            ]
        );
    }

    #[test]
    fn ping_is_answered_with_the_same_id_and_timestamp() {
        let (mut session, now) = started();

        assert_eq!(
            session.on_text(r#"{"t":"ping","id":42,"ts":1767225600000}"#, now),
            Step::Reply(Message::Pong(Pong {
                id: 42,
                ts: 1767225600000
            }))
        );
    }

    #[test]
    fn server_only_and_unknown_messages_are_rejected_after_handshake() {
        let (mut session, now) = started();

        let Step::Reject(rejection) =
            session.on_text(r#"{"t":"pair","token":"x","client_name":"y"}"#, now)
        else {
            panic!("unexpected Client message is rejected");
        };
        assert_eq!(rejection.error.code, "unexpected_message");
        assert!(rejection.error.message.contains("pair"));
    }

    #[test]
    fn an_oversized_frame_is_rejected_before_decoding() {
        let now = Instant::now();
        let mut session = Session::authenticated(
            SessionConfig {
                max_message_bytes: 32,
                ..config()
            },
            now,
            Capabilities::ALL,
        );
        let oversized = format!(r#"{{"t":"hello","pad":"{}"}}"#, "x".repeat(100));

        let Step::Reject(rejection) = session.on_text(&oversized, now) else {
            panic!("oversized frame is rejected");
        };
        assert_eq!(rejection.error.code, "frame_too_large");
    }

    #[test]
    fn binary_frames_are_rejected() {
        let (mut session, _) = started();

        let Step::Reject(rejection) = session.on_binary() else {
            panic!("binary frame is rejected");
        };
        assert_eq!(rejection.error.code, "bad_message");
    }

    #[test]
    fn release_all_releases_every_held_key_and_button_once() {
        let (mut session, now) = started();

        for frame in [
            r#"{"t":"key","code":30,"down":true}"#,
            r#"{"t":"button","b":"left","down":true}"#,
            r#"{"t":"key","code":31,"down":true}"#,
        ] {
            assert_eq!(session.on_text(frame, now), Step::Continue);
        }
        session.take_commands();

        let released = session.release_all();
        assert_eq!(released.len(), 3, "released: {released:?}");
        assert!(released.contains(&Command::Key {
            code: 30,
            down: false
        }));
        assert!(released.contains(&Command::Button {
            button: MouseButton::Left,
            down: false
        }));
        assert!(released.contains(&Command::Key {
            code: 31,
            down: false
        }));
        assert!(session.release_all().is_empty(), "release happens once");
    }

    #[test]
    fn a_client_bye_is_an_orderly_close() {
        let (mut session, now) = started();

        session.on_text(r#"{"t":"key","code":30,"down":true}"#, now);

        assert_eq!(
            session.on_text(r#"{"t":"bye","code":"done","message":"leaving"}"#, now),
            Step::Close
        );
        assert_eq!(
            session.release_all(),
            vec![Command::Key {
                code: 30,
                down: false
            }]
        );
    }

    #[test]
    fn a_released_input_is_not_released_twice() {
        let (mut session, now) = started();

        session.on_text(r#"{"t":"key","code":30,"down":true}"#, now);
        session.on_text(r#"{"t":"key","code":30,"down":false}"#, now);
        session.take_commands();

        assert!(session.release_all().is_empty());
    }

    #[test]
    fn four_seconds_of_silence_times_out_a_started_session() {
        let (session, now) = started();

        assert!(!session.timed_out(now + Duration::from_millis(3_999)));
        assert!(session.timed_out(now + Duration::from_secs(4)));
    }

    #[test]
    fn moves_and_controls_do_not_postpone_the_timeout() {
        let (mut session, now) = started();

        for frame in [
            r#"{"t":"move","dx":1.0,"dy":0.0}"#,
            r#"{"t":"button","b":"left","down":true}"#,
            r#"{"t":"text","text":"hi"}"#,
        ] {
            assert_eq!(
                session.on_text(frame, now + Duration::from_secs(3)),
                Step::Continue
            );
        }

        assert!(session.timed_out(now + Duration::from_secs(4)));
    }

    #[test]
    fn a_ping_resets_the_silence_timer() {
        let (mut session, now) = started();

        session.on_text(
            r#"{"t":"ping","id":1,"ts":0}"#,
            now + Duration::from_secs(3),
        );
        assert!(!session.timed_out(now + Duration::from_secs(6)));
        assert!(session.timed_out(now + Duration::from_secs(7)));
    }

    #[test]
    fn a_pong_resets_the_silence_timer() {
        let (mut session, now) = started();

        session.on_text(
            r#"{"t":"pong","id":1,"ts":0}"#,
            now + Duration::from_secs(3),
        );
        assert!(!session.timed_out(now + Duration::from_secs(6)));
        assert!(session.timed_out(now + Duration::from_secs(7)));
    }

    #[test]
    fn binary_frames_do_not_postpone_the_timeout() {
        let (mut session, now) = started();

        let Step::Reject(_) = session.on_binary() else {
            panic!("binary frame is rejected");
        };
        assert!(session.timed_out(now + Duration::from_secs(4)));
    }

    // CommandQueue tests.

    fn drain_commands(queue: &mut CommandQueue) -> Vec<Command> {
        queue
            .drain()
            .into_iter()
            .map(|timed| timed.command)
            .collect()
    }

    #[test]
    fn adjacent_motion_coalesces() {
        let mut queue = CommandQueue::new(8);
        let now = Instant::now();

        queue.push(movement(1.0), now);
        queue.push(movement(2.5), now);

        assert_eq!(
            drain_commands(&mut queue),
            vec![Command::Move { dx: 3.5, dy: 0.0 }]
        );
    }

    #[test]
    fn a_coalesced_move_keeps_the_first_arrival_instant() {
        let mut queue = CommandQueue::new(8);
        let first = Instant::now();

        queue.push(movement(1.0), first);
        queue.push(movement(2.5), first + Duration::from_millis(5));

        let timed = queue.drain();
        assert_eq!(timed.len(), 1);
        assert_eq!(timed[0].received, first);
        assert_eq!(timed[0].command, Command::Move { dx: 3.5, dy: 0.0 });
    }

    #[test]
    fn motion_beyond_capacity_drops_the_oldest_motion() {
        let mut queue = CommandQueue::new(2);
        let now = Instant::now();

        queue.push(movement(1.0), now);
        queue.push(key(1), now);
        queue.push(movement(2.0), now);
        queue.push(key(2), now);
        queue.push(movement(3.0), now);

        assert_eq!(
            drain_commands(&mut queue),
            vec![key(1), movement(2.0), key(2), movement(3.0)],
            "the oldest motion leaves first and controls stay in order"
        );
    }

    #[test]
    fn keys_buttons_and_text_are_never_dropped() {
        let mut queue = CommandQueue::new(1);
        let now = Instant::now();

        queue.push(movement(1.0), now);
        queue.push(key(30), now);
        queue.push(
            Command::Text {
                text: "hi".to_owned(),
            },
            now,
        );
        queue.push(movement(2.0), now);
        queue.push(key(31), now);

        assert_eq!(
            drain_commands(&mut queue),
            vec![
                key(30),
                Command::Text {
                    text: "hi".to_owned()
                },
                movement(2.0),
                key(31),
            ]
        );
    }

    #[test]
    fn aborting_a_queue_discards_its_pending_work_and_closes_it() {
        let handle = CommandQueueHandle::new(8);
        handle.push(key(30));
        handle.push(movement(1.0));

        handle.abort();

        assert!(handle.is_closed());
        assert!(handle.is_discarded());
        assert!(
            handle.drain().is_empty(),
            "an evicted Session must not inject queued input"
        );
    }

    #[test]
    fn timed_drain_reports_when_each_command_arrived() {
        let handle = CommandQueueHandle::new(8);
        let before = Instant::now();

        handle.push(movement(1.0));
        handle.push(key(30));

        let timed = handle.drain_timed();
        assert_eq!(timed.len(), 2);
        assert_eq!(timed[0].command, movement(1.0));
        assert_eq!(timed[1].command, key(30));
        for sample in &timed {
            assert!(sample.received >= before);
            assert!(sample.received <= Instant::now());
        }
    }
}
