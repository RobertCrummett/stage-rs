//! Clipping, by rectangle and by arbitrary path.
//!
//! AGENTS.md §40 requires clipping, and ADR-0007 sets the shape of it: the
//! `TernaryArrow.svg` asset nests `clipPath` **five levels deep**, so nesting
//! has to compose rather than merely replace.
//!
//! # Two representations, one type
//!
//! A [`Clip`] always carries a rectangle, and *optionally* a coverage mask.
//!
//! Rectangles are kept separate rather than being folded into a mask because
//! they are overwhelmingly the common case — every `box` in the decks this was
//! measured against clipped to a rectangle if it clipped at all — and a
//! rectangle costs four numbers and bounds the scanline work directly.
//! Allocating a full-canvas `f32` buffer for that would be absurd: at 1920x1080
//! a mask is 8 MB. (History: the decks measured were the two reference ones,
//! removed since — ADR-0017.)
//!
//! A mask appears only when a genuine path clip is applied. Intersecting two
//! masks multiplies their coverage, which is what makes five levels of nesting
//! fall out for free.
//!
//! # Why coverage rather than a boolean
//!
//! The mask stores fractional coverage, and filling *multiplies* by it rather
//! than testing a threshold. A clip path has an antialiased edge of its own; if
//! it were reduced to in-or-out, clipping a smooth shape would reintroduce
//! exactly the hard staircase the antialiasing existed to remove.

use crate::raster::scan_contours;
use stage_core::path::{Contour, FillRule, Path};
use stage_core::{Abs, Point, Rect, Transform};
use std::sync::Arc;

/// The pixel grid a mask is rasterised onto.
///
/// Three numbers that only ever travel together: how wide the canvas is, which
/// device row it starts at, and how many rows it holds. They arrived as three
/// parameters and clippy was right to object — they are one fact about where
/// the mask lives, and a band and a whole canvas differ only in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grid {
    /// Canvas width in pixels.
    pub width: u32,
    /// The first device row.
    pub y_origin: u32,
    /// How many rows.
    pub height: u32,
}

impl Grid {
    /// A grid covering a whole canvas, from row zero.
    pub fn whole(width: u32, height: u32) -> Self {
        Self { width, y_origin: 0, height }
    }
}

/// A rasterized clip region, stored as per-pixel coverage.
///
/// Shared with `Arc` because a clip typically applies to many draws and nesting
/// keeps the parent alive; copying an 8 MB buffer per draw would dominate.
#[derive(Clone, PartialEq, Debug)]
pub struct ClipMask {
    width: u32,
    /// The first device row this mask answers for.
    ///
    /// Zero for a whole canvas. A mask built for a horizontal band starts where
    /// the band does, so it covers the rows it will be asked about — without
    /// which everything below the first band reads as clipped away, and a
    /// clipped scene could not be split across threads at all.
    y_origin: u32,
    height: u32,
    coverage: Vec<f32>,
    /// Device-space bounds of non-zero coverage, so callers can skip work
    /// outside without scanning the buffer.
    bounds: Rect,
}

impl ClipMask {
    /// Rasterizes a path into a mask.
    pub fn from_path(
        path: &Path,
        transform: Transform,
        fill_rule: FillRule,
        grid: Grid,
        tolerance: f64,
    ) -> Self {
        let contours = path.flatten(transform, tolerance);
        Self::from_contours(&contours, fill_rule, grid)
    }

    /// Rasterizes already-flattened contours into a mask.
    pub fn from_contours(contours: &[Contour], fill_rule: FillRule, grid: Grid) -> Self {
        let Grid { width, y_origin, height } = grid;
        let mut coverage = vec![0.0f32; (width as usize) * (height as usize)];
        let mut bounds = Rect::nothing();
        // The device rows this mask answers for. A whole canvas starts at zero;
        // a band starts where it starts, and a mask built for one has to cover
        // the rows it will be *asked* about rather than rows zero upwards --
        // otherwise everything below the first band reads as clipped away.
        let region = Rect::from_corners(
            Point::new(Abs::ZERO, Abs::pt(f64::from(y_origin))),
            Point::new(Abs::pt(f64::from(width)), Abs::pt(f64::from(y_origin + height))),
        );

        scan_contours(
            contours,
            fill_rule,
            true,
            width as usize,
            y_origin + height,
            region,
            |y, x_offset, row| {
                let Some(local) = y.checked_sub(y_origin) else { return };
                if local >= height {
                    return;
                }
                let base = (local as usize) * (width as usize);
                let mut first = None;
                let mut last = 0usize;
                for (i, &cov) in row.iter().enumerate() {
                    if cov > 0.0 {
                        let x = x_offset + i;
                        coverage[base + x] = cov.min(1.0);
                        if first.is_none() {
                            first = Some(x);
                        }
                        last = x;
                    }
                }
                if let Some(first) = first {
                    bounds = bounds.union(Rect::from_corners(
                        Point::new(Abs::pt(first as f64), Abs::pt(f64::from(y))),
                        Point::new(Abs::pt((last + 1) as f64), Abs::pt(f64::from(y) + 1.0)),
                    ));
                }
            },
        );

        if bounds.is_empty() {
            bounds = Rect::ZERO;
        }
        Self { width, y_origin, height, coverage, bounds }
    }

    /// Coverage at a pixel, or zero outside the mask.
    #[inline]
    pub fn coverage_at(&self, x: u32, y: u32) -> f32 {
        let Some(local) = y.checked_sub(self.y_origin) else { return 0.0 };
        if x >= self.width || local >= self.height {
            return 0.0;
        }
        self.coverage[(local as usize) * (self.width as usize) + (x as usize)]
    }

    /// The bounds of non-zero coverage.
    #[inline]
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// The mask dimensions.
    #[inline]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Intersects with another mask by multiplying coverage.
    ///
    /// This is what makes nested clip paths compose: each level scales what the
    /// previous level let through, so five levels of nesting need no special
    /// handling at all.
    ///
    /// The result is on **this** mask's grid. That matters when the two differ:
    /// a `debug_assert` used to guard the case and `zip` used to truncate past
    /// it, leaving a mask that claimed rows its buffer did not hold — a release
    /// build then panicked out of bounds in `coverage_at`, at a point far from
    /// the mistake. There is no need for either. Both masks answer in absolute
    /// device coordinates and coverage outside a mask *is* zero by
    /// [`ClipMask::coverage_at`]'s own definition, so sampling the other mask
    /// per pixel is the correct answer rather than a fallback, and the matching
    /// case still takes the straight multiply.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        let coverage: Vec<f32> = if (self.width, self.y_origin, self.height)
            == (other.width, other.y_origin, other.height)
        {
            self.coverage.iter().zip(&other.coverage).map(|(a, b)| a * b).collect()
        } else {
            let mut out = Vec::with_capacity(self.coverage.len());
            for local in 0..self.height {
                let y = self.y_origin + local;
                let base = (local as usize) * (self.width as usize);
                for x in 0..self.width {
                    out.push(self.coverage[base + x as usize] * other.coverage_at(x, y));
                }
            }
            out
        };
        Self {
            width: self.width,
            y_origin: self.y_origin,
            height: self.height,
            coverage,
            bounds: self.bounds.intersect(other.bounds),
        }
    }
}

/// The active clip region.
///
/// Always has a rectangle; gains a mask only when a path clip is applied.
#[derive(Clone, PartialEq, Debug)]
pub struct Clip {
    rect: Rect,
    mask: Option<Arc<ClipMask>>,
}

impl Clip {
    /// A clip limited to a rectangle.
    #[inline]
    pub fn rect(rect: Rect) -> Self {
        Self { rect, mask: None }
    }

    /// The clip rectangle, which bounds the rasterizer's span work.
    ///
    /// Named `bounds` rather than `rect` because `Clip::rect` is the
    /// constructor; having both would read as a getter/setter pair and be a
    /// compile error besides.
    #[inline]
    pub fn bounds(&self) -> Rect {
        self.rect
    }

    /// The coverage mask, if this clip has one.
    #[inline]
    pub fn mask(&self) -> Option<&ClipMask> {
        self.mask.as_deref()
    }

    /// Whether the clip excludes everything.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rect.is_empty()
    }

    /// Narrows to the intersection with a rectangle.
    ///
    /// Stays rectangle-only, so nesting plain boxes never allocates a mask.
    #[must_use]
    pub fn intersect_rect(&self, rect: Rect) -> Self {
        Self { rect: self.rect.intersect(rect), mask: self.mask.clone() }
    }

    /// A clip that is exactly one path.
    ///
    /// For the first clip on a branch, where there is nothing to intersect
    /// with. Starting from a full-canvas rectangle instead would work and would
    /// allocate a mask that is entirely ones over most of it.
    #[must_use]
    pub fn from_path(
        path: &Path,
        transform: Transform,
        fill_rule: FillRule,
        grid: Grid,
        tolerance: f64,
    ) -> Self {
        let mask = ClipMask::from_path(path, transform, fill_rule, grid, tolerance);
        Self { rect: mask.bounds(), mask: Some(Arc::new(mask)) }
    }

    /// Narrows to the intersection with a path.
    ///
    /// `width` and `height` are the canvas dimensions; the mask is allocated at
    /// that size so it can be indexed directly by pixel.
    #[must_use]
    pub fn intersect_path(
        &self,
        path: &Path,
        transform: Transform,
        fill_rule: FillRule,
        grid: Grid,
        tolerance: f64,
    ) -> Self {
        let mask = ClipMask::from_path(path, transform, fill_rule, grid, tolerance);
        // The mask's own bounds narrow the rectangle too, which keeps the
        // scanline range tight even when the mask is mostly empty.
        let rect = self.rect.intersect(mask.bounds());
        // New mask first, because [`ClipMask::intersect`] answers on the
        // receiver's grid and the grid the *caller* asked about is this one.
        let mask = match &self.mask {
            Some(existing) => mask.intersect(existing),
            None => mask,
        };
        Self { rect, mask: Some(Arc::new(mask)) }
    }
}

impl From<Rect> for Clip {
    #[inline]
    fn from(rect: Rect) -> Self {
        Self::rect(rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Size;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )
    }

    fn circle_mask(size: u32, radius: f64) -> ClipMask {
        let c = f64::from(size) / 2.0;
        let path = Path::ellipse(
            Point::new(Abs::pt(c), Abs::pt(c)),
            Size::new(Abs::pt(radius), Abs::pt(radius)),
        );
        ClipMask::from_path(
            &path,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: size, y_origin: 0, height: size },
            0.05,
        )
    }

    #[test]
    fn a_rect_clip_allocates_no_mask() {
        // The common case must stay cheap: at 1920x1080 a mask is 8 MB.
        let clip = Clip::rect(rect(0.0, 0.0, 100.0, 100.0));
        assert!(clip.mask().is_none());
        assert!(clip.intersect_rect(rect(10.0, 10.0, 20.0, 20.0)).mask().is_none());
    }

    #[test]
    fn nested_rect_clips_intersect() {
        let clip = Clip::rect(rect(0.0, 0.0, 100.0, 100.0))
            .intersect_rect(rect(20.0, 20.0, 60.0, 60.0))
            .intersect_rect(rect(40.0, 0.0, 100.0, 30.0));
        let r = clip.bounds();
        assert_eq!(r.min, Point::new(Abs::pt(40.0), Abs::pt(20.0)));
        assert_eq!(r.max, Point::new(Abs::pt(80.0), Abs::pt(30.0)));
    }

    #[test]
    fn disjoint_rect_clips_become_empty() {
        let clip =
            Clip::rect(rect(0.0, 0.0, 10.0, 10.0)).intersect_rect(rect(50.0, 50.0, 10.0, 10.0));
        assert!(clip.is_empty());
    }

    #[test]
    fn a_mask_covers_the_shape_it_was_built_from() {
        let mask = circle_mask(40, 15.0);
        assert_eq!(mask.coverage_at(20, 20), 1.0, "centre must be fully inside");
        assert_eq!(mask.coverage_at(0, 0), 0.0, "corner must be fully outside");
        assert_eq!(mask.size(), (40, 40));
    }

    #[test]
    fn mask_edges_are_fractional_not_binary() {
        // The whole reason for storing coverage: a thresholded clip would
        // reintroduce the staircase antialiasing exists to remove.
        let mask = circle_mask(40, 15.0);
        let has_partial = (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).any(|(x, y)| {
            let c = mask.coverage_at(x, y);
            c > 0.01 && c < 0.99
        });
        assert!(has_partial, "mask has no antialiased edge pixels");
    }

    #[test]
    fn mask_bounds_track_the_shape() {
        let mask = circle_mask(60, 20.0);
        let b = mask.bounds();
        // A circle of radius 20 centred at 30 spans roughly 10..50.
        assert!(b.min.x >= Abs::pt(9.0) && b.min.x <= Abs::pt(11.0), "{b:?}");
        assert!(b.max.x >= Abs::pt(49.0) && b.max.x <= Abs::pt(51.0), "{b:?}");
    }

    #[test]
    fn intersecting_masks_multiplies_coverage() {
        // A rectangle ending mid-pixel rather than a circle, because the
        // multiplication is the whole point of the test and a circle only
        // *probably* has a half-covered pixel: this used to search for one and
        // assert nothing when it found none, so a version of `intersect` that
        // took the maximum, or the minimum, or the left operand would have
        // passed. A right edge at x = 30.5 puts column 30 at exactly a half.
        let half_edged = || {
            ClipMask::from_path(
                &Path::rect(rect(10.0, 10.0, 20.5, 20.0)),
                Transform::IDENTITY,
                FillRule::NonZero,
                Grid { width: 40, y_origin: 0, height: 40 },
                0.05,
            )
        };
        let a = half_edged();
        let both = a.intersect(&half_edged());
        assert_eq!(both.coverage_at(20, 20), 1.0, "fully inside both");

        let (x, y) = (0..40)
            .flat_map(|y| (0..40).map(move |x| (x, y)))
            .find(|&(x, y)| {
                let c = a.coverage_at(x, y);
                c > 0.4 && c < 0.6
            })
            .expect("the half-pixel edge must produce a partially covered pixel");
        let single = a.coverage_at(x, y);
        assert!(
            (both.coverage_at(x, y) - single * single).abs() < 1e-6,
            "{} is not {single} squared",
            both.coverage_at(x, y)
        );
    }

    #[test]
    fn nested_path_clips_compose() {
        // The TernaryArrow.svg case: five levels must narrow, not replace.
        let square = Path::rect(rect(10.0, 10.0, 30.0, 30.0));
        let mut clip = Clip::rect(rect(0.0, 0.0, 60.0, 60.0));
        for _ in 0..5 {
            clip = clip.intersect_path(
                &square,
                Transform::IDENTITY,
                FillRule::NonZero,
                Grid { width: 60, y_origin: 0, height: 60 },
                0.05,
            );
        }
        let mask = clip.mask().expect("has a mask");
        // Inside all five copies, coverage is 1 * 1 * 1 * 1 * 1.
        assert_eq!(mask.coverage_at(25, 25), 1.0);
        // Outside, zero -- and five multiplications must not drift.
        assert_eq!(mask.coverage_at(5, 5), 0.0);
    }

    #[test]
    fn a_path_clip_narrows_the_rectangle_too() {
        // Keeps the scanline range tight even when the mask is mostly empty.
        let small = Path::rect(rect(20.0, 20.0, 10.0, 10.0));
        let clip = Clip::rect(rect(0.0, 0.0, 100.0, 100.0)).intersect_path(
            &small,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 100, y_origin: 0, height: 100 },
            0.05,
        );
        let r = clip.bounds();
        assert!(r.width() <= Abs::pt(12.0), "rect not narrowed: {r:?}");
    }

    #[test]
    fn an_empty_path_clips_everything_away() {
        let clip = Clip::rect(rect(0.0, 0.0, 40.0, 40.0)).intersect_path(
            &Path::new(),
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 0, height: 40 },
            0.05,
        );
        assert!(clip.is_empty());
        assert_eq!(clip.mask().unwrap().coverage_at(20, 20), 0.0);
    }

    #[test]
    fn coverage_outside_the_mask_is_zero_not_a_panic() {
        let mask = circle_mask(16, 6.0);
        assert_eq!(mask.coverage_at(999, 999), 0.0);
        assert_eq!(mask.coverage_at(16, 0), 0.0);
    }

    #[test]
    fn masks_on_different_grids_intersect_rather_than_truncating() {
        // A `debug_assert` guarded this and `zip` truncated past it, leaving a
        // mask that claimed rows its buffer did not hold: a release build then
        // panicked out of bounds inside `coverage_at`, far from the mistake.
        // Both masks answer in absolute device coordinates, so the honest
        // answer is to sample the other one.
        let whole = ClipMask::from_path(
            &Path::rect(rect(0.0, 0.0, 40.0, 40.0)),
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 0, height: 40 },
            0.05,
        );
        let band = ClipMask::from_path(
            &Path::rect(rect(0.0, 0.0, 40.0, 40.0)),
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 10, height: 10 },
            0.05,
        );

        // On the band's grid: its ten rows survive, and asking about a row
        // neither grid has is zero rather than a panic.
        let narrowed = band.intersect(&whole);
        assert_eq!(narrowed.size(), (40, 10));
        assert_eq!(narrowed.coverage_at(20, 15), 1.0);
        assert_eq!(narrowed.coverage_at(20, 35), 0.0);

        // And the other way round: the whole canvas keeps its forty rows, and
        // the rows the band says nothing about are excluded rather than
        // silently kept or read out of bounds.
        let widened = whole.intersect(&band);
        assert_eq!(widened.size(), (40, 40));
        assert_eq!(widened.coverage_at(20, 15), 1.0);
        assert_eq!(widened.coverage_at(20, 35), 0.0);
        assert_eq!(widened.coverage_at(20, 5), 0.0);
    }
}
