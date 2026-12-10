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

/// The evdev code of the left Ctrl key.
///
/// Shared by the key table so the physical position has one definition.
pub const KEY_LEFTCTRL: u32 = 29;

/// The evdev code of the left Shift key.
pub const KEY_LEFTSHIFT: u32 = 42;

/// The evdev code of the physical key at the QWERTY V position.
pub const KEY_V: u32 = 47;

/// The evdev code of the dedicated Insert key.
///
/// Shift+Insert is the layout-independent paste shortcut: every XKB layout
/// carries `Insert`, while Ctrl+V depends on the letter V being in the active
/// layout (it is not in a Russian layout).
pub const KEY_INSERT: u32 = 110;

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
    key(KEY_LEFTCTRL as u16, "LeftCtrl", 0x1D, false),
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
    key(KEY_V as u16, "V", 0x2F, false),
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

/// One `GetKeyboardMapping` reply plus the server's keycode range.
///
/// Every lookup goes through [`Keymap::keysyms_for`], so the "keycode to
/// offset in the flat reply" arithmetic exists once.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    keysyms: Vec<u32>,
    per_keycode: u8,
    first_keycode: u8,
    max_keycode: u8,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Keymap {
    pub fn new(keysyms: Vec<u32>, per_keycode: u8, first_keycode: u8, max_keycode: u8) -> Self {
        Self {
            keysyms,
            per_keycode,
            first_keycode,
            max_keycode,
        }
    }

    /// The whole reply, in server order.
    #[cfg(test)]
    pub fn keysyms(&self) -> &[u32] {
        &self.keysyms
    }

    /// Keysyms per keycode in this server's mapping.
    pub fn per_keycode(&self) -> u8 {
        self.per_keycode
    }

    /// The keysyms carried by one keycode, when the reply covers it.
    pub fn keysyms_for(&self, keycode: u8) -> Option<&[u32]> {
        let per_keycode = usize::from(self.per_keycode);
        if per_keycode == 0 || keycode < self.first_keycode || keycode > self.max_keycode {
            return None;
        }
        let start = usize::from(keycode - self.first_keycode) * per_keycode;
        self.keysyms.get(start..start + per_keycode)
    }

    /// Whether every key this backend can send is actually mapped.
    ///
    /// A server whose mapping is empty, truncated or does not cover these keys
    /// would accept XTest presses but inject nothing, so the backend must not
    /// advertise `keyboard`.
    pub fn keyboard_usable(&self) -> bool {
        KEYS.iter()
            .all(|definition| self.keycode_usable(definition.evdev))
    }

    /// Whether one evdev key survives the trip through this X keymap.
    fn keycode_usable(&self, evdev: u16) -> bool {
        let Ok(evdev) = u8::try_from(evdev) else {
            return false;
        };
        let Some(keycode) = evdev.checked_add(X11_KEYCODE_OFFSET) else {
            return false;
        };
        self.keysyms_for(keycode)
            .is_some_and(|symbols| symbols.iter().any(|&symbol| symbol != 0))
    }

    /// Find a keycode with no keysym at all in any level.
    ///
    /// Unicode text on X11 is typed by temporarily remapping such a keycode.
    /// Choosing a fully unmapped keycode is what keeps the backend from
    /// clobbering a key another application can already produce; the highest
    /// spare is taken first, matching what `xdotool` does and leaving the
    /// common keys alone. `None` means the server has no free keycode, which
    /// is a clear error rather than a reason to overwrite one that is in use.
    pub fn spare_keycode(&self) -> Option<u8> {
        (self.first_keycode..=self.max_keycode)
            .rev()
            .find(|&keycode| {
                self.keysyms_for(keycode)
                    .is_some_and(|symbols| symbols.iter().all(|&symbol| symbol == 0))
            })
    }

    /// Find the first keycode carrying `keysym`.
    pub fn keycode_for(&self, keysym: u32) -> Option<u8> {
        (self.first_keycode..=self.max_keycode).find(|&keycode| {
            self.keysyms_for(keycode)
                .is_some_and(|symbols| symbols.contains(&keysym))
        })
    }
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
///
/// `VK_MEDIA_*` are extended keys (`KEYEVENTF_EXTENDEDKEY`); `VK_VOLUME_*` are
/// not, even though Windows exposes them through the same `SendInput` path.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_media_key(action: MediaAction) -> WindowsMediaKey {
    let (vk, extended) = match action {
        MediaAction::PlayPause => (0xB3, true),
        MediaAction::Next => (0xB0, true),
        MediaAction::Prev => (0xB1, true),
        MediaAction::VolumeUp => (0xAF, false),
        MediaAction::VolumeDown => (0xAE, false),
        MediaAction::Mute => (0xAD, false),
    };
    WindowsMediaKey { vk, extended }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Evdev codes come from the `evdev` crate, which mirrors
    /// `linux/input-event-codes.h`; the test therefore does not repeat the
    /// production table's numeric literals.
    #[cfg(target_os = "linux")]
    fn ev(code: evdev::KeyCode) -> u32 {
        u32::from(code.0)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn letters_map_to_the_evdev_x11_offset() {
        // X keycodes are evdev + 8 under the standard XKB evdev mapping.
        for (name, code, x11) in [
            ("Q", evdev::KeyCode::KEY_Q, 24),
            ("A", evdev::KeyCode::KEY_A, 38),
            ("Z", evdev::KeyCode::KEY_Z, 52),
            ("M", evdev::KeyCode::KEY_M, 58),
        ] {
            assert_eq!(key_name(ev(code)), Some(name));
            assert_eq!(x11_keycode(ev(code)).unwrap(), x11, "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn digits_and_punctuation_map() {
        for (name, code, x11) in [
            ("1", evdev::KeyCode::KEY_1, 10),
            ("0", evdev::KeyCode::KEY_0, 19),
            ("Minus", evdev::KeyCode::KEY_MINUS, 20),
            ("Equal", evdev::KeyCode::KEY_EQUAL, 21),
            ("LeftBrace", evdev::KeyCode::KEY_LEFTBRACE, 34),
            ("RightBrace", evdev::KeyCode::KEY_RIGHTBRACE, 35),
            ("Semicolon", evdev::KeyCode::KEY_SEMICOLON, 47),
            ("Apostrophe", evdev::KeyCode::KEY_APOSTROPHE, 48),
            ("Grave", evdev::KeyCode::KEY_GRAVE, 49),
            ("Backslash", evdev::KeyCode::KEY_BACKSLASH, 51),
            ("Comma", evdev::KeyCode::KEY_COMMA, 59),
            ("Dot", evdev::KeyCode::KEY_DOT, 60),
            ("Slash", evdev::KeyCode::KEY_SLASH, 61),
        ] {
            assert_eq!(key_name(ev(code)), Some(name));
            assert_eq!(x11_keycode(ev(code)).unwrap(), x11, "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn control_navigation_and_function_keys_map() {
        for (name, code) in [
            ("Escape", evdev::KeyCode::KEY_ESC),
            ("Backspace", evdev::KeyCode::KEY_BACKSPACE),
            ("Tab", evdev::KeyCode::KEY_TAB),
            ("Enter", evdev::KeyCode::KEY_ENTER),
            ("Space", evdev::KeyCode::KEY_SPACE),
            ("Delete", evdev::KeyCode::KEY_DELETE),
            ("Insert", evdev::KeyCode::KEY_INSERT),
            ("Home", evdev::KeyCode::KEY_HOME),
            ("End", evdev::KeyCode::KEY_END),
            ("PageUp", evdev::KeyCode::KEY_PAGEUP),
            ("PageDown", evdev::KeyCode::KEY_PAGEDOWN),
            ("Left", evdev::KeyCode::KEY_LEFT),
            ("Right", evdev::KeyCode::KEY_RIGHT),
            ("Up", evdev::KeyCode::KEY_UP),
            ("Down", evdev::KeyCode::KEY_DOWN),
            ("F1", evdev::KeyCode::KEY_F1),
            ("F10", evdev::KeyCode::KEY_F10),
            ("F11", evdev::KeyCode::KEY_F11),
            ("F12", evdev::KeyCode::KEY_F12),
        ] {
            assert_eq!(key_name(ev(code)), Some(name));
            assert_eq!(
                x11_keycode(ev(code)).unwrap(),
                (ev(code) + u32::from(X11_KEYCODE_OFFSET)) as u8,
                "{name}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn modifiers_map_left_and_right() {
        for (name, code) in [
            ("LeftCtrl", evdev::KeyCode::KEY_LEFTCTRL),
            ("LeftShift", evdev::KeyCode::KEY_LEFTSHIFT),
            ("LeftAlt", evdev::KeyCode::KEY_LEFTALT),
            ("LeftMeta", evdev::KeyCode::KEY_LEFTMETA),
            ("RightCtrl", evdev::KeyCode::KEY_RIGHTCTRL),
            ("RightShift", evdev::KeyCode::KEY_RIGHTSHIFT),
            ("RightAlt", evdev::KeyCode::KEY_RIGHTALT),
            ("RightMeta", evdev::KeyCode::KEY_RIGHTMETA),
        ] {
            assert_eq!(key_name(ev(code)), Some(name));
            assert_eq!(
                x11_keycode(ev(code)).unwrap(),
                (ev(code) + u32::from(X11_KEYCODE_OFFSET)) as u8,
                "{name}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn windows_main_block_uses_scan_code_set_one() {
        // Expected scan codes are the published scan-code-set-1 values, not
        // the production table's own literals; the evdev side is independent.
        for (code, scan) in [
            (evdev::KeyCode::KEY_ESC, 0x01),
            (evdev::KeyCode::KEY_BACKSPACE, 0x0E),
            (evdev::KeyCode::KEY_TAB, 0x0F),
            (evdev::KeyCode::KEY_ENTER, 0x1C),
            (evdev::KeyCode::KEY_LEFTCTRL, 0x1D),
            (evdev::KeyCode::KEY_A, 0x1E),
            (evdev::KeyCode::KEY_LEFTSHIFT, 0x2A),
            (evdev::KeyCode::KEY_LEFTALT, 0x38),
            (evdev::KeyCode::KEY_SPACE, 0x39),
            (evdev::KeyCode::KEY_F1, 0x3B),
            (evdev::KeyCode::KEY_F10, 0x44),
            (evdev::KeyCode::KEY_F11, 0x57),
            (evdev::KeyCode::KEY_F12, 0x58),
        ] {
            assert_eq!(
                windows_key(ev(code)).unwrap(),
                WindowsKey {
                    scan,
                    extended: false
                },
                "{code:?}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn windows_extended_keys_set_the_flag() {
        for (name, code, scan) in [
            ("Insert", evdev::KeyCode::KEY_INSERT, 0x52),
            ("Delete", evdev::KeyCode::KEY_DELETE, 0x53),
            ("Home", evdev::KeyCode::KEY_HOME, 0x47),
            ("End", evdev::KeyCode::KEY_END, 0x4F),
            ("PageUp", evdev::KeyCode::KEY_PAGEUP, 0x49),
            ("PageDown", evdev::KeyCode::KEY_PAGEDOWN, 0x51),
            ("Left", evdev::KeyCode::KEY_LEFT, 0x4B),
            ("Right", evdev::KeyCode::KEY_RIGHT, 0x4D),
            ("Up", evdev::KeyCode::KEY_UP, 0x48),
            ("Down", evdev::KeyCode::KEY_DOWN, 0x50),
            ("RightCtrl", evdev::KeyCode::KEY_RIGHTCTRL, 0x1D),
            ("RightAlt", evdev::KeyCode::KEY_RIGHTALT, 0x38),
            ("LeftMeta", evdev::KeyCode::KEY_LEFTMETA, 0x5B),
            ("RightMeta", evdev::KeyCode::KEY_RIGHTMETA, 0x5C),
        ] {
            assert_eq!(
                windows_key(ev(code)).unwrap(),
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
        // `xkeysym` carries the values from X11's `XF86keysym.h`.
        use xkeysym::Keysym;

        for (action, keysym) in [
            (MediaAction::PlayPause, Keysym::XF86_AudioPlay),
            (MediaAction::Next, Keysym::XF86_AudioNext),
            (MediaAction::Prev, Keysym::XF86_AudioPrev),
            (MediaAction::VolumeUp, Keysym::XF86_AudioRaiseVolume),
            (MediaAction::VolumeDown, Keysym::XF86_AudioLowerVolume),
            (MediaAction::Mute, Keysym::XF86_AudioMute),
        ] {
            assert_eq!(x11_media_keysym(action), keysym.raw(), "{action:?}");
        }
    }

    #[test]
    fn media_actions_map_to_windows_virtual_keys() {
        for (action, vk, extended) in [
            (MediaAction::PlayPause, 0xB3, true),
            (MediaAction::Next, 0xB0, true),
            (MediaAction::Prev, 0xB1, true),
            (MediaAction::VolumeUp, 0xAF, false),
            (MediaAction::VolumeDown, 0xAE, false),
            (MediaAction::Mute, 0xAD, false),
        ] {
            assert_eq!(
                windows_media_key(action),
                WindowsMediaKey { vk, extended },
                "{action:?}"
            );
        }
    }

    /// The `windows` crate is the independent source for the VK values; this
    /// only compiles on Windows, so the cross-platform test above still checks
    /// the extended-key distinction everywhere.
    #[cfg(windows)]
    #[test]
    fn windows_media_virtual_keys_match_the_sdk_constants() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_VOLUME_DOWN,
            VK_VOLUME_MUTE, VK_VOLUME_UP,
        };

        for (action, vk) in [
            (MediaAction::PlayPause, VK_MEDIA_PLAY_PAUSE),
            (MediaAction::Next, VK_MEDIA_NEXT_TRACK),
            (MediaAction::Prev, VK_MEDIA_PREV_TRACK),
            (MediaAction::VolumeUp, VK_VOLUME_UP),
            (MediaAction::VolumeDown, VK_VOLUME_DOWN),
            (MediaAction::Mute, VK_VOLUME_MUTE),
        ] {
            assert_eq!(windows_media_key(action).vk, vk.0, "{action:?}");
        }
    }

    #[test]
    fn a_spare_keycode_has_no_keysym_in_any_level() {
        // Two keycodes, two levels each: 10 carries A, 11 is free, 12 is free.
        assert_eq!(
            Keymap::new(vec![0x41, 0, 0, 0, 0, 0], 2, 10, 12).spare_keycode(),
            Some(12),
            "the highest fully unmapped keycode wins"
        );
        // A keysym in the second level still means the keycode is in use.
        assert_eq!(
            Keymap::new(vec![0x41, 0x42, 0, 0], 2, 10, 11).spare_keycode(),
            Some(11)
        );
        assert_eq!(
            Keymap::new(vec![0x41, 0x42, 0x43, 0x44], 2, 10, 11).spare_keycode(),
            None
        );
        assert_eq!(
            Keymap::new(vec![0x41, 0], 2, 10, 11).spare_keycode(),
            None,
            "a truncated reply cannot prove a keycode is free"
        );
        assert_eq!(Keymap::new(vec![0; 6], 0, 10, 12).spare_keycode(), None);
    }

    #[test]
    fn keysym_lookup_finds_the_keycode_in_a_synthetic_mapping() {
        // Two keycodes, two keysyms each: 0x41/0x42 on 10 and 0x1008FF14/0 on 11.
        let keymap = Keymap::new(vec![0x41, 0x42, 0x1008_FF14, 0], 2, 10, 11);

        assert_eq!(keymap.keycode_for(0x41), Some(10));
        assert_eq!(keymap.keycode_for(0x42), Some(10));
        assert_eq!(keymap.keycode_for(0x1008_FF14), Some(11));
        assert_eq!(keymap.keycode_for(0x43), None);
        assert_eq!(Keymap::new(Vec::new(), 2, 10, 11).keycode_for(0x41), None);
        assert_eq!(
            Keymap::new(vec![0x41, 0x42], 0, 10, 11).keycode_for(0x41),
            None
        );
    }

    /// A mapping with one keysym on every key this Host supports.
    fn complete_mapping() -> Keymap {
        let first = 8;
        let max = 255;
        let per = 2;
        let mut keysyms = vec![0; usize::from(max - first + 1) * usize::from(per)];
        for definition in KEYS {
            let keycode = u8::try_from(definition.evdev + u16::from(X11_KEYCODE_OFFSET)).unwrap();
            let index = usize::from(keycode - first) * usize::from(per);
            keysyms[index] = 0x41;
        }
        Keymap::new(keysyms, per, first, max)
    }

    #[test]
    fn a_complete_keymap_supports_the_host_keys() {
        assert!(complete_mapping().keyboard_usable());
    }

    #[test]
    fn an_empty_keymap_disables_keyboard_injection() {
        assert!(!Keymap::new(Vec::new(), 2, 8, 255).keyboard_usable());
        assert!(!Keymap::new(vec![0; 512], 2, 8, 255).keyboard_usable());
        assert!(!Keymap::new(vec![0; 512], 0, 8, 255).keyboard_usable());
    }

    #[test]
    fn a_partial_keymap_disables_keyboard_injection() {
        let first = 8;
        let per = 2u8;
        let mut keysyms = complete_mapping().keysyms().to_vec();
        let missing = usize::from(
            u8::try_from(KEYS[0].evdev + u16::from(X11_KEYCODE_OFFSET)).unwrap() - first,
        ) * usize::from(per);
        keysyms[missing] = 0;
        keysyms[missing + 1] = 0;
        assert!(!Keymap::new(keysyms, per, first, 255).keyboard_usable());
    }

    #[test]
    fn a_keycode_outside_the_server_range_disables_keyboard_injection() {
        let complete = complete_mapping();
        assert!(!Keymap::new(complete.keysyms().to_vec(), 2, 8, 50).keyboard_usable());
    }
}
