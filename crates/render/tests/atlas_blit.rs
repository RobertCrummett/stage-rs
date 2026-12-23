//! The atlas draw path must agree with the direct draw path, **exactly**.
//!
//! ADR-0005 makes the atlas a *cache*: outlines stay in the scene, so the atlas
//! can be cleared, shrunk or bypassed entirely. That promise is only worth
//! anything if both paths produce the same pixels.
//!
//! This file used to allow a tolerance of two levels per channel, because the
//! mask stored coverage as `u8` where a direct fill carries `f32`. That
//! tolerance was the reason the cache could not be switched on: two levels per
//! channel over every glyph on a slide is a visible change in the weight of
//! text, and it would have moved every committed reference image. Masks now
//! carry `f32` coverage and the exact fractional offset, and the assertion here
//! is equality — if a future change reintroduces quantization anywhere on this
//! path, these tests fail rather than drift.

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Transform};
use stage_render::glyph_atlas::TOLERANCE;
use stage_render::{Canvas, Clip, GlyphAtlas, GlyphKey, GlyphMask};

/// A shape with curves, corners and a counter, so the comparison exercises
/// partial coverage rather than a rectangle's clean edges.
fn glyph_like() -> Path {
    let mut b = Path::builder();
    // Outer ring.
    b.move_to(Point::new(Abs::pt(500.0), Abs::pt(-900.0)));
    b.cubic_to(
        Point::new(Abs::pt(900.0), Abs::pt(-900.0)),
        Point::new(Abs::pt(900.0), Abs::pt(-100.0)),
        Point::new(Abs::pt(500.0), Abs::pt(-100.0)),
    );
    b.cubic_to(
        Point::new(Abs::pt(100.0), Abs::pt(-100.0)),
        Point::new(Abs::pt(100.0), Abs::pt(-900.0)),
        Point::new(Abs::pt(500.0), Abs::pt(-900.0)),
    );
    b.close();
    // Counter, wound the other way so non-zero cuts it out.
    b.move_to(Point::new(Abs::pt(500.0), Abs::pt(-700.0)));
    b.cubic_to(
        Point::new(Abs::pt(300.0), Abs::pt(-700.0)),
        Point::new(Abs::pt(300.0), Abs::pt(-300.0)),
        Point::new(Abs::pt(500.0), Abs::pt(-300.0)),
    );
    b.cubic_to(
        Point::new(Abs::pt(700.0), Abs::pt(-300.0)),
        Point::new(Abs::pt(700.0), Abs::pt(-700.0)),
        Point::new(Abs::pt(500.0), Abs::pt(-700.0)),
    );
    b.close();
    b.finish()
}

const UPEM: u16 = 1000;

/// The transform that places the outline on the canvas at a device size.
fn placement(ppem: f64, at: Point) -> Transform {
    Transform::translate(at.x, at.y).pre_concat(Transform::uniform_scale(ppem / f64::from(UPEM)))
}

/// Draws the outline directly, the way the renderer does without a cache.
fn direct(ppem: f64, at: Point, color: Color, clip: Option<&Clip>) -> Canvas {
    let mut canvas = Canvas::filled(160, 160, Color::BLACK);
    canvas.fill_path(&glyph_like(), placement(ppem, at), &Paint::solid(color), clip);
    canvas
}

/// Draws the same outline through a rasterized mask.
fn via_mask(ppem: f64, at: Point, color: Color, clip: Option<&Clip>) -> Canvas {
    let mut canvas = Canvas::filled(160, 160, Color::BLACK);
    let mask = GlyphMask::rasterize(&glyph_like(), placement(ppem, at), TOLERANCE);
    canvas.blit_mask(&mask, color, clip);
    canvas
}

/// How many pixels differ at all, and the largest per-channel byte difference.
///
/// The byte difference is reported only to make a failure legible. The
/// assertions are on the count, which is a comparison of the `f32` pixels
/// themselves and so cannot hide a sub-byte drift.
fn compare(a: &Canvas, b: &Canvas) -> (usize, u8) {
    let mut differing = 0usize;
    let mut worst = 0u8;
    for (p, q) in a.pixels().iter().zip(b.pixels()) {
        if p != q {
            differing += 1;
            let (x, y) = (p.to_rgba8(), q.to_rgba8());
            worst = worst.max((0..4).map(|i| x[i].abs_diff(y[i])).max().unwrap_or(0));
        }
    }
    (differing, worst)
}

/// Asserts two canvases are the same pixel for pixel, bit for bit.
///
/// Also asserts that they are not both blank. An equality test between two
/// empty canvases passes for the wrong reason, and that is exactly the shape of
/// vacuous assertion this suite has been caught making before.
fn identical(a: &Canvas, b: &Canvas, what: &str) {
    let (differing, worst) = compare(a, b);
    assert_eq!(differing, 0, "{what}: {differing} pixels differ, worst {worst}/255");
    assert!(ink(a) > 0, "{what}: nothing was drawn, so this compared two blanks");
}

/// Pixels that are not the black the canvas started as.
fn ink(canvas: &Canvas) -> usize {
    canvas.pixels().iter().filter(|p| **p != Color::BLACK).count()
}

#[test]
fn the_mask_path_matches_the_direct_path_exactly() {
    for ppem in [24.0, 48.0, 96.0] {
        let at = Point::new(Abs::pt(30.0), Abs::pt(120.0));
        identical(
            &direct(ppem, at, Color::WHITE, None),
            &via_mask(ppem, at, Color::WHITE, None),
            &format!("{ppem}ppem"),
        );
    }
}

/// The case the exact key exists for: a glyph whose origin has a fraction in
/// *both* axes. The quantized design bucketed x and rounded y, so this is
/// precisely where it moved pixels.
#[test]
fn a_fractional_origin_in_both_axes_still_matches_exactly() {
    for (dx, dy) in [(0.5, 0.5), (0.25, 0.75), (0.1, 0.9), (0.999, 0.001)] {
        let at = Point::new(Abs::pt(30.0 + dx), Abs::pt(120.0 + dy));
        identical(
            &direct(48.0, at, Color::WHITE, None),
            &via_mask(48.0, at, Color::WHITE, None),
            &format!("origin +({dx}, {dy})"),
        );
    }
}

/// A size that is nothing like a ladder rung. Under the old design this was
/// snapped to within 9% and could not have matched.
#[test]
fn an_arbitrary_device_size_matches_exactly() {
    for ppem in [17.3, 41.9, 63.001, 88.75] {
        let at = Point::new(Abs::pt(20.0), Abs::pt(130.0));
        identical(
            &direct(ppem, at, Color::WHITE, None),
            &via_mask(ppem, at, Color::WHITE, None),
            &format!("{ppem}ppem"),
        );
    }
}

#[test]
fn a_partially_transparent_colour_composites_identically() {
    // The blend is `color.fade(cov).over(dst)` in both paths. If blit_mask
    // premultiplied, or gated coverage instead of scaling it, this is where it
    // would show.
    let at = Point::new(Abs::pt(30.0), Abs::pt(120.0));
    let colour = Color::rgba(255, 120, 60, 128);
    identical(&direct(64.0, at, colour, None), &via_mask(64.0, at, colour, None), "translucent");
}

/// An opaque fill takes `fill_contours`' run-writing fast path, which writes
/// the colour straight in rather than blending it. The blit has no such path,
/// so this is where the two would diverge if `fade(1.0).over(dst)` were not
/// exactly the colour.
#[test]
fn an_opaque_fill_matches_despite_the_direct_paths_run_optimisation() {
    let at = Point::new(Abs::pt(10.0), Abs::pt(150.0));
    identical(
        &direct(120.0, at, Color::WHITE, None),
        &via_mask(120.0, at, Color::WHITE, None),
        "opaque run",
    );
}

#[test]
fn clipping_applies_to_both_paths_the_same_way() {
    // The clip mask must multiply coverage, not gate it, or the clip's own
    // antialiased edge turns hard.
    let at = Point::new(Abs::pt(30.0), Abs::pt(120.0));
    // At 64ppem from x=30 the shape spans roughly x 43..81, y 62..114 -- the
    // curve peaks well inside its control points, so a clip has to be tighter
    // than the control hull to cut anything. The first rect tried here
    // contained the glyph entirely and the sanity check below caught it.
    let clip = Clip::rect(Rect::from_corners(
        Point::new(Abs::pt(50.0), Abs::pt(70.0)),
        Point::new(Abs::pt(72.0), Abs::pt(100.0)),
    ));
    let a = direct(64.0, at, Color::WHITE, Some(&clip));
    identical(&a, &via_mask(64.0, at, Color::WHITE, Some(&clip)), "clipped");

    // And the clip actually did something, so this is not comparing two blanks.
    let unclipped = direct(64.0, at, Color::WHITE, None);
    assert_ne!(compare(&a, &unclipped).0, 0, "the clip should have removed ink");
}

#[test]
fn a_glyph_off_the_canvas_edge_is_clipped_not_wrapped() {
    // The failure mode this guards is an index computed from a negative origin
    // wrapping into a valid row and painting a stripe on the wrong line.
    // At 64ppem the shape sits about x+13..x+51 and y-58..y-6 from its origin,
    // so these four origins put it *across* each edge of a 160x160 canvas
    // rather than beyond it. An earlier version of this test used origins that
    // were simply far outside, and four of its five cases compared two blank
    // canvases while appearing to check something.
    for (at, edge) in [
        (Point::new(Abs::pt(-30.0), Abs::pt(80.0)), "left"),
        (Point::new(Abs::pt(130.0), Abs::pt(80.0)), "right"),
        (Point::new(Abs::pt(40.0), Abs::pt(30.0)), "top"),
        (Point::new(Abs::pt(40.0), Abs::pt(190.0)), "bottom"),
        // Fractional *and* negative, where `floor` and `trunc` disagree.
        (Point::new(Abs::pt(-30.5), Abs::pt(30.25)), "top left, fractional"),
    ] {
        let a = direct(64.0, at, Color::WHITE, None);
        let b = via_mask(64.0, at, Color::WHITE, None);
        let (differing, worst) = compare(&a, &b);
        assert_eq!(differing, 0, "across the {edge}: {differing} pixels differ, worst {worst}/255");
        // Every one of them must straddle, or it is testing nothing.
        assert!(ink(&a) > 0, "across the {edge}: the glyph missed the canvas entirely");
    }
}

#[test]
fn a_fully_offscreen_glyph_draws_nothing() {
    let blank = Canvas::filled(160, 160, Color::BLACK);
    let far = Point::new(Abs::pt(-5000.0), Abs::pt(-5000.0));
    // Deliberately not `identical`: here two blanks are the correct answer.
    assert_eq!(compare(&via_mask(64.0, far, Color::WHITE, None), &blank).0, 0);
}

#[test]
fn subpixel_positions_shift_the_glyph_rather_than_snapping_it() {
    // If the fractional origin were dropped, every sub-pixel step would give
    // byte-identical output and inter-word spacing would quantise. A tenth of a
    // pixel is far below the quarter the old buckets could resolve.
    let base = via_mask(48.0, Point::new(Abs::pt(30.0), Abs::pt(120.0)), Color::WHITE, None);
    for step in [0.1, 0.25, 0.5] {
        let shifted =
            via_mask(48.0, Point::new(Abs::pt(30.0 + step), Abs::pt(120.0)), Color::WHITE, None);
        assert_ne!(compare(&base, &shifted).0, 0, "a {step}px shift must change the pixels");
    }
    // And vertically, which the old design could not express at all.
    let down = via_mask(48.0, Point::new(Abs::pt(30.0), Abs::pt(120.25)), Color::WHITE, None);
    assert_ne!(compare(&base, &down).0, 0, "a quarter-pixel drop must change the pixels");
}

#[test]
fn drawing_through_the_atlas_twice_is_identical() {
    // A cached mask and a freshly rasterized one must be the same object, or
    // the second frame of an animation would differ from the first.
    let mut atlas = GlyphAtlas::new();
    let device = placement(48.0, Point::new(Abs::pt(30.0), Abs::pt(120.0)));
    let key = GlyphKey::new(1, 7, device);

    let build = |budget| GlyphMask::rasterize_within(&glyph_like(), device, TOLERANCE, budget);

    atlas.begin_frame();
    atlas.note(key, build);
    atlas.end_frame();
    assert!(atlas.peek(&key).is_none(), "a first sighting must not rasterize");

    atlas.begin_frame();
    atlas.note(key, build);
    atlas.end_frame();
    let cached = atlas.peek(&key).expect("admitted on the second sighting").clone();

    atlas.begin_frame();
    atlas.note(key, |_| panic!("already resident"));
    atlas.end_frame();
    assert_eq!(&cached, atlas.peek(&key).expect("still resident"));
    assert_eq!(Some(cached), build(usize::MAX), "a cached mask must equal a fresh one");
}
