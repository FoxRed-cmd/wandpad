//! Windows **Input backend** through `SendInput`.
//!
//! Thin adapter: capability reporting and the mechanical conversion of
//! fractional Commands into `INPUT` records. Relative motion is requested with
//! `MOUSEEVENTF_MOVE`; the OS pointer acceleration still applies on top of the
//! Client's curve.

use std::mem::size_of;
use std::sync::Mutex;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};

use crate::proto::{MediaAction, MouseButton};

use super::keymap;
use super::unicode::{self, WindowsTextEvent};
use super::wheel::windows_scroll;
use super::{Capabilities, InputBackend, InputError, InputResult, MAX_NOTCHES, take_whole};

/// One keyboard transition's `SendInput` intent.
///
/// A scan-code stroke lets the active Windows layout translate the physical
/// key; a virtual-key stroke is used for media keys, which have no scan code
/// in the evdev table.
#[derive(Debug, Clone, Copy)]
enum KeyStroke {
    Scan { scan: u16, extended: bool },
    Virtual { vk: u16, extended: bool },
}

impl KeyStroke {
    fn extended(self) -> bool {
        match self {
            Self::Scan { extended, .. } | Self::Virtual { extended, .. } => extended,
        }
    }
}

/// Unicode typing is flushed in batches of about this many `INPUT` records.
///
/// The limit is not a hard OS maximum; it keeps one `text` Command from
/// building one huge input array (the desktop input queue is also bounded) and
/// lets a long paste make progress before the next batch. A surrogate pair is
/// always added whole, so a batch can never split it.
const TEXT_BATCH_INPUTS: usize = 128;

/// One keyboard transition as a `SendInput` record.
fn key_input(stroke: KeyStroke, down: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    let (vk, scan) = match stroke {
        KeyStroke::Scan { scan, .. } => {
            flags |= KEYEVENTF_SCANCODE;
            (0, scan)
        }
        KeyStroke::Virtual { vk, .. } => (vk, 0),
    };
    if stroke.extended() {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// One UTF-16 code unit typed through `KEYEVENTF_UNICODE`.
///
/// Windows takes the code unit in `wScan` and ignores the layout, which is
/// what makes mixed RU/EN and emoji possible at all. A character outside the
/// BMP arrives as its high surrogate followed by its low surrogate.
fn unicode_input(unit: u16, down: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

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

    /// One keyboard transition. Scan-code injection is the default so the
    /// active Windows layout translates the physical key; media keys use
    /// their virtual-key code instead.
    fn keyboard(&self, stroke: KeyStroke, down: bool) -> InputResult {
        self.send(&[key_input(stroke, down)])
    }

    /// Type one whole string through `KEYEVENTF_UNICODE`.
    ///
    /// The text is planned first and then sent in order in bounded batches; a
    /// `SendInput` that accepts only part of a batch is an error, never a
    /// silent drop. The error frame reaches the Client through the injection
    /// worker while the Session stays open.
    fn type_text(&self, text: &str) -> InputResult {
        let mut batch: Vec<INPUT> = Vec::with_capacity(TEXT_BATCH_INPUTS);
        for event in unicode::windows_events(text) {
            match event {
                WindowsTextEvent::Unit(unit) => {
                    batch.push(unicode_input(unit, true));
                    batch.push(unicode_input(unit, false));
                }
                WindowsTextEvent::Control(control) => {
                    let stroke = KeyStroke::Scan {
                        scan: control.windows_scan(),
                        extended: false,
                    };
                    batch.push(key_input(stroke, true));
                    batch.push(key_input(stroke, false));
                }
            }
            if batch.len() >= TEXT_BATCH_INPUTS {
                self.send(&batch)?;
                batch.clear();
            }
        }
        if !batch.is_empty() {
            self.send(&batch)?;
        }
        Ok(())
    }
}

impl InputBackend for WindowsBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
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

        for event in windows_scroll(vertical, horizontal) {
            let flags = if event.horizontal {
                MOUSEEVENTF_HWHEEL
            } else {
                MOUSEEVENTF_WHEEL
            };
            self.mouse(0, 0, event.delta as u32, flags)?;
        }
        Ok(())
    }

    fn key(&self, code: u32, down: bool) -> InputResult {
        let mapped = keymap::windows_key(code).map_err(InputError::new)?;
        self.keyboard(
            KeyStroke::Scan {
                scan: mapped.scan,
                extended: mapped.extended,
            },
            down,
        )
    }

    fn text(&self, text: &str) -> InputResult {
        self.type_text(text)
    }

    fn media(&self, action: MediaAction) -> InputResult {
        let mapped = keymap::windows_media_key(action);
        let stroke = KeyStroke::Virtual {
            vk: mapped.vk,
            extended: mapped.extended,
        };
        self.keyboard(stroke, true)?;
        self.keyboard(stroke, false)
    }
}
