//! The **Input backend** seam: Commands in, operating-system input out.
//!
//! A Session turns wire messages into [`Command`]s and hands them to one
//! backend. Platform backends (SendInput, XTest, uinput) arrive in later
//! slices; this module defines the contract they implement.

use std::fmt;

use crate::proto::{MediaAction, MouseButton};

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

/// The result of realizing one Command.
pub type InputResult = Result<(), InputError>;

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

/// A backend that accepts and discards Commands.
///
/// The Host CLI uses it until the platform backends land; it still reports the
/// capabilities of a fully featured backend so the Session can be exercised.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullBackend;

impl InputBackend for NullBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
    }

    fn move_pointer(&self, _dx: f64, _dy: f64) -> InputResult {
        Ok(())
    }

    fn button(&self, _button: MouseButton, _down: bool) -> InputResult {
        Ok(())
    }

    fn scroll(&self, _dx: f64, _dy: f64, _finish: bool) -> InputResult {
        Ok(())
    }

    fn key(&self, _code: u32, _down: bool) -> InputResult {
        Ok(())
    }

    fn text(&self, _text: &str) -> InputResult {
        Ok(())
    }

    fn media(&self, _action: MediaAction) -> InputResult {
        Ok(())
    }
}

pub mod fake;

pub use fake::FakeBackend;
