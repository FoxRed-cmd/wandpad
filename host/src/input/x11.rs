//! X11 **Input backend** through the XTEST extension.
//!
//! Thin adapter: connection setup, capability reporting and the mechanical
//! conversion of fractional Commands into X11 requests. On a Wayland session
//! XTest only reaches X11/XWayland clients; native Wayland injection is the
//! uinput backend (#13).

use std::sync::Mutex;

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto;
use x11rb::protocol::xtest::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::proto::{MediaAction, MouseButton};

use super::{Capabilities, InputBackend, InputError, InputResult, take_whole};

/// X11 wheel buttons, one notch per press/release pair.
const WHEEL_UP: u8 = 4;
const WHEEL_DOWN: u8 = 5;
const WHEEL_LEFT: u8 = 6;
const WHEEL_RIGHT: u8 = 7;

/// XTest motion `detail` value for relative coordinates.
const RELATIVE: u8 = 1;

/// One Command may emit at most this many wheel notches.
const MAX_NOTCHES: i32 = 32;

/// The XTest backend for one X11 display.
#[derive(Debug)]
pub struct X11Backend {
    connection: RustConnection,
    root: xproto::Window,
    motion: Mutex<[f64; 2]>,
    scroll: Mutex<[f64; 2]>,
}

impl X11Backend {
    /// Connect to `$DISPLAY` and check that XTEST is available.
    pub fn new() -> Result<Self, InputError> {
        let (connection, screen_num) = x11rb::connect(None).map_err(|error| {
            InputError::new(format!("cannot connect to the X11 display: {error}"))
        })?;

        if connection
            .extension_information(xtest::X11_EXTENSION_NAME)
            .map_err(|error| InputError::new(format!("cannot query the XTEST extension: {error}")))?
            .is_none()
        {
            return Err(InputError::new(
                "the X server does not provide the XTEST extension",
            ));
        }
        let root = connection.setup().roots[screen_num].root;

        Ok(Self {
            connection,
            root,
            motion: Mutex::new([0.0; 2]),
            scroll: Mutex::new([0.0; 2]),
        })
    }

    fn fake(&self, type_: u8, detail: u8, x: i16, y: i16) -> InputResult {
        self.connection
            .xtest_fake_input(type_, detail, 0, self.root, x, y, 0)
            .map_err(|error| InputError::new(format!("XTEST request failed: {error}")))?;
        self.connection
            .flush()
            .map_err(|error| InputError::new(format!("cannot flush the X11 connection: {error}")))
    }

    fn wheel(&self, button: u8, notches: i32) -> InputResult {
        for _ in 0..notches {
            self.fake(xproto::BUTTON_PRESS_EVENT, button, 0, 0)?;
            self.fake(xproto::BUTTON_RELEASE_EVENT, button, 0, 0)?;
        }
        Ok(())
    }
}

impl InputBackend for X11Backend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            mouse: true,
            keyboard: false,
            media: false,
        }
    }

    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult {
        let (x, y) = {
            let mut rest = self.motion.lock().expect("x11 motion accumulator");
            (
                take_whole(&mut rest[0], dx, i16::MAX.into()),
                take_whole(&mut rest[1], dy, i16::MAX.into()),
            )
        };
        if x == 0 && y == 0 {
            return Ok(());
        }
        self.fake(xproto::MOTION_NOTIFY_EVENT, RELATIVE, x as i16, y as i16)
    }

    fn button(&self, button: MouseButton, down: bool) -> InputResult {
        let detail = match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
        };
        let type_ = if down {
            xproto::BUTTON_PRESS_EVENT
        } else {
            xproto::BUTTON_RELEASE_EVENT
        };
        self.fake(type_, detail, 0, 0)
    }

    fn scroll(&self, dx: f64, dy: f64, _finish: bool) -> InputResult {
        let (vertical, horizontal) = {
            let mut rest = self.scroll.lock().expect("x11 scroll accumulator");
            (
                take_whole(&mut rest[1], dy, MAX_NOTCHES),
                take_whole(&mut rest[0], dx, MAX_NOTCHES),
            )
        };

        // Protocol direction: positive dy follows the finger down and positive
        // dx follows it right, i.e. content scrolls down/right. X11 wheel
        // buttons are named by the direction the wheel turns, so positive dy
        // is button 5 (down) and positive dx is button 7 (right).
        if vertical > 0 {
            self.wheel(WHEEL_DOWN, vertical)?;
        } else if vertical < 0 {
            self.wheel(WHEEL_UP, -vertical)?;
        }
        if horizontal > 0 {
            self.wheel(WHEEL_RIGHT, horizontal)?;
        } else if horizontal < 0 {
            self.wheel(WHEEL_LEFT, -horizontal)?;
        }
        Ok(())
    }

    fn key(&self, _code: u32, _down: bool) -> InputResult {
        Err(InputError::new(
            "keyboard injection is not part of the X11 M0 backend",
        ))
    }

    fn text(&self, _text: &str) -> InputResult {
        Err(InputError::new(
            "text injection is not part of the X11 M0 backend",
        ))
    }

    fn media(&self, _action: MediaAction) -> InputResult {
        Err(InputError::new(
            "media injection is not part of the X11 M0 backend",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Manual check against a live display: it moves the pointer, so it is
    /// ignored in CI. The two moves cancel out, leaving the cursor where it
    /// started.
    #[test]
    #[ignore = "needs a live X11 display and moves the pointer"]
    fn connects_and_realizes_relative_motion() {
        let backend = X11Backend::new().expect("connect to the X11 display");
        assert!(backend.capabilities().mouse);
        backend.move_pointer(4.0, 0.0).expect("move right");
        backend.move_pointer(-4.0, 0.0).expect("move back");
    }
}
