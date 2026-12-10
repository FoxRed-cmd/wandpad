//! Unicode characters to X11 keysyms for `NotifyKeyboardKeysym`.
//!
//! The RemoteDesktop portal fallback injects *keysyms*, not keycodes. The
//! mapping follows `docs/spec.md` §6 and the X11 keysym definitions:
//!
//! - printable Latin-1 (`U+0020..=U+007E`, `U+00A0..=U+00FF`) is sent as the
//!   codepoint itself;
//! - everything else uses the XKB keysym for the codepoint: the legacy
//!   Cyrillic/Greek/Hebrew/… keysym when X11 defines one (for example
//!   `Cyrillic_pe` for `п`), otherwise the Unicode keysym
//!   `0x0100_0000 | codepoint`. XKB layouts carry the legacy keysyms, so this
//!   is what lets the portal find a Cyrillic key on a Russian layout;
//! - `\n` maps to Return, and the other control characters users type (`\r`,
//!   `\t`, backspace, escape) map to their dedicated keysyms.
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
#[cfg(test)]
const UNICODE_KEYSYM_BASE: u32 = 0x0100_0000;

/// The keysym that types `ch`.
///
/// This is the same conversion as `xkb_utf32_to_keysym`, which is what a
/// compositor expects from `NotifyKeyboardKeysym`. Using a raw Unicode keysym
/// for Cyrillic would not match the `Cyrillic_*` keysyms in a Russian layout.
pub fn keysym(ch: char) -> u32 {
    match ch {
        // `xkb_utf32_to_keysym` maps a line feed to `Linefeed`; a text field
        // wants Return, so keep that one explicit.
        '\n' => XK_RETURN,
        _ => u32::from(xkeysym::Keysym::from_char(ch)),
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
    fn cyrillic_uses_the_legacy_xkb_keysyms() {
        // A Russian XKB layout carries `Cyrillic_pe` (0x6d0), not the Unicode
        // keysym 0x0100043f. Mutter looks the keysym up in that layout, so a
        // Unicode keysym would be dropped as "No keycode found".
        for (character, expected) in [
            ('п', xkeysym::Keysym::Cyrillic_pe),
            ('р', xkeysym::Keysym::Cyrillic_er),
            ('и', xkeysym::Keysym::Cyrillic_i),
            ('в', xkeysym::Keysym::Cyrillic_ve),
            ('е', xkeysym::Keysym::Cyrillic_ie),
            ('т', xkeysym::Keysym::Cyrillic_te),
            ('Ё', xkeysym::Keysym::Cyrillic_IO),
            ('я', xkeysym::Keysym::Cyrillic_ya),
        ] {
            assert_eq!(
                keysym(character),
                u32::from(expected),
                "{character:?} must use the layout keysym"
            );
            assert!(!is_unicode_keysym(keysym(character)));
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
        assert_eq!(mapped[4], u32::from(xkeysym::Keysym::Cyrillic_pe));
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
    fn non_latin1_symbols_use_legacy_keysyms_when_defined() {
        for (character, expected) in [
            ('€', 0x20ac),
            ('→', 0x08fd),
            ('中', 0x0100_4e2d),
            ('\u{00a0}', 0x00a0), // NBSP is still Latin-1
        ] {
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
        // 0x7f is DEL, which maps to the dedicated Delete keysym.
        assert!(!is_unicode_keysym(keysym('\u{7f}')));
        assert_eq!(keysym('\u{7f}'), 0xffff);
        // 0x9f is a C1 control, 0xa0 NBSP is printable Latin-1.
        assert!(is_unicode_keysym(keysym('\u{9f}')));
        assert!(!is_unicode_keysym(keysym('\u{a0}')));
        assert!(!is_unicode_keysym(keysym('\u{ff}')));
        // U+4E2D has no XKB legacy keysym, so it uses the Unicode range.
        assert!(is_unicode_keysym(keysym('\u{4e2d}')));
    }
}
