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
//!
//! Windows `SendInput` is called in bounded batches, and a batch boundary can
//! only fall between characters: a surrogate pair always travels in one call.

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

/// One `SendInput` record for a string: a UTF-16 code unit or a control key.
///
/// A character outside the BMP is two `Unicode` records (high then low
/// surrogate); the key-down/key-up pair each record turns into stays adjacent
/// in the plan.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsInput {
    /// One UTF-16 code unit typed through `KEYEVENTF_UNICODE`.
    Unicode { unit: u16, down: bool },
    /// One Return/Tab/Backspace scan-code transition.
    Scan { scan: u16, down: bool },
}

/// The records for one character or control key, never split internally.
fn step_inputs(step: TextStep) -> Vec<WindowsInput> {
    match step {
        TextStep::Control(control) => {
            let scan = control.windows_scan();
            vec![
                WindowsInput::Scan { scan, down: true },
                WindowsInput::Scan { scan, down: false },
            ]
        }
        TextStep::Char(character) => {
            let mut units = [0u16; 2];
            let mut inputs = Vec::with_capacity(2);
            for unit in character.encode_utf16(&mut units) {
                inputs.push(WindowsInput::Unicode {
                    unit: *unit,
                    down: true,
                });
                inputs.push(WindowsInput::Unicode {
                    unit: *unit,
                    down: false,
                });
            }
            inputs
        }
    }
}

/// The whole Windows `SendInput` plan for a string, in typing order.
#[cfg(test)]
pub fn windows_inputs(text: &str) -> Vec<WindowsInput> {
    text_steps(text).into_iter().flat_map(step_inputs).collect()
}

/// Split the plan into calls of at most `max_inputs` records.
///
/// A boundary is only ever placed before a whole character or control key, so
/// a surrogate pair is never split between two `SendInput` calls. One
/// indivisible character may exceed `max_inputs` when the limit is tiny; the
/// real limit is 128 records (`windows.rs`).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_batches(text: &str, max_inputs: usize) -> Vec<Vec<WindowsInput>> {
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    for step in text_steps(text) {
        let inputs = step_inputs(step);
        if !batch.is_empty() && batch.len() + inputs.len() > max_inputs {
            batches.push(std::mem::take(&mut batch));
        }
        batch.extend(inputs);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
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

    /// The UTF-16 units in `down` order, which is what the desktop receives.
    fn typed_units(inputs: &[WindowsInput]) -> Vec<u16> {
        inputs
            .iter()
            .filter_map(|input| match input {
                WindowsInput::Unicode { unit, down: true } => Some(*unit),
                _ => None,
            })
            .collect()
    }

    /// The code units that become `Unicode` records: control keys do not.
    fn expected_units(text: &str) -> Vec<u16> {
        text.chars()
            .filter(|character| !matches!(character, '\r' | '\n' | '\t' | '\u{8}'))
            .flat_map(|character| {
                let mut units = [0u16; 2];
                let count = character.encode_utf16(&mut units).len();
                units[..count].to_vec()
            })
            .collect()
    }

    fn is_high_surrogate(unit: u16) -> bool {
        (0xd800..=0xdbff).contains(&unit)
    }

    fn is_low_surrogate(unit: u16) -> bool {
        (0xdc00..=0xdfff).contains(&unit)
    }

    /// Every high surrogate must be followed by its low half in the same
    /// batch: a split pair is an OS-level replacement character.
    fn assert_surrogate_pairs_are_whole(batches: &[Vec<WindowsInput>]) {
        for (batch_index, batch) in batches.iter().enumerate() {
            let units = typed_units(batch);
            for (index, unit) in units.iter().enumerate() {
                if is_high_surrogate(*unit) {
                    let next = units.get(index + 1).copied();
                    assert!(
                        next.is_some_and(is_low_surrogate),
                        "batch {batch_index} ends with a high surrogate: {units:x?}"
                    );
                }
                if is_low_surrogate(*unit) {
                    assert!(
                        index > 0 && is_high_surrogate(units[index - 1]),
                        "batch {batch_index} starts with an orphan low surrogate: {units:x?}"
                    );
                }
            }
        }
    }

    #[test]
    fn windows_sends_utf16_code_units_in_order() {
        assert_eq!(
            windows_inputs("Hi"),
            vec![
                WindowsInput::Unicode {
                    unit: 0x0048,
                    down: true
                },
                WindowsInput::Unicode {
                    unit: 0x0048,
                    down: false
                },
                WindowsInput::Unicode {
                    unit: 0x0069,
                    down: true
                },
                WindowsInput::Unicode {
                    unit: 0x0069,
                    down: false
                },
            ]
        );
        assert_eq!(typed_units(&windows_inputs("Hi Ж")), expected_units("Hi Ж"));
    }

    #[test]
    fn windows_expands_an_emoji_to_a_surrogate_pair_and_keeps_marks() {
        // U+1F389 is D83C DF89 in UTF-16; U+0301 is one BMP code unit.
        assert_eq!(
            typed_units(&windows_inputs("🎉\u{0301}")),
            vec![0xd83c, 0xdf89, 0x0301]
        );
    }

    #[test]
    fn windows_keeps_newlines_tabs_and_long_strings_without_reordering() {
        let text = format!("Ж\n{}", "a🎉".repeat(600));

        let inputs = windows_inputs(&text);

        assert_eq!(
            typed_units(&inputs),
            expected_units(&text),
            "every code unit stays in order with nothing dropped"
        );
        assert_eq!(
            inputs[2],
            WindowsInput::Scan {
                scan: 0x1C,
                down: true
            },
            "the newline is Return, after the first character's up"
        );
    }

    #[test]
    fn a_batch_never_splits_a_surrogate_pair() {
        // 63 ASCII is 126 records; the next emoji needs 4, so the old
        // `batch.len() >= 128` flush sent the high surrogate alone.
        let text = format!("{}🎉", "a".repeat(63));

        let batches = windows_batches(&text, 128);

        assert_eq!(
            batches.len(),
            2,
            "the emoji must move whole into the next batch"
        );
        assert_eq!(batches[0].len(), 126);
        assert_eq!(batches[1].len(), 4);
        assert_eq!(typed_units(&batches[1]), vec![0xd83c, 0xdf89]);
        assert_surrogate_pairs_are_whole(&batches);
    }

    #[test]
    fn every_batch_boundary_around_an_emoji_keeps_the_pair_whole() {
        // Put the emoji at every offset that straddles the 128-record limit.
        for ascii in 60..=66 {
            let text = format!("{}🎉{}", "a".repeat(ascii), "b".repeat(4));
            let batches = windows_batches(&text, 128);

            for batch in &batches {
                assert!(
                    batch.len() <= 128,
                    "{ascii} ASCII chars produced a {} record batch",
                    batch.len()
                );
            }
            assert_surrogate_pairs_are_whole(&batches);
            assert_eq!(
                typed_units(&batches.concat()),
                expected_units(&text),
                "{ascii} ASCII chars: nothing dropped or reordered"
            );
        }
    }

    #[test]
    fn many_emoji_and_a_long_mixed_string_stay_whole_and_flatten_to_the_plan() {
        let text = format!("Привет, мир! 🎉🎊🚀 {}", "Жa🎉\t".repeat(300));

        let batches = windows_batches(&text, 128);

        assert!(batches.len() > 1, "the long string must batch");
        for batch in &batches {
            assert!(batch.len() <= 128, "batch of {} records", batch.len());
        }
        assert_surrogate_pairs_are_whole(&batches);
        assert_eq!(typed_units(&batches.concat()), expected_units(&text));
        assert_eq!(batches.concat(), windows_inputs(&text));
    }

    #[test]
    fn control_keys_batch_like_characters() {
        let text = "a\n".repeat(70);

        let batches = windows_batches(&text, 128);

        assert_eq!(typed_units(&batches.concat()), expected_units(&text));
        for batch in &batches {
            assert_eq!(batch.len() % 2, 0, "each record keeps its up/down pair");
            assert!(batch.len() <= 128);
        }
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
