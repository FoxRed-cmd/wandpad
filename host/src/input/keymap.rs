//! Pure evdev → platform key mapping shared by the X11 and Windows backends.
//!
//! The wire protocol carries evdev key codes (the Linux input-event codes).
//! X11 XTest wants X keycodes, Windows `SendInput` wants scan codes; both are
//! mechanical translations of the same physical key. Keeping the table here
//! means the mapping is unit-tested on every CI platform and an unknown code
//! fails loudly instead of injecting nothing.

use crate::proto::MediaAction;

/// A Windows scan code plus the extended-key flag `SendInput` needs.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsKey {
    pub scan: u16,
    pub extended: bool,
}

/// A Windows virtual-key code, used by the media keys rather than a scan code.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsMediaKey {
    pub vk: u16,
    pub extended: bool,
}

/// X11 keycodes are evdev codes plus this offset under the standard Linux
/// XKB mapping (`evdev` keycode + 8).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const X11_KEYCODE_OFFSET: u8 = 8;

/// One supported physical key: its evdev code, display name and Windows scan
/// code. The X11 keycode is derived with [`X11_KEYCODE_OFFSET`].
#[derive(Debug, Clone, Copy)]
struct KeyDef {
    evdev: u16,
    /// Read by the tests and available for diagnostics; the wire only has codes.
    #[allow(dead_code)]
    name: &'static str,
    scan: u16,
    extended: bool,
}

/// Scan-code-set-1 translation for every key this Host accepts. Codes are
/// evdev key codes; `scan` and `extended` are what `SendInput` needs.
const KEYS: &[KeyDef] = &[
    key(1, "Escape", 0x01, false),
    key(2, "1", 0x02, false),
    key(3, "2", 0x03, false),
    key(4, "3", 0x04, false),
    key(5, "4", 0x05, false),
    key(6, "5", 0x06, false),
    key(7, "6", 0x07, false),
    key(8, "7", 0x08, false),
    key(9, "8", 0x09, false),
    key(10, "9", 0x0A, false),
    key(11, "0", 0x0B, false),
    key(12, "Minus", 0x0C, false),
    key(13, "Equal", 0x0D, false),
    key(14, "Backspace", 0x0E, false),
    key(15, "Tab", 0x0F, false),
    key(16, "Q", 0x10, false),
    key(17, "W", 0x11, false),
    key(18, "E", 0x12, false),
    key(19, "R", 0x13, false),
    key(20, "T", 0x14, false),
    key(21, "Y", 0x15, false),
    key(22, "U", 0x16, false),
    key(23, "I", 0x17, false),
    key(24, "O", 0x18, false),
    key(25, "P", 0x19, false),
    key(26, "LeftBrace", 0x1A, false),
    key(27, "RightBrace", 0x1B, false),
    key(28, "Enter", 0x1C, false),
    key(29, "LeftCtrl", 0x1D, false),
    key(30, "A", 0x1E, false),
    key(31, "S", 0x1F, false),
    key(32, "D", 0x20, false),
    key(33, "F", 0x21, false),
    key(34, "G", 0x22, false),
    key(35, "H", 0x23, false),
    key(36, "J", 0x24, false),
    key(37, "K", 0x25, false),
    key(38, "L", 0x26, false),
    key(39, "Semicolon", 0x27, false),
    key(40, "Apostrophe", 0x28, false),
    key(41, "Grave", 0x29, false),
    key(42, "LeftShift", 0x2A, false),
    key(43, "Backslash", 0x2B, false),
    key(44, "Z", 0x2C, false),
    key(45, "X", 0x2D, false),
    key(46, "C", 0x2E, false),
    key(47, "V", 0x2F, false),
    key(48, "B", 0x30, false),
    key(49, "N", 0x31, false),
    key(50, "M", 0x32, false),
    key(51, "Comma", 0x33, false),
    key(52, "Dot", 0x34, false),
    key(53, "Slash", 0x35, false),
    key(54, "RightShift", 0x36, false),
    key(56, "LeftAlt", 0x38, false),
    key(57, "Space", 0x39, false),
    key(58, "CapsLock", 0x3A, false),
    key(59, "F1", 0x3B, false),
    key(60, "F2", 0x3C, false),
    key(61, "F3", 0x3D, false),
    key(62, "F4", 0x3E, false),
    key(63, "F5", 0x3F, false),
    key(64, "F6", 0x40, false),
    key(65, "F7", 0x41, false),
    key(66, "F8", 0x42, false),
    key(67, "F9", 0x43, false),
    key(68, "F10", 0x44, false),
    key(87, "F11", 0x57, false),
    key(88, "F12", 0x58, false),
    key(97, "RightCtrl", 0x1D, true),
    key(100, "RightAlt", 0x38, true),
    key(102, "Home", 0x47, true),
    key(103, "Up", 0x48, true),
    key(104, "PageUp", 0x49, true),
    key(105, "Left", 0x4B, true),
    key(106, "Right", 0x4D, true),
    key(107, "End", 0x4F, true),
    key(108, "Down", 0x50, true),
    key(109, "PageDown", 0x51, true),
    key(110, "Insert", 0x52, true),
    key(111, "Delete", 0x53, true),
    key(125, "LeftMeta", 0x5B, true),
    key(126, "RightMeta", 0x5C, true),
];

const fn key(evdev: u16, name: &'static str, scan: u16, extended: bool) -> KeyDef {
    KeyDef {
        evdev,
        name,
        scan,
        extended,
    }
}

fn lookup(code: u32) -> Option<&'static KeyDef> {
    let code = u16::try_from(code).ok()?;
    KEYS.iter().find(|definition| definition.evdev == code)
}

/// The human name of a supported evdev key code.
#[cfg(test)]
pub fn key_name(code: u32) -> Option<&'static str> {
    lookup(code).map(|definition| definition.name)
}

fn unsupported(code: u32, backend: &str) -> String {
    format!(
        "evdev key code {code} has no {backend} mapping; Wandpad supports letters, digits, \
         punctuation, Tab, Space, Enter, Escape, Backspace, Delete, CapsLock, arrows, \
         Home/End/PgUp/PgDn, Insert, F1-F12 and left/right Ctrl/Shift/Alt/Meta"
    )
}

/// The X11 XTest keycode for an evdev code.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn x11_keycode(code: u32) -> Result<u8, String> {
    let definition = lookup(code).ok_or_else(|| unsupported(code, "X11"))?;
    // The standard Linux XKB mapping keeps evdev keycodes 8 below X keycodes.
    u8::try_from(definition.evdev)
        .ok()
        .and_then(|evdev| evdev.checked_add(X11_KEYCODE_OFFSET))
        .ok_or_else(|| unsupported(code, "X11"))
}

/// The Windows scan code and extended flag for an evdev code.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_key(code: u32) -> Result<WindowsKey, String> {
    let definition = lookup(code).ok_or_else(|| unsupported(code, "Windows"))?;
    Ok(WindowsKey {
        scan: definition.scan,
        extended: definition.extended,
    })
}

/// The X11 keysym for a media action (XF86 keysyms).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn x11_media_keysym(action: MediaAction) -> u32 {
    match action {
        MediaAction::PlayPause => 0x1008_FF14,
        MediaAction::Next => 0x1008_FF17,
        MediaAction::Prev => 0x1008_FF16,
        MediaAction::VolumeUp => 0x1008_FF13,
        MediaAction::VolumeDown => 0x1008_FF11,
        MediaAction::Mute => 0x1008_FF12,
    }
}

/// The Windows virtual-key code for a media action.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_media_key(action: MediaAction) -> WindowsMediaKey {
    let vk = match action {
        MediaAction::PlayPause => 0xB3,
        MediaAction::Next => 0xB0,
        MediaAction::Prev => 0xB1,
        MediaAction::VolumeUp => 0xAF,
        MediaAction::VolumeDown => 0xAE,
        MediaAction::Mute => 0xAD,
    };
    WindowsMediaKey { vk, extended: true }
}

/// Find the first X keycode carrying `keysym` in a `GetKeyboardMapping` reply.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn find_keysym_keycode(
    keysyms: &[u32],
    per_keycode: u8,
    first_keycode: u8,
    keysym: u32,
) -> Option<u8> {
    let per_keycode = usize::from(per_keycode);
    if per_keycode == 0 {
        return None;
    }
    keysyms
        .chunks(per_keycode)
        .enumerate()
        .find_map(|(index, keycode_keysyms)| {
            if keycode_keysyms.contains(&keysym) {
                u8::try_from(usize::from(first_keycode) + index).ok()
            } else {
                None
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_map_to_the_evdev_x11_offset() {
        // Independent literals from linux/input-event-codes.h and the standard
        // XKB evdev+8 keycode mapping.
        for (name, code, x11) in [("Q", 16, 24), ("A", 30, 38), ("Z", 44, 52), ("M", 50, 58)] {
            assert_eq!(key_name(code), Some(name));
            assert_eq!(x11_keycode(code).unwrap(), x11, "{name}");
        }
    }

    #[test]
    fn digits_and_punctuation_map() {
        for (name, code, x11) in [
            ("1", 2, 10),
            ("0", 11, 19),
            ("Minus", 12, 20),
            ("Equal", 13, 21),
            ("LeftBrace", 26, 34),
            ("RightBrace", 27, 35),
            ("Semicolon", 39, 47),
            ("Apostrophe", 40, 48),
            ("Grave", 41, 49),
            ("Backslash", 43, 51),
            ("Comma", 51, 59),
            ("Dot", 52, 60),
            ("Slash", 53, 61),
        ] {
            assert_eq!(key_name(code), Some(name));
            assert_eq!(x11_keycode(code).unwrap(), x11, "{name}");
        }
    }

    #[test]
    fn control_navigation_and_function_keys_map() {
        for (name, code) in [
            ("Escape", 1),
            ("Backspace", 14),
            ("Tab", 15),
            ("Enter", 28),
            ("Space", 57),
            ("Delete", 111),
            ("Insert", 110),
            ("Home", 102),
            ("End", 107),
            ("PageUp", 104),
            ("PageDown", 109),
            ("Left", 105),
            ("Right", 106),
            ("Up", 103),
            ("Down", 108),
            ("F1", 59),
            ("F10", 68),
            ("F11", 87),
            ("F12", 88),
        ] {
            assert_eq!(key_name(code), Some(name));
            assert_eq!(x11_keycode(code).unwrap(), (code + 8) as u8, "{name}");
        }
    }

    #[test]
    fn modifiers_map_left_and_right() {
        for (name, code) in [
            ("LeftCtrl", 29),
            ("LeftShift", 42),
            ("LeftAlt", 56),
            ("LeftMeta", 125),
            ("RightCtrl", 97),
            ("RightShift", 54),
            ("RightAlt", 100),
            ("RightMeta", 126),
        ] {
            assert_eq!(key_name(code), Some(name));
            assert_eq!(x11_keycode(code).unwrap(), (code + 8) as u8, "{name}");
        }
    }

    #[test]
    fn windows_main_block_uses_scan_code_set_one() {
        for (code, scan) in [
            (1, 0x01),  // Escape
            (14, 0x0E), // Backspace
            (15, 0x0F), // Tab
            (28, 0x1C), // Enter
            (29, 0x1D), // LeftCtrl
            (30, 0x1E), // A
            (42, 0x2A), // LeftShift
            (56, 0x38), // LeftAlt
            (57, 0x39), // Space
            (59, 0x3B), // F1
            (68, 0x44), // F10
            (87, 0x57), // F11
            (88, 0x58), // F12
        ] {
            assert_eq!(
                windows_key(code).unwrap(),
                WindowsKey {
                    scan,
                    extended: false
                },
                "evdev {code}"
            );
        }
    }

    #[test]
    fn windows_extended_keys_set_the_flag() {
        for (name, code, scan) in [
            ("Insert", 110, 0x52),
            ("Delete", 111, 0x53),
            ("Home", 102, 0x47),
            ("End", 107, 0x4F),
            ("PageUp", 104, 0x49),
            ("PageDown", 109, 0x51),
            ("Left", 105, 0x4B),
            ("Right", 106, 0x4D),
            ("Up", 103, 0x48),
            ("Down", 108, 0x50),
            ("RightCtrl", 97, 0x1D),
            ("RightAlt", 100, 0x38),
            ("LeftMeta", 125, 0x5B),
            ("RightMeta", 126, 0x5C),
        ] {
            assert_eq!(
                windows_key(code).unwrap(),
                WindowsKey {
                    scan,
                    extended: true
                },
                "{name}"
            );
        }
    }

    #[test]
    fn unknown_codes_fail_with_an_actionable_message() {
        for code in [0, 55, 165, 183, 767, 65_535] {
            assert_eq!(key_name(code), None, "{code}");
            let x11 = x11_keycode(code).unwrap_err();
            assert!(x11.contains(&code.to_string()), "{code}: {x11}");
            assert!(x11.contains("F1-F12"), "{code}: {x11}");
            let win = windows_key(code).unwrap_err();
            assert!(win.contains(&code.to_string()), "{code}: {win}");
            assert!(win.contains("F1-F12"), "{code}: {win}");
        }
    }

    #[test]
    fn media_actions_map_to_xf86_keysyms() {
        for (action, keysym) in [
            (MediaAction::PlayPause, 0x1008_FF14),
            (MediaAction::Next, 0x1008_FF17),
            (MediaAction::Prev, 0x1008_FF16),
            (MediaAction::VolumeUp, 0x1008_FF13),
            (MediaAction::VolumeDown, 0x1008_FF11),
            (MediaAction::Mute, 0x1008_FF12),
        ] {
            assert_eq!(x11_media_keysym(action), keysym);
        }
    }

    #[test]
    fn media_actions_map_to_windows_virtual_keys() {
        for (action, vk) in [
            (MediaAction::PlayPause, 0xB3),
            (MediaAction::Next, 0xB0),
            (MediaAction::Prev, 0xB1),
            (MediaAction::VolumeUp, 0xAF),
            (MediaAction::VolumeDown, 0xAE),
            (MediaAction::Mute, 0xAD),
        ] {
            assert_eq!(
                windows_media_key(action),
                WindowsMediaKey { vk, extended: true }
            );
        }
    }

    #[test]
    fn keysym_lookup_finds_the_keycode_in_a_synthetic_mapping() {
        // Two keycodes, two keysyms each: 0x41/0x42 on 10 and 0x1008FF14/0 on 11.
        let keysyms = [0x41, 0x42, 0x1008_FF14, 0];

        assert_eq!(find_keysym_keycode(&keysyms, 2, 10, 0x41), Some(10));
        assert_eq!(find_keysym_keycode(&keysyms, 2, 10, 0x42), Some(10));
        assert_eq!(find_keysym_keycode(&keysyms, 2, 10, 0x1008_FF14), Some(11));
        assert_eq!(find_keysym_keycode(&keysyms, 2, 10, 0x43), None);
        assert_eq!(find_keysym_keycode(&[], 2, 10, 0x41), None);
        assert_eq!(find_keysym_keycode(&keysyms, 0, 10, 0x41), None);
    }
}
