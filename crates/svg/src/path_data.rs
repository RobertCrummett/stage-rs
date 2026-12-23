//! The `d` attribute: SVG path data.
//!
//! A terse grammar with several traps, all of which appear in real exports:
//!
//! - Numbers run together without separators. `M0 0L1-1` is four numbers, and
//!   `-` starts a new one wherever it appears. So does `.` when the current
//!   number already has a point: `1.5.5` is `1.5` then `.5`.
//! - A command letter may be omitted for repeats. `L1 1 2 2` is two lines.
//!   After an `M` the repeats are **lines**, not moves, which is the single
//!   most common way a path parser draws the wrong picture.
//! - `Z` returns the pen to the last *moved-to* point, not to the origin, and a
//!   command after `Z` starts from there.
//! - `S` and `T` reflect the previous control point, and only when the previous
//!   command was of the matching kind; otherwise the reflection is the current
//!   point.
//!
//! Arcs are converted to cubics here. Keeping an arc segment would push the
//! endpoint parameterisation into the rasteriser, the bounds calculation, the
//! PDF exporter and the stroker, all of which already handle cubics.

use stage_core::Abs;
use stage_core::{Path, PathBuilder, Point};

/// Why path data could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error {
    /// What went wrong.
    pub message: String,
    /// Where, as a byte offset into the `d` attribute.
    pub offset: usize,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

/// Parses path data into a path.
///
/// Returns what was read so far alongside the error, because a truncated `d`
/// still describes most of a shape and drawing most of it beats drawing none
/// (§34).
pub fn parse(data: &str) -> (Path, Option<Error>) {
    let mut parser = Reader { bytes: data.as_bytes(), at: 0 };
    let mut builder = PathBuilder::new();
    let mut state = State::default();
    let mut error = None;

    loop {
        parser.skip_separators();
        let Some(byte) = parser.peek() else { break };

        let command = if byte.is_ascii_alphabetic() {
            parser.at += 1;
            state.last_command = Some(byte);
            byte
        } else {
            // An implicit repeat of the previous command. After `M` or `m` the
            // repeat is a line, which is the rule that catches everyone.
            match state.last_command {
                Some(b'M') => b'L',
                Some(b'm') => b'l',
                // `Z` takes no arguments, so there is nothing for an implicit
                // repeat to consume: running the arm again would advance the
                // reader by nothing and loop for ever. The specification does
                // not define implicit repetition after a closepath either, so
                // this is malformed rather than merely unhandled — say so and
                // keep the shape read so far (§34).
                Some(b'Z' | b'z') => {
                    error = Some(Error {
                        message: "path data: number after Z".into(),
                        offset: parser.at,
                    });
                    break;
                }
                Some(previous) => previous,
                None => {
                    error = Some(Error {
                        message: "path data must begin with a command".into(),
                        offset: parser.at,
                    });
                    break;
                }
            }
        };

        if let Err(e) = state.run(command, &mut parser, &mut builder) {
            error = Some(e);
            break;
        }
    }

    (builder.finish(), error)
}

/// Reads a list of numbers written the way path data writes them.
///
/// `transform`, `points` and `viewBox` take lists of numbers under the same
/// grammar a `d` attribute does: a comma is whitespace, a `-` starts a new
/// number wherever it falls, and so does a second `.`. Splitting on separators
/// instead -- which is what all three used to do -- reads `translate(10-5)` as
/// one unparseable token, and minifiers write exactly that to save the byte.
///
/// `None` if anything in the list is not a number, or is one that is not
/// finite. Dropping the bad token and keeping the rest was the other thing the
/// old readers did, and it is worse than failing: `scale(2 x)` became a
/// uniform scale by two, a different transform from any the file could have
/// meant, with nothing said.
pub(crate) fn numbers(text: &str) -> Option<Vec<f64>> {
    let mut reader = Reader { bytes: text.as_bytes(), at: 0 };
    let mut out = Vec::new();
    loop {
        reader.skip_separators();
        if reader.peek().is_none() {
            return Some(out);
        }
        let value = reader.number().ok()?;
        if !value.is_finite() {
            return None;
        }
        out.push(value);
    }
}

/// Where the pen is and what it was doing.
#[derive(Default)]
struct State {
    /// The current point.
    at: (f64, f64),
    /// Where the last `M` put the pen, which is where `Z` returns to.
    subpath_start: (f64, f64),
    /// The previous cubic's second control point, for `S`.
    last_cubic_control: Option<(f64, f64)>,
    /// The previous quadratic's control point, for `T`.
    last_quad_control: Option<(f64, f64)>,
    /// The command letter last seen, for implicit repeats.
    last_command: Option<u8>,
    /// Whether a subpath is open, so `move_to` is only emitted once per one.
    started: bool,
}

impl State {
    fn run(
        &mut self,
        command: u8,
        reader: &mut Reader<'_>,
        builder: &mut PathBuilder,
    ) -> Result<(), Error> {
        let relative = command.is_ascii_lowercase();
        let (dx, dy) = if relative { self.at } else { (0.0, 0.0) };

        match command.to_ascii_uppercase() {
            b'M' => {
                let (x, y) = (reader.number()? + dx, reader.number()? + dy);
                builder.move_to(point(x, y));
                self.at = (x, y);
                self.subpath_start = (x, y);
                self.started = true;
                self.clear_controls();
            }
            b'L' => {
                let (x, y) = (reader.number()? + dx, reader.number()? + dy);
                self.line(builder, x, y);
                self.clear_controls();
            }
            b'H' => {
                let x = reader.number()? + dx;
                let y = self.at.1;
                self.line(builder, x, y);
                self.clear_controls();
            }
            b'V' => {
                let x = self.at.0;
                let y = reader.number()? + dy;
                self.line(builder, x, y);
                self.clear_controls();
            }
            b'C' => {
                let c1 = (reader.number()? + dx, reader.number()? + dy);
                let c2 = (reader.number()? + dx, reader.number()? + dy);
                let to = (reader.number()? + dx, reader.number()? + dy);
                self.cubic(builder, c1, c2, to);
            }
            b'S' => {
                // The first control point mirrors the previous cubic's second
                // about the current point — but only if the previous command
                // *was* a cubic. Otherwise it is the current point.
                let c1 = self.reflect(self.last_cubic_control);
                let c2 = (reader.number()? + dx, reader.number()? + dy);
                let to = (reader.number()? + dx, reader.number()? + dy);
                self.cubic(builder, c1, c2, to);
            }
            b'Q' => {
                let c = (reader.number()? + dx, reader.number()? + dy);
                let to = (reader.number()? + dx, reader.number()? + dy);
                self.quad(builder, c, to);
            }
            b'T' => {
                let c = self.reflect(self.last_quad_control);
                let to = (reader.number()? + dx, reader.number()? + dy);
                self.quad(builder, c, to);
            }
            b'A' => {
                let rx = reader.number()?;
                let ry = reader.number()?;
                let rotation = reader.number()?;
                let large = reader.flag()?;
                let sweep = reader.flag()?;
                let to = (reader.number()? + dx, reader.number()? + dy);
                self.arc(builder, rx, ry, rotation, large, sweep, to);
                self.clear_controls();
            }
            b'Z' => {
                if self.started {
                    builder.close();
                }
                // The pen returns to where the subpath began, not to the
                // origin, and the next command starts from there.
                self.at = self.subpath_start;
                self.clear_controls();
            }
            other => {
                return Err(Error {
                    message: format!("unknown path command `{}`", other as char),
                    offset: reader.at,
                });
            }
        }
        Ok(())
    }

    /// Emits a line, opening a subpath first if the data did not.
    ///
    /// Path data beginning with anything but a move is malformed, and exporters
    /// still produce it. Treating the first point as a move draws the shape;
    /// refusing loses the figure.
    fn line(&mut self, builder: &mut PathBuilder, x: f64, y: f64) {
        self.open(builder);
        builder.line_to(point(x, y));
        self.at = (x, y);
    }

    fn cubic(&mut self, builder: &mut PathBuilder, c1: (f64, f64), c2: (f64, f64), to: (f64, f64)) {
        self.open(builder);
        builder.cubic_to(point(c1.0, c1.1), point(c2.0, c2.1), point(to.0, to.1));
        self.at = to;
        self.last_cubic_control = Some(c2);
        self.last_quad_control = None;
    }

    fn quad(&mut self, builder: &mut PathBuilder, c: (f64, f64), to: (f64, f64)) {
        self.open(builder);
        builder.quad_to(point(c.0, c.1), point(to.0, to.1));
        self.at = to;
        self.last_quad_control = Some(c);
        self.last_cubic_control = None;
    }

    fn open(&mut self, builder: &mut PathBuilder) {
        if !self.started {
            builder.move_to(point(self.at.0, self.at.1));
            self.subpath_start = self.at;
            self.started = true;
        }
    }

    fn clear_controls(&mut self) {
        self.last_cubic_control = None;
        self.last_quad_control = None;
    }

    /// Mirrors a control point about the current point.
    fn reflect(&self, control: Option<(f64, f64)>) -> (f64, f64) {
        match control {
            Some((cx, cy)) => (2.0 * self.at.0 - cx, 2.0 * self.at.1 - cy),
            None => self.at,
        }
    }

    /// Converts an elliptical arc to cubic segments.
    ///
    /// The endpoint parameterisation SVG uses has to become a centre and a
    /// sweep before anything can be drawn; the conversion is the one given in
    /// the specification's implementation notes. Each quarter turn or less
    /// becomes one cubic, which is accurate to about one part in ten thousand
    /// of the radius — far below a pixel at any size a slide uses.
    #[allow(clippy::too_many_arguments)]
    fn arc(
        &mut self,
        builder: &mut PathBuilder,
        rx: f64,
        ry: f64,
        rotation_degrees: f64,
        large: bool,
        sweep: bool,
        to: (f64, f64),
    ) {
        let (x1, y1) = self.at;
        let (x2, y2) = to;

        // A zero radius, or no movement at all, degenerates to a line. The
        // specification says so explicitly, and it happens in real files.
        if rx == 0.0 || ry == 0.0 || (x1 == x2 && y1 == y2) {
            self.line(builder, x2, y2);
            return;
        }
        let (mut rx, mut ry) = (rx.abs(), ry.abs());

        let phi = rotation_degrees.to_radians();
        let (cos, sin) = (phi.cos(), phi.sin());

        // Into the ellipse's own frame.
        let dx2 = (x1 - x2) / 2.0;
        let dy2 = (y1 - y2) / 2.0;
        let x1p = cos * dx2 + sin * dy2;
        let y1p = -sin * dx2 + cos * dy2;

        // Radii too small to reach the endpoint are scaled up, per the spec.
        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
        if lambda > 1.0 {
            let scale = lambda.sqrt();
            rx *= scale;
            ry *= scale;
        }

        let numerator = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
        let denominator = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
        let coefficient = if denominator == 0.0 {
            0.0
        } else {
            let magnitude = (numerator / denominator).sqrt();
            if large == sweep { -magnitude } else { magnitude }
        };
        let cxp = coefficient * rx * y1p / ry;
        let cyp = -coefficient * ry * x1p / rx;

        let cx = cos * cxp - sin * cyp + (x1 + x2) / 2.0;
        let cy = sin * cxp + cos * cyp + (y1 + y2) / 2.0;

        let start = angle(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
        let mut sweep_angle =
            angle((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
        if !sweep && sweep_angle > 0.0 {
            sweep_angle -= std::f64::consts::TAU;
        } else if sweep && sweep_angle < 0.0 {
            sweep_angle += std::f64::consts::TAU;
        }

        // One cubic per quarter turn keeps the error negligible.
        let steps = (sweep_angle.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
        let step = sweep_angle / steps as f64;
        // The classic magic constant: the control-point distance that makes a
        // cubic match a circular arc of this angle.
        let alpha = 4.0 / 3.0 * (step / 4.0).tan();

        let mut theta = start;
        for _ in 0..steps {
            let (s1, c1t) = theta.sin_cos();
            let next = theta + step;
            let (s2, c2t) = next.sin_cos();

            let p1 = on_ellipse(cx, cy, rx, ry, cos, sin, c1t, s1);
            let p2 = on_ellipse(cx, cy, rx, ry, cos, sin, c2t, s2);
            let d1 = derivative(rx, ry, cos, sin, c1t, s1);
            let d2 = derivative(rx, ry, cos, sin, c2t, s2);

            let ctrl1 = (p1.0 + alpha * d1.0, p1.1 + alpha * d1.1);
            let ctrl2 = (p2.0 - alpha * d2.0, p2.1 - alpha * d2.1);
            self.cubic(builder, ctrl1, ctrl2, p2);
            theta = next;
        }
        self.at = to;
    }
}

/// A point on a rotated ellipse.
#[allow(clippy::too_many_arguments)]
fn on_ellipse(
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    cos: f64,
    sin: f64,
    cos_t: f64,
    sin_t: f64,
) -> (f64, f64) {
    (cx + rx * cos_t * cos - ry * sin_t * sin, cy + rx * cos_t * sin + ry * sin_t * cos)
}

/// The derivative of that point with respect to the parameter.
fn derivative(rx: f64, ry: f64, cos: f64, sin: f64, cos_t: f64, sin_t: f64) -> (f64, f64) {
    (-rx * sin_t * cos - ry * cos_t * sin, -rx * sin_t * sin + ry * cos_t * cos)
}

/// The signed angle between two vectors.
fn angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    let dot = ux * vx + uy * vy;
    let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
    if len == 0.0 {
        return 0.0;
    }
    let mut result = (dot / len).clamp(-1.0, 1.0).acos();
    if ux * vy - uy * vx < 0.0 {
        result = -result;
    }
    result
}

fn point(x: f64, y: f64) -> Point {
    Point::new(Abs::pt(x), Abs::pt(y))
}

/// Reads numbers and flags out of path data.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Skips whitespace and commas.
    ///
    /// SVG treats a comma as whitespace, so `1,2`, `1 2` and `1 , 2` are the
    /// same pair.
    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n' | b',')) {
            self.at += 1;
        }
    }

    /// Reads one number.
    ///
    /// Numbers run together without separators, so this stops at the first
    /// character that cannot continue *this* number: a second `.`, or a `-`
    /// that is not an exponent's sign.
    fn number(&mut self) -> Result<f64, Error> {
        self.skip_separators();
        let start = self.at;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let mut seen_dot = false;
        let mut seen_digit = false;
        while let Some(byte) = self.peek() {
            match byte {
                b'0'..=b'9' => {
                    seen_digit = true;
                    self.at += 1;
                }
                b'.' if !seen_dot => {
                    seen_dot = true;
                    self.at += 1;
                }
                b'e' | b'E' if seen_digit => {
                    // Only an exponent if a sign or digit follows; otherwise
                    // this `e` belongs to whatever comes next.
                    let after = self.bytes.get(self.at + 1).copied();
                    if matches!(after, Some(b'0'..=b'9' | b'+' | b'-')) {
                        self.at += 2;
                        while matches!(self.peek(), Some(b'0'..=b'9')) {
                            self.at += 1;
                        }
                    }
                    break;
                }
                _ => break,
            }
        }
        if !seen_digit {
            return Err(Error { message: "expected a number".into(), offset: start });
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or("");
        text.parse()
            .map_err(|_| Error { message: format!("`{text}` is not a number"), offset: start })
    }

    /// Reads an arc flag, which is a single `0` or `1`.
    ///
    /// A flag is one character and may be run together with what follows:
    /// `a1 1 0 011 1` is radii, rotation, two flags and an endpoint. Reading it
    /// as a number would swallow the `11`.
    fn flag(&mut self) -> Result<bool, Error> {
        self.skip_separators();
        match self.peek() {
            Some(b'0') => {
                self.at += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.at += 1;
                Ok(true)
            }
            _ => Err(Error { message: "expected an arc flag, `0` or `1`".into(), offset: self.at }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Transform;

    /// The path's points, rounded, for comparison.
    fn points(data: &str) -> Vec<(i64, i64)> {
        let (path, error) = parse(data);
        assert!(error.is_none(), "{data:?}: {error:?}");
        path.flatten(Transform::IDENTITY, 0.01)
            .into_iter()
            .flat_map(|contour| contour.points)
            .map(|[x, y]| (x.round() as i64, y.round() as i64))
            .collect()
    }

    fn bounds(data: &str) -> (f64, f64, f64, f64) {
        let (path, error) = parse(data);
        assert!(error.is_none(), "{data:?}: {error:?}");
        let b = path.tight_bounds(Transform::IDENTITY, 0.01);
        (b.min.x.to_pt(), b.min.y.to_pt(), b.max.x.to_pt(), b.max.y.to_pt())
    }

    #[test]
    fn a_list_of_numbers_is_read_the_way_path_data_reads_one() {
        assert_eq!(numbers("1 2,3"), Some(vec![1.0, 2.0, 3.0]));
        // What a minifier writes: no separator before a sign or a second point.
        assert_eq!(numbers("10-5"), Some(vec![10.0, -5.0]));
        assert_eq!(numbers("1.5.5"), Some(vec![1.5, 0.5]));
        assert_eq!(numbers("  "), Some(vec![]));
        // One bad token is a bad list, not a shorter one.
        assert_eq!(numbers("2 x"), None);
        assert_eq!(numbers("1e400"), None, "infinity is not a coordinate");
    }

    #[test]
    fn a_move_and_lines() {
        assert_eq!(points("M0 0 L10 0 L10 10"), [(0, 0), (10, 0), (10, 10)]);
    }

    #[test]
    fn commands_may_be_run_together_without_separators() {
        // Real exports do this to save bytes. `-` starts a number wherever it
        // appears, so `L1-1` is two numbers.
        assert_eq!(points("M0 0L10-10"), [(0, 0), (10, -10)]);
        assert_eq!(points("M0,0 L10,10"), [(0, 0), (10, 10)]);
    }

    #[test]
    fn a_repeated_move_is_a_line() {
        // The single most common way a path parser draws the wrong picture:
        // after `M`, omitted command letters mean `L`, not another move.
        assert_eq!(points("M0 0 10 0 10 10"), [(0, 0), (10, 0), (10, 10)]);
    }

    #[test]
    fn a_repeated_command_continues() {
        assert_eq!(points("M0 0 L1 0 2 0 3 0"), [(0, 0), (1, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn relative_commands_are_relative_to_the_current_point() {
        assert_eq!(points("M10 10 l5 0 l0 5"), [(10, 10), (15, 10), (15, 15)]);
    }

    #[test]
    fn horizontal_and_vertical_lines_keep_the_other_coordinate() {
        assert_eq!(points("M5 5 H10 V10 h-5 v-5"), [(5, 5), (10, 5), (10, 10), (5, 10), (5, 5)]);
    }

    #[test]
    fn close_returns_to_the_start_of_the_subpath_not_the_origin() {
        // And the next command starts from there. Getting this wrong draws a
        // line back to (0,0) across the whole figure.
        let pts = points("M10 10 L20 10 Z l0 5");
        assert_eq!(pts.first(), Some(&(10, 10)));
        assert_eq!(pts.last(), Some(&(10, 15)), "`l` after `Z` starts at the subpath start");
    }

    #[test]
    fn a_cubic_curves_between_its_endpoints() {
        let (x0, y0, x1, y1) = bounds("M0 0 C0 10 10 10 10 0");
        assert!((x0 - 0.0).abs() < 0.01 && (x1 - 10.0).abs() < 0.01, "{x0} {x1}");
        // The curve bulges downward but never reaches the control points.
        assert!(y0 >= -0.01 && y1 > 6.0 && y1 < 8.0, "{y0} {y1}");
    }

    #[test]
    fn a_smooth_cubic_reflects_the_previous_control_point() {
        // `S` after `C` mirrors; `S` with no preceding curve uses the current
        // point, which makes the first half of the segment straight.
        let reflected = bounds("M0 0 C0 -10 10 -10 10 0 S20 10 20 0");
        let plain = bounds("M0 0 S20 10 20 0");
        assert!(reflected.1 < -5.0, "the first curve should rise: {reflected:?}");
        assert!(plain.1 > -0.01, "with nothing to reflect it should not: {plain:?}");
    }

    #[test]
    fn a_quadratic_and_its_smooth_form_work() {
        let pts = points("M0 0 Q5 10 10 0 T20 0");
        assert_eq!(pts.first(), Some(&(0, 0)));
        assert_eq!(pts.last(), Some(&(20, 0)));
    }

    #[test]
    fn an_arc_reaches_its_endpoint() {
        let pts = points("M0 0 A5 5 0 0 1 10 0");
        assert_eq!(pts.first(), Some(&(0, 0)));
        assert_eq!(pts.last(), Some(&(10, 0)));
    }

    #[test]
    fn the_arc_sweep_flag_chooses_which_way_round() {
        // Same endpoints, opposite bulge. If the flag is ignored both look the
        // same and nobody notices until a figure comes out mirrored.
        //
        // Which way is which: SVG's y runs *down*, and sweep 1 means increasing
        // angle. From (0,0) to (10,0) about a centre at (5,0), increasing angle
        // passes through 270 degrees, which is y = -5 — above the line on
        // screen. So sweep 1 bulges up and sweep 0 bulges down, which is the
        // opposite of what the words suggest.
        let down = bounds("M0 0 A5 5 0 0 0 10 0");
        let up = bounds("M0 0 A5 5 0 0 1 10 0");
        assert!(down.3 > 1.0, "sweep 0 should bulge downward: {down:?}");
        assert!(up.1 < -1.0, "sweep 1 should bulge upward: {up:?}");
    }

    #[test]
    fn the_large_arc_flag_chooses_the_long_way_round() {
        // The endpoints must be *closer* than a diameter for the flag to mean
        // anything: exactly a diameter apart, both arcs are the same semicircle
        // and the flag is legitimately ignorable. Six apart with radius five
        // leaves a short arc and a long one.
        let small = bounds("M0 0 A5 5 0 0 1 6 0");
        let large = bounds("M0 0 A5 5 0 1 1 6 0");
        let height = |b: (f64, f64, f64, f64)| b.3 - b.1;
        assert!(
            height(large) > height(small) * 1.5,
            "the long way round should be taller: {small:?} vs {large:?}"
        );
    }

    #[test]
    fn arc_flags_may_be_run_together_with_the_numbers_around_them() {
        // `0011 1` is two flags and the start of a coordinate. Read as numbers
        // the `11` is swallowed and the endpoint is wrong.
        let pts = points("M0 0 a5 5 0 0110 0");
        assert_eq!(pts.first(), Some(&(0, 0)));
        assert_eq!(pts.last(), Some(&(10, 0)));
    }

    #[test]
    fn a_degenerate_arc_becomes_a_line() {
        // The specification says a zero radius is a line, and exports contain
        // them.
        assert_eq!(points("M0 0 A0 0 0 0 1 10 0"), [(0, 0), (10, 0)]);
    }

    #[test]
    fn numbers_may_omit_the_leading_zero_and_run_together() {
        // `.5.5` is two numbers, not one malformed one.
        assert_eq!(points("M0 0 L.5.5"), [(0, 0), (1, 1)]);
    }

    #[test]
    fn exponents_are_read() {
        let pts = points("M0 0 L1e2 1E-1");
        assert_eq!(pts.last(), Some(&(100, 0)));
    }

    #[test]
    fn truncated_data_keeps_what_it_read() {
        // §34: most of a shape beats none of it, and the error says where.
        let (path, error) = parse("M0 0 L10 0 L10");
        assert!(!path.is_empty(), "the first line should survive");
        assert!(error.is_some(), "and the truncation should be reported");
    }

    #[test]
    fn an_unknown_command_is_named() {
        let (_, error) = parse("M0 0 X10 10");
        let error = error.expect("should report");
        assert!(error.message.contains('X'), "{error}");
    }

    #[test]
    fn hostile_input_never_panics() {
        for data in [
            "",
            " ",
            "Z",
            "M",
            "M0",
            "M0 0 C",
            "M0 0 A",
            "M0 0 A1 1 0 5 1 1 1",
            "L1 1",
            "M0 0 L1 1 M",
            "..",
            "-",
            "e",
            "M0 0 A1 1 0",
            "1 2 3",
            "MMM",
            "M0 0 z z z",
            "M0 0 L1 1 Z 5 5",
            "M0 0z1",
        ] {
            let _ = parse(data);
        }
    }

    #[test]
    fn a_number_after_close_is_reported_rather_than_repeated_for_ever() {
        // `Z` consumes no arguments, so treating a following number as an
        // implicit repeat of it advances nothing and spins. Both forms must
        // finish, keep what they read, and say what was wrong.
        for data in ["M0 0 L1 1 Z 5 5", "M0 0z1"] {
            let (path, error) = parse(data);
            assert!(!path.is_empty(), "{data:?} should keep the shape read so far");
            let error = error.unwrap_or_else(|| panic!("{data:?} should report"));
            assert_eq!(error.message, "path data: number after Z", "{data:?}");
        }
    }

    #[test]
    fn data_beginning_without_a_move_still_draws() {
        // Malformed, and exporters produce it. Treating the first point as a
        // move draws the shape; refusing loses the figure.
        let (path, _) = parse("L10 10");
        assert!(!path.is_empty());
    }
}
