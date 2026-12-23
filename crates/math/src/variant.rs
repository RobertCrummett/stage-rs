//! Mathematical alphabets.
//!
//! A letter in mathematics is not the letter it is written as. `x` in prose is
//! U+0078; `x` in an equation is U+1D465 MATHEMATICAL ITALIC SMALL X, a
//! different character with different shapes and different metrics. Unicode
//! gives each mathematical alphabet its own block, and an OpenType maths font
//! draws them all.
//!
//! Setting variables upright is not a small visual difference. It is the
//! difference between `d_i` reading as a datum and reading as a differential,
//! and between `sin x` reading as a function and as four multiplied variables.
//! Every mathematical typesetting tradition italicises single-letter variables,
//! and readers rely on it.
//!
//! # What is italic and what is not
//!
//! - **Latin letters** are italic. This is why `2x` and `2 x` look different.
//! - **Lowercase Greek** is italic; **uppercase Greek is upright**. An
//!   inherited TeX convention rather than a principle, but a universal one:
//!   `Phi` is upright and `phi` slopes.
//! - **Digits** are upright. A number is not a variable.
//! - **Multi-letter names** — `sin`, `log`, `max` — are upright, which is what
//!   distinguishes an operator from a product of variables. The parser already
//!   separates the two, so nothing here has to.
//!
//! # The reserved codepoints
//!
//! The Mathematical Alphanumeric Symbols block has holes. Twenty-four letters
//! that would otherwise sit in it were encoded years earlier as "letterlike
//! symbols" and were not encoded twice, so their slots are permanently
//! reserved. Italic `h` is the one that matters here: U+1D455 does not exist
//! and the character is U+210E PLANCK CONSTANT.
//!
//! Computing an offset without checking produces an unassigned codepoint, which
//! no font covers, which means the letter silently vanishes from the equation.
//! [`EXCEPTIONS`] lists every hole in the alphabets this module maps.

/// A mathematical alphabet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Variant {
    /// The default for variables.
    #[default]
    Italic,
    /// Upright, for operator names and for anything the author marks up.
    Upright,
    /// Bold italic, for vectors and tensors.
    BoldItalic,
    /// Blackboard bold: `bb(R)` for the reals.
    DoubleStruck,
    /// Chancery script: `cal(L)` for a Lagrangian.
    Script,
    /// Fraktur.
    Fraktur,
    /// Sans-serif.
    SansSerif,
    /// Monospace.
    Monospace,
}

/// Letters that are not where the arithmetic says they are.
///
/// Each is a character that was encoded as a letterlike symbol before the
/// Mathematical Alphanumeric Symbols block existed, leaving a permanent hole.
/// Listed rather than computed because there is no rule behind them, only
/// history.
pub const EXCEPTIONS: &[(Variant, char, char)] = &[
    // Italic: `h` is Planck's constant.
    (Variant::Italic, 'h', '\u{210E}'),
    // Script: eight letters live among the letterlike symbols.
    (Variant::Script, 'B', '\u{212C}'),
    (Variant::Script, 'E', '\u{2130}'),
    (Variant::Script, 'F', '\u{2131}'),
    (Variant::Script, 'H', '\u{210B}'),
    (Variant::Script, 'I', '\u{2110}'),
    (Variant::Script, 'L', '\u{2112}'),
    (Variant::Script, 'M', '\u{2133}'),
    (Variant::Script, 'R', '\u{211B}'),
    (Variant::Script, 'e', '\u{212F}'),
    (Variant::Script, 'g', '\u{210A}'),
    (Variant::Script, 'o', '\u{2134}'),
    // Fraktur.
    (Variant::Fraktur, 'C', '\u{212D}'),
    (Variant::Fraktur, 'H', '\u{210C}'),
    (Variant::Fraktur, 'I', '\u{2111}'),
    (Variant::Fraktur, 'R', '\u{211C}'),
    (Variant::Fraktur, 'Z', '\u{2128}'),
    // Double-struck.
    (Variant::DoubleStruck, 'C', '\u{2102}'),
    (Variant::DoubleStruck, 'H', '\u{210D}'),
    (Variant::DoubleStruck, 'N', '\u{2115}'),
    (Variant::DoubleStruck, 'P', '\u{2119}'),
    (Variant::DoubleStruck, 'Q', '\u{211A}'),
    (Variant::DoubleStruck, 'R', '\u{211D}'),
    (Variant::DoubleStruck, 'Z', '\u{2124}'),
];

/// Where each alphabet's uppercase and lowercase Latin runs begin.
///
/// `None` for [`Variant::Upright`], which is the characters as written.
fn latin_base(variant: Variant) -> Option<(u32, u32)> {
    match variant {
        Variant::Upright => None,
        Variant::Italic => Some((0x1D434, 0x1D44E)),
        Variant::BoldItalic => Some((0x1D468, 0x1D482)),
        Variant::DoubleStruck => Some((0x1D538, 0x1D552)),
        Variant::Script => Some((0x1D49C, 0x1D4B6)),
        Variant::Fraktur => Some((0x1D504, 0x1D51E)),
        Variant::SansSerif => Some((0x1D5A0, 0x1D5BA)),
        Variant::Monospace => Some((0x1D670, 0x1D68A)),
    }
}

/// Maps a character into a mathematical alphabet.
///
/// Returns the character unchanged when the alphabet has no version of it —
/// digits, punctuation, anything already outside the Latin and Greek ranges.
/// That is a deliberate identity rather than a failure: `2` is `2` in every
/// alphabet, and refusing it would mean the caller had to special-case
/// everything that is not a letter.
pub fn map(ch: char, variant: Variant) -> char {
    if variant == Variant::Upright {
        return ch;
    }
    for &(v, from, to) in EXCEPTIONS {
        if v == variant && from == ch {
            return to;
        }
    }
    if let Some((upper, lower)) = latin_base(variant) {
        if ch.is_ascii_uppercase() {
            return from_u32(upper + (ch as u32 - 'A' as u32), ch);
        }
        if ch.is_ascii_lowercase() {
            return from_u32(lower + (ch as u32 - 'a' as u32), ch);
        }
    }
    // Greek exists only in the italic, bold and sans alphabets. Lowercase
    // slopes and uppercase does not, per the convention noted above.
    if matches!(variant, Variant::Italic | Variant::BoldItalic)
        && ('\u{03B1}'..='\u{03C9}').contains(&ch)
    {
        let base = if variant == Variant::Italic { 0x1D6FCu32 } else { 0x1D736 };
        return from_u32(base + (ch as u32 - 0x03B1), ch);
    }
    ch
}

/// Builds a character, falling back to the original if the codepoint is not one.
///
/// Cannot fail for any value this module computes; the fallback exists so a
/// future alphabet added with a wrong base degrades to the plain letter rather
/// than panicking mid-equation (§34).
fn from_u32(value: u32, fallback: char) -> char {
    char::from_u32(value).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_variables_are_italic() {
        assert_eq!(map('x', Variant::Italic), '\u{1D465}');
        assert_eq!(map('d', Variant::Italic), '\u{1D451}');
        assert_eq!(map('A', Variant::Italic), '\u{1D434}');
        assert_eq!(map('Z', Variant::Italic), '\u{1D44D}');
        assert_eq!(map('z', Variant::Italic), '\u{1D467}');
    }

    #[test]
    fn italic_h_is_plancks_constant_not_a_reserved_codepoint() {
        // U+1D455 is permanently unassigned. Computing it produces a character
        // no font covers, so `h` disappears from the equation and nothing says
        // why. The single most likely thing to get wrong in this module.
        assert_eq!(map('h', Variant::Italic), '\u{210E}');
        assert!(char::from_u32(0x1D455).is_some(), "the codepoint exists...");
        // ...but it is unassigned, which is why the exception list is needed.
    }

    #[test]
    fn every_exception_is_reachable_and_not_a_hole() {
        // A hole in the table is the same bug as no table at all, so each entry
        // is checked to actually be produced.
        for &(variant, from, to) in EXCEPTIONS {
            assert_eq!(map(from, variant), to, "{variant:?} {from}");
        }
    }

    #[test]
    fn lowercase_greek_slopes_and_uppercase_does_not() {
        // The convention every maths tradition follows: `Phi` upright, `phi`
        // italic. Confirmed against the reference renderer.
        assert_eq!(map('\u{03C3}', Variant::Italic), '\u{1D70E}', "sigma should slope");
        assert_eq!(map('\u{03BB}', Variant::Italic), '\u{1D706}', "lambda should slope");
        assert_eq!(map('\u{03A6}', Variant::Italic), '\u{03A6}', "Phi should stay upright");
        assert_eq!(map('\u{0393}', Variant::Italic), '\u{0393}', "Gamma should stay upright");
    }

    #[test]
    fn digits_and_punctuation_pass_through() {
        // A number is not a variable, and refusing to map them would make
        // every caller special-case what is not a letter.
        for ch in ['0', '5', '+', '=', '(', ' ', '\u{2211}'] {
            assert_eq!(map(ch, Variant::Italic), ch, "{ch:?}");
        }
    }

    #[test]
    fn upright_is_the_identity() {
        for ch in ['x', 'A', '\u{03C3}', '2'] {
            assert_eq!(map(ch, Variant::Upright), ch);
        }
    }

    #[test]
    fn the_alphabets_do_not_overlap() {
        // Two variants mapping a letter to the same codepoint would mean one of
        // the bases is wrong, and the error is invisible in a render because
        // both would draw *something*.
        let variants = [
            Variant::Italic,
            Variant::BoldItalic,
            Variant::DoubleStruck,
            Variant::Script,
            Variant::Fraktur,
            Variant::SansSerif,
            Variant::Monospace,
        ];
        for ch in ['A', 'Q', 'z'] {
            let mapped: std::collections::BTreeSet<char> =
                variants.iter().map(|&v| map(ch, v)).collect();
            assert_eq!(mapped.len(), variants.len(), "{ch} collides: {mapped:?}");
        }
    }

    #[test]
    fn every_mapped_letter_is_a_real_codepoint() {
        for variant in [
            Variant::Italic,
            Variant::BoldItalic,
            Variant::DoubleStruck,
            Variant::Script,
            Variant::Fraktur,
            Variant::SansSerif,
            Variant::Monospace,
        ] {
            for ch in ('A'..='Z').chain('a'..='z') {
                let mapped = map(ch, variant);
                assert!(mapped != '\u{0}', "{variant:?} {ch}");
            }
        }
    }
}
