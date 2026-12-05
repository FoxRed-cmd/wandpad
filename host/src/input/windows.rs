//! Windows **Input backend** through `SendInput`.
//!
//! Thin adapter: capability reporting and the mechanical conversion of
//! fractional Commands into `INPUT` records. Relative motion is requested with
//! `MOUSEEVENTF_MOVE`; the OS pointer acceleration still applies on top of the
//! Client's curve.

use std::mem::size_of;
use std::sync::Mutex;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
};

use crate::proto::{MediaAction, MouseButton};

use super::{Capabilities, InputBackend, InputError, InputResult, take_whole};

/// One wheel notch in Windows' `mouseData` units.
const WHEEL_DELTA: i32 = 120;

/// One Command may emit at most this many wheel notches per axis.
const MAX_NOTCHES: i32 = 32;

/// The `SendInput` backend.
#[derive(Debug, Default)]
pub struct WindowsBackend {
    motion: Mutex<[f64; 2]>,
    scroll: Mutex<[f64; 2]>,
}

impl WindowsBackend {
    pub fn new() -> Self {
        Self::default()
    }

    fn send(&self, inputs: &[INPUT]) -> InputResult {
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err(InputError::new(format!(
                "SendInput accepted {sent} of {} events",
                inputs.len()
            )))
        }
    }

    fn mouse(
        &self,
        dx: i32,
        dy: i32,
        data: u32,
        flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
    ) -> InputResult {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        self.send(&[input])
    }
}

impl InputBackend for WindowsBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            mouse: true,
            keyboard: false,
            media: false,
        }
    }

    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult {
        let (x, y) = {
            let mut rest = self.motion.lock().expect("windows motion accumulator");
            (
                take_whole(&mut rest[0], dx, i32::MAX),
                take_whole(&mut rest[1], dy, i32::MAX),
            )
        };
        if x == 0 && y == 0 {
            return Ok(());
        }
        self.mouse(x, y, 0, MOUSEEVENTF_MOVE)
    }

    fn button(&self, button: MouseButton, down: bool) -> InputResult {
        let flags = match (button, down) {
            (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
            (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
            (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
            (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        };
        self.mouse(0, 0, 0, flags)
    }

    fn scroll(&self, dx: f64, dy: f64, _finish: bool) -> InputResult {
        let (vertical, horizontal) = {
            let mut rest = self.scroll.lock().expect("windows scroll accumulator");
            (
                take_whole(&mut rest[1], dy, MAX_NOTCHES),
                take_whole(&mut rest[0], dx, MAX_NOTCHES),
            )
        };

        // Protocol direction: positive dy follows the finger down and positive
        // dx follows it right. Windows reports wheel-up and wheel-right as
        // positive, so the vertical sign flips and the horizontal one does not.
        if vertical != 0 {
            let data = (-vertical * WHEEL_DELTA) as u32;
            self.mouse(0, 0, data, MOUSEEVENTF_WHEEL)?;
        }
        if horizontal != 0 {
            let data = (horizontal * WHEEL_DELTA) as u32;
            self.mouse(0, 0, data, MOUSEEVENTF_HWHEEL)?;
        }
        Ok(())
    }

    fn key(&self, _code: u32, _down: bool) -> InputResult {
        Err(InputError::new(
            "keyboard injection is not part of the Windows M0 backend",
        ))
    }

    fn text(&self, _text: &str) -> InputResult {
        Err(InputError::new(
            "text injection is not part of the Windows M0 backend",
        ))
    }

    fn media(&self, _action: MediaAction) -> InputResult {
        Err(InputError::new(
            "media injection is not part of the Windows M0 backend",
        ))
    }
}
