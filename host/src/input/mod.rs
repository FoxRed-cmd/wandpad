//! The **Input backend** seam: Commands in, operating-system input out.
//!
//! A Session turns wire messages into [`Command`]s and hands them to one
//! backend. The platform backends are Windows `SendInput`, Linux X11 XTest
//! and Linux Wayland `/dev/uinput`; [`fake`] records Commands for tests and
//! for running the Host without injection. This module defines the contract
//! every backend implements.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use crate::proto::{MediaAction, MouseButton};

/// A boxed, sendable future returned by asynchronous seams.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One input action realized by an [`InputBackend`].
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Relative pointer motion. Fractional and negative deltas are expected.
    Move { dx: f64, dy: f64 },
    /// A mouse button transition.
    Button { button: MouseButton, down: bool },
    /// Relative scroll motion.
    Scroll { dx: f64, dy: f64, finish: bool },
    /// An evdev-style key transition.
    Key { code: u32, down: bool },
    /// Type a UTF-8 string.
    Text { text: String },
    /// A media key action.
    Media { action: MediaAction },
}

/// The categories of [`Command`] an [`InputBackend`] can realize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub mouse: bool,
    pub keyboard: bool,
    pub media: bool,
}

impl Capabilities {
    /// Everything a fake or fully featured backend can do.
    pub const ALL: Self = Self {
        mouse: true,
        keyboard: true,
        media: true,
    };

    /// Nothing is available (used before a platform backend is chosen).
    pub const NONE: Self = Self {
        mouse: false,
        keyboard: false,
        media: false,
    };

    /// Motion, buttons and scroll only (the M0 platform backends).
    pub const MOUSE_ONLY: Self = Self {
        mouse: true,
        keyboard: false,
        media: false,
    };
}

/// A backend failed to realize a Command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputError {
    message: String,
}

impl InputError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for InputError {}

/// The error a mouse-only M0 backend returns for a Command it does not claim.
pub(crate) fn unsupported(backend: &str, capability: &str) -> InputError {
    InputError::new(format!(
        "{capability} injection is not part of the {backend} M0 backend"
    ))
}

/// The result of realizing one Command.
pub type InputResult = Result<(), InputError>;

/// One Command may emit at most this many wheel notches per axis.
pub(crate) const MAX_NOTCHES: i32 = 32;

/// A full-Unicode text injector used by the injection worker.
///
/// On GNOME/KDE Wayland this is the portal grant. The worker checks
/// [`TextInjector::is_full_text`] once per text Command and awaits
/// [`TextInjector::type_text`] before it injects anything that follows, so
/// text and key/button Commands cannot overtake each other.
pub trait TextInjector: Send + Sync {
    /// Whether arbitrary Unicode can be typed right now.
    fn is_full_text(&self) -> bool;

    /// Type one whole string, resolving when it has been submitted.
    ///
    /// A failure means the caller must fall back to layout keycodes; it is
    /// never a reason to drop the text.
    fn type_text<'a>(&'a self, text: &'a str) -> BoxFuture<'a, InputResult>;
}

/// Realizes **Commands** as operating-system input for one platform.
pub trait InputBackend: Send + Sync + 'static {
    /// Which Command categories this backend can provide.
    fn capabilities(&self) -> Capabilities;

    /// Relative pointer motion.
    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult;

    /// A mouse button transition.
    fn button(&self, button: MouseButton, down: bool) -> InputResult;

    /// Relative scroll motion; `finish` ends an inertial scroll gesture.
    fn scroll(&self, dx: f64, dy: f64, finish: bool) -> InputResult;

    /// An evdev-style key transition.
    fn key(&self, code: u32, down: bool) -> InputResult;

    /// Type a UTF-8 string.
    fn text(&self, text: &str) -> InputResult;

    /// A media key action.
    fn media(&self, action: MediaAction) -> InputResult;
}

/// Hand one Command to a backend.
pub fn apply(backend: &dyn InputBackend, command: &Command) -> InputResult {
    match command {
        Command::Move { dx, dy } => backend.move_pointer(*dx, *dy),
        Command::Button { button, down } => backend.button(*button, *down),
        Command::Scroll { dx, dy, finish } => backend.scroll(*dx, *dy, *finish),
        Command::Key { code, down } => backend.key(*code, *down),
        Command::Text { text } => backend.text(text),
        Command::Media { action } => backend.media(*action),
    }
}

/// Split a fractional delta into the whole pixels or notches to emit now,
/// keeping the remainder for the next call.
///
/// Relative motion and scroll deltas are fractional; both XTest and SendInput
/// take integers. Clamping keeps a single Command from turning into thousands
/// of OS events after a stall.
pub(crate) fn take_whole(accumulator: &mut f64, delta: f64, max: i32) -> i32 {
    *accumulator += delta;
    let whole = accumulator.trunc();
    *accumulator -= whole;
    whole.clamp(-f64::from(max), f64::from(max)) as i32
}

#[cfg(test)]
mod tests {
    use super::take_whole;

    #[test]
    fn fractional_deltas_keep_their_remainder() {
        let mut rest = 0.0;

        assert_eq!(take_whole(&mut rest, 0.4, 100), 0);
        assert_eq!(take_whole(&mut rest, 0.4, 100), 0);
        assert_eq!(take_whole(&mut rest, 0.4, 100), 1);
        assert!((rest - 0.2).abs() < 1e-9, "rest was {rest}");
    }

    #[test]
    fn negative_deltas_round_towards_zero_and_accumulate() {
        let mut rest = 0.0;

        assert_eq!(take_whole(&mut rest, -0.6, 100), 0);
        assert_eq!(take_whole(&mut rest, -0.6, 100), -1);
        assert!((rest + 0.2).abs() < 1e-9, "rest was {rest}");
    }

    #[test]
    fn one_command_cannot_flood_the_os_with_events() {
        let mut rest = 0.0;

        assert_eq!(take_whole(&mut rest, 10_000.0, 20), 20);
        assert_eq!(take_whole(&mut rest, -10_000.0, 20), -20);
    }
}

pub mod fake;
pub(crate) mod keymap;
pub mod select;
pub mod wayland;
mod wheel;

#[cfg(windows)]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod x11;

pub use fake::FakeBackend;
pub use select::{
    BackendChoice, BackendKind, Environment, Platform, Selection, SessionType, choose, decide,
    resolve,
};
