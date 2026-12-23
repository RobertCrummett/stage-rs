//! A Mac's keys, as the semantic keys `event` defines.
//!
//! Pure, like `event::translate`, so it is tested without a window. Two
//! sources, because neither alone is right:
//!
//! - **Letters** come from the characters the key types with no modifiers but
//!   shift, which follow the keyboard layout -- as Windows' virtual-key codes
//!   do for letters, so `F` is fullscreen on an AZERTY keyboard too.
//! - **Everything else** comes from the key code, which is a *position* on an
//!   ANSI keyboard: the arrows, return and escape are where they are on every
//!   layout, and the digits and the four punctuation keys the bindings name
//!   are read by position so that shift held with them (`<` and `>`, which a
//!   Mac reports as the characters themselves) is still the comma and period
//!   key with shift, as on Windows.

use crate::event::{Key, Modifiers};

// `kVK_*`, from Carbon's `Events.h`: positions, not characters.
const RETURN: u16 = 36;
const TAB: u16 = 48;
const SPACE: u16 = 49;
const DELETE: u16 = 51;
const ESCAPE: u16 = 53;
const KEYPAD_ENTER: u16 = 76;
const KEYPAD_PLUS: u16 = 69;
const KEYPAD_MINUS: u16 = 78;
const HOME: u16 = 115;
const PAGE_UP: u16 = 116;
const END: u16 = 119;
const PAGE_DOWN: u16 = 121;
const LEFT: u16 = 123;
const RIGHT: u16 = 124;
const DOWN: u16 = 125;
const UP: u16 = 126;
const COMMA: u16 = 43;
const PERIOD: u16 = 47;
const MINUS: u16 = 27;
const EQUAL: u16 = 24;

/// The digit row, by position: `kVK_ANSI_0` .. `kVK_ANSI_9`.
const DIGITS: [(u16, u8); 10] =
    [(29, 0), (18, 1), (19, 2), (20, 3), (21, 4), (23, 5), (22, 6), (26, 7), (28, 8), (25, 9)];

/// The function keys: `kVK_F1` .. `kVK_F12`.
const FUNCTIONS: [(u16, u8); 12] = [
    (122, 1),
    (120, 2),
    (99, 3),
    (118, 4),
    (96, 5),
    (97, 6),
    (98, 7),
    (100, 8),
    (101, 9),
    (109, 10),
    (103, 11),
    (111, 12),
];

/// The semantic key for a key code and the characters it typed.
///
/// `characters` is `charactersIgnoringModifiers`. A key that is none of the
/// named ones is `Key::Other` with its code, which binds to nothing.
pub fn key_for(code: u16, characters: Option<&str>) -> Key {
    match code {
        LEFT => return Key::Left,
        RIGHT => return Key::Right,
        UP => return Key::Up,
        DOWN => return Key::Down,
        SPACE => return Key::Space,
        RETURN | KEYPAD_ENTER => return Key::Enter,
        ESCAPE => return Key::Escape,
        TAB => return Key::Tab,
        DELETE => return Key::Backspace,
        PAGE_UP => return Key::PageUp,
        PAGE_DOWN => return Key::PageDown,
        HOME => return Key::Home,
        END => return Key::End,
        COMMA => return Key::Comma,
        PERIOD => return Key::Period,
        MINUS | KEYPAD_MINUS => return Key::Minus,
        EQUAL | KEYPAD_PLUS => return Key::Plus,
        _ => {}
    }
    if let Some(&(_, digit)) = DIGITS.iter().find(|(position, _)| *position == code) {
        return Key::Digit(digit);
    }
    if let Some(&(_, n)) = FUNCTIONS.iter().find(|(position, _)| *position == code) {
        return Key::Function(n);
    }
    match characters.and_then(|typed| typed.chars().next()) {
        Some(letter) if letter.is_ascii_alphabetic() => Key::Letter(letter.to_ascii_uppercase()),
        _ => Key::Other(u32::from(code)),
    }
}

// `NSEventModifierFlag*`.
const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;

/// The modifiers an event's flags say are held.
///
/// **Command is control.** The bindings name control -- control-O back from a
/// link, control-Q to quit -- because that is the hand Windows uses; a Mac
/// hand uses command for the same things, and expects command-Q to end a
/// program. Control itself counts too, so a Windows hand on a Mac keyboard is
/// not wrong either. Option is alt.
pub fn modifiers_for(flags: u64) -> Modifiers {
    Modifiers {
        shift: flags & SHIFT != 0,
        ctrl: flags & (CONTROL | COMMAND) != 0,
        alt: flags & OPTION != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_a_talk_is_given_with_are_found_by_position() {
        assert_eq!(key_for(124, Some("\u{F703}")), Key::Right);
        assert_eq!(key_for(123, None), Key::Left);
        assert_eq!(key_for(49, Some(" ")), Key::Space);
        assert_eq!(key_for(36, Some("\r")), Key::Enter);
        assert_eq!(key_for(53, Some("\u{1b}")), Key::Escape);
        assert_eq!(key_for(116, None), Key::PageUp);
        assert_eq!(key_for(121, None), Key::PageDown);
        assert_eq!(key_for(122, None), Key::Function(1));
    }

    #[test]
    fn letters_follow_the_layout_and_digits_do_not() {
        // `kVK_ANSI_Q` is where A is on AZERTY: the letter is what it types.
        assert_eq!(key_for(12, Some("a")), Key::Letter('A'));
        assert_eq!(key_for(3, Some("f")), Key::Letter('F'));
        assert_eq!(key_for(3, Some("F")), Key::Letter('F'));
        assert_eq!(key_for(18, Some("1")), Key::Digit(1));
        assert_eq!(key_for(29, Some("0")), Key::Digit(0));
        // Shift with comma types `<`; the key is still the comma key.
        assert_eq!(key_for(43, Some("<")), Key::Comma);
        assert_eq!(key_for(47, Some(">")), Key::Period);
        assert_eq!(key_for(24, Some("+")), Key::Plus);
        assert_eq!(key_for(27, Some("_")), Key::Minus);
        // Something nothing binds keeps its code.
        assert_eq!(key_for(50, Some("`")), Key::Other(50));
    }

    #[test]
    fn command_is_control_and_option_is_alt() {
        let command_q = modifiers_for(COMMAND);
        assert!(command_q.ctrl && !command_q.shift && !command_q.alt);
        assert!(modifiers_for(CONTROL).ctrl);
        assert!(modifiers_for(OPTION).alt);
        assert!(modifiers_for(SHIFT | COMMAND).shift);
        assert!(modifiers_for(0).is_none());
    }
}
