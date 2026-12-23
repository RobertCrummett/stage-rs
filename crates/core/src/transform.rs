//! 2D affine transforms.
//!
//! AGENTS.md §11 requires translation, scaling, rotation, composition and
//! local coordinate systems, implemented with matrices rather than
//! special-cased rotation logic.
//!
//! The storage order is deliberately `(a, b, c, d, e, f)`, matching **both**
//! SVG's `transform="matrix(a b c d e f)"` (ADR-0007) and PDF's `cm` operator
//! (ADR-0008). Those are the two external formats the project reads and writes,
//! and sharing their layout means neither needs a conversion step that could
//! transpose a matrix by accident.
//!
//! The matrix represents
//!
//! ```text
//! | a  c  e |     x' = a*x + c*y + e
//! | b  d  f |     y' = b*x + d*y + f
//! | 0  0  1 |
//! ```
//!
//! Note that `b` and `c` are *not* in the order a reader might expect: `b` is
//! the vertical shear and `c` the horizontal one. That is the SVG/PDF
//! convention, and deviating from it to be more intuitive would guarantee a bug
//! at every format boundary.

use crate::geom::{Point, Rect};
use crate::units::{Abs, Angle};
use std::fmt::{self, Debug};

/// A 2D affine transform.
///
/// The translation components are [`Abs`] lengths; the linear components are
/// dimensionless factors.
#[derive(Clone, Copy, PartialEq)]
pub struct Transform {
    /// Horizontal scale.
    pub a: f64,
    /// Vertical shear.
    pub b: f64,
    /// Horizontal shear.
    pub c: f64,
    /// Vertical scale.
    pub d: f64,
    /// Horizontal translation.
    pub e: Abs,
    /// Vertical translation.
    pub f: Abs,
}

impl Transform {
    /// The identity transform.
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: Abs::ZERO, f: Abs::ZERO };

    /// Creates a transform from raw components in SVG/PDF order.
    #[inline]
    pub const fn new(a: f64, b: f64, c: f64, d: f64, e: Abs, f: Abs) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// A translation.
    #[inline]
    pub const fn translate(x: Abs, y: Abs) -> Self {
        Self { e: x, f: y, ..Self::IDENTITY }
    }

    /// A scale about the origin.
    #[inline]
    pub const fn scale(x: f64, y: f64) -> Self {
        Self { a: x, d: y, ..Self::IDENTITY }
    }

    /// A uniform scale about the origin.
    #[inline]
    pub const fn uniform_scale(factor: f64) -> Self {
        Self::scale(factor, factor)
    }

    /// A rotation about the origin.
    ///
    /// Positive angles rotate clockwise on screen, because the coordinate
    /// system is y-down (see [`Point`]). `rotate(270deg)` in pres1 therefore
    /// turns the axis label to read bottom-to-top, which is what the deck
    /// renders.
    #[inline]
    pub fn rotate(angle: Angle) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self { a: cos, b: sin, c: -sin, d: cos, ..Self::IDENTITY }
    }

    /// A rotation about an arbitrary centre.
    ///
    /// Equivalent to translating the centre to the origin, rotating, and
    /// translating back — which is the operation actually wanted whenever
    /// something is rotated in place.
    #[inline]
    pub fn rotate_about(angle: Angle, center: Point) -> Self {
        Self::translate(center.x, center.y)
            .pre_concat(Self::rotate(angle))
            .pre_concat(Self::translate(-center.x, -center.y))
    }

    /// Composes so that `other` is applied **first**, then `self`.
    ///
    /// This is the scene-graph direction: a child's world transform is
    /// `parent.pre_concat(child_local)`.
    #[inline]
    pub fn pre_concat(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: other.e * self.a + other.f * self.c + self.e,
            f: other.e * self.b + other.f * self.d + self.f,
        }
    }

    /// Composes so that `self` is applied **first**, then `other`.
    #[inline]
    pub fn post_concat(self, other: Self) -> Self {
        other.pre_concat(self)
    }

    /// Maps a point through the transform.
    #[inline]
    pub fn apply(self, point: Point) -> Point {
        Point {
            x: point.x * self.a + point.y * self.c + self.e,
            y: point.x * self.b + point.y * self.d + self.f,
        }
    }

    /// Maps a vector through the transform, ignoring translation.
    ///
    /// Use for directions and extents, which should not be displaced.
    #[inline]
    pub fn apply_vector(self, point: Point) -> Point {
        Point { x: point.x * self.a + point.y * self.c, y: point.x * self.b + point.y * self.d }
    }

    /// The axis-aligned bounding box of a transformed rectangle.
    ///
    /// A rotated rectangle is not a rectangle, so this returns the bounds of
    /// the mapped corners. Bounds therefore grow under rotation, which is
    /// correct and expected — §41 wants node bounds, not a claim that geometry
    /// stayed axis-aligned.
    #[inline]
    pub fn apply_rect(self, rect: Rect) -> Rect {
        let mut out = Rect::nothing();
        for corner in rect.corners() {
            let p = self.apply(corner);
            out = out.union(Rect::from_corners(p, p));
        }
        out
    }

    /// The determinant.
    ///
    /// Its absolute value is the factor by which the transform scales area; a
    /// negative value means the transform flips orientation.
    #[inline]
    pub fn determinant(self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// Whether the transform is invertible.
    #[inline]
    pub fn is_invertible(self) -> bool {
        let det = self.determinant();
        det.is_finite() && det != 0.0
    }

    /// The inverse, or `None` if the transform is degenerate.
    ///
    /// Returns `None` rather than producing infinities, because a degenerate
    /// transform means a zero-area object and the caller must decide what that
    /// means (§34).
    pub fn invert(self) -> Option<Self> {
        if !self.is_invertible() {
            return None;
        }
        let det = self.determinant();
        Some(Self {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        })
    }

    /// The approximate uniform scale factor.
    ///
    /// Used to choose a glyph rasterization size (ADR-0005) and to decide
    /// curve flattening tolerance. Defined as the square root of the absolute
    /// determinant, which is exact for uniform scales and a reasonable average
    /// for anisotropic ones.
    #[inline]
    pub fn scale_factor(self) -> f64 {
        self.determinant().abs().sqrt()
    }

    /// Whether the transform is the identity to within `tolerance`.
    #[inline]
    pub fn is_identity(self, tolerance: f64) -> bool {
        (self.a - 1.0).abs() <= tolerance
            && self.b.abs() <= tolerance
            && self.c.abs() <= tolerance
            && (self.d - 1.0).abs() <= tolerance
            && self.e.to_pt().abs() <= tolerance
            && self.f.to_pt().abs() <= tolerance
    }

    /// Whether two transforms agree to within `tolerance` on every component.
    #[inline]
    pub fn approx_eq(self, other: Self, tolerance: f64) -> bool {
        (self.a - other.a).abs() <= tolerance
            && (self.b - other.b).abs() <= tolerance
            && (self.c - other.c).abs() <= tolerance
            && (self.d - other.d).abs() <= tolerance
            && (self.e - other.e).to_pt().abs() <= tolerance
            && (self.f - other.f).to_pt().abs() <= tolerance
    }
}

impl Default for Transform {
    #[inline]
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Debug for Transform {
    fn fmt(&self, fm: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            fm,
            "matrix({} {} {} {} {} {})",
            self.a,
            self.b,
            self.c,
            self.d,
            self.e.to_pt(),
            self.f.to_pt()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Size;

    const TOL: f64 = 1e-9;
    const ATOL: Abs = Abs::pt(1e-9);

    fn pt(x: f64, y: f64) -> Point {
        Point::new(Abs::pt(x), Abs::pt(y))
    }

    #[test]
    fn identity_leaves_points_alone() {
        let p = pt(3.0, 4.0);
        assert_eq!(Transform::IDENTITY.apply(p), p);
        assert!(Transform::IDENTITY.is_identity(TOL));
    }

    #[test]
    fn translation_offsets() {
        let t = Transform::translate(Abs::inches(1.0), Abs::inches(-0.5));
        assert_eq!(t.apply(Point::ZERO), Point::new(Abs::inches(1.0), Abs::inches(-0.5)));
    }

    #[test]
    fn translation_does_not_move_vectors() {
        let t = Transform::translate(Abs::inches(1.0), Abs::inches(2.0));
        // An extent must not be displaced by a translation.
        assert_eq!(t.apply_vector(pt(10.0, 10.0)), pt(10.0, 10.0));
    }

    #[test]
    fn scale_multiplies_both_axes() {
        let t = Transform::scale(2.0, 3.0);
        assert_eq!(t.apply(pt(4.0, 5.0)), pt(8.0, 15.0));
        assert_eq!(t.scale_factor(), 6.0f64.sqrt());
    }

    #[test]
    fn quarter_turn_maps_x_to_y() {
        // y-down, so a positive rotation takes +x towards +y.
        let t = Transform::rotate(Angle::deg(90.0));
        assert!(t.apply(pt(1.0, 0.0)).approx_eq(pt(0.0, 1.0), ATOL));
        assert!(t.apply(pt(0.0, 1.0)).approx_eq(pt(-1.0, 0.0), ATOL));
    }

    #[test]
    fn rotation_preserves_area() {
        let t = Transform::rotate(Angle::deg(37.0));
        assert!((t.determinant() - 1.0).abs() < TOL);
        assert!((t.scale_factor() - 1.0).abs() < TOL);
    }

    #[test]
    fn full_turn_is_identity() {
        assert!(Transform::rotate(Angle::deg(360.0)).is_identity(1e-12));
    }

    #[test]
    fn rotate_about_leaves_the_centre_fixed() {
        // pres2 rotates SVG triangles in place at many angles.
        let center = pt(100.0, 50.0);
        for deg in [45.0, 110.0, 170.0, 200.0, 260.0, -45.0] {
            let t = Transform::rotate_about(Angle::deg(deg), center);
            assert!(t.apply(center).approx_eq(center, Abs::pt(1e-9)), "centre moved at {deg}deg");
        }
    }

    #[test]
    fn pre_concat_applies_the_argument_first() {
        // Scale then translate: the translation must NOT be scaled.
        let t = Transform::translate(Abs::pt(10.0), Abs::ZERO)
            .pre_concat(Transform::uniform_scale(2.0));
        assert!(t.apply(pt(1.0, 0.0)).approx_eq(pt(12.0, 0.0), ATOL));
    }

    #[test]
    fn post_concat_is_the_mirror_of_pre_concat() {
        // Translate then scale: the translation IS scaled.
        let t = Transform::translate(Abs::pt(10.0), Abs::ZERO)
            .post_concat(Transform::uniform_scale(2.0));
        assert!(t.apply(pt(1.0, 0.0)).approx_eq(pt(22.0, 0.0), ATOL));

        let a = Transform::rotate(Angle::deg(30.0));
        let b = Transform::translate(Abs::pt(5.0), Abs::pt(7.0));
        assert!(a.post_concat(b).approx_eq(b.pre_concat(a), TOL));
    }

    #[test]
    fn composition_is_associative() {
        let a = Transform::rotate(Angle::deg(20.0));
        let b = Transform::scale(2.0, 0.5);
        let c = Transform::translate(Abs::pt(3.0), Abs::pt(-4.0));
        let left = a.pre_concat(b).pre_concat(c);
        let right = a.pre_concat(b.pre_concat(c));
        assert!(left.approx_eq(right, TOL));
    }

    #[test]
    fn inverse_round_trips() {
        let t = Transform::translate(Abs::pt(30.0), Abs::pt(-12.0))
            .pre_concat(Transform::rotate(Angle::deg(33.0)))
            .pre_concat(Transform::scale(2.5, 1.25));
        let inv = t.invert().expect("invertible");
        assert!(t.pre_concat(inv).is_identity(1e-9));

        let p = pt(17.0, -3.0);
        assert!(inv.apply(t.apply(p)).approx_eq(p, Abs::pt(1e-9)));
    }

    #[test]
    fn degenerate_transform_has_no_inverse() {
        // A zero scale collapses the plane; must not yield infinities.
        assert_eq!(Transform::scale(0.0, 1.0).invert(), None);
        assert!(!Transform::scale(1.0, 0.0).is_invertible());
    }

    #[test]
    fn mirroring_flips_orientation() {
        let t = Transform::scale(-1.0, 1.0);
        assert!(t.determinant() < 0.0);
        assert_eq!(t.scale_factor(), 1.0);
    }

    #[test]
    fn rect_bounds_grow_under_rotation() {
        let unit = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        let rotated = Transform::rotate_about(Angle::deg(45.0), unit.center()).apply_rect(unit);
        // A square rotated 45 degrees has a bounding box sqrt(2) times as wide.
        let expected = Abs::pt(10.0 * std::f64::consts::SQRT_2);
        assert!(rotated.width().approx_eq(expected, Abs::pt(1e-9)));
        // ...and stays centred on the same point.
        assert!(rotated.center().approx_eq(unit.center(), Abs::pt(1e-9)));
    }

    #[test]
    fn rect_bounds_are_exact_for_axis_aligned_transforms() {
        let r = Rect::from_origin_size(pt(1.0, 2.0), Size::new(Abs::pt(4.0), Abs::pt(6.0)));
        let out = Transform::uniform_scale(3.0).apply_rect(r);
        assert!(out.min.approx_eq(pt(3.0, 6.0), ATOL));
        assert!(out.max.approx_eq(pt(15.0, 24.0), ATOL));
    }

    #[test]
    fn debug_emits_svg_matrix_syntax() {
        let t = Transform::new(1.29365, 0.0, 0.0, 1.29622, Abs::pt(34.0), Abs::pt(34.0));
        // This is the literal transform from TernaryArrow.svg (ADR-0007).
        assert_eq!(format!("{t:?}"), "matrix(1.29365 0 0 1.29622 34 34)");
    }
}
