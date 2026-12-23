//! Named coordinate planes: what makes two figures comparable.
//!
//! A figure may declare that it depicts a region of some named plane. Two
//! figures naming the same plane are then in correspondence — a point in one
//! has a counterpart in the other — and that correspondence is what matched
//! zoom is built on (§18, §19).
//!
//! # This is not a coordinate reference system
//!
//! Deliberately, and the boundary is the whole reason the feature is small
//! enough to belong in a presentation engine. A plane is **a name and an affine
//! map**. Nothing here parses `EPSG:32613`, reprojects, knows what a datum is,
//! or can tell whether two figures an author claimed are in the same projection
//! actually are. The name is an opaque token, matched and never interpreted,
//! exactly like a [`crate::Name`] on a scene node.
//!
//! The consequence, stated plainly because somebody will eventually want to
//! "improve" it: if a deck declares two figures on the plane `survey` and they
//! were exported in different projections, they will zoom together and be
//! wrong, and no part of this system can detect it. That is an authoring error
//! of the same kind as a mislabelled axis. The alternative — knowing enough
//! about projections to check — is a geospatial library, and this is not one.
//!
//! # An extent calibrates; it does not bound
//!
//! The single most important property here. An [`Extent`] states what plane
//! coordinates the figure's corners hold, and from two corners the map is
//! determined everywhere. [`PlaneMap`] is therefore **total**: it answers for
//! points left of the west edge, above the north edge, and arbitrarily far
//! outside the picture, with negative and unbounded values, and it never
//! clamps.
//!
//! That is what lets a viewer zoom into the corner of a figure and keep going.
//! The alternative — treating the extent as a clip — would make the map fail
//! exactly where a presenter is most likely to be looking, and would need a
//! rule about what to do at the boundary that no rule makes pleasant.

use crate::{Abs, Name, Point, Size};

/// A point in a plane's own units.
///
/// Bare `f64`, not [`Abs`]: these are the author's numbers — metres, kilometres
/// eastings, milliseconds of two-way time — and the engine has no idea which.
/// Giving them a length type would be a lie that invites unit conversion on
/// values nobody can convert.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct PlanePoint {
    /// Along the plane's first axis, increasing rightward in the figure.
    pub x: f64,
    /// Along the plane's second axis.
    ///
    /// Which screen direction this increases in is whatever the [`Extent`]
    /// says: a north-up map has it increasing upward, a depth section has it
    /// increasing downward, and neither is a special case.
    pub y: f64,
}

impl PlanePoint {
    /// Creates a point.
    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Whether both coordinates are finite.
    #[inline]
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl From<(f64, f64)> for PlanePoint {
    /// So a deck can write the pair it read off a map.
    ///
    /// Ordered as every coordinate is written and printed: along the first axis
    /// then the second — easting then northing, distance then depth.
    fn from((x, y): (f64, f64)) -> Self {
        Self::new(x, y)
    }
}

/// What plane coordinates a figure's corners hold.
///
/// Stored as the four *edges* rather than as minima and maxima, because that is
/// what makes a y-down plane free rather than a flag: `top` is simply the value
/// at the figure's top edge, whether that is larger or smaller than `bottom`.
///
/// See the module documentation: this calibrates the map and does not bound it.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Extent {
    /// The coordinate at the figure's left edge.
    pub left: f64,
    /// The coordinate at the figure's top edge.
    pub top: f64,
    /// The coordinate at the figure's right edge.
    pub right: f64,
    /// The coordinate at the figure's bottom edge.
    pub bottom: f64,
}

/// The region a north-up figure covers, in the order a bounding box is printed.
///
/// `gdalinfo`, `rasterio`, GeoJSON and almost everything else report a bounding
/// box as (min x, min y, max x, max y) — west, south, east, north. Taking the
/// arguments in that order means the four numbers can be copied across without
/// being shuffled, which is the step at which they would otherwise be
/// transposed.
///
/// North is placed at the *top* of the figure, which is what a georeferenced
/// export means by it. For anything else — a depth section, a plot with y
/// increasing downward — use [`Extent::corners`], which says which edge is
/// which and has no convention in it at all.
pub fn extent(west: f64, south: f64, east: f64, north: f64) -> Extent {
    Extent { left: west, top: north, right: east, bottom: south }
}

impl Extent {
    /// The coordinates of the top-left and bottom-right corners.
    ///
    /// The general form, with no assumption about which way either axis runs.
    /// A seismic section from 0 to 12 km at 0 to 4 s of depth is
    /// `Extent::corners((0.0, 0.0), (12.0, 4.0))`, and it works because `top`
    /// being the smaller number is not a special case here.
    pub fn corners(top_left: (f64, f64), bottom_right: (f64, f64)) -> Self {
        Self { left: top_left.0, top: top_left.1, right: bottom_right.0, bottom: bottom_right.1 }
    }

    /// How far the extent runs across, signed.
    ///
    /// Negative for an axis that decreases rightward, which is unusual and
    /// legal.
    #[inline]
    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    /// How far the extent runs down, signed.
    ///
    /// Negative for the ordinary north-up case, where the top holds the larger
    /// value.
    #[inline]
    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }

    /// Whether this extent can define a map.
    ///
    /// Both spans must be finite and non-zero. A zero span is the one input
    /// that cannot produce an invertible map, and it is what a deck writes when
    /// it repeats a number by mistake.
    pub fn is_usable(&self) -> bool {
        [self.left, self.top, self.right, self.bottom].iter().all(|v| v.is_finite())
            && self.width() != 0.0
            && self.height() != 0.0
    }
}

/// The correspondence between a figure's own coordinates and a plane's.
///
/// Produced by layout, once the figure has a size, and recorded on the scene
/// node. Everything that matches two views to each other goes through this and
/// nothing else.
///
/// The map is **total** in both directions: see the module documentation.
#[derive(Clone, PartialEq, Debug)]
pub struct PlaneMap {
    /// The plane's name.
    pub name: Name,
    /// What the figure's corners hold.
    pub extent: Extent,
    /// The figure's size, in its own coordinates, whose corners the extent
    /// describes. The figure's top-left corner is its local origin.
    pub size: Size,
}

impl PlaneMap {
    /// Builds the map, or reports that it cannot be built.
    ///
    /// `None` when the extent has a zero or non-finite span, or the figure has
    /// no area — the cases where there is no invertible map to be had. The
    /// caller turns that into a diagnostic (§34) rather than a wrong slide.
    pub fn new(name: Name, extent: Extent, size: Size) -> Option<Self> {
        if !extent.is_usable() || size.width == Abs::ZERO || size.height == Abs::ZERO {
            return None;
        }
        Some(Self { name, extent, size })
    }

    /// Where a plane coordinate falls in the figure's own coordinates.
    ///
    /// Total: a point outside the extent lands outside the figure, which is the
    /// correct answer and not an error.
    pub fn local(&self, at: PlanePoint) -> Point {
        let u = (at.x - self.extent.left) / self.extent.width();
        let v = (at.y - self.extent.top) / self.extent.height();
        Point::new(self.size.width * u, self.size.height * v)
    }

    /// What plane coordinate a point of the figure holds.
    ///
    /// The inverse of [`PlaneMap::local`], and total for the same reason: this
    /// is what answers "where is the pointer?" when the pointer is past the
    /// edge of the picture.
    pub fn plane(&self, at: Point) -> PlanePoint {
        let u = at.x / self.size.width;
        let v = at.y / self.size.height;
        PlanePoint::new(
            self.extent.left + u * self.extent.width(),
            self.extent.top + v * self.extent.height(),
        )
    }

    /// How many plane units one point of figure length covers, on each axis.
    ///
    /// The scale that has to match for two views to be showing the same thing
    /// at the same magnification. Signed, following the extent.
    pub fn units_per_pt(&self) -> (f64, f64) {
        (
            self.extent.width() / self.size.width.to_pt(),
            self.extent.height() / self.size.height.to_pt(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Name {
        Name::new(s).expect("valid name")
    }

    fn survey() -> PlaneMap {
        // A north-up figure, six inches wide, covering 6 km by 3 km.
        PlaneMap::new(
            name("survey"),
            extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0),
            Size::new(Abs::inches(6.0), Abs::inches(3.0)),
        )
        .expect("usable")
    }

    #[test]
    fn the_corners_map_to_the_corners() {
        let map = survey();
        let top_left = map.local(PlanePoint::new(512_000.0, 4_313_000.0));
        assert!((top_left.x.to_pt()).abs() < 1e-9);
        assert!((top_left.y.to_pt()).abs() < 1e-9);

        let bottom_right = map.local(PlanePoint::new(518_000.0, 4_310_000.0));
        assert!((bottom_right.x - Abs::inches(6.0)).to_pt().abs() < 1e-9);
        assert!((bottom_right.y - Abs::inches(3.0)).to_pt().abs() < 1e-9);
    }

    #[test]
    fn north_is_up() {
        // Larger northings must land nearer the top of the figure, which is the
        // whole reason the extent stores edges rather than minima.
        let map = survey();
        let high = map.local(PlanePoint::new(515_000.0, 4_312_000.0));
        let low = map.local(PlanePoint::new(515_000.0, 4_311_000.0));
        assert!(high.y < low.y, "north {high:?} should be above south {low:?}");
    }

    #[test]
    fn a_y_down_plane_needs_no_flag() {
        // A depth section: 12 km across, 4 s deep, time increasing downward.
        let map = PlaneMap::new(
            name("section"),
            Extent::corners((0.0, 0.0), (12.0, 4.0)),
            Size::new(Abs::inches(8.0), Abs::inches(2.0)),
        )
        .expect("usable");
        let shallow = map.local(PlanePoint::new(6.0, 1.0));
        let deep = map.local(PlanePoint::new(6.0, 3.0));
        assert!(shallow.y < deep.y, "deeper should be lower down");
    }

    #[test]
    fn the_map_is_total_outside_the_extent() {
        // The property the whole design rests on: an extent calibrates and does
        // not bound. A point well west of the figure has a location, and it is
        // negative.
        let map = survey();
        let west_of_it = map.local(PlanePoint::new(509_000.0, 4_313_000.0));
        assert!(west_of_it.x < Abs::ZERO, "expected a negative x, got {west_of_it:?}");
        assert!((west_of_it.x + Abs::inches(3.0)).to_pt().abs() < 1e-9);

        let above_it = map.local(PlanePoint::new(512_000.0, 4_320_000.0));
        assert!(above_it.y < Abs::ZERO, "expected a negative y, got {above_it:?}");
    }

    #[test]
    fn reading_back_a_point_outside_the_figure_works_too() {
        let map = survey();
        let far = Point::new(Abs::inches(-2.0), Abs::inches(9.0));
        let there = map.plane(far);
        assert!(there.is_finite());
        assert!(there.x < 512_000.0, "left of the figure is west of the extent");
        assert!(there.y < 4_310_000.0, "below the figure is south of the extent");
    }

    #[test]
    fn the_two_directions_are_inverses() {
        let map = survey();
        for point in [
            PlanePoint::new(512_500.0, 4_312_900.0),
            PlanePoint::new(517_999.0, 4_310_001.0),
            // Outside, both ways, including negative coordinates.
            PlanePoint::new(-1_000.0, 4_400_000.0),
            PlanePoint::new(600_000.0, -50.0),
        ] {
            let round = map.plane(map.local(point));
            assert!(
                (round.x - point.x).abs() < 1e-6 && (round.y - point.y).abs() < 1e-6,
                "{point:?} came back as {round:?}",
            );
        }
    }

    #[test]
    fn a_degenerate_extent_is_refused_rather_than_dividing_by_zero() {
        // What a deck writes when it repeats a number by mistake.
        assert!(
            PlaneMap::new(
                name("flat"),
                extent(512_000.0, 4_310_000.0, 512_000.0, 4_313_000.0),
                Size::new(Abs::inches(6.0), Abs::inches(3.0)),
            )
            .is_none()
        );
        assert!(
            PlaneMap::new(
                name("nan"),
                extent(f64::NAN, 0.0, 1.0, 1.0),
                Size::new(Abs::inches(6.0), Abs::inches(3.0)),
            )
            .is_none()
        );
        assert!(
            PlaneMap::new(
                name("thin"),
                extent(0.0, 0.0, 1.0, 1.0),
                Size::new(Abs::ZERO, Abs::inches(3.0)),
            )
            .is_none()
        );
    }

    #[test]
    fn the_scale_is_what_two_views_have_to_agree_on() {
        let map = survey();
        let (x, y) = map.units_per_pt();
        // 6000 m across six inches: 6000 / 432 pt.
        assert!((x - 6_000.0 / Abs::inches(6.0).to_pt()).abs() < 1e-9);
        // Negative, because northing decreases downward.
        assert!(y < 0.0);
    }
}
