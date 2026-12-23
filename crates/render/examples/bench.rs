//! Frame-time measurements for the software rasterizer.
//!
//! AGENTS.md §68: "Use real measurements. Do not optimize based on intuition."
//! This exists so that claim can be made honestly.
//!
//! Run with: cargo run --release -p stage-render --example bench

use stage_core::{Abs, Angle, Color, Corners, Path, Point, Rect, Size, Stroke, Transform};
use stage_render::{Canvas, Clip, FillRule, Grid, Paint, Texture};
use stage_scene::{Scene, Shape};
use std::time::Instant;

/// The reference decks' page, at 1080p.
const W: u32 = 1920;
const H: u32 = 1080;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

/// Times a closure that draws into a reused canvas.
///
/// Reuse matters: allocating a fresh 33 MB canvas per iteration measures page
/// faults, not rendering. A real frame loop clears and redraws one buffer.
fn frame(label: &str, iterations: u32, mut f: impl FnMut(&mut Canvas)) -> f64 {
    let mut canvas = Canvas::filled(W, H, Color::BLACK);
    f(&mut canvas);
    let start = Instant::now();
    for _ in 0..iterations {
        canvas.clear(Color::BLACK);
        f(&mut canvas);
        std::hint::black_box(canvas.pixel(0, 0));
    }
    let per_call = start.elapsed().as_secs_f64() / f64::from(iterations);
    let budget = per_call / (1.0 / 60.0) * 100.0;
    println!("  {label:<44} {:>9.3} ms  {budget:>6.1}% of a 60fps frame", per_call * 1000.0);
    per_call
}

fn time<T>(label: &str, iterations: u32, mut f: impl FnMut() -> T) -> f64 {
    // One warm-up pass, so the first-touch page faults on a fresh canvas do not
    // land in the measurement.
    std::hint::black_box(f());
    let start = Instant::now();
    for _ in 0..iterations {
        std::hint::black_box(f());
    }
    let per_call = start.elapsed().as_secs_f64() / f64::from(iterations);
    let budget = per_call / (1.0 / 60.0) * 100.0;
    println!("  {label:<44} {:>9.3} ms  {budget:>6.1}% of a 60fps frame", per_call * 1000.0);
    per_call
}

fn main() {
    println!("canvas {W}x{H}\n");

    println!("baseline");
    time("allocate a fresh canvas", 50, || Canvas::filled(W, H, Color::BLACK));
    frame("clear only", 100, |_| {});

    println!("\nfills");
    let big = Path::rect(rect(0.0, 0.0, 1900.0, 1060.0));
    frame("one full-screen rectangle", 50, |c| {
        c.fill_path(&big, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
    });

    let circle = Path::ellipse(Point::ZERO, Size::new(Abs::pt(40.0), Abs::pt(40.0)));
    frame("500 small ellipses", 20, |c| {
        for i in 0..500 {
            let t = Transform::translate(
                Abs::pt(f64::from(i % 25) * 76.0 + 40.0),
                Abs::pt(f64::from(i / 25) * 52.0 + 40.0),
            );
            c.fill_path(&circle, t, &Paint::solid(Color::WHITE), None);
        }
    });

    let rounded = Path::rounded_rect(rect(0.0, 0.0, 200.0, 120.0), Corners::splat(Abs::pt(20.0)));
    frame("200 rounded rectangles, 50% alpha", 20, |c| {
        for i in 0..200 {
            let t = Transform::translate(
                Abs::pt(f64::from(i % 20) * 90.0),
                Abs::pt(f64::from(i / 20) * 100.0),
            );
            c.fill_path(&rounded, t, &Paint::solid(Color::WHITE.with_alpha(0.5)), None);
        }
    });

    println!("\nstrokes");
    let zig = {
        let mut b = Path::builder();
        b.move_to(Point::ZERO);
        for i in 0..40 {
            b.line_to(Point::new(Abs::pt(f64::from(i) * 45.0), Abs::pt(f64::from(i % 2) * 300.0)));
        }
        b.finish()
    };
    frame("40-segment polyline, 8pt stroke", 50, |c| {
        c.stroke_path(
            &zig,
            Transform::IDENTITY,
            &Stroke::new(Abs::pt(8.0)),
            &Paint::solid(Color::WHITE),
            None,
        );
    });

    println!("\nclipping");
    let lens = Path::ellipse(
        Point::new(Abs::pt(960.0), Abs::pt(540.0)),
        Size::new(Abs::pt(400.0), Abs::pt(300.0)),
    );
    time("build a full-canvas clip mask", 20, || {
        Clip::rect(rect(0.0, 0.0, f64::from(W), f64::from(H))).intersect_path(
            &lens,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: W, y_origin: 0, height: H },
            0.1,
        )
    });
    let clip = Clip::rect(rect(0.0, 0.0, f64::from(W), f64::from(H))).intersect_path(
        &lens,
        Transform::IDENTITY,
        FillRule::NonZero,
        Grid { width: W, y_origin: 0, height: H },
        0.1,
    );
    frame("full-screen fill through a clip mask", 20, |c| {
        c.fill_path(&big, Transform::IDENTITY, &Paint::solid(Color::WHITE), Some(&clip));
    });

    println!("\nimages");
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let logo_bytes = std::fs::read(format!("{root}/examples/assets/mark.png")).unwrap();
    let decode_start = Instant::now();
    let logo_image = stage_image::png::decode(&logo_bytes).unwrap();
    let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
    let mpx = f64::from(logo_image.width) * f64::from(logo_image.height) / 1e6;
    println!(
        "  {:<44} {decode_ms:>9.3} ms  ({mpx:.1} Mpx, {:.0} Mpx/s)",
        "decode cgem-logo.png",
        mpx / (decode_ms / 1000.0)
    );

    let texture_start = Instant::now();
    let logo =
        Texture::from_rgba8(logo_image.width, logo_image.height, &logo_image.pixels).unwrap();
    println!(
        "  {:<44} {:>9.3} ms  ({} levels, {:.1} MB)",
        "build texture + mips",
        texture_start.elapsed().as_secs_f64() * 1000.0,
        logo.level_count(),
        logo.memory_usage() as f64 / 1e6
    );

    let (sw, _) = logo.source_size();
    let fit = Transform::uniform_scale(1800.0 / f64::from(sw));
    frame("draw one near-full-screen image", 20, |c| {
        c.draw_image(&logo, fit, 1.0, None);
    });
    let small = Transform::uniform_scale(120.0 / f64::from(sw));
    frame("draw 50 small images", 20, |c| {
        for i in 0..50 {
            let t = Transform::translate(
                Abs::pt(f64::from(i % 10) * 190.0),
                Abs::pt(f64::from(i / 10) * 200.0),
            )
            .pre_concat(small);
            c.draw_image(&logo, t, 1.0, None);
        }
    });

    println!("\nscene graph");
    let mut scene = Scene::new();
    let deck = scene.add_group(None);
    for i in 0..1000 {
        let group = scene.add_group(Some(deck));
        scene.set_transform(
            group,
            Transform::translate(
                Abs::pt(f64::from(i % 40) * 48.0),
                Abs::pt(f64::from(i / 40) * 43.0),
            ),
        );
        let shape = scene.add_shape(
            Some(group),
            Shape::filled(Path::rect(rect(0.0, 0.0, 40.0, 35.0)), Paint::solid(Color::WHITE)),
        );
        scene.set_transform(shape, Transform::rotate(Angle::deg(f64::from(i % 90))));
    }
    let textures = stage_render::TextureCache::new();
    println!("  {:<44} {} nodes", "scene size", scene.len());
    time("scene bounds (whole tree)", 20, || scene.bounds());
    frame("render 1000-shape scene", 10, |c| {
        stage_render::scene_render::render(&scene, c, Transform::IDENTITY, None, &textures);
    });
}
