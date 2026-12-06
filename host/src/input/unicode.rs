//! Pure Unicode → text-input event plans used by the Windows and X11
//! backends.
//!
//! The two platforms type arbitrary Unicode differently: Windows sends UTF-16
//! code units through `KEYEVENTF_UNICODE`, X11 remaps a spare keycode to a
//! keysym. Both still have to turn the same string into the same ordered
//! stream, and both agree on what a newline, a tab and a backspace mean. That
//! shared decision is here, away from any OS call, so it is unit-tested on
//! every CI target.
//!
//! Newlines become Return and tabs become Tab, matching a physical keyboard.
//! A CRLF pair is one Return, not two. Emoji are one `char` each, so Windows
//! expands them to a surrogate pair while X11 uses one Unicode keysym; neither
//! side ever reorders or drops a character.

use crate::text::keysym;

/// A typing key that is not a printable character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKey {
    Return,
    Tab,
    Backspace,
}

impl ControlKey {
    /// The scan-code-set-1 value Windows `SendInput` uses for this key.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn windows_scan(self) -> u16 {
        match self {
            Self::Return => 0x1C,
            Self::Tab => 0x0F,
            Self::Backspace => 0x0E,
        }
    }
}

/// One ordered step of typing a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextStep {
    Char(char),
    Control(ControlKey),
}

/// Split a string into ordered characters and control keys.
pub fn text_steps(text: &str) -> Vec<TextStep> {
    let mut steps = Vec::with_capacity(text.chars().count());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let control = match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                Some(ControlKey::Return)
            }
            '\n' => Some(ControlKey::Return),
            '\t' => Some(ControlKey::Tab),
            '\u{8}' => Some(ControlKey::Backspace),
            _ => None,
        };
        steps.push(match control {
            Some(control) => TextStep::Control(control),
            None => TextStep::Char(character),
        });
    }
    steps
}

/// One `SendInput` unit: a UTF-16 code unit or a control key.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsTextEvent {
    Unit(u16),
    Control(ControlKey),
}

/// The Windows event stream for a string.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_events(text: &str) -> Vec<WindowsTextEvent> {
    let mut events = Vec::with_capacity(text.len());
    for step in text_steps(text) {
        match step {
            TextStep::Control(control) => events.push(WindowsTextEvent::Control(control)),
            TextStep::Char(character) => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    events.push(WindowsTextEvent::Unit(*unit));
                }
            }
        }
    }
    events
}

/// One X11 step: a keysym to remap and press, or an already mapped control
/// keycode.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum X11TextEvent {
    Keysym(u32),
    Control(ControlKey),
}

/// The X11 event stream for a string.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn x11_events(text: &str) -> Vec<X11TextEvent> {
    text_steps(text)
        .into_iter()
        .map(|step| match step {
            TextStep::Control(control) => X11TextEvent::Control(control),
            TextStep::Char(character) => X11TextEvent::Keysym(keysym(character)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_tab_and_backspace_become_their_keys() {
        assert_eq!(
            text_steps("a\nb\tc\u{8}"),
            vec![
                TextStep::Char('a'),
                TextStep::Control(ControlKey::Return),
                TextStep::Char('b'),
                TextStep::Control(ControlKey::Tab),
                TextStep::Char('c'),
                TextStep::Control(ControlKey::Backspace),
            ]
        );
    }

    #[test]
    fn windows_sends_utf16_code_units_in_order() {
        assert_eq!(
            windows_events("Hi Ж"),
            vec![
                WindowsTextEvent::Unit(0x0048),
                WindowsTextEvent::Unit(0x0069),
                WindowsTextEvent::Unit(0x0020),
                WindowsTextEvent::Unit(0x0416),
            ]
        );
    }

    #[test]
    fn windows_expands_an_emoji_to_a_surrogate_pair_and_keeps_marks() {
        // U+1F389 is D83C DF89 in UTF-16; U+0301 is one BMP code unit.
        assert_eq!(
            windows_events("🎉\u{0301}"),
            vec![
                WindowsTextEvent::Unit(0xd83c),
                WindowsTextEvent::Unit(0xdf89),
                WindowsTextEvent::Unit(0x0301),
            ]
        );
    }

    #[test]
    fn windows_keeps_newlines_tabs_and_long_strings_without_reordering() {
        let text = format!("Ж\n{}", "a🎉".repeat(600));

        let events = windows_events(&text);

        assert_eq!(
            events[0],
            WindowsTextEvent::Unit(0x0416),
            "the first character stays first"
        );
        assert_eq!(events[1], WindowsTextEvent::Control(ControlKey::Return));
        assert_eq!(
            &events[2..4],
            &[
                WindowsTextEvent::Unit(0x0061),
                WindowsTextEvent::Unit(0xd83c),
            ]
        );
        assert_eq!(
            events.len(),
            2 + 600 * 3,
            "each 'a' is one unit and each emoji two, with nothing dropped"
        );
        assert_eq!(
            events.last(),
            Some(&WindowsTextEvent::Unit(0xdf89)),
            "the last surrogate half stays last"
        );
    }

    #[test]
    fn x11_uses_plain_latin1_and_unicode_keysyms() {
        assert_eq!(
            x11_events("AéЖ"),
            vec![
                X11TextEvent::Keysym(0x41),
                X11TextEvent::Keysym(0xe9),
                X11TextEvent::Keysym(0x0100_0416),
            ]
        );
    }

    #[test]
    fn x11_emoji_and_combining_marks_are_one_keysym_each() {
        assert_eq!(
            x11_events("🎉\u{0301}"),
            vec![
                X11TextEvent::Keysym(0x0101_f389),
                X11TextEvent::Keysym(0x0100_0301),
            ]
        );
    }

    #[test]
    fn x11_control_characters_use_mapped_keycodes_not_keysyms() {
        assert_eq!(
            x11_events("a\r\n\t\u{8}"),
            vec![
                X11TextEvent::Keysym(0x61),
                X11TextEvent::Control(ControlKey::Return),
                X11TextEvent::Control(ControlKey::Tab),
                X11TextEvent::Control(ControlKey::Backspace),
            ]
        );
    }

    #[test]
    fn a_crlf_pair_is_one_return_not_two() {
        assert_eq!(
            text_steps("one\r\ntwo\rthree\n"),
            vec![
                TextStep::Char('o'),
                TextStep::Char('n'),
                TextStep::Char('e'),
                TextStep::Control(ControlKey::Return),
                TextStep::Char('t'),
                TextStep::Char('w'),
                TextStep::Char('o'),
                TextStep::Control(ControlKey::Return),
                TextStep::Char('t'),
                TextStep::Char('h'),
                TextStep::Char('r'),
                TextStep::Char('e'),
                TextStep::Char('e'),
                TextStep::Control(ControlKey::Return),
            ]
        );
    }
}
