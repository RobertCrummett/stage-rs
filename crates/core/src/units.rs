//! The unit system.
//!
//! AGENTS.md §32 requires a logical coordinate system with inches, points,
//! percentages and relative dimensions, converted to one canonical
//! representation, with conversion confined to one place rather than scattered
//! through rendering code.
//!
//! The canonical unit is the **typographic point**, 1/72 inch. Points were
//! chosen over inches because PDF's default user space is already in points
//! (ADR-0008) and font metrics are conventionally expressed in them, so the two
//! largest consumers need no conversion at all.
//!
//! There are five kinds of length measurement, and they differ in *what they need to
//! know* before they become a concrete distance:
//!
//! | Type | Depends on | Example |
//! |---|---|---|
//! | [`Abs`] | nothing | `0.3in`, `32pt` |
//! | [`Em`] | font size | `0.5em` leading |
//! | [`Length`] | font size | `1.15in + 0.2em` |
//! | [`Ratio`] | a reference length | `100%` |
//! | [`Rel`] | both | `50% + 1in` |
//!
//! Resolution is explicit: a [`Rel`] cannot be turned into an [`Abs`] without
//! supplying both the reference length and the font size, so it is impossible
//! to accidentally treat a percentage as an absolute distance.

use std::fmt::{self, Debug, Display};
use std::iter::Sum;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

/// Points per inch.
const PT_PER_IN: f64 = 72.0;
/// Points per millimetre.
const PT_PER_MM: f64 = PT_PER_IN / 25.4;

/// An absolute length, stored in points.
///
/// This is the canonical representation every other unit resolves into.
#[derive(Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Abs(f64);

impl Abs {
    /// A length of zero.
    pub const ZERO: Self = Self(0.0);
    /// An infinite length, used as the identity for `min`.
    pub const INFINITE: Self = Self(f64::INFINITY);

    /// Creates a length from points.
    #[inline]
    pub const fn pt(points: f64) -> Self {
        Self(points)
    }

    /// Creates a length from inches.
    #[inline]
    pub fn inches(inches: f64) -> Self {
        Self(inches * PT_PER_IN)
    }

    /// Creates a length from millimetres.
    #[inline]
    pub fn mm(mm: f64) -> Self {
        Self(mm * PT_PER_MM)
    }

    /// Creates a length from centimetres.
    #[inline]
    pub fn cm(cm: f64) -> Self {
        Self::mm(cm * 10.0)
    }

    /// The length in points.
    #[inline]
    pub const fn to_pt(self) -> f64 {
        self.0
    }

    /// The length in inches.
    #[inline]
    pub fn to_inches(self) -> f64 {
        self.0 / PT_PER_IN
    }

    /// The length in device pixels at the given pixels-per-inch.
    ///
    /// This is the *only* place logical units become device units. ADR-0002
    /// requires that conversion happen once, in the viewport transform.
    #[inline]
    pub fn to_px(self, ppi: f64) -> f64 {
        self.to_inches() * ppi
    }

    /// Whether the length is finite.
    #[inline]
    pub fn is_finite(self) -> bool {
        self.0.is_finite()
    }

    /// Whether two lengths agree to within `tolerance`.
    ///
    /// Exact equality is almost always the wrong test for a *derived* length.
    /// `Abs::inches(0.3)` is 21.599999999999998pt, not 21.6pt, because 0.3 has
    /// no exact binary representation — so any length that has been through a
    /// unit conversion, a transform or a layout pass must be compared with a
    /// tolerance.
    ///
    /// Exact equality remains correct for lengths that are only ever copied,
    /// and for whole-inch values like the 16x9 page, whose point values happen
    /// to be exactly representable.
    #[inline]
    pub fn approx_eq(self, other: Self, tolerance: Self) -> bool {
        (self - other).abs() <= tolerance
    }

    /// The absolute value of the length.
    #[inline]
    pub fn abs(self) -> Self {
        Self(self.0.abs())
    }

    /// The smaller of two lengths.
    #[inline]
    pub fn min(self, other: Self) -> Self {
        Self(self.0.min(other.0))
    }

    /// The larger of two lengths.
    #[inline]
    pub fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }

    /// Clamps the length into a range.
    #[inline]
    pub fn clamp(self, min: Self, max: Self) -> Self {
        self.max(min).min(max)
    }

    /// Linearly interpolates towards `other`, where `t` of 0 yields `self`.
    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self(self.0 + (other.0 - self.0) * t)
    }
}

/// A length as a multiple of the current font size.
#[derive(Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Em(f64);

impl Em {
    /// Zero ems.
    pub const ZERO: Self = Self(0.0);

    /// Creates a length from a multiple of the font size.
    #[inline]
    pub const fn new(factor: f64) -> Self {
        Self(factor)
    }

    /// The multiple of the font size.
    #[inline]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// Resolves against a font size.
    #[inline]
    pub fn at(self, font_size: Abs) -> Abs {
        Abs(self.0 * font_size.0)
    }
}

/// A length that may mix absolute and font-relative parts, as in `1in + 0.2em`.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Length {
    /// The absolute component.
    pub abs: Abs,
    /// The font-relative component.
    pub em: Em,
}

impl Length {
    /// A length of zero.
    pub const ZERO: Self = Self { abs: Abs::ZERO, em: Em::ZERO };

    /// Resolves against a font size.
    #[inline]
    pub fn resolve(self, font_size: Abs) -> Abs {
        self.abs + self.em.at(font_size)
    }
}

impl From<Abs> for Length {
    #[inline]
    fn from(abs: Abs) -> Self {
        Self { abs, em: Em::ZERO }
    }
}

impl From<Em> for Length {
    #[inline]
    fn from(em: Em) -> Self {
        Self { abs: Abs::ZERO, em }
    }
}

/// An angle, stored in radians.
///
/// The decks author angles in degrees (`rotate(270deg)`, `45deg`), but every
/// consumer is a trigonometric function, so radians is the canonical form and
/// degrees are a constructor.
#[derive(Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Angle(f64);

impl Angle {
    /// A zero angle.
    pub const ZERO: Self = Self(0.0);

    /// Creates an angle from radians.
    #[inline]
    pub const fn rad(radians: f64) -> Self {
        Self(radians)
    }

    /// Creates an angle from degrees.
    #[inline]
    pub fn deg(degrees: f64) -> Self {
        Self(degrees.to_radians())
    }

    /// The angle in radians.
    #[inline]
    pub const fn to_rad(self) -> f64 {
        self.0
    }

    /// The angle in degrees.
    #[inline]
    pub fn to_deg(self) -> f64 {
        self.0.to_degrees()
    }

    /// The sine and cosine of the angle.
    ///
    /// Returned together because every use here needs both, and computing them
    /// in one place keeps a rotation matrix consistent.
    #[inline]
    pub fn sin_cos(self) -> (f64, f64) {
        self.0.sin_cos()
    }
}

impl Debug for Angle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}deg", self.to_deg())
    }
}

/// A fraction of some reference length. `1.0` means 100%.
#[derive(Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Ratio(f64);

impl Ratio {
    /// Zero percent.
    pub const ZERO: Self = Self(0.0);
    /// One hundred percent.
    pub const ONE: Self = Self(1.0);

    /// Creates a ratio, where `1.0` is 100%.
    #[inline]
    pub const fn new(factor: f64) -> Self {
        Self(factor)
    }

    /// Creates a ratio from a percentage, where `100.0` is 100%.
    #[inline]
    pub fn percent(percent: f64) -> Self {
        Self(percent / 100.0)
    }

    /// The ratio as a factor, where `1.0` is 100%.
    #[inline]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// Resolves against a reference length.
    #[inline]
    pub fn of(self, whole: Abs) -> Abs {
        Abs(self.0 * whole.0)
    }
}

/// A length that may mix a ratio with an absolute and font-relative part,
/// as in `50% + 1in`.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Rel {
    /// The relative component.
    pub rel: Ratio,
    /// The absolute and font-relative component.
    pub abs: Length,
}

impl Rel {
    /// A relative length of zero.
    pub const ZERO: Self = Self { rel: Ratio::ZERO, abs: Length::ZERO };

    /// Resolves against a reference length and a font size.
    ///
    /// Both are required, so a percentage can never be mistaken for an
    /// absolute distance.
    #[inline]
    pub fn resolve(self, whole: Abs, font_size: Abs) -> Abs {
        self.rel.of(whole) + self.abs.resolve(font_size)
    }
}

impl From<Abs> for Rel {
    #[inline]
    fn from(abs: Abs) -> Self {
        Self { rel: Ratio::ZERO, abs: abs.into() }
    }
}

impl From<Ratio> for Rel {
    #[inline]
    fn from(rel: Ratio) -> Self {
        Self { rel, abs: Length::ZERO }
    }
}

impl From<Length> for Rel {
    #[inline]
    fn from(abs: Length) -> Self {
        Self { rel: Ratio::ZERO, abs }
    }
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

/// Implements the usual arithmetic for a newtype wrapping a single `f64`.
macro_rules! impl_scalar_ops {
    ($ty:ty) => {
        impl Add for $ty {
            type Output = Self;
            #[inline]
            fn add(self, rhs: Self) -> Self {
                Self(self.0 + rhs.0)
            }
        }

        impl Sub for $ty {
            type Output = Self;
            #[inline]
            fn sub(self, rhs: Self) -> Self {
                Self(self.0 - rhs.0)
            }
        }

        impl Neg for $ty {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self(-self.0)
            }
        }

        impl Mul<f64> for $ty {
            type Output = Self;
            #[inline]
            fn mul(self, rhs: f64) -> Self {
                Self(self.0 * rhs)
            }
        }

        impl Mul<$ty> for f64 {
            type Output = $ty;
            #[inline]
            fn mul(self, rhs: $ty) -> $ty {
                <$ty>::from(rhs.0 * self)
            }
        }

        impl Div<f64> for $ty {
            type Output = Self;
            #[inline]
            fn div(self, rhs: f64) -> Self {
                Self(self.0 / rhs)
            }
        }

        /// Dividing two like quantities yields a bare ratio.
        impl Div for $ty {
            type Output = f64;
            #[inline]
            fn div(self, rhs: Self) -> f64 {
                self.0 / rhs.0
            }
        }

        impl AddAssign for $ty {
            #[inline]
            fn add_assign(&mut self, rhs: Self) {
                self.0 += rhs.0;
            }
        }

        impl SubAssign for $ty {
            #[inline]
            fn sub_assign(&mut self, rhs: Self) {
                self.0 -= rhs.0;
            }
        }

        impl Sum for $ty {
            fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
                iter.fold(Self(0.0), Add::add)
            }
        }

        impl From<f64> for $ty {
            #[inline]
            fn from(value: f64) -> Self {
                Self(value)
            }
        }
    };
}

impl_scalar_ops!(Abs);
impl_scalar_ops!(Em);
impl_scalar_ops!(Ratio);
impl_scalar_ops!(Angle);

/// Implements component-wise arithmetic for a composite length type.
macro_rules! impl_composite_ops {
    ($ty:ty, $($field:ident),+) => {
        impl Add for $ty {
            type Output = Self;
            #[inline]
            fn add(self, rhs: Self) -> Self {
                Self { $($field: self.$field + rhs.$field),+ }
            }
        }

        impl Sub for $ty {
            type Output = Self;
            #[inline]
            fn sub(self, rhs: Self) -> Self {
                Self { $($field: self.$field - rhs.$field),+ }
            }
        }

        impl Neg for $ty {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self { $($field: -self.$field),+ }
            }
        }

        impl Mul<f64> for $ty {
            type Output = Self;
            #[inline]
            fn mul(self, rhs: f64) -> Self {
                Self { $($field: self.$field * rhs),+ }
            }
        }

        impl Div<f64> for $ty {
            type Output = Self;
            #[inline]
            fn div(self, rhs: f64) -> Self {
                Self { $($field: self.$field / rhs),+ }
            }
        }
    };
}

impl_composite_ops!(Length, abs, em);
impl_composite_ops!(Rel, rel, abs);

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

impl Debug for Abs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.0)
    }
}

impl Display for Abs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Debug::fmt(self, f)
    }
}

impl Debug for Em {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}em", self.0)
    }
}

impl Debug for Ratio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0 * 100.0)
    }
}

impl Debug for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.abs == Abs::ZERO, self.em == Em::ZERO) {
            (false, true) => Debug::fmt(&self.abs, f),
            (true, false) => Debug::fmt(&self.em, f),
            (true, true) => write!(f, "0pt"),
            (false, false) => write!(f, "{:?} + {:?}", self.abs, self.em),
        }
    }
}

impl Debug for Rel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.rel == Ratio::ZERO, self.abs == Length::ZERO) {
            (false, true) => Debug::fmt(&self.rel, f),
            (true, _) => Debug::fmt(&self.abs, f),
            (false, false) => write!(f, "{:?} + {:?}", self.rel, self.abs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page size used by both reference presentations.
    const PAGE_W: Abs = Abs::pt(16.0 * 72.0);

    #[test]
    fn inch_conversion_is_exact_for_the_reference_page() {
        assert_eq!(Abs::inches(16.0), PAGE_W);
        assert_eq!(Abs::inches(9.0).to_pt(), 648.0);
        assert_eq!(PAGE_W.to_inches(), 16.0);
    }

    #[test]
    fn metric_conversions_round_trip() {
        assert!((Abs::mm(25.4).to_inches() - 1.0).abs() < 1e-12);
        assert!((Abs::cm(2.54).to_inches() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn device_pixels_depend_only_on_ppi() {
        // 16in at 120 DPI, the measured native scale of the dev machine.
        assert_eq!(Abs::inches(16.0).to_px(120.0), 1920.0);
        assert_eq!(Abs::inches(16.0).to_px(96.0), 1536.0);
    }

    #[test]
    fn em_resolves_against_font_size() {
        // pres1 sets 60pt text with `par(leading: 0.5em)`.
        assert_eq!(Em::new(0.5).at(Abs::pt(60.0)), Abs::pt(30.0));
        assert_eq!(Em::ZERO.at(Abs::pt(60.0)), Abs::ZERO);
    }

    #[test]
    fn length_mixes_absolute_and_relative_parts() {
        let len = Length { abs: Abs::inches(1.0), em: Em::new(0.25) };
        assert_eq!(len.resolve(Abs::pt(48.0)), Abs::pt(72.0 + 12.0));
    }

    #[test]
    fn ratio_of_the_page_width() {
        // pres1 places Sponsors.png at `width: 100%`.
        assert_eq!(Ratio::percent(100.0).of(PAGE_W), PAGE_W);
        assert_eq!(Ratio::percent(50.0).of(PAGE_W), Abs::inches(8.0));
    }

    #[test]
    fn rel_needs_both_references() {
        let rel = Rel { rel: Ratio::percent(50.0), abs: Abs::inches(1.0).into() };
        assert_eq!(rel.resolve(PAGE_W, Abs::pt(60.0)), Abs::inches(9.0));
    }

    /// Tolerance for comparing derived lengths in tests: well below any
    /// distance that could matter visually, but far above conversion noise.
    const TOL: Abs = Abs::pt(1e-9);

    #[test]
    fn negative_offsets_work() {
        // pres1 uses `dx: -0.3in, dy: -0.3in` for the page number.
        assert!((-Abs::inches(0.3)).approx_eq(Abs::pt(-21.6), TOL));
        assert!((Abs::inches(1.0) - Abs::inches(0.3)).approx_eq(Abs::pt(50.4), TOL));
    }

    #[test]
    fn approx_eq_catches_conversion_noise_but_not_real_differences() {
        // 0.3 is not exactly representable, so this is NOT exactly equal.
        assert_ne!(Abs::inches(0.3), Abs::pt(21.6));
        assert!(Abs::inches(0.3).approx_eq(Abs::pt(21.6), TOL));

        // A difference that would actually be visible must still fail.
        assert!(!Abs::inches(0.3).approx_eq(Abs::pt(21.7), TOL));
    }

    #[test]
    fn dividing_like_quantities_yields_a_factor() {
        assert_eq!(Abs::inches(16.0) / Abs::inches(9.0), 16.0 / 9.0);
    }

    #[test]
    fn scalar_multiplication_commutes() {
        assert_eq!(Abs::pt(3.0) * 2.0, 2.0 * Abs::pt(3.0));
    }

    #[test]
    fn lengths_sum() {
        let total: Abs = [Abs::pt(1.0), Abs::pt(2.0), Abs::pt(3.0)].into_iter().sum();
        assert_eq!(total, Abs::pt(6.0));
    }

    #[test]
    fn lerp_interpolates_endpoints() {
        let a = Abs::ZERO;
        let b = Abs::inches(10.0);
        assert_eq!(a.lerp(b, 0.0), a);
        assert_eq!(a.lerp(b, 1.0), b);
        assert_eq!(a.lerp(b, 0.5), Abs::inches(5.0));
    }

    #[test]
    fn clamp_bounds_both_ends() {
        let lo = Abs::pt(10.0);
        let hi = Abs::pt(20.0);
        assert_eq!(Abs::pt(5.0).clamp(lo, hi), lo);
        assert_eq!(Abs::pt(25.0).clamp(lo, hi), hi);
        assert_eq!(Abs::pt(15.0).clamp(lo, hi), Abs::pt(15.0));
    }

    #[test]
    fn debug_output_is_readable() {
        assert_eq!(format!("{:?}", Abs::pt(12.0)), "12pt");
        assert_eq!(format!("{:?}", Em::new(0.5)), "0.5em");
        assert_eq!(format!("{:?}", Ratio::percent(30.0)), "30%");
        assert_eq!(format!("{:?}", Length::ZERO), "0pt");
        let mixed = Length { abs: Abs::pt(4.0), em: Em::new(2.0) };
        assert_eq!(format!("{mixed:?}"), "4pt + 2em");
    }
}
