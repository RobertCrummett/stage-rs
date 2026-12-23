//! Colour and alpha compositing.
//!
//! AGENTS.md §5.2 requires RGB, RGBA, hex colours, transparency, alpha
//! compositing and user-named colour variables, and states that compositing
//! order must be tested.
//!
//! # Which colour space compositing happens in
//!
//! This is the one genuinely contentious decision here, so it is recorded
//! explicitly.
//!
//! Blending in *linear* light is physically correct: it is what happens when
//! two beams of light overlap. Blending in *sRGB* (gamma-encoded) values is
//! what PDF, SVG, Canvas, Cairo, and Typst all actually do by default.
//!
//! This project blends in **sRGB space**, matching the oracle. Choosing linear
//! light would make every semi-transparent overlay in the reference decks land
//! at a different colour than the deck author saw when they wrote it — pres1's
//! `black.transparentize(30%)` title panel would come out visibly darker. The
//! goal is reproducing the decks (§3), not winning a colour-science argument.
//!
//! The components are stored as `f32` rather than `u8` so that repeated
//! compositing does not accumulate rounding error; quantisation to 8 bits
//! happens once, at output.

use crate::units::Ratio;
use std::fmt::{self, Debug};

/// An RGBA colour with non-premultiplied, gamma-encoded sRGB components in the
/// range 0 to 1.
#[derive(Clone, Copy, PartialEq)]
pub struct Color {
    /// The red component.
    pub r: f32,
    /// The green component.
    pub g: f32,
    /// The blue component.
    pub b: f32,
    /// The alpha component, where 0 is fully transparent.
    pub a: f32,
}

impl Color {
    /// Fully transparent. Equivalent to the decks' `rgb("#00000000")`.
    pub const TRANSPARENT: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    /// Opaque black. The page fill in both reference decks.
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    /// Opaque white. The default text colour in both reference decks.
    pub const WHITE: Self = Self { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    /// Opaque red.
    pub const RED: Self = Self { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    /// Opaque green.
    pub const GREEN: Self = Self { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
    /// Opaque blue.
    pub const BLUE: Self = Self { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };

    /// Creates an opaque colour from 8-bit components.
    ///
    /// `const` so that a deck's palette can be a `const`, which is what a
    /// palette wants to be.
    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// Creates a colour from 8-bit components.
    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: a as f32 / 255.0 }
    }

    /// Creates a colour from floating-point components, clamped to 0..=1.
    #[inline]
    pub fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r: unit(r), g: unit(g), b: unit(b), a: unit(a) }
    }

    /// Parses a hex colour.
    ///
    /// Accepts `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`, with or without the
    /// leading `#`. The decks use the 6-digit form for their palettes and the
    /// 8-digit form for `rgb("#00000000")`.
    ///
    /// Returns `None` on malformed input so the caller can emit a diagnostic
    /// naming the source location (§34) rather than silently rendering black.
    ///
    /// `const`, so that a deck's palette entry is checked when the deck is
    /// compiled: `const CGEM: Color = hex("#90C5FB");` with a typo in the
    /// string is a compile error pointing at that line, which is a better
    /// diagnostic than this project could produce on its own.
    pub const fn from_hex(hex: &str) -> Option<Self> {
        // Written against bytes with explicit loops rather than iterators
        // because `const fn` cannot call them; the behaviour is unchanged.
        let raw = hex.as_bytes();
        let b = match raw {
            [b'#', rest @ ..] => rest,
            rest => rest,
        };

        let mut i = 0;
        while i < b.len() {
            if !b[i].is_ascii_hexdigit() {
                return None;
            }
            i += 1;
        }

        /// The value of one hex digit, which the caller has already checked.
        const fn digit(c: u8) -> u8 {
            match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => c - b'A' + 10,
            }
        }
        /// Expands a single hex digit to a byte, so `f` becomes `0xff`.
        const fn nibble(c: u8) -> u8 {
            digit(c) * 17
        }
        const fn byte(hi: u8, lo: u8) -> u8 {
            digit(hi) * 16 + digit(lo)
        }

        match b.len() {
            3 => Some(Self::rgb(nibble(b[0]), nibble(b[1]), nibble(b[2]))),
            4 => Some(Self::rgba(nibble(b[0]), nibble(b[1]), nibble(b[2]), nibble(b[3]))),
            6 => Some(Self::rgb(byte(b[0], b[1]), byte(b[2], b[3]), byte(b[4], b[5]))),
            8 => Some(Self::rgba(
                byte(b[0], b[1]),
                byte(b[2], b[3]),
                byte(b[4], b[5]),
                byte(b[6], b[7]),
            )),
            _ => None,
        }
    }

    /// Makes the colour more transparent by the given factor.
    ///
    /// Scales alpha by `1 - amount`, so `transparentize(30%)` on an opaque
    /// colour yields alpha `0.7`, and applying it twice compounds to `0.49`
    /// rather than subtracting to `0.4`.
    ///
    /// These semantics were confirmed against the oracle — see
    /// `oracle_verified` in this module's tests, and `scripts/probe-color.sh`
    /// to re-derive the values.
    #[inline]
    pub fn transparentize(self, amount: Ratio) -> Self {
        Self { a: unit(self.a * (1.0 - amount.get() as f32)), ..self }
    }

    /// Makes the colour more opaque by the given factor.
    #[inline]
    pub fn opacify(self, amount: Ratio) -> Self {
        Self { a: unit(self.a + (1.0 - self.a) * amount.get() as f32), ..self }
    }

    /// Replaces the alpha component outright.
    #[inline]
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self { a: unit(alpha), ..self }
    }

    /// Whether the colour is fully opaque.
    ///
    /// Worth checking: an opaque fill lets the renderer skip blending
    /// entirely, and lets a covering rectangle discard what is behind it.
    #[inline]
    pub fn is_opaque(self) -> bool {
        self.a >= 1.0
    }

    /// Whether the colour is fully transparent, and so need not be drawn.
    #[inline]
    pub fn is_transparent(self) -> bool {
        self.a <= 0.0
    }

    /// Composites this colour over a backdrop, using the Porter-Duff
    /// source-over operator.
    ///
    /// This is the operator every fill in the decks uses. Layering is
    /// order-dependent, which is exactly what §12 relies on: `image`, then a
    /// black overlay, then text.
    #[inline]
    pub fn over(self, backdrop: Self) -> Self {
        let sa = self.a;
        // An opaque source replaces the backdrop outright. Worth special-casing:
        // the general path divides three times per pixel, and opaque fills are
        // the overwhelming majority of what a slide draws.
        if sa >= 1.0 {
            return self;
        }
        let out_a = sa + backdrop.a * (1.0 - sa);
        if out_a <= 0.0 {
            return Self::TRANSPARENT;
        }
        // Blend premultiplied, then un-premultiply to stay in the
        // non-premultiplied representation this type stores.
        //
        // One reciprocal, not three divisions. This runs once per pixel for
        // every translucent fill on a slide, and a division is twenty-odd
        // cycles against a multiply's four -- two hundred rounded rectangles at
        // half alpha were three times a frame's budget on their own.
        //
        // `x * (1/out_a)` rounds once more than `x / out_a`. The difference is
        // a unit in the last place of an `f32`, four thousand times smaller
        // than the step a colour channel can take once it is written out as a
        // byte, and the ninety reference images do not move.
        let inv = 1.0 / out_a;
        let carried = backdrop.a * (1.0 - sa);
        let blend = |s: f32, d: f32| (s * sa + d * carried) * inv;
        Self {
            r: blend(self.r, backdrop.r),
            g: blend(self.g, backdrop.g),
            b: blend(self.b, backdrop.b),
            a: out_a,
        }
    }

    /// Multiplies alpha by a factor, as a group opacity does.
    ///
    /// Note this is *not* the same as compositing each child separately: §12's
    /// group opacity applies to the composited group, which the renderer must
    /// honour by rendering to a layer first when a group is both non-opaque
    /// and has overlapping children.
    #[inline]
    pub fn fade(self, factor: f32) -> Self {
        Self { a: unit(self.a * factor), ..self }
    }

    /// Linearly interpolates towards another colour, including alpha.
    ///
    /// Used by §21's colour interpolation. Interpolation happens in the same
    /// sRGB space as compositing, for the same consistency reason.
    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    /// Quantises to 8-bit non-premultiplied RGBA.
    ///
    /// Rounds rather than truncating: truncation loses a level on every
    /// round-trip and drifts colours darker over repeated operations.
    #[inline]
    pub fn to_rgba8(self) -> [u8; 4] {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(self.r), q(self.g), q(self.b), q(self.a)]
    }

    /// Quantises to 8-bit premultiplied RGBA, the layout GPU blending expects.
    #[inline]
    pub fn to_premultiplied_rgba8(self) -> [u8; 4] {
        let q = |v: f32| (v.clamp(0.0, 1.0) * self.a.clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(self.r), q(self.g), q(self.b), (self.a.clamp(0.0, 1.0) * 255.0).round() as u8]
    }

    /// Whether two colours agree to within `tolerance` on every component.
    #[inline]
    pub fn approx_eq(self, other: Self, tolerance: f32) -> bool {
        (self.r - other.r).abs() <= tolerance
            && (self.g - other.g).abs() <= tolerance
            && (self.b - other.b).abs() <= tolerance
            && (self.a - other.a).abs() <= tolerance
    }
}

impl Default for Color {
    #[inline]
    fn default() -> Self {
        Self::BLACK
    }
}

impl Debug for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b, a] = self.to_rgba8();
        if a == 255 {
            write!(f, "#{r:02X}{g:02X}{b:02X}")
        } else {
            write!(f, "#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }
}

/// A component brought into `0..=1`, with a NaN becoming nothing.
///
/// Not `f32::clamp`, which hands a NaN straight back. A colour whose opacity
/// was computed -- `with_alpha(c, hits / total)` on a row with no total -- then
/// carried a NaN into the renderer as a compositing factor that is neither
/// opaque nor transparent, and what was drawn was whatever the blend happened
/// to make of it. `stage_doc::mixture` and a deck's `opacity(..)` already order
/// their comparison this way for the same reason; this is the one place every
/// colour passes through.
#[inline]
fn unit(value: f32) -> f32 {
    if value > 0.0 { value.min(1.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f32 = 1e-6;

    #[test]
    fn a_component_that_is_not_a_number_becomes_nothing_rather_than_staying_one() {
        // `f32::clamp` returns a NaN unchanged, so every one of these used to
        // hand back a colour with a NaN in it.
        let nan = f32::NAN;
        assert_eq!(Color::new(nan, 0.5, nan, nan), Color::new(0.0, 0.5, 0.0, 0.0));
        assert_eq!(Color::WHITE.with_alpha(nan).a, 0.0);
        assert_eq!(Color::WHITE.fade(nan).a, 0.0);
        assert_eq!(Color::WHITE.transparentize(Ratio::new(f64::NAN)).a, 0.0);
        assert_eq!(Color::WHITE.with_alpha(0.0).opacify(Ratio::new(f64::NAN)).a, 0.0);
        // And the ends are still the ends.
        assert_eq!(Color::WHITE.with_alpha(7.0).a, 1.0);
        assert_eq!(Color::WHITE.with_alpha(-7.0).a, 0.0);
        assert_eq!(Color::WHITE.with_alpha(f32::INFINITY).a, 1.0);
    }

    #[test]
    fn deck_palettes_parse() {
        // Every colour literal defined in the two reference decks.
        assert_eq!(Color::from_hex("#90C5FB"), Some(Color::rgb(0x90, 0xC5, 0xFB)));
        assert_eq!(Color::from_hex("#797979"), Some(Color::rgb(0x79, 0x79, 0x79)));
        assert_eq!(Color::from_hex("#FF0000"), Some(Color::RED));
        assert_eq!(Color::from_hex("#00FF00"), Some(Color::GREEN));
        assert_eq!(Color::from_hex("#0000FF"), Some(Color::BLUE));
        assert_eq!(Color::from_hex("#37B7EC"), Some(Color::rgb(0x37, 0xB7, 0xEC)));
        assert_eq!(Color::from_hex("#F6906D"), Some(Color::rgb(0xF6, 0x90, 0x6D)));
    }

    #[test]
    fn eight_digit_hex_carries_alpha() {
        // pres2 defines `None = rgb("#00000000")` and uses it to reserve space.
        let none = Color::from_hex("#00000000").expect("valid");
        assert_eq!(none, Color::TRANSPARENT);
        assert!(none.is_transparent());
    }

    #[test]
    fn short_hex_expands_by_repeating_nibbles() {
        // #f00 must become #ff0000, not #f00000.
        assert_eq!(Color::from_hex("#f00"), Some(Color::RED));
        assert_eq!(Color::from_hex("#fff"), Some(Color::WHITE));
        assert_eq!(Color::from_hex("#0000"), Some(Color::TRANSPARENT));
    }

    #[test]
    fn hex_parsing_is_case_insensitive_and_hash_optional() {
        assert_eq!(Color::from_hex("90c5fb"), Color::from_hex("#90C5FB"));
    }

    #[test]
    fn malformed_hex_is_rejected_rather_than_guessed() {
        assert_eq!(Color::from_hex("#12345"), None);
        assert_eq!(Color::from_hex("#GGGGGG"), None);
        assert_eq!(Color::from_hex(""), None);
        assert_eq!(Color::from_hex("#"), None);
    }

    #[test]
    fn transparentize_scales_alpha() {
        // pres1: `fill: black.transparentize(30%)`
        let c = Color::BLACK.transparentize(Ratio::percent(30.0));
        assert!((c.a - 0.7).abs() < TOL);
        // Applying it twice compounds, it does not subtract.
        let twice = c.transparentize(Ratio::percent(30.0));
        assert!((twice.a - 0.49).abs() < TOL);
    }

    #[test]
    fn transparentize_preserves_hue() {
        let c = Color::from_hex("#90C5FB").unwrap().transparentize(Ratio::percent(20.0));
        assert_eq!(
            [c.r, c.g, c.b],
            [f32::from(0x90u8) / 255.0, f32::from(0xC5u8) / 255.0, f32::from(0xFBu8) / 255.0]
        );
    }

    #[test]
    fn opacify_is_the_inverse_direction() {
        let half = Color::BLACK.with_alpha(0.5);
        assert!((half.opacify(Ratio::percent(100.0)).a - 1.0).abs() < TOL);
        assert!((half.opacify(Ratio::ZERO).a - 0.5).abs() < TOL);
    }

    #[test]
    fn opaque_source_replaces_the_backdrop() {
        assert_eq!(Color::RED.over(Color::WHITE), Color::RED);
    }

    #[test]
    fn transparent_source_leaves_the_backdrop() {
        assert_eq!(Color::TRANSPARENT.over(Color::WHITE), Color::WHITE);
    }

    #[test]
    fn half_alpha_black_over_white_is_mid_grey() {
        let out = Color::BLACK.with_alpha(0.5).over(Color::WHITE);
        assert!(out.approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), TOL));
    }

    #[test]
    fn the_title_panel_composites_correctly() {
        // pres1's title card: black at 30% transparency over the background image.
        // With alpha 0.7, a white backdrop must come through at exactly 30%.
        let panel = Color::BLACK.transparentize(Ratio::percent(30.0));
        let out = panel.over(Color::WHITE);
        assert!(out.approx_eq(Color::new(0.3, 0.3, 0.3, 1.0), 1e-6));
        assert!(out.is_opaque());
    }

    #[test]
    fn compositing_order_matters() {
        // §12 depends on this: image, then black overlay, then text.
        let a = Color::RED.with_alpha(0.5);
        let b = Color::BLUE.with_alpha(0.5);
        assert_ne!(a.over(b), b.over(a));
    }

    #[test]
    fn compositing_is_associative() {
        // Grouping must not change the result, or nested groups would shift colour.
        let a = Color::RED.with_alpha(0.6);
        let b = Color::GREEN.with_alpha(0.4);
        let c = Color::BLUE.with_alpha(0.8);
        assert!(a.over(b).over(c).approx_eq(a.over(b.over(c)), 1e-5));
    }

    #[test]
    fn two_transparent_layers_stay_transparent() {
        let out = Color::TRANSPARENT.over(Color::TRANSPARENT);
        assert!(out.is_transparent());
        // Must not produce NaN from the zero-alpha division.
        assert!(out.r.is_finite() && out.g.is_finite() && out.b.is_finite());
    }

    #[test]
    fn partial_over_partial_accumulates_alpha() {
        let out = Color::BLACK.with_alpha(0.5).over(Color::WHITE.with_alpha(0.5));
        // 0.5 + 0.5*(1-0.5) = 0.75
        assert!((out.a - 0.75).abs() < TOL);
    }

    #[test]
    fn quantisation_rounds_rather_than_truncates() {
        // 0.5 -> 127.5, which must round to 128, not truncate to 127.
        assert_eq!(Color::new(0.5, 0.5, 0.5, 1.0).to_rgba8(), [128, 128, 128, 255]);
        // Round-tripping an 8-bit colour must be lossless.
        let c = Color::rgb(0x90, 0xC5, 0xFB);
        assert_eq!(c.to_rgba8(), [0x90, 0xC5, 0xFB, 255]);
    }

    #[test]
    fn premultiplication_scales_channels_by_alpha() {
        let c = Color::WHITE.with_alpha(0.5);
        assert_eq!(c.to_premultiplied_rgba8(), [128, 128, 128, 128]);
        assert_eq!(c.to_rgba8(), [255, 255, 255, 128]);
    }

    #[test]
    fn lerp_interpolates_endpoints_and_alpha() {
        assert_eq!(Color::BLACK.lerp(Color::WHITE, 0.0), Color::BLACK);
        assert_eq!(Color::BLACK.lerp(Color::WHITE, 1.0), Color::WHITE);
        let mid = Color::BLACK.lerp(Color::WHITE, 0.5);
        assert!(mid.approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), TOL));

        let fade = Color::RED.lerp(Color::TRANSPARENT, 0.5);
        assert!((fade.a - 0.5).abs() < TOL);
    }

    #[test]
    fn out_of_range_components_are_clamped() {
        let c = Color::new(2.0, -1.0, 0.5, 5.0);
        assert_eq!(c.to_rgba8(), [255, 0, 128, 255]);
    }

    /// Values measured from the Typst oracle on 2026-08-26 by rendering
    /// `scripts/probe-color.sh` and sampling the resulting PNG. These pin our
    /// compositing against the renderer the decks were authored in.
    ///
    /// Agreement is asserted to within 1/255, not exactly. The oracle
    /// quantises alpha to 8 bits at every step — `transparentize(50%)` becomes
    /// alpha `128/255 = 0.50196`, not `0.5` — so its results differ from exact
    /// arithmetic by up to one least-significant bit. Storing `f32` makes us
    /// *more* accurate, and this is a deliberate divergence well inside the
    /// structural tolerances the golden-image harness uses.
    #[test]
    fn oracle_verified_compositing_over_white() {
        const ONE_LSB: f32 = 1.0 / 255.0;

        let cases: &[(Color, [u8; 3])] = &[
            (Color::BLACK.transparentize(Ratio::percent(30.0)), [76, 76, 76]),
            (Color::BLACK.transparentize(Ratio::percent(50.0)), [127, 127, 127]),
            (
                Color::from_hex("#90C5FB").unwrap().transparentize(Ratio::percent(20.0)),
                [166, 209, 252],
            ),
            (
                Color::BLACK
                    .transparentize(Ratio::percent(30.0))
                    .transparentize(Ratio::percent(30.0)),
                [130, 130, 130],
            ),
        ];

        for (src, expected) in cases {
            let got = src.over(Color::WHITE);
            let want = Color::rgb(expected[0], expected[1], expected[2]);
            assert!(
                got.approx_eq(want, ONE_LSB),
                "compositing {src:?} over white gave {got:?}, oracle said {want:?}"
            );
        }
    }

    #[test]
    fn debug_omits_alpha_when_opaque() {
        assert_eq!(format!("{:?}", Color::from_hex("#90C5FB").unwrap()), "#90C5FB");
        assert_eq!(format!("{:?}", Color::TRANSPARENT), "#00000000");
    }
}
