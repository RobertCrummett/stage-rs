//! Named terms in an equation, with the rectangle a camera would frame.
//!
//! This is what §7's "mathematics is structured, not a bitmap" buys. Because a
//! fraction is a node with a numerator and a denominator, §19 can say
//! `camera.zoom_to(<residual>)` and frame one term — and the same handle serves
//! an animated highlight (§21) or a live numerical update (§24).
//!
//! Each named term is outlined here in its own colour. Getting an outline in
//! the wrong place would be invisible in the equation itself, which is exactly
//! why it is drawn.

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Transform};
use stage_layout::{Face, bounds_of, lower, names};
use stage_math::{Context, MathNode, Style};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Font, MathTable};

/// A hollow rectangle, drawn as four thin filled bars.
///
/// Stroking would do, but four rects keep the example independent of stroke
/// geometry — the thing under test is the *bounds*, not the outline renderer.
fn outline(scene: &mut Scene, rect: Rect, width: f64, colour: Color) {
    let (x0, y0) = (rect.min.x.to_pt(), rect.min.y.to_pt());
    let (x1, y1) = (rect.max.x.to_pt(), rect.max.y.to_pt());
    for (a, b, c, d) in [
        (x0, y0, x1, y0 + width),
        (x0, y1 - width, x1, y1),
        (x0, y0, x0 + width, y1),
        (x1 - width, y0, x1, y1),
    ] {
        let r = Rect::from_corners(
            Point::new(Abs::pt(a), Abs::pt(b)),
            Point::new(Abs::pt(c), Abs::pt(d)),
        );
        scene.add_shape(None, Shape::filled(Path::rect(r), Paint::solid(colour)));
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "equation_targets.png".into());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let Ok(data) = std::fs::read(path) else {
        eprintln!("maths font unavailable");
        return;
    };
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    let ctx = Context::new(&font, &math, 34.0);

    // A misfit functional, with the parts a presenter would want to talk about
    // named individually.
    let equation = MathNode::row([
        MathNode::tagged("misfit", MathNode::symbol('\u{03A6}')),
        MathNode::symbol('='),
        MathNode::tagged(
            "data-term",
            MathNode::fraction(
                MathNode::superscript(
                    MathNode::delimited(
                        '(',
                        MathNode::row([
                            MathNode::tagged("observed", MathNode::symbol('d')),
                            MathNode::symbol('-'),
                            MathNode::tagged("predicted", MathNode::symbol('m')),
                        ]),
                        ')',
                    ),
                    MathNode::symbol('2'),
                ),
                MathNode::tagged(
                    "noise",
                    MathNode::superscript(MathNode::symbol('\u{03C3}'), MathNode::symbol('2')),
                ),
            ),
        ),
        MathNode::symbol('+'),
        MathNode::tagged(
            "regulariser",
            MathNode::sqrt(MathNode::row([MathNode::symbol('\u{03BB}'), MathNode::symbol('m')])),
        ),
    ]);

    let laid = ctx.layout(&equation, Style::DISPLAY);
    let origin = Point::new(Abs::pt(60.0), Abs::pt(laid.ascent + 60.0));

    let mut scene = Scene::new();
    let (_, stats) = lower(
        &mut scene,
        None,
        &laid,
        Face { font: &font, id: 0 },
        None,
        origin,
        Color::WHITE,
        None,
    );
    println!(
        "{} glyphs, {} rules, {} named groups, {} glyphs without outlines",
        stats.glyphs, stats.rules, stats.groups, stats.outlines_missing
    );

    // Outline each named term where a camera would frame it.
    let palette = ["#F6906D", "#90C5FB", "#7FD6A4", "#E4C46B", "#C79BE8", "#6FD3D3"];
    println!("\n{:<14} {:>8} {:>8} {:>8} {:>8}", "name", "x", "y", "width", "height");
    for (i, name) in names(&laid).iter().enumerate() {
        let Some(local) = bounds_of(&laid, name) else { continue };
        // `bounds_of` reports relative to the baseline origin; place it.
        let rect = Rect::from_corners(
            Point::new(local.min.x + origin.x, local.min.y + origin.y),
            Point::new(local.max.x + origin.x, local.max.y + origin.y),
        );
        println!(
            "{:<14} {:>8.1} {:>8.1} {:>8.1} {:>8.1}",
            name.as_str(),
            rect.min.x.to_pt(),
            rect.min.y.to_pt(),
            rect.width().to_pt(),
            rect.height().to_pt()
        );
        let colour = Color::from_hex(palette[i % palette.len()]).unwrap();
        outline(&mut scene, rect, 1.5, colour);
    }

    let width = (origin.x.to_pt() + laid.width + 60.0) as u32;
    let height = (origin.y.to_pt() + laid.descent + 60.0) as u32;
    let mut canvas = Canvas::filled(width, height, Color::BLACK);
    let render =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("\n{} shapes drawn", render.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
