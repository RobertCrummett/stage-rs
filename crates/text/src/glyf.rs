//! TrueType glyph outlines: `loca` and `glyf`.
//!
//! §6 requires text to stay structured all the way to glyph positions, and §63
//! forbids baking pixels early. Outlines therefore come out as
//! [`Path`](stage_core::Path) — the same geometry type shapes and SVG use — so a
//! glyph is zoomable, exportable to PDF as a vector, and rasterizable at
//! whatever size ADR-0005's size ladder asks for.
//!
//! # Coordinate system
//!
//! TrueType measures **y upward from the baseline**; this project measures y
//! downward from the top-left (see `stage_core::Point`). Outlines are therefore
//! emitted with y negated, so a glyph placed at a baseline position renders
//! upright with no further flipping.
//!
//! Doing the flip here rather than in layout means exactly one place knows about
//! it. Doing it in layout would mean every consumer — rasterizer, PDF exporter,
//! hit testing — had to remember, and one of them eventually would not.
//!
//! # Curves
//!
//! TrueType outlines are quadratic B-splines. Two consecutive off-curve points
//! imply an on-curve point at their midpoint, which is a compression trick that
//! saves a coordinate pair per curve and is the single most common source of
//! subtly wrong glyph shapes in hand-written parsers.

use crate::metrics::{GlyphId, LocaFormat, Metrics};
use crate::sfnt::{Directory, Error, Reader, tags};
use stage_core::{Abs, Path, PathBuilder, Point};

/// How deeply composite glyphs may nest.
///
/// Composites reference other glyphs, and nothing in the format prevents a
/// cycle. A bound is simpler and more robust than cycle detection, and no real
/// font nests more than two or three deep — accents on accented letters.
const MAX_COMPOSITE_DEPTH: u8 = 8;

/// How many components one outline may visit in total.
///
/// The depth cap bounds *nesting*; it does not bound *branching*. Sixteen
/// components that each reference their own glyph cost 16^8 visits — around
/// 7x10^10 — which is a hang rather than a diagnostic, and a font is untrusted
/// input (§34). A whole-outline budget bounds the product instead. A thousand
/// is far past any real composite: the largest in the fonts here is a handful
/// of components deep and two wide.
const MAX_COMPONENTS: u32 = 1024;

/// Glyph outlines from a TrueType-flavoured font.
#[derive(Clone, Copy, Debug)]
pub struct Outlines<'a> {
    loca: &'a [u8],
    glyf: &'a [u8],
    format: LocaFormat,
    glyph_count: u16,
    units_per_em: u16,
}

impl<'a> Outlines<'a> {
    /// Reads the `loca` and `glyf` tables.
    ///
    /// Returns `Ok(None)` when the font has neither — a CFF-flavoured font such
    /// as New Computer Modern Math is not malformed, it simply stores its
    /// outlines elsewhere.
    pub fn parse(directory: &Directory<'a>, metrics: &Metrics) -> Result<Option<Self>, Error> {
        if !directory.has(tags::GLYF) && !directory.has(tags::LOCA) {
            return Ok(None);
        }
        let loca = directory.require(tags::LOCA)?;
        let glyf = directory.require(tags::GLYF)?;
        Ok(Some(Self {
            loca,
            glyf,
            format: metrics.loca_format,
            glyph_count: metrics.glyph_count,
            units_per_em: metrics.units_per_em,
        }))
    }

    /// Font units per em, for scaling the returned paths.
    #[inline]
    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    /// The byte range of a glyph within `glyf`.
    fn range(&self, glyph: GlyphId) -> Option<(usize, usize)> {
        if glyph.0 >= self.glyph_count {
            return None;
        }
        let reader = Reader::new(self.loca);
        let index = usize::from(glyph.0);
        let (start, end) = match self.format {
            // Short offsets are stored halved, which is why a short-format font
            // is limited to 128 KB of outlines.
            LocaFormat::Short => (
                usize::from(reader.u16_at(index * 2)?) * 2,
                usize::from(reader.u16_at(index * 2 + 2)?) * 2,
            ),
            LocaFormat::Long => {
                (reader.u32_at(index * 4)? as usize, reader.u32_at(index * 4 + 4)? as usize)
            }
        };
        // Equal offsets mean an empty glyph -- a space, for instance. That is
        // normal, not an error.
        if end <= start || end > self.glyf.len() {
            return None;
        }
        Some((start, end))
    }

    /// Whether a glyph has any outline at all.
    ///
    /// A space is a real glyph with a real advance and no contours.
    pub fn is_empty(&self, glyph: GlyphId) -> bool {
        self.range(glyph).is_none()
    }

    /// The outline of a glyph, in font units, y-down, baseline at the origin.
    ///
    /// Returns `None` for a glyph with no contours, which includes the space.
    pub fn outline(&self, glyph: GlyphId) -> Option<Path> {
        let mut builder = PathBuilder::new();
        let mut budget = MAX_COMPONENTS;
        self.append(glyph, Affine::IDENTITY, 0, &mut budget, &mut builder)?;
        let path = builder.finish();
        (!path.is_empty()).then_some(path)
    }

    /// Appends a glyph's contours to a builder, applying a transform.
    ///
    /// `None` means the glyph is *malformed* — truncated data, nesting past the
    /// depth cap, or a component budget exhausted — and the whole outline is
    /// abandoned. A glyph that simply has no contours is `Some`, because a
    /// space is not an error and neither is a component a font leaves empty.
    fn append(
        &self,
        glyph: GlyphId,
        transform: Affine,
        depth: u8,
        budget: &mut u32,
        builder: &mut PathBuilder,
    ) -> Option<()> {
        if depth > MAX_COMPOSITE_DEPTH {
            return None;
        }
        let Some((start, end)) = self.range(glyph) else { return Some(()) };
        let data = self.glyf.get(start..end)?;
        let mut reader = Reader::new(data);
        let contour_count = reader.i16()?;
        // The bounding box follows; it is advisory and recomputed from the
        // outline anyway, so it is skipped rather than trusted.
        reader.skip(8);

        if contour_count >= 0 {
            append_simple(&mut reader, contour_count as usize, transform, builder)
        } else {
            self.append_composite(&mut reader, transform, depth, budget, builder)
        }
    }

    /// Appends the components of a composite glyph.
    fn append_composite(
        &self,
        reader: &mut Reader<'a>,
        transform: Affine,
        depth: u8,
        budget: &mut u32,
        builder: &mut PathBuilder,
    ) -> Option<()> {
        loop {
            let flags = reader.u16()?;
            let component = GlyphId(reader.u16()?);

            const ARGS_ARE_WORDS: u16 = 0x0001;
            const ARGS_ARE_XY: u16 = 0x0002;
            const HAS_SCALE: u16 = 0x0008;
            const MORE_COMPONENTS: u16 = 0x0020;
            const HAS_XY_SCALE: u16 = 0x0040;
            const HAS_TWO_BY_TWO: u16 = 0x0080;

            let (dx, dy) = if flags & ARGS_ARE_WORDS != 0 {
                (f64::from(reader.i16()?), f64::from(reader.i16()?))
            } else {
                (f64::from(reader.u8()? as i8), f64::from(reader.u8()? as i8))
            };
            // Point-matching placement (the ARGS_ARE_XY bit clear) is vanishingly
            // rare and needs the parent's already-placed points; treating the
            // arguments as an offset is the standard fallback.
            let (dx, dy) = if flags & ARGS_ARE_XY != 0 { (dx, dy) } else { (0.0, 0.0) };

            // Component scales are F2Dot14: a signed 2.14 fixed-point value.
            let f2dot14 = |v: i16| f64::from(v) / 16384.0;
            let component_transform = if flags & HAS_TWO_BY_TWO != 0 {
                let a = f2dot14(reader.i16()?);
                let b = f2dot14(reader.i16()?);
                let c = f2dot14(reader.i16()?);
                let d = f2dot14(reader.i16()?);
                Affine { a, b, c, d, e: dx, f: dy }
            } else if flags & HAS_XY_SCALE != 0 {
                let a = f2dot14(reader.i16()?);
                let d = f2dot14(reader.i16()?);
                Affine { a, b: 0.0, c: 0.0, d, e: dx, f: dy }
            } else if flags & HAS_SCALE != 0 {
                let s = f2dot14(reader.i16()?);
                Affine { a: s, b: 0.0, c: 0.0, d: s, e: dx, f: dy }
            } else {
                Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: dx, f: dy }
            };

            // The component's own transform places it in *this* glyph's space,
            // and only then does this glyph's accumulated transform apply. The
            // other order composes the parent's scale into the child's offset
            // and draws a nested component displaced. Pure translations commute,
            // which is why an accented letter looks right either way and a font
            // that scales a nested component does not.
            let placement = component_transform.then(transform);

            // A component with no outline of its own is skipped -- an accented
            // letter missing its accent is better than nothing at all -- but
            // malformed data now aborts the outline rather than being swallowed,
            // which is also what stops the budget below from being ignored.
            *budget = budget.checked_sub(1)?;
            self.append(component, placement, depth + 1, budget, builder)?;

            if flags & MORE_COMPONENTS == 0 {
                return Some(());
            }
        }
    }
}

/// A 2x3 affine transform in font units.
///
/// Local to this module: composite glyph placement is the only thing that needs
/// it, and it works in raw `f64` font units rather than `Abs`.
#[derive(Clone, Copy, Debug)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Affine {
    const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// Applies `self` first, then `next`.
    fn then(self, next: Self) -> Self {
        Self {
            a: self.a * next.a + self.b * next.c,
            b: self.a * next.b + self.b * next.d,
            c: self.c * next.a + self.d * next.c,
            d: self.c * next.b + self.d * next.d,
            e: self.e * next.a + self.f * next.c + next.e,
            f: self.e * next.b + self.f * next.d + next.f,
        }
    }

    /// Maps a point, then flips y so the result is in this project's y-down
    /// space.
    fn apply(self, x: f64, y: f64) -> Point {
        let tx = x * self.a + y * self.c + self.e;
        let ty = x * self.b + y * self.d + self.f;
        Point::new(Abs::pt(tx), Abs::pt(-ty))
    }
}

/// One outline point, before curve reconstruction.
#[derive(Clone, Copy)]
struct Vertex {
    x: f64,
    y: f64,
    on_curve: bool,
}

/// Appends a simple glyph's contours.
fn append_simple(
    reader: &mut Reader<'_>,
    contour_count: usize,
    transform: Affine,
    builder: &mut PathBuilder,
) -> Option<()> {
    if contour_count == 0 {
        return Some(());
    }

    let mut ends = Vec::with_capacity(contour_count);
    for _ in 0..contour_count {
        ends.push(reader.u16()?);
    }
    let point_count = usize::from(*ends.last()?) + 1;

    // Hinting instructions follow, and are deliberately skipped: ADR-0005
    // rejects hinting outright, because it would snap outlines differently at
    // each of the size ladder's steps and make text jitter during a zoom.
    let instruction_length = usize::from(reader.u16()?);
    reader.skip(instruction_length);

    const ON_CURVE: u8 = 0x01;
    const X_SHORT: u8 = 0x02;
    const Y_SHORT: u8 = 0x04;
    const REPEAT: u8 = 0x08;
    const X_SAME_OR_POSITIVE: u8 = 0x10;
    const Y_SAME_OR_POSITIVE: u8 = 0x20;

    let mut flags = Vec::with_capacity(point_count);
    while flags.len() < point_count {
        let flag = reader.u8()?;
        flags.push(flag);
        if flag & REPEAT != 0 {
            let repeats = reader.u8()?;
            for _ in 0..repeats {
                if flags.len() >= point_count {
                    break;
                }
                flags.push(flag);
            }
        }
    }

    // Coordinates are deltas, and the flag bits mean different things depending
    // on whether the short bit is set: with it, the "same" bit is a sign; without
    // it, the "same" bit means the delta is zero and no bytes are stored at all.
    let mut xs = Vec::with_capacity(point_count);
    let mut x = 0i32;
    for &flag in &flags {
        if flag & X_SHORT != 0 {
            let delta = i32::from(reader.u8()?);
            x += if flag & X_SAME_OR_POSITIVE != 0 { delta } else { -delta };
        } else if flag & X_SAME_OR_POSITIVE == 0 {
            x += i32::from(reader.i16()?);
        }
        xs.push(x);
    }

    let mut ys = Vec::with_capacity(point_count);
    let mut y = 0i32;
    for &flag in &flags {
        if flag & Y_SHORT != 0 {
            let delta = i32::from(reader.u8()?);
            y += if flag & Y_SAME_OR_POSITIVE != 0 { delta } else { -delta };
        } else if flag & Y_SAME_OR_POSITIVE == 0 {
            y += i32::from(reader.i16()?);
        }
        ys.push(y);
    }

    let vertices: Vec<Vertex> = flags
        .iter()
        .zip(&xs)
        .zip(&ys)
        .map(|((&flag, &x), &y)| Vertex {
            x: f64::from(x),
            y: f64::from(y),
            on_curve: flag & ON_CURVE != 0,
        })
        .collect();

    let mut start = 0usize;
    for &end in &ends {
        let end = usize::from(end);
        if end >= vertices.len() || end < start {
            break;
        }
        emit_contour(&vertices[start..=end], transform, builder);
        start = end + 1;
    }
    Some(())
}

/// Converts one contour's points into path segments.
///
/// TrueType quadratics omit the on-curve point between two consecutive
/// off-curve points, implying it at their midpoint. Reconstructing those
/// midpoints is what separates a correct outline from one that is subtly wrong
/// everywhere it curves.
fn emit_contour(points: &[Vertex], transform: Affine, builder: &mut PathBuilder) {
    if points.len() < 2 {
        return;
    }

    let midpoint = |a: &Vertex, b: &Vertex| Vertex {
        x: (a.x + b.x) / 2.0,
        y: (a.y + b.y) / 2.0,
        on_curve: true,
    };

    // A contour may begin on an off-curve point. Rotating to start on a real
    // on-curve point -- or on a synthesised midpoint when every point is
    // off-curve, which does occur in circular shapes -- keeps the walk simple.
    let (first, rotation) = match points.iter().position(|p| p.on_curve) {
        Some(index) => (points[index], index),
        None => (midpoint(&points[0], &points[points.len() - 1]), 0),
    };

    builder.move_to(transform.apply(first.x, first.y));

    let count = points.len();
    let mut index = 0usize;
    let mut pending: Option<Vertex> = None;

    // `count - 1` points, not `count`. The segment back to the start is what
    // `close()` draws; walking every point emits it twice, which shows up as a
    // duplicate zero-length edge on every closed contour in the font.
    while index < count - 1 {
        let point = points[(rotation + 1 + index) % count];
        index += 1;

        if point.on_curve {
            match pending.take() {
                Some(control) => builder.quad_to(
                    transform.apply(control.x, control.y),
                    transform.apply(point.x, point.y),
                ),
                None => builder.line_to(transform.apply(point.x, point.y)),
            };
        } else {
            if let Some(control) = pending {
                // Two off-curve points in a row: the on-curve point between
                // them is implied at their midpoint.
                let implied = midpoint(&control, &point);
                builder.quad_to(
                    transform.apply(control.x, control.y),
                    transform.apply(implied.x, implied.y),
                );
            }
            pending = Some(point);
        }
    }

    // Close back to the start, through any trailing control point.
    if let Some(control) = pending {
        builder.quad_to(transform.apply(control.x, control.y), transform.apply(first.x, first.y));
    }
    builder.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Verb;

    /// Builds a simple glyph with the given contours of (x, y, on_curve).
    ///
    /// Coordinates are written as 16-bit deltas, the least compressed encoding,
    /// because the compression is what the parser is being tested on elsewhere.
    fn simple_glyph(contours: &[&[(i16, i16, bool)]]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&(contours.len() as i16).to_be_bytes());
        data.extend_from_slice(&[0; 8]); // bounding box, advisory

        let mut end = -1i32;
        for contour in contours {
            end += contour.len() as i32;
            data.extend_from_slice(&(end as u16).to_be_bytes());
        }
        data.extend_from_slice(&0u16.to_be_bytes()); // no instructions

        let all: Vec<(i16, i16, bool)> = contours.iter().flat_map(|c| c.iter().copied()).collect();
        for &(_, _, on_curve) in &all {
            // No short bits, no repeat: every delta is a full i16.
            data.push(if on_curve { 0x01 } else { 0x00 });
        }
        let mut previous = 0i16;
        for &(x, _, _) in &all {
            data.extend_from_slice(&(x - previous).to_be_bytes());
            previous = x;
        }
        let mut previous = 0i16;
        for &(_, y, _) in &all {
            data.extend_from_slice(&(y - previous).to_be_bytes());
            previous = y;
        }
        data
    }

    fn outline_of(glyph: &[u8]) -> Path {
        let mut reader = Reader::new(glyph);
        let contours = reader.i16().expect("contour count");
        reader.skip(8);
        let mut builder = PathBuilder::new();
        append_simple(&mut reader, contours as usize, Affine::IDENTITY, &mut builder)
            .expect("appends");
        builder.finish()
    }

    #[test]
    fn a_square_becomes_four_lines_and_a_close() {
        let glyph =
            simple_glyph(&[&[(0, 0, true), (100, 0, true), (100, 100, true), (0, 100, true)]]);
        let path = outline_of(&glyph);
        assert_eq!(
            path.verbs(),
            &[Verb::MoveTo, Verb::LineTo, Verb::LineTo, Verb::LineTo, Verb::Close]
        );
    }

    #[test]
    fn the_y_axis_is_flipped_into_this_projects_space() {
        // TrueType measures y up from the baseline; this project measures it
        // down. Getting this wrong renders every glyph upside down.
        let glyph = simple_glyph(&[&[(0, 0, true), (100, 0, true), (0, 100, true)]]);
        let path = outline_of(&glyph);
        let ys: Vec<f64> = path.points().iter().map(|p| p.y.to_pt()).collect();
        assert!(ys.contains(&-100.0), "expected a negated y, got {ys:?}");
        assert!(!ys.contains(&100.0));
    }

    #[test]
    fn an_off_curve_point_becomes_a_quadratic() {
        let glyph = simple_glyph(&[&[(0, 0, true), (50, 100, false), (100, 0, true)]]);
        let path = outline_of(&glyph);
        assert!(path.verbs().contains(&Verb::QuadTo), "got {:?}", path.verbs());
    }

    #[test]
    fn consecutive_off_curve_points_imply_a_midpoint() {
        // The compression trick that most hand-written parsers get wrong: the
        // on-curve point between two control points is omitted and implied at
        // their midpoint.
        let glyph =
            simple_glyph(&[&[(0, 0, true), (50, 100, false), (150, 100, false), (200, 0, true)]]);
        let path = outline_of(&glyph);
        // Two quadratics: P1 to the implied midpoint, then P2 to P3. The
        // closing edge back to P0 is a straight line drawn by `close()`.
        let quads = path.verbs().iter().filter(|&&v| v == Verb::QuadTo).count();
        assert_eq!(quads, 2, "expected two quadratics, got {:?}", path.verbs());

        // The implied point sits at the midpoint of the two controls: (100, 100),
        // negated to (100, -100).
        let has_midpoint = path
            .points()
            .iter()
            .any(|p| (p.x.to_pt() - 100.0).abs() < 1e-9 && (p.y.to_pt() + 100.0).abs() < 1e-9);
        assert!(has_midpoint, "implied midpoint missing from {:?}", path.points());
    }

    #[test]
    fn a_contour_starting_off_curve_is_rotated_to_an_on_curve_point() {
        let glyph = simple_glyph(&[&[(50, 100, false), (100, 0, true), (0, 0, true)]]);
        let path = outline_of(&glyph);
        assert_eq!(path.verbs().first(), Some(&Verb::MoveTo));
        // The move must land on a real on-curve point, not the control.
        let start = path.points()[0];
        assert!((start.y.to_pt()).abs() < 1e-9, "started on the off-curve point: {start:?}");
    }

    #[test]
    fn an_all_off_curve_contour_synthesises_a_start() {
        // Circular shapes are sometimes written entirely in control points.
        let glyph =
            simple_glyph(&[&[(0, 50, false), (50, 100, false), (100, 50, false), (50, 0, false)]]);
        let path = outline_of(&glyph);
        assert_eq!(path.verbs().first(), Some(&Verb::MoveTo));
        assert!(path.verbs().contains(&Verb::QuadTo));
        assert_eq!(path.verbs().last(), Some(&Verb::Close));
    }

    #[test]
    fn multiple_contours_produce_multiple_subpaths() {
        // An 'o' is two contours: outer and inner.
        let glyph = simple_glyph(&[
            &[(0, 0, true), (100, 0, true), (100, 100, true), (0, 100, true)],
            &[(25, 25, true), (75, 25, true), (75, 75, true), (25, 75, true)],
        ]);
        let path = outline_of(&glyph);
        let moves = path.verbs().iter().filter(|&&v| v == Verb::MoveTo).count();
        let closes = path.verbs().iter().filter(|&&v| v == Verb::Close).count();
        assert_eq!(moves, 2);
        assert_eq!(closes, 2);
    }

    #[test]
    fn a_zero_contour_glyph_produces_nothing() {
        // A space is a real glyph with a real advance and no outline.
        let glyph = simple_glyph(&[]);
        assert!(outline_of(&glyph).is_empty());
    }

    #[test]
    fn truncated_glyph_data_does_not_panic() {
        // §34: fonts are untrusted input.
        let glyph = simple_glyph(&[&[(0, 0, true), (50, 100, false), (100, 0, true)]]);
        for cut in 0..glyph.len() {
            let mut reader = Reader::new(&glyph[..cut]);
            let Some(contours) = reader.i16() else { continue };
            reader.skip(8);
            let mut builder = PathBuilder::new();
            let _ = append_simple(
                &mut reader,
                contours.max(0) as usize,
                Affine::IDENTITY,
                &mut builder,
            );
        }
    }

    /// A composite glyph: one entry per `(component, dx, dy, scale)`.
    ///
    /// Arguments are always words and always an offset, and the scale is
    /// written as F2Dot14 whether or not it is 1, so the encoding stays fixed
    /// while the values vary.
    fn composite_glyph(components: &[(u16, i16, i16, f64)]) -> Vec<u8> {
        const ARGS_ARE_WORDS: u16 = 0x0001;
        const ARGS_ARE_XY: u16 = 0x0002;
        const HAS_SCALE: u16 = 0x0008;
        const MORE_COMPONENTS: u16 = 0x0020;

        let mut data = Vec::new();
        data.extend_from_slice(&(-1i16).to_be_bytes()); // a negative count is a composite
        data.extend_from_slice(&[0; 8]); // bounding box, advisory
        for (i, &(component, dx, dy, scale)) in components.iter().enumerate() {
            let mut flags = ARGS_ARE_WORDS | ARGS_ARE_XY | HAS_SCALE;
            if i + 1 < components.len() {
                flags |= MORE_COMPONENTS;
            }
            data.extend_from_slice(&flags.to_be_bytes());
            data.extend_from_slice(&component.to_be_bytes());
            data.extend_from_slice(&dx.to_be_bytes());
            data.extend_from_slice(&dy.to_be_bytes());
            data.extend_from_slice(&((scale * 16384.0) as i16).to_be_bytes());
        }
        data
    }

    /// Packs glyphs into a `glyf` table and the long-format `loca` that indexes
    /// it, so a synthetic font can be driven through the real reader.
    fn tables(glyphs: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for glyph in glyphs {
            loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
            glyf.extend_from_slice(glyph);
        }
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        (loca, glyf)
    }

    fn outlines<'a>(loca: &'a [u8], glyf: &'a [u8], count: u16) -> Outlines<'a> {
        Outlines { loca, glyf, format: LocaFormat::Long, glyph_count: count, units_per_em: 1000 }
    }

    #[test]
    fn a_nested_component_is_placed_inside_its_parents_transform() {
        // G holds C at (100, 0) scaled by a half; C holds D at (10, 0). D's
        // point must land at p/2 + 105 -- its own offset scaled by the parent --
        // and not at p/2 + 110, which is what applying the parent's transform
        // first produces. Pure translations commute, so only a scale shows it.
        //
        // A half rather than a double because F2Dot14 is a signed 2.14 fixed
        // point value and cannot encode 2.
        let d = simple_glyph(&[&[(10, 0, true), (20, 0, true), (10, 10, true)]]);
        let c = composite_glyph(&[(1, 10, 0, 1.0)]);
        let g = composite_glyph(&[(2, 100, 0, 0.5)]);
        let (loca, glyf) = tables(&[Vec::new(), d, c, g]);
        let outlines = outlines(&loca, &glyf, 4);

        let path = outlines.outline(GlyphId(3)).expect("draws");
        let x = path.points()[0].x.to_pt();
        assert!((x - 110.0).abs() < 1e-9, "expected (10 + 10)/2 + 100 = 110, got {x}");
    }

    #[test]
    fn a_component_the_font_leaves_empty_does_not_lose_the_rest() {
        // Glyph 0 is empty, as `.notdef` and a space are. A composite naming it
        // must still draw its other component: an accented letter missing its
        // accent is better than nothing at all.
        let d = simple_glyph(&[&[(0, 0, true), (100, 0, true), (0, 100, true)]]);
        let g = composite_glyph(&[(0, 0, 0, 1.0), (1, 0, 0, 1.0)]);
        let (loca, glyf) = tables(&[Vec::new(), d, g]);
        let outlines = outlines(&loca, &glyf, 3);
        assert!(outlines.outline(GlyphId(2)).is_some(), "the drawable component was dropped");
    }

    #[test]
    fn a_fan_of_self_referencing_components_is_refused_rather_than_explored() {
        // Sixteen components, each naming the glyph itself. The depth cap alone
        // bounds nesting at 8 and so admits 16^8 visits; the component budget
        // bounds the product. This test hanging *is* the failure.
        let components: Vec<(u16, i16, i16, f64)> = (0..16).map(|_| (1u16, 0, 0, 1.0)).collect();
        let (loca, glyf) = tables(&[Vec::new(), composite_glyph(&components)]);
        let outlines = outlines(&loca, &glyf, 2);

        let start = std::time::Instant::now();
        assert_eq!(outlines.outline(GlyphId(1)), None, "a fan-out bomb must be refused");
        assert!(start.elapsed().as_secs() < 5, "refusing it took {:?}", start.elapsed());
    }

    #[test]
    fn affine_composition_applies_in_order() {
        let scale = Affine { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 0.0, f: 0.0 };
        let shift = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 10.0, f: 0.0 };
        // Scale first, then shift: (1,0) -> (2,0) -> (12,0).
        let combined = scale.then(shift);
        let p = combined.apply(1.0, 0.0);
        assert!((p.x.to_pt() - 12.0).abs() < 1e-9, "got {p:?}");
    }
}
