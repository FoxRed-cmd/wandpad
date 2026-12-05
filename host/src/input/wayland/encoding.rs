//! Pure evdev/uinput event encoding.
//!
//! These helpers turn **Commands** into the `(type, code, value)` records a
//! virtual device emits. They depend on no device, display or OS handle, so
//! the direction and layout mappings are unit-tested on every CI platform.
//! The real `/dev/uinput` writer in [`super::uinput`] is a thin adapter over
//! this module.

use crate::proto::{MediaAction, MouseButton};

/// One evdev event ready for `InputEvent::new`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedEvent {
    pub event_type: u16,
    pub code: u16,
    pub value: i32,
}

/// Which virtual device an encoded batch belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Pointer,
    Keyboard,
    Media,
}

/// A batch for one virtual device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    pub device: Device,
    pub events: Vec<EncodedEvent>,
}

impl Encoded {
    fn new(device: Device, events: Vec<EncodedEvent>) -> Self {
        Self { device, events }
    }
}

/// Linux input event types.
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;

/// Relative axes.
pub const REL_X: u16 = 0x00;
pub const REL_Y: u16 = 0x01;
pub const REL_HWHEEL: u16 = 0x06;
pub const REL_WHEEL: u16 = 0x08;

/// The highest valid Linux key code (`KEY_MAX` in `input-event-codes.h`).
///
/// `evdev` 0.13 does not re-export this boundary, so it lives here once for
/// both the declarable keyboard range and the wire-level validator.
pub const KEY_MAX: u16 = 0x2ff;

/// The Linux `BTN_*` block. These are pointer/gamepad codes, not keyboard keys.
const BTN_FIRST: u16 = 0x100;
const BTN_LAST: u16 = 0x151;

/// Mouse buttons.
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;

/// Whether an evdev code is a keyboard key this backend can declare and emit.
///
/// Reserved code 0, codes above `KEY_MAX`, and the `BTN_*` block are rejected:
/// the kernel silently drops them for a keyboard device, so accepting them
/// would report success while injecting nothing.
pub fn is_keyboard_code(code: u16) -> bool {
    (1..=KEY_MAX).contains(&code) && !(BTN_FIRST..=BTN_LAST).contains(&code)
}

/// Keyboard key codes used by the layout and media mappings.
pub const KEY_1: u16 = 2;
pub const KEY_2: u16 = 3;
pub const KEY_3: u16 = 4;
pub const KEY_4: u16 = 5;
pub const KEY_5: u16 = 6;
pub const KEY_6: u16 = 7;
pub const KEY_7: u16 = 8;
pub const KEY_8: u16 = 9;
pub const KEY_9: u16 = 10;
pub const KEY_0: u16 = 11;
pub const KEY_MINUS: u16 = 12;
pub const KEY_EQUAL: u16 = 13;
pub const KEY_TAB: u16 = 15;
pub const KEY_LEFTBRACE: u16 = 26;
pub const KEY_RIGHTBRACE: u16 = 27;
pub const KEY_ENTER: u16 = 28;
pub const KEY_A: u16 = 30;

/// Evdev codes for `a`..=`z`, in alphabetical order.
///
/// Linux assigns letter codes by physical key position, not alphabetically,
/// so a lookup table is the only correct compact mapping (for example
/// `KEY_A` is 30 but `KEY_B` is 48).
const LETTER_CODES: [u16; 26] = [
    KEY_A, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
    45, 21, 44,
];
pub const KEY_SEMICOLON: u16 = 39;
pub const KEY_APOSTROPHE: u16 = 40;
pub const KEY_GRAVE: u16 = 41;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_BACKSLASH: u16 = 43;
pub const KEY_COMMA: u16 = 51;
pub const KEY_DOT: u16 = 52;
pub const KEY_SLASH: u16 = 53;
pub const KEY_SPACE: u16 = 57;

/// Consumer-control key codes.
pub const KEY_MUTE: u16 = 113;
pub const KEY_VOLUMEDOWN: u16 = 114;
pub const KEY_VOLUMEUP: u16 = 115;
pub const KEY_NEXTSONG: u16 = 163;
pub const KEY_PLAYPAUSE: u16 = 164;
pub const KEY_PREVIOUSSONG: u16 = 165;

fn key(code: u16, down: bool) -> EncodedEvent {
    EncodedEvent {
        event_type: EV_KEY,
        code,
        value: i32::from(down),
    }
}

/// Relative pointer motion in desktop pixels.
///
/// Zero axes are omitted; both are omitted for a no-op.
pub fn motion(dx: i32, dy: i32) -> Encoded {
    let mut events = Vec::new();
    if dx != 0 {
        events.push(EncodedEvent {
            event_type: EV_REL,
            code: REL_X,
            value: dx,
        });
    }
    if dy != 0 {
        events.push(EncodedEvent {
            event_type: EV_REL,
            code: REL_Y,
            value: dy,
        });
    }
    Encoded::new(Device::Pointer, events)
}

/// One mouse button transition.
pub fn button(button: MouseButton, down: bool) -> Encoded {
    let code = match button {
        MouseButton::Left => BTN_LEFT,
        MouseButton::Right => BTN_RIGHT,
        MouseButton::Middle => BTN_MIDDLE,
    };
    Encoded::new(Device::Pointer, vec![key(code, down)])
}

/// Wheel notches.
///
/// Protocol scroll is positive down/right (the content follows the finger).
/// evdev `REL_WHEEL` is positive up, so the vertical sign flips;
/// `REL_HWHEEL` is positive right and keeps the protocol sign.
pub fn wheel(vertical: i32, horizontal: i32) -> Encoded {
    let mut events = Vec::new();
    if vertical != 0 {
        events.push(EncodedEvent {
            event_type: EV_REL,
            code: REL_WHEEL,
            value: -vertical,
        });
    }
    if horizontal != 0 {
        events.push(EncodedEvent {
            event_type: EV_REL,
            code: REL_HWHEEL,
            value: horizontal,
        });
    }
    Encoded::new(Device::Pointer, events)
}

/// One evdev-style key transition from the wire protocol.
pub fn key_event(code: u32, down: bool) -> Result<Encoded, String> {
    let code = u16::try_from(code)
        .map_err(|_| format!("evdev key code {code} does not fit in 16 bits"))?;
    if !is_keyboard_code(code) {
        return Err(format!(
            "evdev key code {code} is not a keyboard key: use 1..={KEY_MAX}, \
             excluding the BTN_* pointer range; the virtual keyboard would drop it"
        ));
    }
    Ok(Encoded::new(Device::Keyboard, vec![key(code, down)]))
}

/// Release the modifier a failed `text` batch may have pressed.
///
/// The current text mapping only presses `KEY_LEFTSHIFT`, so a failed batch
/// needs exactly this cleanup to avoid a stuck Shift.
pub fn modifier_release() -> Encoded {
    Encoded::new(Device::Keyboard, vec![key(KEY_LEFTSHIFT, false)])
}

/// A media key press and release.
pub fn media(action: MediaAction) -> Encoded {
    let code = match action {
        MediaAction::PlayPause => KEY_PLAYPAUSE,
        MediaAction::Next => KEY_NEXTSONG,
        MediaAction::Prev => KEY_PREVIOUSSONG,
        MediaAction::VolumeUp => KEY_VOLUMEUP,
        MediaAction::VolumeDown => KEY_VOLUMEDOWN,
        MediaAction::Mute => KEY_MUTE,
    };
    Encoded::new(Device::Media, vec![key(code, true), key(code, false)])
}

/// The layout a `text` Command is mapped through.
///
/// Only `us` is implemented in this slice. The xkbcommon mapping for the
/// configured Host layout and full Unicode arrive with #14/#15.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Us,
}

/// Resolve the configured Host layout name, or explain why text is unavailable.
pub fn layout(name: &str) -> Result<Layout, String> {
    match name.to_ascii_lowercase().as_str() {
        "us" | "en" => Ok(Layout::Us),
        other => Err(format!(
            "text injection currently supports only the `us` layout; \
             the Host layout is `{other}` and mapped text arrives with #14/#15"
        )),
    }
}

/// A character that has no key on the supported layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub char);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "uinput text cannot type {:?} with layout-mapped keycodes; \
             full Unicode arrives with #14/#15",
            self.0
        )
    }
}

impl std::error::Error for Unsupported {}

/// Keycode and Shift state for one printable US-layout character.
fn us_key(ch: char) -> Option<(u16, bool)> {
    let unshifted = match ch {
        'a'..='z' => {
            let code = LETTER_CODES[usize::from(ch as u8 - b'a')];
            return Some((code, false));
        }
        '0' => KEY_0,
        '1' => KEY_1,
        '2' => KEY_2,
        '3' => KEY_3,
        '4' => KEY_4,
        '5' => KEY_5,
        '6' => KEY_6,
        '7' => KEY_7,
        '8' => KEY_8,
        '9' => KEY_9,
        '-' => KEY_MINUS,
        '=' => KEY_EQUAL,
        '[' => KEY_LEFTBRACE,
        ']' => KEY_RIGHTBRACE,
        ';' => KEY_SEMICOLON,
        '\'' => KEY_APOSTROPHE,
        '`' => KEY_GRAVE,
        '\\' => KEY_BACKSLASH,
        ',' => KEY_COMMA,
        '.' => KEY_DOT,
        '/' => KEY_SLASH,
        ' ' => KEY_SPACE,
        '\n' => KEY_ENTER,
        '\t' => KEY_TAB,
        _ => return None,
    };
    Some((unshifted, false))
}

/// Keycode and Shift state for a US-layout character, including Shift pairs.
fn us_character(ch: char) -> Option<(u16, bool)> {
    if let Some(mapped) = us_key(ch) {
        return Some(mapped);
    }
    let (code, _) = match ch {
        'A'..='Z' => us_key(ch.to_ascii_lowercase())?,
        '!' => (KEY_1, false),
        '@' => (KEY_2, false),
        '#' => (KEY_3, false),
        '$' => (KEY_4, false),
        '%' => (KEY_5, false),
        '^' => (KEY_6, false),
        '&' => (KEY_7, false),
        '*' => (KEY_8, false),
        '(' => (KEY_9, false),
        ')' => (KEY_0, false),
        '_' => (KEY_MINUS, false),
        '+' => (KEY_EQUAL, false),
        '{' => (KEY_LEFTBRACE, false),
        '}' => (KEY_RIGHTBRACE, false),
        ':' => (KEY_SEMICOLON, false),
        '"' => (KEY_APOSTROPHE, false),
        '~' => (KEY_GRAVE, false),
        '|' => (KEY_BACKSLASH, false),
        '<' => (KEY_COMMA, false),
        '>' => (KEY_DOT, false),
        '?' => (KEY_SLASH, false),
        _ => return None,
    };
    Some((code, true))
}

/// Encode a string as layout keycodes, with Shift pressed per character.
///
/// The whole string is validated first, so an unsupported character cannot
/// leave half of a text Command typed.
pub fn text(text: &str, layout: Layout) -> Result<Encoded, Unsupported> {
    let Layout::Us = layout;
    let mut mapped = Vec::with_capacity(text.chars().count());
    for ch in text.chars() {
        let Some((code, shift)) = us_character(ch) else {
            return Err(Unsupported(ch));
        };
        mapped.push((code, shift));
    }

    let mut events = Vec::with_capacity(mapped.len() * 4);
    for (code, shift) in mapped {
        if shift {
            events.push(key(KEY_LEFTSHIFT, true));
        }
        events.push(key(code, true));
        events.push(key(code, false));
        if shift {
            events.push(key(KEY_LEFTSHIFT, false));
        }
    }
    Ok(Encoded::new(Device::Keyboard, events))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: u16, code: u16, value: i32) -> EncodedEvent {
        EncodedEvent {
            event_type,
            code,
            value,
        }
    }

    #[test]
    fn motion_is_relative_and_omits_zero_axes() {
        assert_eq!(
            motion(3, -2),
            Encoded::new(
                Device::Pointer,
                vec![event(EV_REL, REL_X, 3), event(EV_REL, REL_Y, -2)]
            )
        );
        assert_eq!(motion(0, 0), Encoded::new(Device::Pointer, vec![]));
        assert_eq!(
            motion(0, 5),
            Encoded::new(Device::Pointer, vec![event(EV_REL, REL_Y, 5)])
        );
    }

    #[test]
    fn buttons_map_to_evdev_pointer_buttons() {
        assert_eq!(
            button(MouseButton::Left, true),
            Encoded::new(Device::Pointer, vec![event(EV_KEY, BTN_LEFT, 1)])
        );
        assert_eq!(
            button(MouseButton::Right, false),
            Encoded::new(Device::Pointer, vec![event(EV_KEY, BTN_RIGHT, 0)])
        );
        assert_eq!(
            button(MouseButton::Middle, true),
            Encoded::new(Device::Pointer, vec![event(EV_KEY, BTN_MIDDLE, 1)])
        );
    }

    #[test]
    fn scroll_down_and_right_follow_the_finger() {
        // evdev REL_WHEEL is positive up, so positive protocol dy is negative.
        assert_eq!(
            wheel(2, 0),
            Encoded::new(Device::Pointer, vec![event(EV_REL, REL_WHEEL, -2)])
        );
        assert_eq!(
            wheel(-3, 0),
            Encoded::new(Device::Pointer, vec![event(EV_REL, REL_WHEEL, 3)])
        );
        assert_eq!(
            wheel(0, 4),
            Encoded::new(Device::Pointer, vec![event(EV_REL, REL_HWHEEL, 4)])
        );
        assert_eq!(
            wheel(1, -2),
            Encoded::new(
                Device::Pointer,
                vec![event(EV_REL, REL_WHEEL, -1), event(EV_REL, REL_HWHEEL, -2)]
            )
        );
    }

    #[test]
    fn keycodes_pass_through_as_evdev_key_events() {
        assert_eq!(
            key_event(30, true).unwrap(),
            Encoded::new(Device::Keyboard, vec![event(EV_KEY, KEY_A, 1)])
        );
        assert_eq!(
            key_event(30, false).unwrap(),
            Encoded::new(Device::Keyboard, vec![event(EV_KEY, KEY_A, 0)])
        );
        assert_eq!(
            key_event(u32::from(KEY_MAX), true)
                .unwrap()
                .events
                .as_slice(),
            &[event(EV_KEY, KEY_MAX, 1)]
        );
        assert!(key_event(u32::from(u16::MAX) + 1, true).is_err());
    }

    #[test]
    fn out_of_range_and_button_codes_are_rejected_instead_of_succeeding_silently() {
        for code in [
            0,
            u32::from(KEY_MAX) + 1,
            u32::from(u16::MAX),
            u32::from(BTN_LEFT),
        ] {
            let error = key_event(code, true).expect_err("code must be rejected");
            assert!(error.contains("not a keyboard key"), "code {code}: {error}");
        }
    }

    #[test]
    fn the_declarable_keyboard_range_matches_the_validator() {
        assert!(is_keyboard_code(1));
        assert!(is_keyboard_code(KEY_MAX));
        assert!(!is_keyboard_code(0));
        assert!(!is_keyboard_code(BTN_FIRST));
        assert!(!is_keyboard_code(BTN_LAST));
        assert!(!is_keyboard_code(KEY_MAX + 1));
    }

    #[test]
    fn every_ascii_letter_maps_to_its_evdev_code() {
        // From linux/input-event-codes.h, alphabetical by character. These
        // are not contiguous: KEY_A is 30 but KEY_B is 48.
        let expected = [
            ('a', 30),
            ('b', 48),
            ('c', 46),
            ('d', 32),
            ('e', 18),
            ('f', 33),
            ('g', 34),
            ('h', 35),
            ('i', 23),
            ('j', 36),
            ('k', 37),
            ('l', 38),
            ('m', 50),
            ('n', 49),
            ('o', 24),
            ('p', 25),
            ('q', 16),
            ('r', 19),
            ('s', 31),
            ('t', 20),
            ('u', 22),
            ('v', 47),
            ('w', 17),
            ('x', 45),
            ('y', 21),
            ('z', 44),
        ];
        assert_eq!(expected.len(), 26);
        for (letter, key) in expected {
            let (code, shift) = us_key(letter).expect("a lowercase letter");
            assert_eq!(code, key, "{letter}");
            assert!(!shift, "{letter} is unshifted");

            let (upper_code, upper_shift) =
                us_character(letter.to_ascii_uppercase()).expect("an uppercase letter");
            assert_eq!(upper_code, code, "{letter}");
            assert!(upper_shift, "{letter} needs Shift");
        }
    }

    #[test]
    fn media_actions_press_and_release_the_consumer_key() {
        for (action, code) in [
            (MediaAction::PlayPause, KEY_PLAYPAUSE),
            (MediaAction::Next, KEY_NEXTSONG),
            (MediaAction::Prev, KEY_PREVIOUSSONG),
            (MediaAction::VolumeUp, KEY_VOLUMEUP),
            (MediaAction::VolumeDown, KEY_VOLUMEDOWN),
            (MediaAction::Mute, KEY_MUTE),
        ] {
            assert_eq!(
                media(action),
                Encoded::new(
                    Device::Media,
                    vec![event(EV_KEY, code, 1), event(EV_KEY, code, 0)]
                )
            );
        }
    }

    #[test]
    fn text_types_plain_ascii_without_shift() {
        assert_eq!(
            text("hi", Layout::Us).unwrap(),
            Encoded::new(
                Device::Keyboard,
                vec![
                    event(EV_KEY, LETTER_CODES[7], 1),
                    event(EV_KEY, LETTER_CODES[7], 0),
                    event(EV_KEY, LETTER_CODES[8], 1),
                    event(EV_KEY, LETTER_CODES[8], 0),
                ]
            )
        );
    }

    #[test]
    fn text_presses_shift_only_for_shifted_characters() {
        assert_eq!(
            text("A!", Layout::Us).unwrap(),
            Encoded::new(
                Device::Keyboard,
                vec![
                    event(EV_KEY, KEY_LEFTSHIFT, 1),
                    event(EV_KEY, KEY_A, 1),
                    event(EV_KEY, KEY_A, 0),
                    event(EV_KEY, KEY_LEFTSHIFT, 0),
                    event(EV_KEY, KEY_LEFTSHIFT, 1),
                    event(EV_KEY, KEY_1, 1),
                    event(EV_KEY, KEY_1, 0),
                    event(EV_KEY, KEY_LEFTSHIFT, 0),
                ]
            )
        );
    }

    #[test]
    fn text_handles_newline_tab_and_space() {
        assert_eq!(
            text("\n\t ", Layout::Us).unwrap().events,
            vec![
                event(EV_KEY, KEY_ENTER, 1),
                event(EV_KEY, KEY_ENTER, 0),
                event(EV_KEY, KEY_TAB, 1),
                event(EV_KEY, KEY_TAB, 0),
                event(EV_KEY, KEY_SPACE, 1),
                event(EV_KEY, KEY_SPACE, 0),
            ]
        );
    }

    #[test]
    fn unsupported_text_fails_before_typing_anything() {
        let error = text("ok привет", Layout::Us).unwrap_err();
        assert_eq!(error, Unsupported('п'));
        assert!(error.to_string().contains("#14/#15"));
    }

    #[test]
    fn only_the_us_layout_is_available_here() {
        assert_eq!(layout("us").unwrap(), Layout::Us);
        assert_eq!(layout("EN").unwrap(), Layout::Us);
        let error = layout("ru").unwrap_err();
        assert!(error.contains("`ru`"));
        assert!(error.contains("#14/#15"));
    }
}
