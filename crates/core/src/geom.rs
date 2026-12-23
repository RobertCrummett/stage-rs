//! Points, sizes, rectangles, and the per-side and per-corner containers that
//! box properties need.
//!
//! Geometry is expressed in [`Abs`] rather than raw floats so that a coordinate
//! can never be silently confused with a scale factor or a device pixel.

use crate::units::Abs;
use std::fmt::{self, Debug};
use std::ops::{Add, Neg, Sub};

/// A position in a 2D coordinate system.
///
/// The convention throughout the project is y-down: the origin is the top-left
/// of the page and y increases downward. This matches the `place(top + left,
/// dx:, dy:)` model the reference decks are written in, and both Win32 and PDF
/// page space can be mapped onto it in one place.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Point {
    /// The horizontal coordinate, increasing rightward.
    pub x: Abs,
    /// The vertical coordinate, increasing downward.
    pub y: Abs,
}

impl Point {
    /// The origin.
    pub const ZERO: Self = Self { x: Abs::ZERO, y: Abs::ZERO };

    /// Creates a point.
    #[inline]
    pub const fn new(x: Abs, y: Abs) -> Self {
        Self { x, y }
    }

    /// Creates a point with both coordinates set to the same value.
    #[inline]
    pub const fn splat(value: Abs) -> Self {
        Self { x: value, y: value }
    }

    /// Whether two points agree to within `tolerance` on both axes.
    #[inline]
    pub fn approx_eq(self, other: Self, tolerance: Abs) -> bool {
        self.x.approx_eq(other.x, tolerance) && self.y.approx_eq(other.y, tolerance)
    }

    /// Linearly interpolates towards `other`.
    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self { x: self.x.lerp(other.x, t), y: self.y.lerp(other.y, t) }
    }
}

impl Add for Point {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self { x: self.x + rhs.x, y: self.y + rhs.y }
    }
}

impl Sub for Point {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self { x: self.x - rhs.x, y: self.y - rhs.y }
    }
}

impl Neg for Point {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self { x: -self.x, y: -self.y }
    }
}

impl Debug for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({:?}, {:?})", self.x, self.y)
    }
}

/// A 2D extent.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Size {
    /// The horizontal extent.
    pub width: Abs,
    /// The vertical extent.
    pub height: Abs,
}

impl Size {
    /// A size of zero.
    pub const ZERO: Self = Self { width: Abs::ZERO, height: Abs::ZERO };

    /// Creates a size.
    #[inline]
    pub const fn new(width: Abs, height: Abs) -> Self {
        Self { width, height }
    }

    /// The aspect ratio, width divided by height.
    ///
    /// Returns `None` for a zero height rather than an infinity, so callers
    /// must decide what a degenerate box means (§34: prefer a diagnostic to a
    /// silently propagating NaN).
    #[inline]
    pub fn aspect_ratio(self) -> Option<f64> {
        (self.height != Abs::ZERO).then(|| self.width / self.height)
    }

    /// Scales the size to the given width, preserving the aspect ratio.
    ///
    /// This is what `image(.., width: 5.8in)` does in both decks: the height
    /// follows from the image's intrinsic proportions.
    #[inline]
    pub fn fit_width(self, width: Abs) -> Self {
        match self.aspect_ratio() {
            Some(ratio) => Self { width, height: width / ratio },
            None => Self { width, height: Abs::ZERO },
        }
    }

    /// Scales the size to the given height, preserving the aspect ratio.
    #[inline]
    pub fn fit_height(self, height: Abs) -> Self {
        match self.aspect_ratio() {
            Some(ratio) => Self { width: height * ratio, height },
            None => Self { width: Abs::ZERO, height },
        }
    }

    /// Whether either extent is zero or negative.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.width <= Abs::ZERO || self.height <= Abs::ZERO
    }

    /// The point at `(width, height)`.
    #[inline]
    pub const fn to_point(self) -> Point {
        Point { x: self.width, y: self.height }
    }
}

impl Debug for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} x {:?}", self.width, self.height)
    }
}

/// An axis-aligned rectangle, stored as two corners.
///
/// Corner storage rather than origin-plus-size because the operations that
/// matter most here — union for bounds accumulation, intersection for clipping
/// — are both trivial on corners and fiddly on extents.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Rect {
    /// The top-left corner.
    pub min: Point,
    /// The bottom-right corner.
    pub max: Point,
}

impl Rect {
    /// An empty rectangle at the origin.
    pub const ZERO: Self = Self { min: Point::ZERO, max: Point::ZERO };

    /// Creates a rectangle from two corners, normalising them so that `min` is
    /// genuinely the top-left.
    #[inline]
    pub fn from_corners(a: Point, b: Point) -> Self {
        Self {
            min: Point::new(a.x.min(b.x), a.y.min(b.y)),
            max: Point::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    /// Creates a rectangle from a top-left origin and a size.
    #[inline]
    pub fn from_origin_size(origin: Point, size: Size) -> Self {
        Self { min: origin, max: origin + size.to_point() }
    }

    /// An empty rectangle positioned so that any union with it yields the other
    /// operand. Use as the identity when accumulating bounds.
    #[inline]
    pub fn nothing() -> Self {
        Self { min: Point::splat(Abs::INFINITE), max: Point::splat(-Abs::INFINITE) }
    }

    /// The width.
    #[inline]
    pub fn width(self) -> Abs {
        self.max.x - self.min.x
    }

    /// The height.
    #[inline]
    pub fn height(self) -> Abs {
        self.max.y - self.min.y
    }

    /// The size.
    #[inline]
    pub fn size(self) -> Size {
        Size::new(self.width(), self.height())
    }

    /// The centre point.
    #[inline]
    pub fn center(self) -> Point {
        self.min.lerp(self.max, 0.5)
    }

    /// Whether the rectangle encloses no area.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.max.x <= self.min.x || self.max.y <= self.min.y
    }

    /// Whether the rectangle contains the point, treating the min edges as
    /// inside and the max edges as outside.
    #[inline]
    pub fn contains(self, point: Point) -> bool {
        point.x >= self.min.x
            && point.x < self.max.x
            && point.y >= self.min.y
            && point.y < self.max.y
    }

    /// The smallest rectangle containing both operands.
    #[inline]
    pub fn union(self, other: Self) -> Self {
        Self {
            min: Point::new(self.min.x.min(other.min.x), self.min.y.min(other.min.y)),
            max: Point::new(self.max.x.max(other.max.x), self.max.y.max(other.max.y)),
        }
    }

    /// The overlap of two rectangles, or an empty rectangle if they are
    /// disjoint.
    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        let min = Point::new(self.min.x.max(other.min.x), self.min.y.max(other.min.y));
        let max = Point::new(self.max.x.min(other.max.x), self.max.y.min(other.max.y));
        if max.x <= min.x || max.y <= min.y { Self::ZERO } else { Self { min, max } }
    }

    /// Grows the rectangle by the given amount on every side.
    #[inline]
    pub fn inflate(self, amount: Abs) -> Self {
        Self { min: self.min - Point::splat(amount), max: self.max + Point::splat(amount) }
    }

    /// Moves the rectangle by an offset.
    #[inline]
    pub fn translate(self, offset: Point) -> Self {
        Self { min: self.min + offset, max: self.max + offset }
    }

    /// The four corners, in clockwise order from the top-left.
    ///
    /// Needed to compute the bounds of a rotated rectangle: an affine
    /// transform maps corners, not edges.
    #[inline]
    pub fn corners(self) -> [Point; 4] {
        [self.min, Point::new(self.max.x, self.min.y), self.max, Point::new(self.min.x, self.max.y)]
    }
}

impl Debug for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rect({:?} -> {:?})", self.min, self.max)
    }
}

/// A value per side of a box.
///
/// The decks use both the uniform form (`inset: 0.5in`) and the partial form
/// (`inset: (bottom: 1em)`), so this must support each side independently.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Sides<T> {
    /// The left side.
    pub left: T,
    /// The top side.
    pub top: T,
    /// The right side.
    pub right: T,
    /// The bottom side.
    pub bottom: T,
}

impl<T: Copy> Sides<T> {
    /// Creates sides with every side set to the same value.
    #[inline]
    pub const fn splat(value: T) -> Self {
        Self { left: value, top: value, right: value, bottom: value }
    }

    /// Applies a function to every side.
    #[inline]
    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> Sides<U> {
        Sides { left: f(self.left), top: f(self.top), right: f(self.right), bottom: f(self.bottom) }
    }
}

impl Sides<Abs> {
    /// Sides of zero.
    pub const ZERO: Self = Self::splat(Abs::ZERO);

    /// The total horizontal extent, left plus right.
    #[inline]
    pub fn horizontal(self) -> Abs {
        self.left + self.right
    }

    /// The total vertical extent, top plus bottom.
    #[inline]
    pub fn vertical(self) -> Abs {
        self.top + self.bottom
    }

    /// Shrinks a rectangle inward by these amounts, as a box inset does.
    #[inline]
    pub fn shrink(self, rect: Rect) -> Rect {
        Rect {
            min: Point::new(rect.min.x + self.left, rect.min.y + self.top),
            max: Point::new(rect.max.x - self.right, rect.max.y - self.bottom),
        }
    }

    /// Grows a rectangle outward by these amounts.
    #[inline]
    pub fn grow(self, rect: Rect) -> Rect {
        Rect {
            min: Point::new(rect.min.x - self.left, rect.min.y - self.top),
            max: Point::new(rect.max.x + self.right, rect.max.y + self.bottom),
        }
    }
}

/// A value per corner of a box, used for border radii.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Corners<T> {
    /// The top-left corner.
    pub top_left: T,
    /// The top-right corner.
    pub top_right: T,
    /// The bottom-right corner.
    pub bottom_right: T,
    /// The bottom-left corner.
    pub bottom_left: T,
}

impl<T: Copy> Corners<T> {
    /// Creates corners with every corner set to the same value.
    #[inline]
    pub const fn splat(value: T) -> Self {
        Self { top_left: value, top_right: value, bottom_right: value, bottom_left: value }
    }

    /// Applies a function to every corner.
    #[inline]
    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> Corners<U> {
        Corners {
            top_left: f(self.top_left),
            top_right: f(self.top_right),
            bottom_right: f(self.bottom_right),
            bottom_left: f(self.bottom_left),
        }
    }
}

impl Corners<Abs> {
    /// Corners of zero radius.
    pub const ZERO: Self = Self::splat(Abs::ZERO);

    /// Whether every corner radius is zero, meaning the box is a plain
    /// rectangle and the renderer can skip the rounded path entirely.
    #[inline]
    pub fn is_square(self) -> bool {
        self.top_left == Abs::ZERO
            && self.top_right == Abs::ZERO
            && self.bottom_right == Abs::ZERO
            && self.bottom_left == Abs::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: Abs = Abs::pt(1e-9);

    fn page() -> Rect {
        Rect::from_origin_size(Point::ZERO, Size::new(Abs::inches(16.0), Abs::inches(9.0)))
    }

    #[test]
    fn page_geometry_matches_the_reference_decks() {
        let p = page();
        assert_eq!(p.width(), Abs::inches(16.0));
        assert_eq!(p.height(), Abs::inches(9.0));
        assert_eq!(p.center(), Point::new(Abs::inches(8.0), Abs::inches(4.5)));
        assert_eq!(p.size().aspect_ratio(), Some(16.0 / 9.0));
    }

    #[test]
    fn from_corners_normalises_inverted_input() {
        let a = Point::new(Abs::pt(10.0), Abs::pt(20.0));
        let b = Point::new(Abs::pt(2.0), Abs::pt(5.0));
        let rect = Rect::from_corners(a, b);
        assert_eq!(rect.min, b);
        assert_eq!(rect.max, a);
        assert!(!rect.is_empty());
    }

    #[test]
    fn nothing_is_the_union_identity() {
        let p = page();
        assert_eq!(Rect::nothing().union(p), p);
        // Accumulating over an empty set leaves the identity untouched.
        assert!(Rect::nothing().is_empty());
    }

    #[test]
    fn union_accumulates_bounds() {
        let a = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        let b = Rect::from_origin_size(
            Point::new(Abs::pt(20.0), Abs::pt(5.0)),
            Size::new(Abs::pt(10.0), Abs::pt(10.0)),
        );
        let u = a.union(b);
        assert_eq!(u.min, Point::ZERO);
        assert_eq!(u.max, Point::new(Abs::pt(30.0), Abs::pt(15.0)));
    }

    #[test]
    fn disjoint_intersection_is_empty() {
        let a = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        let b = Rect::from_origin_size(
            Point::new(Abs::pt(50.0), Abs::pt(50.0)),
            Size::new(Abs::pt(10.0), Abs::pt(10.0)),
        );
        assert!(a.intersect(b).is_empty());
        assert!(!a.intersect(a).is_empty());
    }

    #[test]
    fn contains_excludes_the_max_edge() {
        let r = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert!(r.contains(Point::ZERO));
        assert!(r.contains(Point::new(Abs::pt(9.99), Abs::pt(9.99))));
        // Half-open, so tiling rectangles never double-count a point.
        assert!(!r.contains(Point::new(Abs::pt(10.0), Abs::pt(5.0))));
    }

    #[test]
    fn fit_width_preserves_aspect_ratio() {
        // pres2 places a 5.8in-wide image; check the height follows.
        let intrinsic = Size::new(Abs::pt(4330.0), Abs::pt(3307.0));
        let fitted = intrinsic.fit_width(Abs::inches(5.8));
        assert_eq!(fitted.width, Abs::inches(5.8));
        let expected = Abs::inches(5.8) / (4330.0 / 3307.0);
        assert!(fitted.height.approx_eq(expected, TOL));
    }

    #[test]
    fn degenerate_size_has_no_aspect_ratio() {
        let degenerate = Size::new(Abs::pt(10.0), Abs::ZERO);
        assert_eq!(degenerate.aspect_ratio(), None);
        // fit_width must not produce a NaN.
        assert_eq!(degenerate.fit_width(Abs::pt(5.0)).height, Abs::ZERO);
    }

    #[test]
    fn uniform_inset_shrinks_symmetrically() {
        // pres1: `box(.., inset: 0.5in, ..)`
        let inset = Sides::splat(Abs::inches(0.5));
        let inner = inset.shrink(page());
        assert_eq!(inner.min, Point::splat(Abs::inches(0.5)));
        assert_eq!(inner.width(), Abs::inches(15.0));
        assert_eq!(inset.horizontal(), Abs::inches(1.0));
    }

    #[test]
    fn partial_inset_affects_only_that_side() {
        // pres1: `inset: (bottom: 1em)` on a rule box.
        let inset = Sides { bottom: Abs::pt(48.0), ..Sides::ZERO };
        let inner = inset.shrink(page());
        assert_eq!(inner.min, Point::ZERO);
        assert_eq!(inner.height(), Abs::inches(9.0) - Abs::pt(48.0));
        assert_eq!(inset.horizontal(), Abs::ZERO);
    }

    #[test]
    fn grow_and_shrink_are_inverse() {
        let inset = Sides {
            left: Abs::pt(1.0),
            top: Abs::pt(2.0),
            right: Abs::pt(3.0),
            bottom: Abs::pt(4.0),
        };
        let r = page();
        assert_eq!(inset.grow(inset.shrink(r)), r);
    }

    #[test]
    fn square_corners_are_detected() {
        assert!(Corners::ZERO.is_square());
        // pres1: `radius: 0.2in`
        assert!(!Corners::splat(Abs::inches(0.2)).is_square());
    }

    #[test]
    fn corners_are_clockwise_from_top_left() {
        let r = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(4.0)));
        let c = r.corners();
        assert_eq!(c[0], Point::ZERO);
        assert_eq!(c[1], Point::new(Abs::pt(10.0), Abs::ZERO));
        assert_eq!(c[2], Point::new(Abs::pt(10.0), Abs::pt(4.0)));
        assert_eq!(c[3], Point::new(Abs::ZERO, Abs::pt(4.0)));
    }

    #[test]
    fn inflate_and_translate() {
        let r = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert_eq!(r.inflate(Abs::pt(1.0)).width(), Abs::pt(12.0));
        let moved = r.translate(Point::new(Abs::pt(5.0), Abs::pt(-5.0)));
        assert_eq!(moved.min, Point::new(Abs::pt(5.0), Abs::pt(-5.0)));
        assert_eq!(moved.size(), r.size());
    }

    #[test]
    fn sides_map_changes_type() {
        let sides = Sides::splat(Abs::inches(1.0));
        let in_points: Sides<f64> = sides.map(Abs::to_pt);
        assert_eq!(in_points.left, 72.0);
    }
}
