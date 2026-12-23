//! Is the rasterizer exactly equivariant under integer translation?
//!
//! **Yes, and it is not enough** — which is the more useful half of the answer
//! and took a while to learn.
//!
//! The question was asked to decide whether a glyph could be rasterized once
//! into a mask and blitted wherever it recurs. Given a *fixed polygon*, moving
//! it by whole pixels moves its coverage by whole pixels and changes nothing
//! else; the tests below shift geometry by integers and assert exactly that,
//! and they pass.
//!
//! The step that argument skips is the one before it. A glyph is not a polygon,
//! it is a set of curves, and **flattening curves into a polygon is not
//! translation-invariant in floating point**. Wang's formula takes a second
//! difference `p0 - 2*p1 + p2`, which is invariant in exact arithmetic and not
//! at `f64` precision: evaluated on coordinates around 880 rather than around
//! 16, the rounding differs. One Segoe UI Symbol glyph at 20pt flattened to 61
//! points at one origin and 60 at another — a different polygon, differing by
//! 7/255 inside the glyph.
//!
//! `equivariance_is_about_a_polygon_not_about_a_curve` below is the guard
//! against re-deriving the appealing wrong conclusion. ADR-0005 has the full
//! account; `crates/render/src/glyph_atlas.rs` has what was done about it,
//! which is to key masks on the whole translation and rasterize them in
//! absolute device coordinates.

use stage_core::{Abs, Color, Paint, Path, Point, Size, Transform};
use stage_render::Canvas;

/// A shape with curves, thin parts and awkward edges, at a deliberately
/// unpleasant subpixel offset.
fn blob(dx: f64, dy: f64) -> Path {
    let mut b = Path::builder();
    b.move_to(Point::new(Abs::pt(3.37 + dx), Abs::pt(4.61 + dy)));
    b.cubic_to(
        Point::new(Abs::pt(11.2 + dx), Abs::pt(1.05 + dy)),
        Point::new(Abs::pt(18.9 + dx), Abs::pt(12.7 + dy)),
        Point::new(Abs::pt(13.4 + dx), Abs::pt(17.3 + dy)),
    );
    b.line_to(Point::new(Abs::pt(6.02 + dx), Abs::pt(15.9 + dy)));
    b.cubic_to(
        Point::new(Abs::pt(4.1 + dx), Abs::pt(13.0 + dy)),
        Point::new(Abs::pt(2.2 + dx), Abs::pt(8.4 + dy)),
        Point::new(Abs::pt(3.37 + dx), Abs::pt(4.61 + dy)),
    );
    b.close();
    b.finish()
}

fn drawn(dx: f64, dy: f64) -> Canvas {
    let mut canvas = Canvas::filled(64, 64, Color::BLACK);
    canvas.fill_path(&blob(dx, dy), Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
    canvas
}

#[test]
fn filling_a_shape_is_exactly_equivariant_under_integer_translation() {
    let base = drawn(0.0, 0.0);
    for (dx, dy) in [(3.0, 5.0), (1.0, 0.0), (0.0, 7.0), (11.0, 2.0)] {
        let moved = drawn(dx, dy);
        let (sx, sy) = (dx as usize, dy as usize);
        let mut compared = 0;
        for y in 0..64 - sy {
            for x in 0..64 - sx {
                assert_eq!(
                    base.pixel(x as u32, y as u32),
                    moved.pixel((x + sx) as u32, (y + sy) as u32),
                    "({dx}, {dy}) at ({x}, {y}): coverage differs under an integer shift",
                );
                compared += 1;
            }
        }
        assert!(compared > 2000, "the comparison must actually have run: {compared}");
    }
}

/// And a *fractional* shift does change it, which is why the key must carry the
/// fraction rather than round it away.
#[test]
fn a_fractional_shift_does_change_the_coverage() {
    let base = drawn(0.0, 0.0);
    let nudged = drawn(0.25, 0.0);
    let differs = (0..64)
        .flat_map(|y| (0..64).map(move |x| (x, y)))
        .any(|(x, y)| base.pixel(x, y) != nudged.pixel(x, y));
    assert!(differs, "a quarter-pixel shift must change coverage, or the premise is wrong");
}

/// The same, for a stroke — glyph outlines are filled, but a cache that
/// generalised to strokes would need this too.
#[test]
fn stroking_is_equivariant_too() {
    let stroke = |dx: f64, dy: f64| {
        let mut canvas = Canvas::filled(64, 64, Color::BLACK);
        canvas.stroke_path(
            &blob(dx, dy),
            Transform::IDENTITY,
            &stage_core::Stroke::new(Abs::pt(1.7)),
            &Paint::solid(Color::WHITE),
            None,
        );
        canvas
    };
    let base = stroke(0.0, 0.0);
    let moved = stroke(4.0, 6.0);
    for y in 0..58 {
        for x in 0..60 {
            assert_eq!(base.pixel(x, y), moved.pixel(x + 4, y + 6), "stroke at ({x}, {y})");
        }
    }
}

/// A guard on the size the mask would have to be: a glyph's coverage must not
/// depend on where the canvas edge is.
#[test]
fn coverage_does_not_depend_on_the_canvas_size() {
    let small = {
        let mut canvas = Canvas::filled(32, 32, Color::BLACK);
        canvas.fill_path(&blob(0.0, 0.0), Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
        canvas
    };
    let large = drawn(0.0, 0.0);
    for y in 0..32 {
        for x in 0..32 {
            assert_eq!(small.pixel(x, y), large.pixel(x, y), "at ({x}, {y})");
        }
    }
}

/// The test shape is actually a shape, so the comparisons above are about
/// something.
#[test]
fn the_shape_has_area_to_compare() {
    let bounds = blob(0.0, 0.0).control_bounds();
    assert!(bounds.width() > Abs::pt(5.0), "the test shape must be a shape");
    assert!(bounds.height() > Abs::pt(5.0), "the test shape must be a shape");
    assert_ne!(Size::new(bounds.width(), bounds.height()), Size::new(Abs::ZERO, Abs::ZERO));
}

/// Equivariance holds for a polygon and fails for the curves it came from.
///
/// The first half restates what the tests above establish. The second is the
/// one that matters: the *same curve*, flattened under two transforms that
/// differ by a whole number of pixels, need not give the same polygon. If this
/// test ever starts reporting that it does, `Path::flatten` has been made
/// translation-invariant and the note in ADR-0005 about a latent panning
/// artefact can be closed.
#[test]
fn equivariance_is_about_a_polygon_not_about_a_curve() {
    // A curve at a realistic device size and a realistic device position: a
    // glyph of a 20pt font, a thousand units to the em, most of the way across
    // a 1920-pixel frame.
    let outline = blob(0.0, 0.0);
    let scale = Transform::uniform_scale(20.0 / 1000.0 * 40.0);
    let near = Transform::translate(Abs::pt(11.37), Abs::pt(9.61)).pre_concat(scale);
    let far = Transform::translate(Abs::pt(891.37), Abs::pt(509.61)).pre_concat(scale);

    let tolerance = 0.1;
    let a = outline.flatten(near, tolerance);
    let b = outline.flatten(far, tolerance);

    let points = |cs: &[stage_core::path::Contour]| -> Vec<[f64; 2]> {
        cs.iter().flat_map(|c| c.points.iter().copied()).collect()
    };
    let (pa, pb) = (points(&a), points(&b));

    // Same shape, so the same number of contours -- subdivision is the only
    // thing that can differ, and it differs by position, not by shape.
    assert_eq!(a.len(), b.len(), "the same outline must give the same contours");

    // The interesting assertion: the polygons are the same length only by
    // luck, and their points are not the same shifted. Reported rather than
    // demanded either way, because which of the two it is depends on the
    // outline -- what must never be assumed is that they agree.
    let shift = [880.0, 500.0];
    let matched = pa.len() == pb.len()
        && pa.iter().zip(&pb).all(|(p, q)| (0..2).all(|axis| p[axis] + shift[axis] == q[axis]));
    eprintln!(
        "flattened near: {} points; far: {} points; identical under an exact shift: {matched}",
        pa.len(),
        pb.len()
    );
    assert!(
        !matched,
        "flattening has become translation-invariant. That is an improvement, not a failure: a curve no longer changes shape as the camera pans. Close the TODO(DESIGN) in ADR-0005 about that artefact, and note that a glyph mask could now be keyed on its sub-pixel offset alone -- which would let one mask serve every position a letter appears at, rather than one per position."
    );

    // And the consequence, which is the thing a mask cache would have got
    // wrong: coverage differs. Drawn at the same place on the canvas, via the
    // two transforms, the two flattenings need not agree.
    let mut canvas_a = Canvas::filled(64, 64, Color::BLACK);
    canvas_a.fill_path(&outline, near, &Paint::solid(Color::WHITE), None);
    let mut canvas_b = Canvas::filled(64, 64, Color::BLACK);
    canvas_b.fill_path(
        &outline,
        Transform::translate(Abs::pt(-880.0), Abs::pt(-500.0)).pre_concat(far),
        &Paint::solid(Color::WHITE),
        None,
    );
    let differing = canvas_a.pixels().iter().zip(canvas_b.pixels()).filter(|(p, q)| p != q).count();
    eprintln!("drawing the same curve via a near and a far transform: {differing} pixels differ");
}
