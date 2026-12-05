//! Unicode characters to X11 keysyms for `NotifyKeyboardKeysym`.
//!
//! The RemoteDesktop portal injects *keysyms*, not keycodes, so the Host can
//! type characters that have no key on the configured layout. The mapping is
//! from `docs/spec.md` §6 and the X11 keysym definitions:
//!
//! - printable Latin-1 (`U+0020..=U+007E`, `U+00A0..=U+00FF`) is sent as the
//!   codepoint itself;
//! - everything else is a Unicode keysym, `0x0100_0000 | codepoint`;
//! - the few control characters that users type (`\n`, `\r`, `\t`, backspace,
//!   escape) map to their dedicated keysyms, because the Latin-1 control
//!   codepoints (`0x0A`, `0x09`, …) are not the Return/Tab keysyms and most
//!   applications ignore them.
//!
//! Rust `char` is a Unicode scalar value, so an emoji outside the BMP is one
//! `char` and becomes one keysym; no UTF-16 surrogate half is ever sent.

/// `XK_BackSpace`.
pub const XK_BACKSPACE: u32 = 0xff08;
/// `XK_Tab`.
pub const XK_TAB: u32 = 0xff09;
/// `XK_Return`.
pub const XK_RETURN: u32 = 0xff0d;
/// `XK_Escape`.
pub const XK_ESCAPE: u32 = 0xff1b;

/// The Unicode keysym range starts here (`0x0100_0000 + codepoint`).
const UNICODE_KEYSYM_BASE: u32 = 0x0100_0000;

/// The keysym that types `ch`.
pub fn keysym(ch: char) -> u32 {
    match ch {
        '\u{8}' => XK_BACKSPACE,
        '\t' => XK_TAB,
        '\n' | '\r' => XK_RETURN,
        '\u{1b}' => XK_ESCAPE,
        _ => {
            let codepoint = ch as u32;
            if (0x20..=0x7e).contains(&codepoint) || (0xa0..=0xff).contains(&codepoint) {
                codepoint
            } else {
                UNICODE_KEYSYM_BASE | codepoint
            }
        }
    }
}

/// Every keysym for a string, in order.
///
/// Only the mapping tests need the whole string at once (the portal types
/// character by character), so it is compiled for tests only.
#[cfg(test)]
fn keysyms(text: &str) -> Vec<u32> {
    text.chars().map(keysym).collect()
}

/// Whether a keysym is the Unicode range (as opposed to Latin-1 or a
/// dedicated control keysym). Only the mapping tests classify keysyms.
#[cfg(test)]
fn is_unicode_keysym(keysym: u32) -> bool {
    keysym & 0xff00_0000 == UNICODE_KEYSYM_BASE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_latin1_is_the_codepoint_itself() {
        for (character, expected) in [
            ('a', 0x61),
            ('z', 0x7a),
            ('A', 0x41),
            ('0', 0x30),
            (' ', 0x20),
            ('~', 0x7e),
            ('é', 0xe9),
            ('ÿ', 0xff),
            ('ß', 0xdf),
            ('°', 0xb0),
        ] {
            assert_eq!(keysym(character), expected, "{character:?}");
        }
    }

    #[test]
    fn cyrillic_uses_the_unicode_keysym_range() {
        for (character, codepoint) in [
            ('п', 0x043f),
            ('р', 0x0440),
            ('и', 0x0438),
            ('в', 0x0432),
            ('е', 0x0435),
            ('т', 0x0442),
            ('Ё', 0x0401),
            ('я', 0x044f),
        ] {
            assert_eq!(
                keysym(character),
                0x0100_0000 | codepoint,
                "{character:?} must be a Unicode keysym"
            );
            assert!(is_unicode_keysym(keysym(character)));
        }
    }

    #[test]
    fn mixed_scripts_keep_their_order_and_each_character_gets_a_keysym() {
        let text = "Hi, привет!";
        let mapped = keysyms(text);

        assert_eq!(mapped.len(), text.chars().count());
        assert_eq!(mapped[0], u32::from('H'));
        assert_eq!(mapped[2], u32::from(','));
        assert_eq!(mapped[3], u32::from(' '));
        assert_eq!(mapped[4], 0x0100_0000 | u32::from('п'));
        assert_eq!(mapped[mapped.len() - 1], u32::from('!'));
    }

    #[test]
    fn emoji_outside_the_bmp_becomes_one_unicode_keysym() {
        // U+1F389 PARTY POPPER is a surrogate pair in UTF-16 (D83C DF89).
        let keysym = keysym('🎉');

        assert_eq!(keysym, 0x0101_f389);
        assert_eq!(
            keysym & 0xffff,
            0xf389,
            "the low surrogate half is not used"
        );
        assert_ne!(keysym, 0x0100_d83c, "the high surrogate half is not used");
        assert!(is_unicode_keysym(keysym));
    }

    #[test]
    fn combining_marks_are_sent_as_their_own_unicode_keysym() {
        // U+0301 COMBINING ACUTE ACCENT. The portal has no compose engine, so
        // a decomposed sequence arrives as base + mark; that is the truthful
        // best effort rather than silently dropping the mark.
        assert_eq!(keysym('\u{0301}'), 0x0100_0301);
        assert_eq!(keysym('\u{200d}'), 0x0100_200d);
        assert_eq!(keysym('\u{fe0f}'), 0x0100_fe0f);
    }

    #[test]
    fn newline_tab_and_backspace_use_their_dedicated_keysyms() {
        assert_eq!(keysym('\n'), XK_RETURN);
        assert_eq!(keysym('\r'), XK_RETURN);
        assert_eq!(keysym('\t'), XK_TAB);
        assert_eq!(keysym('\u{8}'), XK_BACKSPACE);
        assert_eq!(keysym('\u{1b}'), XK_ESCAPE);
        // The Latin-1 control codepoint is not a usable Return keysym.
        assert_ne!(keysym('\n'), 0x0a);
        assert_ne!(keysym('\t'), 0x09);
    }

    #[test]
    fn non_latin1_symbols_use_the_unicode_range() {
        for (character, codepoint) in [
            ('€', 0x20ac),
            ('→', 0x2192),
            ('中', 0x4e2d),
            ('\u{00a0}', 0x00a0), // NBSP is still Latin-1
        ] {
            let expected = if codepoint <= 0xff {
                codepoint
            } else {
                0x0100_0000 | codepoint
            };
            assert_eq!(keysym(character), expected, "{character:?}");
        }
    }

    #[test]
    fn the_boundaries_land_on_the_right_side() {
        // 0x1F is a control: not printable Latin-1.
        assert!(is_unicode_keysym(keysym('\u{1f}')));
        // 0x20 and 0x7e are printable.
        assert!(!is_unicode_keysym(keysym(' ')));
        assert!(!is_unicode_keysym(keysym('~')));
        // 0x7f is DEL, not printable.
        assert!(is_unicode_keysym(keysym('\u{7f}')));
        // 0x9f is a C1 control, 0xa0 NBSP is printable Latin-1.
        assert!(is_unicode_keysym(keysym('\u{9f}')));
        assert!(!is_unicode_keysym(keysym('\u{a0}')));
        assert!(!is_unicode_keysym(keysym('\u{ff}')));
        assert!(is_unicode_keysym(keysym('\u{100}')));
    }
}
