//! Lengths, colours and alignments, as values a deck writes.
//!
//! Free functions rather than methods on `f64`. `inches(1.0)` says what it is
//! at the point of use and can be found by searching for it; `1.0.inches()`
//! reads well in a chain and badly everywhere else, and requires a trait to be
//! in scope before a number knows what an inch is.
//!
//! # Two length types, deliberately
//!
//! `inches` and `pt` produce an [`Abs`]: a length that is what it says.
//! `percent` and `em` produce a [`Relative`]: a length that depends on
//! something else — the container, or the text size in force.
//!
//! Anything that *can* be relative takes `impl Into<Relative>`, and an `Abs`
//! converts, so `boxed().width(inches(6.5))` and `boxed().width(percent(100.0))`
//! both work. Anything that *must* be absolute — a font size, a stroke
//! thickness — takes `Abs`, so `text("x").size(percent(50.0))` does not
//! compile. The earlier version took `Relative` everywhere and quietly threw
//! the relative part away, which is exactly the class of mistake §15 asks the
//! types to catch.
//!
//! A width may be either:
//!
//! ```
//! # use stage_deck::prelude::*;
//! boxed().width(inches(6.5));
//! boxed().width(percent(100.0));
//! ```
//!
//! A text size may not, and this is what says so. §35 asks for compile-fail
//! tests exactly where a compile error *is* the intended diagnostic, so that a
//! refactor cannot quietly make the wrong thing compile again:
//!
//! ```compile_fail
//! # use stage_deck::prelude::*;
//! text("x").size(percent(50.0));
//! ```

use stage_core::{Abs, Color, Ratio};
use stage_doc::Relative;

/// A length in inches. The unit the reference decks are written in.
pub fn inches(value: f64) -> Abs {
    Abs::inches(value)
}

/// A length in points.
pub fn pt(value: f64) -> Abs {
    Abs::pt(value)
}

/// A length in millimetres.
pub fn mm(value: f64) -> Abs {
    Abs::mm(value)
}

/// A length in centimetres.
pub fn cm(value: f64) -> Abs {
    Abs::cm(value)
}

/// A length in multiples of the text size in force.
///
/// Resolved where it is *used*, not where it is written, which is what makes a
/// helper written once look right at every size it is called with.
pub fn em(value: f64) -> Relative {
    Relative::em(value)
}

/// A fraction of the containing dimension. `percent(50.0)` is half of it.
pub fn percent(value: f64) -> Relative {
    Relative::ratio(value / 100.0)
}

/// A colour from its components.
///
/// `const`, so a palette entry can be one. See [`hex`].
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::rgb(r, g, b)
}

/// A colour from its components and an opacity, where 255 is opaque.
///
/// `const`, so a palette entry can be one. See [`hex`].
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::rgba(r, g, b, a)
}

/// A colour from a hex string, as a deck's palette is usually written.
///
/// Panics on a malformed string rather than returning an option. A palette
/// entry is a constant at the top of the deck, so the failure is immediate and
/// points at the line the author is already looking at; threading a `Result`
/// through every colour costs more than it saves. [`Color::from_hex`] is there
/// for the case where the string is not a constant.
///
/// Accepts `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`, with or without the `#`.
///
/// `const`, which is what makes the panic worth having: a palette is a set of
/// consts at the top of a deck, and in a const the panic happens when the deck
/// is *compiled*, with `rustc` pointing at the offending line. A typo in a
/// colour becomes a compile error rather than a black rectangle in a talk.
///
/// ```compile_fail
/// # use stage_deck::prelude::*;
/// const WRONG: Color = hex("#12345");
/// ```
pub const fn hex(value: &str) -> Color {
    match Color::from_hex(value) {
        Some(colour) => colour,
        // `const fn` cannot format, so the value is not in the message. The
        // span is, which is the half that matters.
        None => panic!("not a colour: write it as `#RRGGBB`, or `#RRGGBBAA` for transparency"),
    }
}

/// Makes a colour more transparent, as a percentage of what opacity it has.
///
/// `transparentize(BLACK, 20.0)` is the decks' `black.transparentize(20%)`: a
/// panel that lets a fifth of the figure behind it through. Applied twice it
/// compounds rather than subtracting, which is what makes it composable.
pub fn transparentize(colour: Color, percent: f64) -> Color {
    colour.transparentize(Ratio::percent(percent))
}

/// Sets a colour's opacity outright, where `1.0` is opaque.
///
/// The other way to say the same thing, and the one to reach for when the
/// number comes from data rather than from a design decision.
///
/// Outside `0.0..=1.0` is clamped, and a NaN becomes nothing -- which is what
/// a number that comes from data sometimes is.
pub fn with_alpha(colour: Color, alpha: f64) -> Color {
    Color::new(colour.r, colour.g, colour.b, alpha as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_carry_their_unit_rather_than_a_number() {
        assert_eq!(inches(1.0), Abs::pt(72.0));
        assert_eq!(pt(72.0), Abs::inches(1.0));
        assert_eq!(percent(50.0).ratio, 0.5);
        assert_eq!(em(2.0).em, 2.0);
    }

    #[test]
    fn an_em_is_not_a_fraction_of_the_container() {
        // Collapsing the two is wrong by orders of magnitude: a fifth of a
        // 44pt kern is nine points; a fifth of a sixteen-inch page is three
        // inches. The types keep them apart.
        assert_eq!(em(2.0).ratio, 0.0);
        assert_eq!(percent(50.0).em, 0.0);
        assert_eq!(em(2.0).abs, Abs::ZERO);
    }

    #[test]
    fn an_absolute_length_goes_where_a_relative_one_is_wanted() {
        let width: Relative = inches(6.5).into();
        assert_eq!(width.abs, Abs::inches(6.5));
    }

    #[test]
    fn a_hex_colour_reads_as_written() {
        assert_eq!(hex("#90C5FB").to_rgba8()[..3], [0x90, 0xC5, 0xFB]);
        assert_eq!(hex("90C5FB"), hex("#90C5FB"));
    }

    #[test]
    fn transparency_survives_the_hex_form() {
        // The reference decks write occlusion panels this way.
        assert_eq!(hex("#00000000").to_rgba8()[3], 0);
    }

    #[test]
    fn transparency_is_written_the_way_the_decks_write_it() {
        // A fifth of the way to invisible, and compounding rather than
        // subtracting when applied again.
        let once = transparentize(Color::BLACK, 20.0);
        assert!((f64::from(once.a) - 0.8).abs() < 1e-6);
        let twice = transparentize(once, 20.0);
        assert!((f64::from(twice.a) - 0.64).abs() < 1e-6);
    }

    #[test]
    fn alpha_can_be_set_outright() {
        assert!((f64::from(with_alpha(Color::WHITE, 0.25).a) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn an_opacity_that_is_not_a_number_is_none_rather_than_a_nan_in_the_colour() {
        // A fraction of nothing: `hits / total` on a row with no total.
        assert_eq!(with_alpha(Color::WHITE, f64::NAN).a, 0.0);
        assert_eq!(transparentize(Color::WHITE, f64::NAN).a, 0.0);
    }

    #[test]
    #[should_panic(expected = "not a colour")]
    fn a_malformed_colour_says_so_rather_than_drawing_something_else() {
        // Called on a runtime value, this panics. Called on a literal in a
        // `const`, the same panic is a compile error — see the doc test.
        let written_by_a_human = String::from("#12345");
        let _ = hex(&written_by_a_human);
    }

    #[test]
    fn a_palette_can_be_const() {
        // Which is what a palette wants to be, and the reason `hex` is a
        // `const fn` at all.
        const CGEM: Color = hex("#90C5FB");
        assert_eq!(CGEM.to_rgba8()[..3], [0x90, 0xC5, 0xFB]);
    }
}
