//! Converting strokes into fillable geometry.
//!
//! AGENTS.md §10 requires stroking, and ADR-0007 fixes the scope precisely: the
//! reference SVG assets specify `stroke-width`, `stroke-linecap`,
//! `stroke-linejoin` and `stroke-miterlimit`, and nothing else.
//!
//! # Approach: stamp and union, not outline offsetting
//!
//! The textbook method is to compute the true offset outline — walk the path
//! producing left and right offsets, join them, and handle self-intersection.
//! It is notoriously fiddly: inner joins on tight corners produce loops that
//! must be detected and removed, and getting that wrong yields visible spurs.
//!
//! Instead each piece of the stroke is emitted as its own **closed convex
//! stamp**: a quad per segment, a wedge per join, a shape per cap. They overlap
//! freely, and filling their union with the non-zero rule resolves the overlap
//! exactly. No intersection maths, no loop removal, and inner joins are correct
//! for free because the stamps simply overlap there.
//!
//! This is safe for transparent strokes too. Non-zero fill asks whether the
//! winding number is non-zero, not how large it is, so overlapping stamps do
//! not composite twice — the rasterizer derives coverage from winding, and a
//! doubly-covered pixel is still just covered.
//!
//! **Every stamp is forced to positive orientation.** Two overlapping stamps of
//! opposite winding would cancel to zero and punch a hole. Normalising is a
//! signed-area test per stamp, and it makes the whole scheme robust rather than
//! merely usually-correct.
//!
//! # Where stroking happens
//!
//! In device space, after flattening, with the width scaled by the transform.
//! Stroking in logical space would require offsetting curves rather than
//! polylines, which is exactly the difficulty this approach avoids.
//!
//! The consequence is that an **anisotropic** transform strokes with a single
//! averaged width rather than an elliptical pen. Uniform scales, rotations and
//! translations — everything the reference decks use — are exact.

use crate::Abs;
use crate::path::Contour;

/// How the ends of an open subpath are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum LineCap {
    /// Stop exactly at the endpoint.
    #[default]
    Butt,
    /// Extend by half the stroke width, squared off.
    Square,
    /// Extend by a semicircle.
    Round,
}

/// How corners between segments are filled.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum LineJoin {
    /// Extend the outer edges until they meet, falling back to a bevel when
    /// the spike would exceed the miter limit.
    #[default]
    Miter,
    /// Fill the corner with an arc.
    Round,
    /// Cut the corner off with a straight edge.
    Bevel,
}

/// Stroke parameters.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stroke {
    /// The full width of the stroke, centred on the path.
    pub width: Abs,
    /// How open ends are drawn.
    pub cap: LineCap,
    /// How corners are drawn.
    pub join: LineJoin,
    /// Maximum ratio of miter length to stroke width before falling back to a
    /// bevel. SVG's initial value is 4; `TernaryArrow.svg` sets 10.
    pub miter_limit: f64,
}

impl Stroke {
    /// A stroke of the given width with default joins and caps.
    pub fn new(width: Abs) -> Self {
        Self { width, cap: LineCap::Butt, join: LineJoin::Miter, miter_limit: 4.0 }
    }

    /// Sets the cap style.
    #[must_use]
    pub fn with_cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    /// Sets the join style.
    #[must_use]
    pub fn with_join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    /// Sets the miter limit.
    #[must_use]
    pub fn with_miter_limit(mut self, limit: f64) -> Self {
        self.miter_limit = limit.max(1.0);
        self
    }
}

impl Default for Stroke {
    fn default() -> Self {
        Self::new(Abs::pt(1.0))
    }
}

type P = [f64; 2];

#[inline]
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

#[inline]
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

#[inline]
fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

#[inline]
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

#[inline]
fn length(a: P) -> f64 {
    dot(a, a).sqrt()
}

/// The left-hand normal of a direction, in a y-down coordinate system.
#[inline]
fn perp(a: P) -> P {
    [-a[1], a[0]]
}

/// Normalises, returning `None` for a degenerate vector rather than NaNs.
#[inline]
fn normalize(a: P) -> Option<P> {
    let len = length(a);
    (len > 1e-12).then(|| mul(a, 1.0 / len))
}

/// Twice the signed area of a polygon. Positive is one orientation, negative
/// the other; which is which does not matter, only that they agree.
fn signed_area2(points: &[P]) -> f64 {
    let mut total = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        total += cross(a, b);
    }
    total
}

/// The stamps of a stroke, in storage kept from one stroke to the next.
///
/// [`stroke_into`] writes here and [`stroke_contours`] is it with a fresh one.
/// The difference is what a renderer drawing the same long line every frame
/// pays for: a plotted line of forty thousand points is eighty thousand
/// stamps, and giving each of them an allocation of its own, then freeing them
/// all, was most of the 8 to 15 ms that stroking took of each frame on the GPU
/// worker for the survey talk's slide 23. Kept, a stamp's storage is written
/// over by the next stroke's, and stroking allocates nothing once it has grown
/// to the largest stroke it is given.
#[derive(Clone, Debug, Default)]
pub struct Stamps {
    /// This stroke's stamps, then storage kept from earlier strokes.
    contours: Vec<Contour>,
    /// How many of `contours` are this stroke's.
    used: usize,
    /// The contour being stroked, with its repeated points dropped.
    points: Vec<P>,
}

impl Stamps {
    /// None yet, and nothing allocated.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The last stroke's stamps.
    #[must_use]
    pub fn as_slice(&self) -> &[Contour] {
        &self.contours[..self.used]
    }

    /// Adds a stamp, forcing positive orientation.
    ///
    /// This is the step that makes the union safe: stamps of mixed winding
    /// would cancel where they overlap and leave a hole in the stroke. A stamp
    /// of fewer than three points encloses nothing and is not kept.
    fn push(&mut self, points: &[P]) {
        self.push_with(|out| out.extend_from_slice(points));
    }

    /// [`Stamps::push`], for a stamp whose points `fill` writes.
    fn push_with(&mut self, fill: impl FnOnce(&mut Vec<P>)) {
        if self.used == self.contours.len() {
            self.contours.push(Contour { points: Vec::new(), closed: true });
        }
        let stamp = &mut self.contours[self.used];
        stamp.points.clear();
        stamp.closed = true;
        fill(&mut stamp.points);
        if stamp.points.len() < 3 {
            return;
        }
        if signed_area2(&stamp.points) < 0.0 {
            stamp.points.reverse();
        }
        self.used += 1;
    }
}

/// Number of segments to approximate an arc of the given radius and sweep.
fn arc_segments(radius: f64, sweep: f64, tolerance: f64) -> usize {
    if radius <= tolerance {
        return 1;
    }
    // Sagitta of a chord subtending angle t is r(1 - cos(t/2)); solving for the
    // step that keeps it under tolerance gives this count.
    let step = 2.0 * (1.0 - (tolerance / radius).min(1.0)).acos();
    if step <= 1e-6 {
        return 1;
    }
    ((sweep.abs() / step).ceil() as usize).clamp(1, 256)
}

/// Appends an arc fan centred on `center`, from angle `from` sweeping by
/// `sweep` radians, as a closed stamp.
fn push_arc(out: &mut Stamps, center: P, radius: f64, from: f64, sweep: f64, tol: f64) {
    let n = arc_segments(radius, sweep, tol);
    out.push_with(|points| {
        points.reserve(n + 2);
        points.push(center);
        for i in 0..=n {
            let a = from + sweep * (i as f64 / n as f64);
            points.push([center[0] + radius * a.cos(), center[1] + radius * a.sin()]);
        }
    });
}

/// The parts of flattened contours whose stroke can reach a rectangle, given as
/// left, top, right and bottom in device pixels.
///
/// A segment further from it than the stroke reaches puts nothing in it, and
/// neither does the join or the cap at its ends, so leaving it out changes no
/// pixel there. What it saves is a stamp for each and one for each join: a
/// line that runs a thousand screens past the edge of the one being drawn was
/// stroked for all of them.
pub fn reaching(
    contours: Vec<Contour>,
    stroke: &Stroke,
    half_width: f64,
    [left, top, right, bottom]: [f64; 4],
) -> Vec<Contour> {
    // A mitre reaches furthest, a square cap by the diagonal; two pixels for
    // the soft edge.
    let reach = half_width * stroke.miter_limit.max(std::f64::consts::SQRT_2) + 2.0;
    let out_of_reach = |a: [f64; 2], b: [f64; 2]| {
        a[0].max(b[0]) < left - reach
            || a[0].min(b[0]) > right + reach
            || a[1].max(b[1]) < top - reach
            || a[1].min(b[1]) > bottom + reach
    };
    let mut kept = Vec::new();
    for contour in contours {
        let count = contour.points.len();
        let segments = if contour.closed { count } else { count.saturating_sub(1) };
        let at = |index: usize| contour.points[index % count];
        let Some(first) = (0..segments).find(|&n| out_of_reach(at(n), at(n + 1))) else {
            kept.push(contour);
            continue;
        };
        // Round a closed one from the first segment left out, so that the
        // place its ends met is still a join.
        let from = if contour.closed { first } else { 0 };
        let mut run: Vec<[f64; 2]> = Vec::new();
        for n in from..from + segments {
            if out_of_reach(at(n), at(n + 1)) {
                if !run.is_empty() {
                    kept.push(Contour { points: std::mem::take(&mut run), closed: false });
                }
                continue;
            }
            if run.is_empty() {
                run.push(at(n));
            }
            run.push(at(n + 1));
        }
        if !run.is_empty() {
            kept.push(Contour { points: run, closed: false });
        }
    }
    kept
}

/// Converts flattened contours into fillable stamps.
///
/// `half_width` is in device pixels. The result must be filled with the
/// **non-zero** rule; even-odd would turn every overlap into a hole.
///
/// [`stroke_into`] with storage of its own, which is what a caller stroking
/// once wants; one stroking line after line, frame after frame, keeps a
/// [`Stamps`] instead. The stamps are the same either way.
pub fn stroke_contours(
    contours: &[Contour],
    stroke: &Stroke,
    half_width: f64,
    tolerance: f64,
) -> Vec<Contour> {
    let mut stamps = Stamps::new();
    stroke_into(&mut stamps, contours, stroke, half_width, tolerance);
    let Stamps { mut contours, used, .. } = stamps;
    contours.truncate(used);
    contours
}

/// Converts flattened contours into fillable stamps, written over the last
/// stroke's in `out`, and returns them.
///
/// Exactly [`stroke_contours`]'s stamps, in its order; only where they are
/// kept differs.
pub fn stroke_into<'a>(
    out: &'a mut Stamps,
    contours: &[Contour],
    stroke: &Stroke,
    half_width: f64,
    tolerance: f64,
) -> &'a [Contour] {
    let hw = half_width;
    out.used = 0;
    if hw <= 0.0 {
        return out.as_slice();
    }

    // Taken for the length of the stroke, so that stamps can be written while
    // it is read, and put back for the next one.
    let mut pts = std::mem::take(&mut out.points);
    for contour in contours {
        // Consecutive duplicate points carry no direction and would produce
        // degenerate normals, so they are dropped up front.
        pts.clear();
        for &p in &contour.points {
            if pts.last().is_none_or(|&last| length(sub(p, last)) > 1e-12) {
                pts.push(p);
            }
        }
        if contour.closed && pts.len() > 1 && length(sub(pts[0], *pts.last().unwrap())) <= 1e-12 {
            pts.pop();
        }

        if pts.len() < 2 {
            // A lone point is visible only if the cap is round or square.
            if let Some(&p) = pts.first() {
                match stroke.cap {
                    LineCap::Round => {
                        push_arc(out, p, hw, 0.0, std::f64::consts::TAU, tolerance);
                    }
                    LineCap::Square => out.push(&[
                        [p[0] - hw, p[1] - hw],
                        [p[0] + hw, p[1] - hw],
                        [p[0] + hw, p[1] + hw],
                        [p[0] - hw, p[1] + hw],
                    ]),
                    LineCap::Butt => {}
                }
            }
            continue;
        }

        let n = pts.len();
        let segment_count = if contour.closed { n } else { n - 1 };

        // One quad per segment.
        for i in 0..segment_count {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let Some(dir) = normalize(sub(b, a)) else { continue };
            let offset = mul(perp(dir), hw);
            out.push(&[add(a, offset), add(b, offset), sub(b, offset), sub(a, offset)]);
        }

        // One wedge per interior corner.
        let joint_count = if contour.closed { n } else { n - 2 };
        for k in 0..joint_count {
            let i = (k + 1) % n;
            let prev = pts[(i + n - 1) % n];
            let here = pts[i];
            let next = pts[(i + 1) % n];
            let (Some(d0), Some(d1)) = (normalize(sub(here, prev)), normalize(sub(next, here)))
            else {
                continue;
            };
            push_join(out, here, d0, d1, hw, stroke, tolerance);
        }

        if !contour.closed {
            push_cap(out, pts[0], pts[1], hw, stroke.cap, tolerance);
            push_cap(out, pts[n - 1], pts[n - 2], hw, stroke.cap, tolerance);
        }
    }
    out.points = pts;
    out.as_slice()
}

/// Emits the wedge filling the outer side of a corner.
fn push_join(out: &mut Stamps, at: P, d0: P, d1: P, hw: f64, stroke: &Stroke, tol: f64) {
    let turn = cross(d0, d1);
    if turn.abs() < 1e-12 && dot(d0, d1) > 0.0 {
        // Collinear and continuing: the two quads already meet flush.
        return;
    }

    // The gap opens on the outside of the turn. Picking the wrong side would
    // add a wedge where the quads already overlap and leave the real gap open.
    let sign = if turn > 0.0 { -1.0 } else { 1.0 };
    let n0 = mul(perp(d0), hw * sign);
    let n1 = mul(perp(d1), hw * sign);
    let a = add(at, n0);
    let b = add(at, n1);

    match stroke.join {
        LineJoin::Bevel => out.push(&[at, a, b]),
        LineJoin::Round => {
            let from = n0[1].atan2(n0[0]);
            let to = n1[1].atan2(n1[0]);
            let mut sweep = to - from;
            // Take the short way round; the long way would sweep across the
            // stroke body and paint outside the join entirely.
            while sweep > std::f64::consts::PI {
                sweep -= std::f64::consts::TAU;
            }
            while sweep < -std::f64::consts::PI {
                sweep += std::f64::consts::TAU;
            }
            push_arc(out, at, hw, from, sweep, tol);
        }
        LineJoin::Miter => {
            let sum = add(n0, n1);
            let denom = dot(sum, sum);
            if denom <= 1e-12 {
                // A full reversal has no finite miter point.
                out.push(&[at, a, b]);
                return;
            }
            let scale = 2.0 * hw * hw / denom;
            let tip = add(at, mul(sum, scale));
            // The miter ratio is the spike length over the half width. SVG
            // compares exactly this against stroke-miterlimit.
            let ratio = length(sub(tip, at)) / hw;
            if ratio > stroke.miter_limit {
                out.push(&[at, a, b]);
            } else {
                out.push(&[at, a, tip, b]);
            }
        }
    }
}

/// Emits the cap at an open end.
///
/// `end` is the endpoint, `inward` its neighbour, so the outward direction is
/// away from the path.
fn push_cap(out: &mut Stamps, end: P, inward: P, hw: f64, cap: LineCap, tol: f64) {
    let Some(dir) = normalize(sub(end, inward)) else { return };
    let normal = mul(perp(dir), hw);
    let a = add(end, normal);
    let b = sub(end, normal);

    match cap {
        LineCap::Butt => {}
        LineCap::Square => {
            let ext = mul(dir, hw);
            out.push(&[a, add(a, ext), add(b, ext), b]);
        }
        LineCap::Round => {
            let from = normal[1].atan2(normal[0]);
            // Sweep the half-turn that bulges away from the path.
            let sweep =
                if cross(normal, dir) > 0.0 { std::f64::consts::PI } else { -std::f64::consts::PI };
            push_arc(out, end, hw, from, sweep, tol);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn horizontal(len: f64) -> Vec<Contour> {
        vec![Contour { points: vec![[0.0, 0.0], [len, 0.0]], closed: false }]
    }

    fn corner() -> Vec<Contour> {
        vec![Contour { points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], closed: false }]
    }

    #[test]
    fn kept_stamps_are_the_stamps_a_fresh_stroke_makes() {
        // What lets a renderer keep one `Stamps` for every stroke of every
        // frame: whatever an earlier stroke left in it -- more stamps, longer
        // ones, a lone point's -- the next stroke's are exactly the ones
        // `stroke_contours` makes, in its order.
        let wiggle = vec![Contour {
            points: (0..40).map(|i| [f64::from(i) * 3.0, f64::from(i % 3) * 4.0]).collect(),
            closed: false,
        }];
        let square = vec![Contour {
            points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            closed: true,
        }];
        let dot_path = vec![Contour { points: vec![[5.0, 5.0]], closed: false }];
        let round = Stroke::new(Abs::pt(4.0)).with_join(LineJoin::Round).with_cap(LineCap::Round);
        let mitred = Stroke::new(Abs::pt(3.0)).with_cap(LineCap::Square);
        let mut kept = Stamps::new();
        for (shape, stroke, half_width) in [
            (&wiggle, round, 2.0),
            (&square, mitred, 1.5),
            (&dot_path, round, 2.0),
            (&corner(), mitred, 1.5),
            (&wiggle, mitred, 0.0),
            (&wiggle, round, 2.0),
        ] {
            let fresh = stroke_contours(shape, &stroke, half_width, 0.1);
            let reused = stroke_into(&mut kept, shape, &stroke, half_width, 0.1);
            assert_eq!(reused, fresh.as_slice());
        }
    }

    #[test]
    fn a_segment_becomes_one_quad() {
        let stamps = stroke_contours(&horizontal(10.0), &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        assert_eq!(stamps.len(), 1);
        assert_eq!(stamps[0].points.len(), 4);
        assert!(stamps[0].closed);
    }

    #[test]
    fn every_stamp_has_positive_orientation() {
        // The invariant the whole union approach rests on. Mixed winding would
        // cancel on overlap and punch holes in the stroke.
        let stroke = Stroke::new(Abs::pt(4.0)).with_join(LineJoin::Round).with_cap(LineCap::Round);
        let shapes = [
            corner(),
            horizontal(5.0),
            vec![Contour {
                points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                closed: true,
            }],
        ];
        for shape in shapes {
            for stamp in stroke_contours(&shape, &stroke, 2.0, 0.1) {
                assert!(signed_area2(&stamp.points) >= 0.0, "negative stamp: {:?}", stamp.points);
            }
        }
    }

    #[test]
    fn quad_width_matches_the_stroke() {
        let stamps = stroke_contours(&horizontal(10.0), &Stroke::new(Abs::pt(6.0)), 3.0, 0.1);
        let ys: Vec<f64> = stamps[0].points.iter().map(|p| p[1]).collect();
        let min = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let max = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!((max - min - 6.0).abs() < 1e-9, "width was {}", max - min);
    }

    #[test]
    fn butt_cap_adds_nothing() {
        let stamps = stroke_contours(&horizontal(10.0), &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        assert_eq!(stamps.len(), 1, "butt caps must not emit geometry");
    }

    #[test]
    fn square_cap_extends_by_half_the_width() {
        let stroke = Stroke::new(Abs::pt(2.0)).with_cap(LineCap::Square);
        let stamps = stroke_contours(&horizontal(10.0), &stroke, 1.0, 0.1);
        let xs: Vec<f64> = stamps.iter().flat_map(|c| c.points.iter().map(|p| p[0])).collect();
        let min = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let max = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!((min + 1.0).abs() < 1e-9, "left extent {min}");
        assert!((max - 11.0).abs() < 1e-9, "right extent {max}");
    }

    #[test]
    fn round_cap_stays_within_half_a_width_of_the_end() {
        let stroke = Stroke::new(Abs::pt(2.0)).with_cap(LineCap::Round);
        let stamps = stroke_contours(&horizontal(10.0), &stroke, 1.0, 0.001);
        for c in &stamps {
            for p in &c.points {
                // Every point must lie inside the capsule of radius 1.
                let d = if p[0] < 0.0 {
                    length(*p)
                } else if p[0] > 10.0 {
                    length(sub(*p, [10.0, 0.0]))
                } else {
                    p[1].abs()
                };
                assert!(d <= 1.0 + 1e-6, "point {p:?} escaped the capsule at {d}");
            }
        }
    }

    #[test]
    fn a_corner_emits_segments_plus_one_join() {
        let stroke = Stroke::new(Abs::pt(2.0));
        let stamps = stroke_contours(&corner(), &stroke, 1.0, 0.1);
        // Two quads plus one miter wedge; butt caps add nothing.
        assert_eq!(stamps.len(), 3);
    }

    #[test]
    fn miter_produces_a_spike_and_bevel_does_not() {
        let stroke_miter = Stroke::new(Abs::pt(2.0)).with_join(LineJoin::Miter);
        let stroke_bevel = Stroke::new(Abs::pt(2.0)).with_join(LineJoin::Bevel);
        let m = stroke_contours(&corner(), &stroke_miter, 1.0, 0.1);
        let b = stroke_contours(&corner(), &stroke_bevel, 1.0, 0.1);
        // The miter wedge has a fourth point, the tip.
        assert_eq!(m[2].points.len(), 4);
        assert_eq!(b[2].points.len(), 3);
    }

    #[test]
    fn miter_limit_falls_back_to_bevel_on_sharp_corners() {
        // A very sharp corner has a huge miter ratio; SVG requires the join to
        // degrade rather than emit an enormous spike.
        let sharp =
            vec![Contour { points: vec![[0.0, 0.0], [10.0, 0.0], [0.0, 0.3]], closed: false }];
        let generous = Stroke::new(Abs::pt(2.0)).with_miter_limit(100.0);
        let strict = Stroke::new(Abs::pt(2.0)).with_miter_limit(2.0);
        assert_eq!(stroke_contours(&sharp, &generous, 1.0, 0.1)[2].points.len(), 4);
        assert_eq!(stroke_contours(&sharp, &strict, 1.0, 0.1)[2].points.len(), 3);
    }

    #[test]
    fn join_goes_on_the_outside_of_the_turn() {
        // Turning right (in y-down space) at the origin: the gap is on the
        // upper-left, so the wedge must have a point with negative y.
        let right_turn =
            vec![Contour { points: vec![[0.0, 10.0], [0.0, 0.0], [10.0, 0.0]], closed: false }];
        let stamps = stroke_contours(&right_turn, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        let wedge = &stamps[2];
        assert!(
            wedge.points.iter().any(|p| p[1] < -0.5 && p[0] < 0.5),
            "wedge on the wrong side: {:?}",
            wedge.points
        );
    }

    #[test]
    fn closed_contour_joins_every_corner() {
        let square = vec![Contour {
            points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            closed: true,
        }];
        let stamps = stroke_contours(&square, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        // Four segments and four joins, with no caps on a closed contour.
        assert_eq!(stamps.len(), 8);
    }

    #[test]
    fn duplicate_points_do_not_produce_degenerate_stamps() {
        let doubled = vec![Contour {
            points: vec![[0.0, 0.0], [0.0, 0.0], [10.0, 0.0], [10.0, 0.0]],
            closed: false,
        }];
        let stamps = stroke_contours(&doubled, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        assert_eq!(stamps.len(), 1, "duplicates should collapse to one segment");
        for c in &stamps {
            for p in &c.points {
                assert!(p[0].is_finite() && p[1].is_finite(), "NaN from a zero-length segment");
            }
        }
    }

    #[test]
    fn a_lone_point_is_visible_only_with_a_non_butt_cap() {
        let dot_path = vec![Contour { points: vec![[5.0, 5.0]], closed: false }];
        assert!(stroke_contours(&dot_path, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1).is_empty());
        let round = Stroke::new(Abs::pt(2.0)).with_cap(LineCap::Round);
        assert_eq!(stroke_contours(&dot_path, &round, 1.0, 0.1).len(), 1);
        let square = Stroke::new(Abs::pt(2.0)).with_cap(LineCap::Square);
        assert_eq!(stroke_contours(&dot_path, &square, 1.0, 0.1).len(), 1);
    }

    #[test]
    fn zero_width_strokes_nothing() {
        assert!(stroke_contours(&horizontal(10.0), &Stroke::new(Abs::ZERO), 0.0, 0.1).is_empty());
    }

    #[test]
    fn a_full_reversal_does_not_divide_by_zero() {
        // Doubling back on itself makes n0 + n1 vanish, so the miter point is
        // at infinity; the join must degrade rather than emit NaNs.
        let spike =
            vec![Contour { points: vec![[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]], closed: false }];
        let stamps = stroke_contours(&spike, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        for c in &stamps {
            for p in &c.points {
                assert!(p[0].is_finite() && p[1].is_finite(), "NaN at a reversal: {p:?}");
            }
        }
    }

    #[test]
    fn collinear_points_need_no_join() {
        let straight =
            vec![Contour { points: vec![[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]], closed: false }];
        let stamps = stroke_contours(&straight, &Stroke::new(Abs::pt(2.0)), 1.0, 0.1);
        // Two quads, no wedge: the quads already meet flush.
        assert_eq!(stamps.len(), 2);
    }

    #[test]
    fn arc_segment_count_responds_to_radius_and_tolerance() {
        let half = std::f64::consts::PI;
        assert!(arc_segments(100.0, half, 0.01) > arc_segments(10.0, half, 0.01));
        assert!(arc_segments(50.0, half, 0.001) > arc_segments(50.0, half, 1.0));
        // Bounded, so a huge radius cannot allocate without limit.
        assert!(arc_segments(1e9, half, 1e-9) <= 256);
        assert_eq!(arc_segments(0.001, half, 1.0), 1);
    }

    #[test]
    fn what_a_stroke_cannot_reach_is_left_out_and_the_rest_is_as_it_was() {
        let stroke = Stroke::new(Abs::pt(2.0));
        let region = [0.0, 0.0, 10.0, 10.0];
        let open = |points: &[[f64; 2]]| Contour { points: points.to_vec(), closed: false };

        // In, out for two segments, and in again: two runs, each with the ends
        // of the segments that cross the edge.
        let there = open(&[[5.0, 5.0], [99.0, 5.0], [99.0, 9.0], [99.0, 7.0], [5.0, 7.0]]);
        let kept = reaching(vec![there], &stroke, 1.0, region);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].points, [[5.0, 5.0], [99.0, 5.0]]);
        assert_eq!(kept[1].points, [[99.0, 7.0], [5.0, 7.0]]);

        // A closed one that leaves the page keeps the corner it started at.
        let round = Contour {
            points: vec![[5.0, 5.0], [99.0, 5.0], [99.0, 90.0], [5.0, 90.0]],
            closed: true,
        };
        let kept = reaching(vec![round], &stroke, 1.0, region);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].points, [[5.0, 90.0], [5.0, 5.0], [99.0, 5.0]]);

        // One wholly in reach is not touched, closed or not.
        let near = Contour { points: vec![[1.0, 1.0], [9.0, 1.0], [9.0, 9.0]], closed: true };
        assert_eq!(reaching(vec![near.clone()], &stroke, 1.0, region), [near]);
    }
}
