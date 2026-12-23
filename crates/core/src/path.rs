//! Path geometry and flattening.
//!
//! A [`Path`] is the single geometric primitive. Rectangles, rounded
//! rectangles, lines and ellipses are all constructors for one, so the
//! rasterizer has exactly one shape to understand — AGENTS.md §10 lists them
//! separately as *authoring* primitives, not as separate rendering paths.
//!
//! Paths live in `stage-core` rather than in the renderer because they are
//! geometry: a scene node holds one, and the scene cannot depend on a renderer
//! (§64). Flattening produces device-space polylines but still touches no GPU.
//!
//! # Storage
//!
//! Points and verbs live in parallel vectors rather than an enum-per-segment.
//! A path with a thousand segments is one allocation of each, not a thousand
//! enum discriminants interleaved with coordinates, and iteration stays
//! cache-friendly.
//!
//! # Coordinates
//!
//! Paths are stored in **logical units** ([`Abs`]), because they belong to the
//! scene. Flattening is where they become device pixels, and it takes the
//! transform so that curve subdivision is measured against the pixels a curve
//! will actually occupy. That is what makes camera zoom stay smooth: zooming in
//! re-flattens finer rather than magnifying a polyline chosen at the old scale
//! (§18, §63).

use crate::{Abs, Angle, Corners, Point, Rect, Size, Transform};

/// How to decide which regions of a self-overlapping path are inside.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum FillRule {
    /// A point is inside when the winding number is non-zero.
    #[default]
    NonZero,
    /// A point is inside when the crossing count is odd.
    ///
    /// Required by the reference decks: the pie-chart SVGs specify
    /// `fill-rule="evenodd"` (ADR-0007).
    EvenOdd,
}

/// One step in a path.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Verb {
    /// Start a new subpath at the following point.
    MoveTo,
    /// Straight line to the following point.
    LineTo,
    /// Quadratic curve through one control point to the following point.
    QuadTo,
    /// Cubic curve through two control points to the following point.
    CubicTo,
    /// Close the current subpath back to its start.
    Close,
}

impl Verb {
    /// How many points this verb consumes.
    #[inline]
    pub const fn point_count(self) -> usize {
        match self {
            Self::MoveTo | Self::LineTo => 1,
            Self::QuadTo => 2,
            Self::CubicTo => 3,
            Self::Close => 0,
        }
    }
}

/// A sequence of subpaths.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Path {
    verbs: Vec<Verb>,
    points: Vec<Point>,
}

impl Path {
    /// An empty path.
    #[inline]
    pub const fn new() -> Self {
        Self { verbs: Vec::new(), points: Vec::new() }
    }

    /// Starts building a path.
    #[inline]
    pub fn builder() -> PathBuilder {
        PathBuilder::new()
    }

    /// The verbs.
    #[inline]
    pub fn verbs(&self) -> &[Verb] {
        &self.verbs
    }

    /// The points, in verb order.
    #[inline]
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// Whether the path contains no segments.
    #[inline]
    /// The same path with every point put through a transform.
    pub fn transformed(&self, by: Transform) -> Self {
        Self {
            verbs: self.verbs.clone(),
            points: self.points.iter().map(|point| by.apply(*point)).collect(),
        }
    }

    /// Whether there is nothing in it.
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// An axis-aligned rectangle.
    pub fn rect(rect: Rect) -> Self {
        let mut b = PathBuilder::new();
        b.move_to(rect.min);
        b.line_to(Point::new(rect.max.x, rect.min.y));
        b.line_to(rect.max);
        b.line_to(Point::new(rect.min.x, rect.max.y));
        b.close();
        b.finish()
    }

    /// A rectangle with independently rounded corners.
    ///
    /// Radii are clamped so that adjacent corners cannot overlap; a radius
    /// larger than half the side would otherwise produce a self-intersecting
    /// outline rather than the obvious pill shape.
    pub fn rounded_rect(rect: Rect, radii: Corners<Abs>) -> Self {
        if radii.is_square() {
            return Self::rect(rect);
        }

        let (w, h) = (rect.width(), rect.height());
        let limit = w.min(h) * 0.5;
        let r = radii.map(|v| v.clamp(Abs::ZERO, limit));

        // Distance from the corner to the curve's control point, for a cubic
        // approximation of a quarter circle. The constant is the standard
        // 4/3 * (sqrt(2) - 1).
        const KAPPA: f64 = 0.552_284_749_830_793_4;
        let k = |radius: Abs| radius * KAPPA;

        let (x0, y0, x1, y1) = (rect.min.x, rect.min.y, rect.max.x, rect.max.y);
        let mut b = PathBuilder::new();

        b.move_to(Point::new(x0 + r.top_left, y0));
        b.line_to(Point::new(x1 - r.top_right, y0));
        b.cubic_to(
            Point::new(x1 - r.top_right + k(r.top_right), y0),
            Point::new(x1, y0 + r.top_right - k(r.top_right)),
            Point::new(x1, y0 + r.top_right),
        );
        b.line_to(Point::new(x1, y1 - r.bottom_right));
        b.cubic_to(
            Point::new(x1, y1 - r.bottom_right + k(r.bottom_right)),
            Point::new(x1 - r.bottom_right + k(r.bottom_right), y1),
            Point::new(x1 - r.bottom_right, y1),
        );
        b.line_to(Point::new(x0 + r.bottom_left, y1));
        b.cubic_to(
            Point::new(x0 + r.bottom_left - k(r.bottom_left), y1),
            Point::new(x0, y1 - r.bottom_left + k(r.bottom_left)),
            Point::new(x0, y1 - r.bottom_left),
        );
        b.line_to(Point::new(x0, y0 + r.top_left));
        b.cubic_to(
            Point::new(x0, y0 + r.top_left - k(r.top_left)),
            Point::new(x0 + r.top_left - k(r.top_left), y0),
            Point::new(x0 + r.top_left, y0),
        );
        b.close();
        b.finish()
    }

    /// An ellipse inscribed in a rectangle.
    pub fn ellipse(center: Point, radii: Size) -> Self {
        const KAPPA: f64 = 0.552_284_749_830_793_4;
        let (rx, ry) = (radii.width, radii.height);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let (cx, cy) = (center.x, center.y);

        let mut b = PathBuilder::new();
        b.move_to(Point::new(cx + rx, cy));
        b.cubic_to(
            Point::new(cx + rx, cy + ky),
            Point::new(cx + kx, cy + ry),
            Point::new(cx, cy + ry),
        );
        b.cubic_to(
            Point::new(cx - kx, cy + ry),
            Point::new(cx - rx, cy + ky),
            Point::new(cx - rx, cy),
        );
        b.cubic_to(
            Point::new(cx - rx, cy - ky),
            Point::new(cx - kx, cy - ry),
            Point::new(cx, cy - ry),
        );
        b.cubic_to(
            Point::new(cx + kx, cy - ry),
            Point::new(cx + rx, cy - ky),
            Point::new(cx + rx, cy),
        );
        b.close();
        b.finish()
    }

    /// A single straight segment, for use with a stroke.
    pub fn line(from: Point, to: Point) -> Self {
        let mut b = PathBuilder::new();
        b.move_to(from);
        b.line_to(to);
        b.finish()
    }

    /// The bounds of the control points.
    ///
    /// Cheap, and always contains the true outline because a Bezier lies within
    /// the convex hull of its control points. Looser than the tight bounds for
    /// curved paths, which is the right trade for culling.
    pub fn control_bounds(&self) -> Rect {
        self.points.iter().fold(Rect::nothing(), |acc, &p| acc.union(Rect::from_corners(p, p)))
    }

    /// The bounds of the flattened outline under a transform.
    ///
    /// Tighter than [`Path::control_bounds`] because it measures the curve
    /// rather than its hull, at the cost of doing the flattening work.
    pub fn tight_bounds(&self, transform: Transform, tolerance: f64) -> Rect {
        let mut bounds = Rect::nothing();
        for contour in self.flatten(transform, tolerance) {
            for [x, y] in contour.points {
                let p = Point::new(Abs::pt(x), Abs::pt(y));
                bounds = bounds.union(Rect::from_corners(p, p));
            }
        }
        bounds
    }

    /// The most segments any one curve of this path may have, so that the
    /// whole keeps to [`MAX_PATH_SEGMENTS`].
    ///
    /// Counted only for a path with enough curves to pass it, and lowered only
    /// for one that does: every other path flattens as finely as it asked to.
    fn most_segments(&self, transform: Transform, tolerance: f64) -> usize {
        let curves =
            self.verbs.iter().filter(|v| matches!(v, Verb::QuadTo | Verb::CubicTo)).count();
        if curves.saturating_mul(MAX_SEGMENTS) <= MAX_PATH_SEGMENTS {
            return MAX_SEGMENTS;
        }
        let at = |index: usize| {
            let p = transform.apply(self.points[index]);
            [p.x.to_pt(), p.y.to_pt()]
        };
        let mut total = 0usize;
        let mut index = 0usize;
        for &verb in &self.verbs {
            // A curve follows the point it starts at, except straight after a
            // `Close`, where the start of the contour stands in: near enough
            // for a count.
            let from = at(index.saturating_sub(1));
            total += match verb {
                Verb::QuadTo => quad_segments(from, at(index), at(index + 1), tolerance),
                Verb::CubicTo => {
                    cubic_segments(from, at(index), at(index + 1), at(index + 2), tolerance)
                }
                _ => 0,
            };
            index += verb.point_count();
        }
        if total <= MAX_PATH_SEGMENTS { MAX_SEGMENTS } else { (MAX_PATH_SEGMENTS / curves).max(1) }
    }

    /// Converts to polylines in device space.
    ///
    /// `transform` maps logical coordinates to device pixels, and `tolerance`
    /// is the maximum permitted deviation **in device pixels** — so a curve
    /// subdivides more finely when the camera zooms in, rather than revealing
    /// the polygon chosen at the previous scale.
    pub fn flatten(&self, transform: Transform, tolerance: f64) -> Vec<Contour> {
        let tolerance = tolerance.max(1e-4);
        let most = self.most_segments(transform, tolerance);
        let mut out: Vec<Contour> = Vec::new();
        let mut current: Option<Contour> = None;
        let mut index = 0;
        let mut cursor = [0.0, 0.0];
        let mut start = [0.0, 0.0];

        let map = |p: Point| {
            let t = transform.apply(p);
            [t.x.to_pt(), t.y.to_pt()]
        };

        for &verb in &self.verbs {
            match verb {
                Verb::MoveTo => {
                    if let Some(contour) = current.take()
                        && contour.points.len() > 1
                    {
                        out.push(contour);
                    }
                    cursor = map(self.points[index]);
                    start = cursor;
                    current = Some(Contour { points: vec![cursor], closed: false });
                }
                Verb::LineTo => {
                    cursor = map(self.points[index]);
                    if let Some(c) = current.as_mut() {
                        c.points.push(cursor);
                    }
                }
                Verb::QuadTo => {
                    let ctrl = map(self.points[index]);
                    let end = map(self.points[index + 1]);
                    if let Some(c) = current.as_mut() {
                        let n = quad_segments(cursor, ctrl, end, tolerance).min(most);
                        flatten_quad(cursor, ctrl, end, n, &mut c.points);
                    }
                    cursor = end;
                }
                Verb::CubicTo => {
                    let c1 = map(self.points[index]);
                    let c2 = map(self.points[index + 1]);
                    let end = map(self.points[index + 2]);
                    if let Some(c) = current.as_mut() {
                        let n = cubic_segments(cursor, c1, c2, end, tolerance).min(most);
                        flatten_cubic(cursor, c1, c2, end, n, &mut c.points);
                    }
                    cursor = end;
                }
                Verb::Close => {
                    if let Some(mut c) = current.take() {
                        c.closed = true;
                        if c.points.len() > 1 {
                            out.push(c);
                        }
                    }
                    cursor = start;
                    current = Some(Contour { points: vec![cursor], closed: false });
                }
            }
            index += verb.point_count();
        }

        if let Some(contour) = current
            && contour.points.len() > 1
        {
            out.push(contour);
        }
        out
    }

    /// The same outline cut into dashes, for stroking.
    ///
    /// `pattern` is lengths along the path, drawn and skipped in turn, starting
    /// drawn; `phase` is how far into the pattern the path begins. An odd
    /// number of lengths is used twice over, which is SVG's rule and makes
    /// `[3]` mean "three on, three off".
    ///
    /// # Why this is a path operation rather than a property of a stroke
    ///
    /// A dashed line is a different *outline* — many short open subpaths where
    /// there was one long one — and everything downstream of an outline already
    /// knows what to do with it: both rasterizers stroke it, the exporter writes
    /// it as vectors, bounds are measured from it. A dash array on `Stroke`
    /// would have to be taught to each of those separately, and to agree.
    ///
    /// A dash carries round a corner rather than restarting at it, so a curve
    /// drawn through many points is dashed by its length and not by its
    /// vertices: a series sampled twice as finely looks the same.
    ///
    /// Curves are flattened first, to within a fiftieth of a point. That is far
    /// below anything a slide shows at rest and is the one place this is not
    /// exact; a polyline, which is what a plot draws, is cut exactly.
    ///
    /// A pattern that cannot be walked — empty, negative, not finite, or with
    /// nothing drawn or nothing skipped — returns the path as it is. Solid is
    /// what such a pattern most plausibly meant, and the alternative is a line
    /// that vanishes.
    #[must_use]
    pub fn dashed(&self, pattern: &[Abs], phase: Abs) -> Self {
        let mut lengths: Vec<f64> = pattern.iter().map(|length| length.to_pt()).collect();
        if lengths.is_empty() || lengths.iter().any(|length| !length.is_finite() || *length < 0.0) {
            return self.clone();
        }
        if lengths.len() % 2 == 1 {
            lengths.extend_from_within(..);
        }
        let drawn: f64 = lengths.iter().step_by(2).sum();
        let skipped: f64 = lengths.iter().skip(1).step_by(2).sum();
        // The period bounds how many dashes a path of a given length becomes,
        // so one too short to see is refused rather than obeyed: a millionth of
        // a point would turn an inch of line into seventy million subpaths.
        if drawn <= 0.0 || skipped <= 0.0 || drawn + skipped < MIN_DASH_PERIOD {
            return self.clone();
        }
        let period = drawn + skipped;
        let phase = if phase.to_pt().is_finite() { phase.to_pt().rem_euclid(period) } else { 0.0 };

        let at = |p: [f64; 2]| Point::new(Abs::pt(p[0]), Abs::pt(p[1]));
        let mut out = PathBuilder::new();
        for mut contour in self.flatten(Transform::IDENTITY, DASH_TOLERANCE) {
            if contour.closed
                && let Some(first) = contour.points.first().copied()
            {
                contour.points.push(first);
            }

            // Where in the pattern this subpath begins. Each subpath starts the
            // pattern again, which is what SVG does and what a reader expects of
            // two separate lines.
            let mut index = 0;
            let mut left = lengths[0];
            let mut skip = phase;
            while skip > 0.0 {
                if skip >= left {
                    skip -= left;
                    index = (index + 1) % lengths.len();
                    left = lengths[index];
                } else {
                    left -= skip;
                    skip = 0.0;
                }
            }

            let mut pen_down = false;
            for pair in contour.points.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                let length = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
                if !length.is_finite() || length <= 0.0 {
                    continue;
                }
                let along = |d: f64| {
                    let t = d / length;
                    [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]
                };
                let mut done = 0.0;
                while done < length {
                    let on = index % 2 == 0;
                    let step = left.min(length - done);
                    if on {
                        if !pen_down {
                            out.move_to(at(along(done)));
                            pen_down = true;
                        }
                        out.line_to(at(along(done + step)));
                    }
                    done += step;
                    left -= step;
                    if left <= 0.0 {
                        index = (index + 1) % lengths.len();
                        left = lengths[index];
                        pen_down = false;
                    }
                }
            }
        }
        out.finish()
    }
}

/// How closely a curve is followed before it is cut into dashes, in points.
const DASH_TOLERANCE: f64 = 0.02;

/// The shortest dash-and-gap a path will be cut by, in points.
///
/// A quarter of a point is already below what a projector resolves. See
/// [`Path::dashed`].
const MIN_DASH_PERIOD: f64 = 0.25;

/// A flattened subpath in device pixels.
#[derive(Clone, PartialEq, Debug)]
pub struct Contour {
    /// The polyline vertices.
    pub points: Vec<[f64; 2]>,
    /// Whether the subpath was explicitly closed.
    ///
    /// Filling always treats a contour as closed; stroking does not, which is
    /// the only reason this is recorded.
    pub closed: bool,
}

/// Number of line segments needed to approximate a quadratic within tolerance.
///
/// Wang's formula: the deviation of a Bezier from its chord is bounded by the
/// magnitude of its second difference, so the segment count follows in closed
/// form without recursive subdivision and without an error estimate per step.
fn quad_segments(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], tolerance: f64) -> usize {
    let dx = p0[0] - 2.0 * p1[0] + p2[0];
    let dy = p0[1] - 2.0 * p1[1] + p2[1];
    let d = (dx * dx + dy * dy).sqrt();
    segment_count(d / (4.0 * tolerance))
}

/// Number of line segments needed to approximate a cubic within tolerance.
fn cubic_segments(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2], tolerance: f64) -> usize {
    let d1x = p0[0] - 2.0 * p1[0] + p2[0];
    let d1y = p0[1] - 2.0 * p1[1] + p2[1];
    let d2x = p1[0] - 2.0 * p2[0] + p3[0];
    let d2y = p1[1] - 2.0 * p2[1] + p3[1];
    let d = (d1x * d1x + d1y * d1y).max(d2x * d2x + d2y * d2y).sqrt();
    segment_count(0.75 * d / tolerance)
}

/// Turns a squared segment-count estimate into a usable count.
///
/// Clamped at both ends: at least one segment so a degenerate curve still
/// produces a line, and at most 4096 so a pathological control polygon — or a
/// transform with an enormous scale — cannot allocate without bound (§34).
///
/// NaN and infinity are deliberately given *opposite* answers. A NaN means the
/// estimate is meaningless — usually a degenerate transform — so there is
/// nothing to subdivide and one segment is the honest answer. An infinity means
/// the estimate overflowed, i.e. the curve is astronomically large in device
/// space, so the cap is the honest answer. Collapsing both to one value would
/// hide whichever case was actually the bug.
fn segment_count(squared: f64) -> usize {
    if squared.is_nan() || squared <= 1.0 {
        return 1;
    }
    if squared.is_infinite() {
        return MAX_SEGMENTS;
    }
    (squared.sqrt().ceil() as usize).clamp(1, MAX_SEGMENTS)
}

/// Upper bound on subdivision per curve.
const MAX_SEGMENTS: usize = 4096;

/// Upper bound on the segments all the curves of one path come to together.
///
/// The cap on each does not bound a path: ten thousand curves of 4096 segments
/// are a figure of two hundred kilobytes and eight gigabytes of points.
const MAX_PATH_SEGMENTS: usize = 1 << 20;

/// Appends a flattened quadratic, excluding the start point.
fn flatten_quad(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], n: usize, out: &mut Vec<[f64; 2]>) {
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let mt = 1.0 - t;
        let a = mt * mt;
        let b = 2.0 * mt * t;
        let c = t * t;
        out.push([a * p0[0] + b * p1[0] + c * p2[0], a * p0[1] + b * p1[1] + c * p2[1]]);
    }
}

/// Appends a flattened cubic, excluding the start point.
fn flatten_cubic(
    p0: [f64; 2],
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
    n: usize,
    out: &mut Vec<[f64; 2]>,
) {
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let mt = 1.0 - t;
        let a = mt * mt * mt;
        let b = 3.0 * mt * mt * t;
        let c = 3.0 * mt * t * t;
        let d = t * t * t;
        out.push([
            a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
            a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
        ]);
    }
}

/// Incrementally builds a [`Path`].
#[derive(Clone, Default, Debug)]
pub struct PathBuilder {
    path: Path,
    /// Whether a subpath is open, so a stray `line_to` can be given an origin
    /// rather than being dropped or panicking (§34).
    started: bool,
    cursor: Point,
}

impl PathBuilder {
    /// Creates an empty builder.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Begins a new subpath.
    pub fn move_to(&mut self, to: Point) -> &mut Self {
        self.path.verbs.push(Verb::MoveTo);
        self.path.points.push(to);
        self.cursor = to;
        self.started = true;
        self
    }

    /// Adds a line segment.
    ///
    /// If no subpath is open this implicitly starts one at the origin, which
    /// matches SVG's behaviour for a path that begins with `L`.
    pub fn line_to(&mut self, to: Point) -> &mut Self {
        self.ensure_started();
        self.path.verbs.push(Verb::LineTo);
        self.path.points.push(to);
        self.cursor = to;
        self
    }

    /// Adds a quadratic curve.
    pub fn quad_to(&mut self, ctrl: Point, to: Point) -> &mut Self {
        self.ensure_started();
        self.path.verbs.push(Verb::QuadTo);
        self.path.points.push(ctrl);
        self.path.points.push(to);
        self.cursor = to;
        self
    }

    /// Adds a cubic curve.
    pub fn cubic_to(&mut self, c1: Point, c2: Point, to: Point) -> &mut Self {
        self.ensure_started();
        self.path.verbs.push(Verb::CubicTo);
        self.path.points.push(c1);
        self.path.points.push(c2);
        self.path.points.push(to);
        self.cursor = to;
        self
    }

    /// Closes the current subpath.
    pub fn close(&mut self) -> &mut Self {
        if self.started {
            self.path.verbs.push(Verb::Close);
        }
        self
    }

    /// Appends another path's subpaths to this one.
    ///
    /// The two keep their own subpaths rather than being joined end to end, so
    /// a fill rule sees them as separate contours. That is what makes this the
    /// right operation for building a clip region out of several shapes, which
    /// is how SVG's `<clipPath>` is defined.
    pub fn extend(&mut self, other: &Path) -> &mut Self {
        let mut points = other.points().iter().copied();
        for verb in other.verbs() {
            match verb {
                Verb::MoveTo => {
                    if let Some(p) = points.next() {
                        self.move_to(p);
                    }
                }
                Verb::LineTo => {
                    if let Some(p) = points.next() {
                        self.line_to(p);
                    }
                }
                Verb::QuadTo => {
                    if let (Some(c), Some(p)) = (points.next(), points.next()) {
                        self.quad_to(c, p);
                    }
                }
                Verb::CubicTo => {
                    if let (Some(a), Some(b), Some(p)) =
                        (points.next(), points.next(), points.next())
                    {
                        self.cubic_to(a, b, p);
                    }
                }
                Verb::Close => {
                    self.close();
                }
            }
        }
        self
    }

    /// The current pen position.
    #[inline]
    pub fn cursor(&self) -> Point {
        self.cursor
    }

    /// Finishes the path.
    #[inline]
    pub fn finish(&mut self) -> Path {
        std::mem::take(&mut self.path)
    }

    fn ensure_started(&mut self) {
        if !self.started {
            self.move_to(Point::ZERO);
        }
    }
}

/// Rotates a path about a point, as a convenience for callers that would
/// otherwise build a transform by hand.
pub fn rotate_about(angle: Angle, center: Point) -> Transform {
    Transform::rotate_about(angle, center)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 0.1;

    fn unit_rect() -> Rect {
        Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)))
    }

    #[test]
    fn rect_has_four_corners_and_closes() {
        let p = Path::rect(unit_rect());
        assert_eq!(
            p.verbs(),
            &[Verb::MoveTo, Verb::LineTo, Verb::LineTo, Verb::LineTo, Verb::Close]
        );
        assert_eq!(p.points().len(), 4);
    }

    #[test]
    fn rect_flattens_to_a_closed_contour() {
        let contours = Path::rect(unit_rect()).flatten(Transform::IDENTITY, TOL);
        assert_eq!(contours.len(), 1);
        assert!(contours[0].closed);
        assert_eq!(contours[0].points.len(), 4);
    }

    #[test]
    fn zero_radius_rounded_rect_is_just_a_rect() {
        // Avoids emitting four degenerate curves for the common square case.
        let rounded = Path::rounded_rect(unit_rect(), Corners::ZERO);
        assert_eq!(rounded, Path::rect(unit_rect()));
    }

    #[test]
    fn rounded_rect_radii_are_clamped_to_half_the_short_side() {
        // pres1 uses `radius: 0.2in` on a large box, but an over-large radius
        // must degrade to a pill rather than self-intersecting.
        let rect = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(4.0)));
        let path = Path::rounded_rect(rect, Corners::splat(Abs::pt(100.0)));
        let bounds = path.tight_bounds(Transform::IDENTITY, TOL);
        // The outline must stay within the rectangle it was asked for.
        assert!(bounds.min.x >= Abs::pt(-0.01), "escaped left: {bounds:?}");
        assert!(bounds.max.x <= Abs::pt(10.01), "escaped right: {bounds:?}");
        assert!(bounds.max.y <= Abs::pt(4.01), "escaped bottom: {bounds:?}");
    }

    #[test]
    fn ellipse_bounds_match_its_radii() {
        let center = Point::new(Abs::pt(50.0), Abs::pt(30.0));
        let path = Path::ellipse(center, Size::new(Abs::pt(20.0), Abs::pt(10.0)));
        let b = path.tight_bounds(Transform::IDENTITY, 0.01);
        assert!(b.min.x.approx_eq(Abs::pt(30.0), Abs::pt(0.05)), "{b:?}");
        assert!(b.max.x.approx_eq(Abs::pt(70.0), Abs::pt(0.05)), "{b:?}");
        assert!(b.min.y.approx_eq(Abs::pt(20.0), Abs::pt(0.05)), "{b:?}");
        assert!(b.max.y.approx_eq(Abs::pt(40.0), Abs::pt(0.05)), "{b:?}");
    }

    #[test]
    fn zoom_subdivides_more_finely() {
        // The core reason flattening takes a transform: a curve magnified by
        // the camera must be re-flattened, not stretched. Without this, zoom
        // reveals the polygon chosen at the previous scale (§18, §63).
        let path = Path::ellipse(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        let near = path.flatten(Transform::IDENTITY, TOL)[0].points.len();
        let far = path.flatten(Transform::uniform_scale(50.0), TOL)[0].points.len();
        assert!(far > near * 4, "zoomed flattening produced {far} vs {near} points");
    }

    #[test]
    fn many_enormous_curves_share_one_budget() {
        let far = |x: f64, y: f64| Point::new(Abs::pt(x), Abs::pt(y));
        let mut b = Path::builder();
        b.move_to(far(0.0, 0.0));
        for _ in 0..10_000 {
            b.cubic_to(far(1e7, 0.0), far(0.0, 1e7), far(9.0, 9.0));
        }
        let points = b.finish().flatten(Transform::IDENTITY, TOL)[0].points.len();
        assert!(points <= MAX_PATH_SEGMENTS + 1, "{points}");
        assert!(points > 10_000 * 50, "and still curves: {points}");

        // As many small ones come to little, and are left alone.
        let mut b = Path::builder();
        b.move_to(far(0.0, 0.0));
        for _ in 0..10_000 {
            b.cubic_to(far(40.0, 0.0), far(0.0, 40.0), far(9.0, 9.0));
        }
        let path = b.finish();
        assert_eq!(path.most_segments(Transform::IDENTITY, TOL), MAX_SEGMENTS);
    }

    #[test]
    fn flattening_tolerance_controls_point_count() {
        let path = Path::ellipse(Point::ZERO, Size::new(Abs::pt(100.0), Abs::pt(100.0)));
        let coarse = path.flatten(Transform::IDENTITY, 5.0)[0].points.len();
        let fine = path.flatten(Transform::IDENTITY, 0.01)[0].points.len();
        assert!(fine > coarse);
    }

    #[test]
    fn segment_count_is_bounded_for_pathological_input() {
        // A NaN or an absurd scale must not try to allocate unboundedly.
        assert_eq!(segment_count(f64::NAN), 1);
        assert_eq!(segment_count(f64::INFINITY), 4096);
        assert_eq!(segment_count(-5.0), 1);
        assert_eq!(segment_count(0.5), 1);
    }

    #[test]
    fn straight_curves_flatten_to_one_segment() {
        // A cubic whose control points are collinear and evenly spaced is a
        // line; subdividing it would be wasted work.
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        b.cubic_to(
            Point::new(Abs::pt(10.0), Abs::ZERO),
            Point::new(Abs::pt(20.0), Abs::ZERO),
            Point::new(Abs::pt(30.0), Abs::ZERO),
        );
        let contours = b.finish().flatten(Transform::IDENTITY, TOL);
        assert_eq!(contours[0].points.len(), 2);
    }

    #[test]
    fn multiple_subpaths_produce_multiple_contours() {
        // The pie-chart SVGs are several closed subpaths in one path element.
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        b.line_to(Point::new(Abs::pt(10.0), Abs::ZERO));
        b.close();
        b.move_to(Point::new(Abs::pt(20.0), Abs::pt(20.0)));
        b.line_to(Point::new(Abs::pt(30.0), Abs::pt(20.0)));
        b.close();
        let contours = b.finish().flatten(Transform::IDENTITY, TOL);
        assert_eq!(contours.len(), 2);
        assert!(contours.iter().all(|c| c.closed));
    }

    #[test]
    fn line_to_without_move_to_starts_at_the_origin() {
        // SVG permits a path beginning with L; dropping it or panicking would
        // both be wrong (§34).
        let mut b = PathBuilder::new();
        b.line_to(Point::new(Abs::pt(5.0), Abs::pt(5.0)));
        let path = b.finish();
        assert_eq!(path.verbs()[0], Verb::MoveTo);
        assert_eq!(path.points()[0], Point::ZERO);
    }

    #[test]
    fn empty_path_flattens_to_nothing() {
        assert!(Path::new().is_empty());
        assert!(Path::new().flatten(Transform::IDENTITY, TOL).is_empty());
        assert!(Path::new().control_bounds().is_empty());
    }

    #[test]
    fn degenerate_subpaths_are_dropped() {
        // A lone move_to encloses no area and must not reach the rasterizer.
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        assert!(b.finish().flatten(Transform::IDENTITY, TOL).is_empty());
    }

    #[test]
    fn control_bounds_contain_tight_bounds() {
        // Guaranteed by the convex hull property; if this ever fails, culling
        // would discard visible geometry.
        let path = Path::ellipse(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        let control = path.control_bounds();
        let tight = path.tight_bounds(Transform::IDENTITY, 0.01);
        assert!(control.min.x <= tight.min.x && control.min.y <= tight.min.y);
        assert!(control.max.x >= tight.max.x && control.max.y >= tight.max.y);
    }

    #[test]
    fn transform_is_applied_during_flattening() {
        let path = Path::rect(unit_rect());
        let moved = Transform::translate(Abs::pt(100.0), Abs::pt(50.0));
        let contours = path.flatten(moved, TOL);
        assert_eq!(contours[0].points[0], [100.0, 50.0]);
    }

    #[test]
    fn verb_point_counts_match_storage() {
        // If these disagree, flattening reads the wrong points and silently
        // draws garbage rather than failing.
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        b.line_to(Point::new(Abs::pt(1.0), Abs::ZERO));
        b.quad_to(Point::new(Abs::pt(2.0), Abs::ZERO), Point::new(Abs::pt(3.0), Abs::ZERO));
        b.cubic_to(
            Point::new(Abs::pt(4.0), Abs::ZERO),
            Point::new(Abs::pt(5.0), Abs::ZERO),
            Point::new(Abs::pt(6.0), Abs::ZERO),
        );
        b.close();
        let path = b.finish();
        let expected: usize = path.verbs().iter().map(|v| v.point_count()).sum();
        assert_eq!(expected, path.points().len());
    }

    /// The `(from, to)` of every dash a path was cut into, along x.
    fn dashes(path: &Path) -> Vec<(f64, f64)> {
        path.flatten(Transform::IDENTITY, TOL)
            .iter()
            .map(|c| (c.points[0][0], c.points[c.points.len() - 1][0]))
            .collect()
    }

    fn along_x(length: f64) -> Path {
        Path::line(Point::ZERO, Point::new(Abs::pt(length), Abs::ZERO))
    }

    #[test]
    fn a_line_is_cut_into_the_lengths_it_was_given() {
        let cut = along_x(10.0).dashed(&[Abs::pt(3.0), Abs::pt(2.0)], Abs::ZERO);
        assert_eq!(dashes(&cut), [(0.0, 3.0), (5.0, 8.0)]);
    }

    #[test]
    fn an_odd_pattern_is_used_twice_over() {
        // SVG's rule, and the one that makes `[3]` mean three on, three off.
        let cut = along_x(12.0).dashed(&[Abs::pt(3.0)], Abs::ZERO);
        assert_eq!(dashes(&cut), [(0.0, 3.0), (6.0, 9.0)]);
    }

    #[test]
    fn a_phase_starts_part_way_into_the_pattern() {
        let cut = along_x(10.0).dashed(&[Abs::pt(3.0), Abs::pt(2.0)], Abs::pt(4.0));
        // Four in is one into the gap, so one more of nothing and then a dash.
        assert_eq!(dashes(&cut), [(1.0, 4.0), (6.0, 9.0)]);
    }

    #[test]
    fn a_dash_carries_round_a_corner_rather_than_restarting_at_it() {
        // Dashed by length, not by vertices: the same curve sampled twice as
        // finely must look the same.
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        b.line_to(Point::new(Abs::pt(2.0), Abs::ZERO));
        b.line_to(Point::new(Abs::pt(2.0), Abs::pt(2.0)));
        let cut = b.finish().dashed(&[Abs::pt(3.0), Abs::pt(10.0)], Abs::ZERO);
        let contours = cut.flatten(Transform::IDENTITY, TOL);
        assert_eq!(contours.len(), 1, "one dash, bent, not two");
        assert_eq!(contours[0].points, [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0]]);
    }

    #[test]
    fn splitting_a_segment_does_not_move_its_dashes() {
        let mut b = PathBuilder::new();
        b.move_to(Point::ZERO);
        for x in 1..=10 {
            b.line_to(Point::new(Abs::pt(f64::from(x)), Abs::ZERO));
        }
        let pattern = [Abs::pt(3.0), Abs::pt(2.0)];
        let fine = b.finish().dashed(&pattern, Abs::ZERO);
        let coarse = along_x(10.0).dashed(&pattern, Abs::ZERO);
        assert_eq!(dashes(&fine), dashes(&coarse));
    }

    #[test]
    fn a_closed_outline_is_dashed_all_the_way_round() {
        // The closing edge is part of the outline and is the one a flattened
        // contour leaves implicit.
        let cut = Path::rect(unit_rect()).dashed(&[Abs::pt(5.0), Abs::pt(5.0)], Abs::ZERO);
        assert_eq!(cut.flatten(Transform::IDENTITY, TOL).len(), 4, "a dash on each side");
    }

    #[test]
    fn a_pattern_that_cannot_be_walked_leaves_the_line_solid() {
        // Solid is what such a pattern most plausibly meant; the alternative is
        // a line that vanishes, or a loop that never ends.
        let line = along_x(10.0);
        for pattern in [
            vec![],
            vec![Abs::pt(-1.0), Abs::pt(2.0)],
            vec![Abs::pt(f64::NAN), Abs::pt(2.0)],
            vec![Abs::ZERO, Abs::ZERO],
            vec![Abs::pt(3.0), Abs::ZERO],
            vec![Abs::ZERO, Abs::pt(3.0)],
            vec![Abs::pt(1e-9), Abs::pt(1e-9)],
        ] {
            assert_eq!(line.dashed(&pattern, Abs::ZERO), line, "{pattern:?}");
        }
    }
}
