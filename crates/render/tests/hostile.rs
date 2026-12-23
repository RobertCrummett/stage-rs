//! What the rasterizer does when it is handed nonsense.
//!
//! §34 says a malformed presentation must never crash if a useful diagnostic
//! can be produced, and the rasterizer's version of that promise is stronger,
//! because it has nothing to report *to*: it is below the diagnostics layer, on
//! a band thread, inside a frame loop. Its whole contract for bad input is
//! **return, and leave finite pixels behind**. A panic there takes a band
//! thread with it (`scene_render::fold`'s reason for existing); an infinity or
//! a NaN in the canvas survives compositing, reaches the quantiser, and comes
//! out as a wrong colour a long way from whatever produced it.
//!
//! So this file asserts almost nothing about *what* is drawn. It is a
//! cross-product — every transform against every path against every canvas —
//! and the assertion is that each call comes back and the canvas is still
//! numbers. Tests that check a picture live in `golden.rs` and `pipeline.rs`;
//! this one checks that there is a picture at all.
//!
//! The inputs are not imaginary. A NaN transform is what a camera produces from
//! a zero-size viewport, a singular one is a group scaled to nothing, a
//! thousandfold scale is §18's zoom at its limit, and a band with a large
//! `y_origin` is what every frame above the first is made of.

use stage_core::{Abs, Angle, Color, Point, Rect, Size, Transform};
use stage_render::{
    Canvas, ClipMask, FillRule, GlyphMask, Grid, LineCap, LineJoin, Paint, Path, PathBuilder,
    Stroke, Texture,
};

/// Transforms that are each a real thing something upstream can produce.
fn transforms() -> Vec<(&'static str, Transform)> {
    vec![
        ("identity", Transform::IDENTITY),
        ("a billionth", Transform::uniform_scale(1e-9)),
        ("a billionfold", Transform::uniform_scale(1e9)),
        ("NaN scale", Transform::uniform_scale(f64::NAN)),
        ("NaN translation", Transform::translate(Abs::pt(f64::NAN), Abs::pt(3.0))),
        ("infinite", Transform::translate(Abs::pt(f64::INFINITY), Abs::ZERO)),
        ("negative infinite", Transform::translate(Abs::ZERO, Abs::pt(f64::NEG_INFINITY))),
        // Both axes collapsed, and one: a group scaled to nothing, and a figure
        // whose height layout resolved to zero.
        ("singular", Transform::scale(0.0, 0.0)),
        ("flat", Transform::scale(1.0, 0.0)),
        ("mirrored", Transform::scale(-1.0, 1.0)),
        (
            "rotated and mirrored",
            Transform::rotate(Angle::deg(37.0)).pre_concat(Transform::scale(-2.0, 1.0)),
        ),
    ]
}

/// Paths that break a different assumption each.
fn paths() -> Vec<(&'static str, Path)> {
    vec![
        ("empty", Path::new()),
        ("a single point", {
            let mut b = PathBuilder::new();
            b.move_to(Point::new(Abs::pt(4.0), Abs::pt(4.0)));
            b.finish()
        }),
        ("a closed zero-length subpath", {
            let mut b = PathBuilder::new();
            b.move_to(Point::new(Abs::pt(4.0), Abs::pt(4.0)));
            b.line_to(Point::new(Abs::pt(4.0), Abs::pt(4.0)));
            b.close();
            b.finish()
        }),
        ("NaN coordinates", {
            let mut b = PathBuilder::new();
            b.move_to(Point::new(Abs::pt(f64::NAN), Abs::pt(1.0)));
            b.line_to(Point::new(Abs::pt(20.0), Abs::pt(f64::INFINITY)));
            b.line_to(Point::new(Abs::pt(3.0), Abs::pt(30.0)));
            b.close();
            b.finish()
        }),
        ("a curve that flattens to the cap", {
            // Wang's formula asks for far more than `MAX_SEGMENTS` here, which
            // is the case the clamp exists for.
            let mut b = PathBuilder::new();
            b.move_to(Point::ZERO);
            b.cubic_to(
                Point::new(Abs::pt(1e6), Abs::pt(-1e6)),
                Point::new(Abs::pt(-1e6), Abs::pt(1e6)),
                Point::new(Abs::pt(40.0), Abs::pt(40.0)),
            );
            b.close();
            b.finish()
        }),
        ("self-intersecting", {
            // A pentagram: every edge crosses two others, so the two fill rules
            // disagree about the middle and the winding number is not in
            // {0, 1}.
            let mut b = PathBuilder::new();
            let centre = 32.0;
            for step in 0..5 {
                let angle = std::f64::consts::TAU * f64::from(step) * 2.0 / 5.0;
                let p = Point::new(
                    Abs::pt(centre + 28.0 * angle.cos()),
                    Abs::pt(centre + 28.0 * angle.sin()),
                );
                if step == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
            b.close();
            b.finish()
        }),
    ]
}

/// Canvases, including the two shapes a window really produces.
fn canvases() -> Vec<(&'static str, Canvas)> {
    vec![
        // Minimised on Windows: a client area of nothing.
        ("0x0", Canvas::new(0, 0)),
        ("0x16", Canvas::new(0, 16)),
        ("16x0", Canvas::new(16, 0)),
        ("1x1", Canvas::new(1, 1)),
        ("64x64", Canvas::filled(64, 64, Color::BLACK)),
        // Every band of a threaded frame but the first, and the source of a
        // whole class of arithmetic that is the identity on a whole canvas.
        ("a high band", Canvas::band(64, 1_000_000, 8, stage_render::raster::DEFAULT_TOLERANCE)),
    ]
}

/// The property. Not "the right pixels" — only that they are still numbers.
#[track_caller]
fn finite(canvas: &Canvas, what: &str) {
    for (index, pixel) in canvas.pixels().iter().enumerate() {
        assert!(
            pixel.r.is_finite()
                && pixel.g.is_finite()
                && pixel.b.is_finite()
                && pixel.a.is_finite(),
            "{what}: pixel {index} is {pixel:?}"
        );
    }
}

fn grid_of(canvas: &Canvas) -> Grid {
    Grid { width: canvas.width(), y_origin: canvas.y_origin(), height: canvas.height() }
}

fn a_texture() -> Texture {
    // Four pixels, one of them transparent, so sampling has something to
    // interpolate and an alpha that is not one.
    Texture::from_rgba8(2, 2, &[255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 9, 9, 9, 0])
        .expect("a 2x2 texture")
}

#[test]
fn filling_survives_every_combination() {
    let paint = Paint::solid(Color::new(1.0, 0.5, 0.25, 0.75));
    for (canvas_name, mut canvas) in canvases() {
        for (transform_name, transform) in transforms() {
            for (path_name, path) in paths() {
                canvas.fill_path(&path, transform, &paint, None);
                finite(&canvas, &format!("fill {path_name} / {transform_name} / {canvas_name}"));
            }
        }
    }
}

#[test]
fn stroking_survives_every_combination() {
    // Zero and negative are refused by `stroke_path`; the other two are the
    // ones that reach the stamp generator. A round cap and a round join are
    // included because they are what turn a width into arc segments, which is
    // where an unbounded width would become unbounded work.
    let widths = [0.0, -1.0, 1e-9, 1.0, 1e9, f64::NAN];
    let paint = Paint::solid(Color::WHITE);
    for (canvas_name, mut canvas) in canvases() {
        for (transform_name, transform) in transforms() {
            for (path_name, path) in paths() {
                for width in widths {
                    let stroke = Stroke::new(Abs::pt(width))
                        .with_cap(LineCap::Round)
                        .with_join(LineJoin::Round);
                    canvas.stroke_path(&path, transform, &stroke, &paint, None);
                    finite(
                        &canvas,
                        &format!(
                            "stroke {width} of {path_name} / {transform_name} / {canvas_name}"
                        ),
                    );
                }
            }
        }
    }
}

#[test]
fn drawing_an_image_survives_every_combination() {
    let texture = a_texture();
    // Whole, empty, inverted, and one reaching past the texture: all four are
    // shapes a crop can take, and `unit_rect` is the only one that is normal.
    let sources = [
        ("whole", texture.unit_rect()),
        ("empty", Rect::ZERO),
        (
            "inverted",
            Rect::from_corners(
                Point::new(Abs::pt(2.0), Abs::pt(2.0)),
                Point::new(Abs::pt(0.0), Abs::pt(0.0)),
            ),
        ),
        (
            "past the edge",
            Rect::from_corners(
                Point::new(Abs::pt(-50.0), Abs::pt(-50.0)),
                Point::new(Abs::pt(500.0), Abs::pt(500.0)),
            ),
        ),
        (
            "NaN",
            Rect::from_corners(
                Point::new(Abs::pt(f64::NAN), Abs::ZERO),
                Point::new(Abs::pt(2.0), Abs::pt(f64::NAN)),
            ),
        ),
    ];
    for (canvas_name, mut canvas) in canvases() {
        for (transform_name, transform) in transforms() {
            for (source_name, source) in sources {
                for opacity in [-1.0, 0.0, 0.5, 1.0, f32::NAN] {
                    canvas.draw_image_region(&texture, source, transform, opacity, None);
                    finite(
                        &canvas,
                        &format!("image {source_name} / {transform_name} / {canvas_name}"),
                    );
                }
            }
        }
    }
}

#[test]
fn clip_masks_survive_every_combination() {
    for (canvas_name, canvas) in canvases() {
        let grid = grid_of(&canvas);
        for (transform_name, transform) in transforms() {
            for (path_name, path) in paths() {
                for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                    let mask = ClipMask::from_path(&path, transform, rule, grid, 0.1);
                    let (width, height) = mask.size();
                    assert_eq!(
                        (width, height),
                        (grid.width, grid.height),
                        "a mask must cover the grid it was asked for"
                    );
                    // Coverage is multiplied into a colour, so a NaN here is a
                    // NaN in the frame; and it is read at absolute device rows,
                    // which for a band are not rows from zero.
                    for y in 0..height {
                        for x in 0..width {
                            let coverage = mask.coverage_at(x, grid.y_origin + y);
                            assert!(
                                coverage.is_finite() && (0.0..=1.0).contains(&coverage),
                                "clip {path_name} / {transform_name} / {canvas_name}: \
                                 coverage at ({x}, {y}) is {coverage}"
                            );
                        }
                    }
                    // And asking outside it answers rather than indexing.
                    assert_eq!(mask.coverage_at(u32::MAX, 0), 0.0);
                    assert_eq!(mask.coverage_at(0, u32::MAX), 0.0);
                }
            }
        }
    }
}

#[test]
fn glyph_masks_survive_every_combination_and_stay_inside_the_budget() {
    // A quarter of a megabyte, which the billionfold scale is several orders of
    // magnitude past: a 40-unit outline at 1e9 is 4e10 pixels across, and
    // allocating that before checking is what `rasterize_within` exists to
    // avoid. The refusal is the expected answer here, not a failure.
    const BUDGET: usize = 256 * 1024;
    let mut canvas = Canvas::filled(64, 64, Color::BLACK);
    for (transform_name, transform) in transforms() {
        for (path_name, path) in paths() {
            let what = format!("glyph {path_name} / {transform_name}");
            let Some(mask) = GlyphMask::rasterize_within(&path, transform, 0.1, BUDGET) else {
                continue;
            };
            assert!(mask.bytes() <= BUDGET, "{what}: {} bytes past the budget", mask.bytes());
            for &coverage in mask.coverage() {
                assert!(coverage.is_finite() && (0.0..=1.0).contains(&coverage), "{what}");
            }
            canvas.blit_mask(&mask, Color::WHITE, None);
            finite(&canvas, &what);
        }
    }
}

/// Every glyph in the table, at a zoom that makes each one gigantic, must cost
/// nothing.
///
/// The bound is on the *arithmetic*, before the buffer is asked for, so this
/// finishes immediately rather than after a few hundred gigabytes of
/// allocation. It is here rather than in the unit tests because it is the one
/// assertion in this file about work rather than about output.
#[test]
fn a_glyph_the_camera_has_blown_up_is_refused_rather_than_allocated() {
    let outline =
        Path::rect(Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(6.0), Abs::pt(6.0))));
    for zoom in [1e3, 1e6, 1e9, 1e18] {
        assert!(
            GlyphMask::rasterize_within(&outline, Transform::uniform_scale(zoom), 0.1, 4096)
                .is_none(),
            "a {zoom}x glyph was not refused"
        );
    }
}

/// Bands at sizes that do not divide evenly, including none at all.
///
/// `fit_frame` divided the height by the band count and then divided by the
/// result: a frame of no rows made the second division a division by zero, and
/// a minimised window is a frame of no rows.
#[test]
fn a_frame_of_any_height_bands_and_writes_out() {
    for height in [0u32, 1, 15, 16, 17, 31, 33, 64, 1079, 1080] {
        for threads in [1usize, 3, 8, 20] {
            let mut bands = stage_render::Bands::new();
            bands.fit_frame(97, height, threads, stage_render::raster::DEFAULT_TOLERANCE);
            bands.clear(Color::rgb(10, 20, 30));

            let mut out = vec![0xABu8; (97 * height * 4) as usize];
            bands.write_bgra8_into(&mut out);
            assert!(
                !out.contains(&0xAB),
                "{height} rows over {threads} threads left part of the frame unwritten"
            );
            assert_eq!(bands.to_pixels().len(), (97 * height) as usize);
            // Reading a row nobody holds answers rather than panicking.
            assert_eq!(bands.pixel(0, height), Color::TRANSPARENT);
            assert_eq!(bands.pixel(u32::MAX, 0), Color::TRANSPARENT);
        }
    }
}
