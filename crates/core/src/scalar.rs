//! A floating-point wrapper with total ordering.
//!
//! `f64` implements neither `Eq`, `Ord` nor `Hash` because NaN breaks
//! reflexivity. That is correct for general arithmetic but makes it impossible
//! to use a length as a map key — which the glyph atlas needs (ADR-0005 keys
//! entries by quantized size) and which caching layers generally want.
//!
//! [`Scalar`] fixes that by normalising the two awkward cases: every NaN
//! becomes one canonical NaN, and `-0.0` becomes `0.0`. Ordering then follows
//! IEEE 754 total order, with NaN sorting above every real number.

use std::cmp::Ordering;
use std::fmt::{self, Debug, Display};
use std::hash::{Hash, Hasher};

/// An `f64` that is `Eq`, `Ord` and `Hash`.
///
/// Comparison treats all NaNs as equal to each other and greater than
/// everything else, and treats `-0.0` as equal to `0.0`.
#[derive(Default, Clone, Copy)]
pub struct Scalar(f64);

impl Scalar {
    /// A scalar of zero.
    pub const ZERO: Self = Self(0.0);
    /// A scalar of one.
    pub const ONE: Self = Self(1.0);

    /// Wraps a float.
    #[inline]
    pub const fn new(value: f64) -> Self {
        Self(value)
    }

    /// Returns the wrapped float.
    ///
    /// If a NaN went in, a NaN comes out — normalisation affects comparison
    /// and hashing only, never the value itself.
    #[inline]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// The bit pattern used for comparison and hashing.
    ///
    /// Collapses all NaNs to one representation and `-0.0` to `0.0`, then maps
    /// the sign-magnitude layout of IEEE 754 onto an ordering that `u64`
    /// comparison gets right for negatives.
    #[inline]
    fn key(self) -> u64 {
        if self.0.is_nan() {
            return u64::MAX;
        }
        let bits = if self.0 == 0.0 { 0.0f64 } else { self.0 }.to_bits();
        // For negative values the sign-magnitude order is reversed, so flip all
        // bits; for positive values just set the high bit so they sort above.
        if bits & (1 << 63) != 0 { !bits } else { bits ^ (1 << 63) }
    }
}

impl PartialEq for Scalar {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Scalar {}

impl PartialOrd for Scalar {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Scalar {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl Hash for Scalar {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl From<f64> for Scalar {
    #[inline]
    fn from(value: f64) -> Self {
        Self(value)
    }
}

impl From<Scalar> for f64 {
    #[inline]
    fn from(value: Scalar) -> Self {
        value.0
    }
}

impl Debug for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Debug::fmt(&self.0, f)
    }
}

impl Display for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn nan_is_reflexive_and_sorts_last() {
        let nan = Scalar::new(f64::NAN);
        assert_eq!(nan, nan);
        assert_eq!(nan, Scalar::new(-f64::NAN));
        assert!(nan > Scalar::new(f64::INFINITY));
    }

    #[test]
    fn signed_zeros_are_equal() {
        assert_eq!(Scalar::new(0.0), Scalar::new(-0.0));
        let mut set = HashSet::new();
        set.insert(Scalar::new(0.0));
        assert!(set.contains(&Scalar::new(-0.0)));
    }

    #[test]
    fn ordering_matches_float_ordering_for_reals() {
        let mut values: Vec<Scalar> = [3.0, -1.5, 0.0, f64::INFINITY, -f64::INFINITY, 2.0]
            .into_iter()
            .map(Scalar::new)
            .collect();
        values.sort();
        let plain: Vec<f64> = values.iter().map(|s| s.get()).collect();
        assert_eq!(plain, vec![f64::NEG_INFINITY, -1.5, 0.0, 2.0, 3.0, f64::INFINITY]);
    }

    #[test]
    fn equal_values_hash_equally() {
        let mut set = HashSet::new();
        set.insert(Scalar::new(1.25));
        assert!(set.contains(&Scalar::new(1.25)));
        assert!(!set.contains(&Scalar::new(1.26)));
    }

    #[test]
    fn get_round_trips_nan() {
        assert!(Scalar::new(f64::NAN).get().is_nan());
    }
}
