//! A recording sink used by tests and by the Host before platform backends land.

use std::sync::{Condvar, Mutex};

use crate::proto::{MediaAction, MouseButton};

use super::{Capabilities, Command, InputBackend, InputResult};

/// Records every Command it receives, in order.
///
/// The recorder can be switched off ([`FakeBackend::null`]); the backend then
/// accepts and discards Commands and reports no capabilities. A test can also
/// hold the recorder ([`FakeBackend::hold`]) to build a backlog in the
/// Session's bounded queue.
#[derive(Debug)]
pub struct FakeBackend {
    commands: Option<Mutex<Vec<Command>>>,
    capabilities: Capabilities,
    gate: Gate,
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    /// A recording backend that reports every capability.
    pub fn new() -> Self {
        Self {
            commands: Some(Mutex::new(Vec::new())),
            capabilities: Capabilities::ALL,
            gate: Gate::default(),
        }
    }

    /// A discarding backend that reports no capabilities.
    pub fn null() -> Self {
        Self {
            commands: None,
            capabilities: Capabilities::NONE,
            gate: Gate::default(),
        }
    }

    /// A recording backend that reports exactly `capabilities`.
    pub fn with_capabilities(capabilities: Capabilities) -> Self {
        Self {
            commands: Some(Mutex::new(Vec::new())),
            capabilities,
            gate: Gate::default(),
        }
    }

    /// A snapshot of the ordered Command stream.
    pub fn commands(&self) -> Vec<Command> {
        self.commands
            .as_ref()
            .map(|commands| commands.lock().expect("fake backend lock").clone())
            .unwrap_or_default()
    }

    /// Forget everything recorded so far.
    pub fn clear(&self) {
        if let Some(commands) = &self.commands {
            commands.lock().expect("fake backend lock").clear();
        }
    }

    /// Block injection until [`FakeBackend::resume`] is called.
    ///
    /// This lets an end-to-end test build a real backlog in the Session's
    /// bounded queue.
    pub fn hold(&self) {
        self.gate.close();
    }

    /// Allow injection to proceed again.
    pub fn resume(&self) {
        self.gate.open();
    }

    fn record(&self, command: Command) {
        let Some(commands) = &self.commands else {
            return;
        };
        self.gate.wait();
        commands.lock().expect("fake backend lock").push(command);
    }
}

/// A test-controlled gate in front of the recorder.
#[derive(Debug)]
struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            open: Mutex::new(true),
            changed: Condvar::new(),
        }
    }
}

impl Gate {
    fn wait(&self) {
        let mut open = self.open.lock().expect("fake backend gate");
        while !*open {
            open = self.changed.wait(open).expect("fake backend gate");
        }
    }

    fn close(&self) {
        *self.open.lock().expect("fake backend gate") = false;
    }

    fn open(&self) {
        *self.open.lock().expect("fake backend gate") = true;
        self.changed.notify_all();
    }
}

impl InputBackend for FakeBackend {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult {
        self.record(Command::Move { dx, dy });
        Ok(())
    }

    fn button(&self, button: MouseButton, down: bool) -> InputResult {
        self.record(Command::Button { button, down });
        Ok(())
    }

    fn scroll(&self, dx: f64, dy: f64, finish: bool) -> InputResult {
        self.record(Command::Scroll { dx, dy, finish });
        Ok(())
    }

    fn key(&self, code: u32, down: bool) -> InputResult {
        self.record(Command::Key { code, down });
        Ok(())
    }

    fn text(&self, text: &str) -> InputResult {
        self.record(Command::Text {
            text: text.to_owned(),
        });
        Ok(())
    }

    fn media(&self, action: MediaAction) -> InputResult {
        self.record(Command::Media { action });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_commands_in_the_order_they_are_realized() {
        let backend = FakeBackend::new();

        backend.move_pointer(1.5, -2.0).unwrap();
        backend.button(MouseButton::Left, true).unwrap();
        backend.key(30, true).unwrap();
        backend.text("hi").unwrap();
        backend.media(MediaAction::PlayPause).unwrap();

        assert_eq!(
            backend.commands(),
            vec![
                Command::Move { dx: 1.5, dy: -2.0 },
                Command::Button {
                    button: MouseButton::Left,
                    down: true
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
    fn the_null_variant_reports_no_capabilities_and_records_nothing() {
        let backend = FakeBackend::null();

        assert_eq!(backend.capabilities(), Capabilities::NONE);
        backend.move_pointer(1.0, 1.0).unwrap();
        backend.key(30, true).unwrap();
        assert!(backend.commands().is_empty());
    }
}
