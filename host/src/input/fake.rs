//! A thread-safe recorder used by tests as the **Input backend**.

use std::sync::Mutex;

use crate::proto::{MediaAction, MouseButton};

use super::{Capabilities, Command, InputBackend, InputResult};

/// Records every Command it receives, in order.
#[derive(Debug, Default)]
pub struct FakeBackend {
    commands: Mutex<Vec<Command>>,
}

impl FakeBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// A snapshot of the ordered Command stream.
    pub fn commands(&self) -> Vec<Command> {
        self.commands.lock().expect("fake backend lock").clone()
    }

    /// Forget everything recorded so far.
    pub fn clear(&self) {
        self.commands.lock().expect("fake backend lock").clear();
    }

    fn record(&self, command: Command) {
        self.commands
            .lock()
            .expect("fake backend lock")
            .push(command);
    }
}

impl InputBackend for FakeBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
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
}
