//! Renders a showcase of every Phase 3 primitive and writes a PNG.
//!
//! This is the visual test AGENTS.md §40 asks for. It is an example rather than
//! a unit test because its value is in being *looked at*; the numeric
//! assertions live alongside the rasterizer.
//!
//! Run with: cargo run -p stage-render --example primitives -- out.png

use stage_core::{Abs, Angle, Color, Corners, Point, Rect, Size, Transform};
use stage_render::{Canvas, Clip, FillRule, Grid, LineCap, LineJoin, Paint, Path, Stroke};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "primitives.png".into());
    let mut canvas = Canvas::filled(640, 480, Color::BLACK);

    let cgem = Color::from_hex("#90C5FB").unwrap();
    let gray = Color::from_hex("#797979").unwrap();

    // Plain rectangle.
    canvas.fill_rect(rect(20.0, 20.0, 120.0, 80.0), Transform::IDENTITY, &Paint::solid(cgem));

    // Rounded rectangle, as the decks' title cards use.
    canvas.fill_path(
        &Path::rounded_rect(rect(160.0, 20.0, 120.0, 80.0), Corners::splat(Abs::pt(18.0))),
        Transform::IDENTITY,
        &Paint::solid(Color::WHITE),
        None,
    );

    // Ellipse.
    canvas.fill_path(
        &Path::ellipse(
            Point::new(Abs::pt(360.0), Abs::pt(60.0)),
            Size::new(Abs::pt(60.0), Abs::pt(40.0)),
        ),
        Transform::IDENTITY,
        &Paint::solid(Color::RED),
        None,
    );

    // Rotation about a centre.
    let square = rect(-40.0, -40.0, 80.0, 80.0);
    for (i, angle) in [0.0, 15.0, 30.0, 45.0].into_iter().enumerate() {
        let t = Transform::translate(Abs::pt(500.0 + i as f64 * 12.0), Abs::pt(60.0))
            .pre_concat(Transform::rotate(Angle::deg(angle)));
        canvas.fill_path(
            &Path::rect(square),
            t,
            &Paint::solid(Color::GREEN).with_opacity(0.35),
            None,
        );
    }

    // Alpha compositing stack, mirroring the decks' transparent panels.
    for (i, alpha) in [0.25f32, 0.5, 0.75, 1.0].into_iter().enumerate() {
        canvas.fill_rect(
            rect(20.0 + i as f64 * 70.0, 130.0, 60.0, 60.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE.with_alpha(alpha)),
        );
    }

    // Even-odd versus non-zero: two nested squares, same winding.
    let mut nested = Path::builder();
    for (o, s) in [(0.0, 90.0), (25.0, 40.0)] {
        nested.move_to(Point::new(Abs::pt(o), Abs::pt(o)));
        nested.line_to(Point::new(Abs::pt(o + s), Abs::pt(o)));
        nested.line_to(Point::new(Abs::pt(o + s), Abs::pt(o + s)));
        nested.line_to(Point::new(Abs::pt(o), Abs::pt(o + s)));
        nested.close();
    }
    let nested = nested.finish();
    canvas.fill_path(
        &nested,
        Transform::translate(Abs::pt(320.0), Abs::pt(130.0)),
        &Paint::solid(cgem),
        None,
    );
    canvas.fill_path(
        &nested,
        Transform::translate(Abs::pt(430.0), Abs::pt(130.0)),
        &Paint::solid(cgem).with_fill_rule(FillRule::EvenOdd),
        None,
    );

    // Clipping.
    canvas.fill_path(
        &Path::ellipse(
            Point::new(Abs::pt(560.0), Abs::pt(175.0)),
            Size::new(Abs::pt(50.0), Abs::pt(50.0)),
        ),
        Transform::IDENTITY,
        &Paint::solid(Color::from_hex("#F6906D").unwrap()),
        Some(&Clip::rect(rect(560.0, 130.0, 60.0, 90.0))),
    );

    // Path clipping: a fan of bars seen through a circular clip mask. The
    // circle's own edge must stay antialiased, not become a staircase.
    let lens = Path::ellipse(
        Point::new(Abs::pt(575.0), Abs::pt(285.0)),
        Size::new(Abs::pt(52.0), Abs::pt(40.0)),
    );
    let clip = Clip::rect(rect(0.0, 0.0, 640.0, 480.0)).intersect_path(
        &lens,
        Transform::IDENTITY,
        FillRule::NonZero,
        Grid { width: 640, y_origin: 0, height: 480 },
        0.05,
    );
    for i in 0..14 {
        canvas.fill_rect(
            rect(520.0 + i as f64 * 8.0, 240.0, 4.0, 90.0),
            Transform::IDENTITY,
            &Paint::solid(cgem),
        );
    }
    // Redraw through the clip in a second colour so the boundary is obvious.
    for i in 0..14 {
        canvas.fill_path(
            &Path::rect(rect(520.0 + i as f64 * 8.0, 240.0, 4.0, 90.0)),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );
    }

    // Sub-pixel hairlines: widths below one pixel must not vanish.
    for i in 0..12 {
        let w = 0.1 + i as f64 * 0.15;
        canvas.fill_rect(
            rect(20.0 + i as f64 * 16.0, 240.0, w, 90.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
    }

    // A fan of thin rotated bars, which is where scanline rasterizers usually
    // show seams or dropouts if span accumulation is wrong.
    for i in 0..24 {
        let t = Transform::translate(Abs::pt(420.0), Abs::pt(285.0))
            .pre_concat(Transform::rotate(Angle::deg(i as f64 * 7.5)));
        canvas.fill_path(&Path::rect(rect(0.0, -0.8, 70.0, 1.6)), t, &Paint::solid(gray), None);
    }

    // --- strokes ---------------------------------------------------------
    // Joins: miter, round, bevel, and a miter sharp enough to hit its limit.
    let mut corner = Path::builder();
    corner.move_to(Point::new(Abs::pt(0.0), Abs::pt(60.0)));
    corner.line_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)));
    corner.line_to(Point::new(Abs::pt(50.0), Abs::pt(0.0)));
    let corner = corner.finish();

    for (i, join) in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel].into_iter().enumerate() {
        canvas.stroke_path(
            &corner,
            Transform::translate(Abs::pt(40.0 + i as f64 * 90.0), Abs::pt(370.0)),
            &Stroke::new(Abs::pt(12.0)).with_join(join),
            &Paint::solid(cgem),
            None,
        );
    }

    // A sharp corner at two miter limits: one spikes, one degrades to a bevel.
    let mut spike = Path::builder();
    spike.move_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)));
    spike.line_to(Point::new(Abs::pt(60.0), Abs::pt(10.0)));
    spike.line_to(Point::new(Abs::pt(0.0), Abs::pt(20.0)));
    let spike = spike.finish();
    for (i, limit) in [20.0, 2.0].into_iter().enumerate() {
        canvas.stroke_path(
            &spike,
            Transform::translate(Abs::pt(320.0), Abs::pt(370.0 + i as f64 * 45.0)),
            &Stroke::new(Abs::pt(8.0)).with_miter_limit(limit),
            &Paint::solid(Color::WHITE),
            None,
        );
    }

    // Caps, drawn over a hairline so the extension past the endpoint is visible.
    let seg =
        Path::line(Point::new(Abs::pt(0.0), Abs::pt(0.0)), Point::new(Abs::pt(70.0), Abs::pt(0.0)));
    for (i, cap) in [LineCap::Butt, LineCap::Square, LineCap::Round].into_iter().enumerate() {
        let at = Transform::translate(Abs::pt(430.0), Abs::pt(370.0 + i as f64 * 34.0));
        canvas.stroke_path(
            &seg,
            at,
            &Stroke::new(Abs::pt(16.0)).with_cap(cap),
            &Paint::solid(gray),
            None,
        );
        canvas.stroke_path(&seg, at, &Stroke::new(Abs::pt(1.0)), &Paint::solid(Color::RED), None);
    }

    // A stroked curve: joins along a flattened ellipse must not show facets.
    canvas.stroke_path(
        &Path::ellipse(
            Point::new(Abs::pt(575.0), Abs::pt(415.0)),
            Size::new(Abs::pt(48.0), Abs::pt(30.0)),
        ),
        Transform::IDENTITY,
        &Stroke::new(Abs::pt(5.0)).with_join(LineJoin::Round),
        &Paint::solid(Color::from_hex("#F6906D").unwrap()),
        None,
    );

    // Transparent stroke over itself: overlaps must not darken at the join.
    let mut zig = Path::builder();
    zig.move_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)));
    zig.line_to(Point::new(Abs::pt(40.0), Abs::pt(40.0)));
    zig.line_to(Point::new(Abs::pt(80.0), Abs::pt(0.0)));
    zig.line_to(Point::new(Abs::pt(120.0), Abs::pt(40.0)));
    canvas.stroke_path(
        &zig.finish(),
        Transform::translate(Abs::pt(40.0), Abs::pt(430.0)),
        &Stroke::new(Abs::pt(14.0)).with_join(LineJoin::Miter),
        &Paint::solid(Color::WHITE.with_alpha(0.45)),
        None,
    );

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png =
        stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).expect("encode");
    std::fs::write(&path, png).expect("write");
    println!("wrote {path} ({}x{})", canvas.width(), canvas.height());
}
