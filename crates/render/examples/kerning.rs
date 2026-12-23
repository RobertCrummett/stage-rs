//! Kerning, drawn twice: nominal advances above, GPOS-adjusted below.
//!
//! §6 lists shaping as a stage the pipeline must not skip. Kerning is the part
//! the reference decks visibly need — at title sizes an unkerned `AV` or `To`
//! is obvious. The numbers are already checked against an independent GPOS
//! reader in `stage-text`'s tests; what this shows is that the adjustment
//! reaches the page, applies to the right pair, and moves in the right
//! direction.
//!
//! Each line is drawn twice at the same origin: once at nominal advances, once
//! kerned. A vertical rule marks where the unkerned run ends, so the tightening
//! is measurable by eye rather than asserted.

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Font, GlyphId};

/// How one line is set: whether to kern, and how to colour the result.
struct Style {
    /// Apply GPOS pair adjustments.
    kern: bool,
    /// Glyphs whose following pair was not adjusted.
    plain: Color,
    /// Glyphs whose following pair *was* adjusted, so the highlight names the
    /// pair that moved rather than every glyph that shifted as a consequence.
    kerned: Color,
}

/// Draws a string at a baseline and returns the pen position it ended at.
fn draw(
    scene: &mut Scene,
    font: &Font<'_>,
    text: &str,
    origin: Point,
    size: f64,
    style: &Style,
) -> f64 {
    let glyphs: Vec<GlyphId> = text.chars().filter_map(|c| font.glyph(c)).collect();
    let scale = font.scale(size);
    let mut pen = origin.x.to_pt();
    for (i, &glyph) in glyphs.iter().enumerate() {
        let adjustment = glyphs.get(i + 1).map_or(0, |&next| font.kern(glyph, next));
        let colour = if style.kern && adjustment != 0 { style.kerned } else { style.plain };

        if let Some(path) = font.outline(glyph) {
            let node = scene.add_shape(None, Shape::filled(path, Paint::solid(colour)));
            scene.set_transform(
                node,
                Transform::translate(Abs::pt(pen), origin.y)
                    .pre_concat(Transform::uniform_scale(scale)),
            );
        }
        pen += f64::from(font.advance(glyph).unwrap_or(0)) * scale;
        if style.kern {
            pen += f64::from(adjustment) * scale;
        }
    }
    pen
}

/// A thin vertical rule, for measuring against.
fn rule(scene: &mut Scene, x: f64, y0: f64, y1: f64, colour: Color) {
    let rect = Rect::from_corners(
        Point::new(Abs::pt(x), Abs::pt(y0)),
        Point::new(Abs::pt(x + 1.0), Abs::pt(y1)),
    );
    scene.add_shape(None, Shape::filled(Path::rect(rect), Paint::solid(colour)));
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "kerning.png".into());
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let Ok(data) = std::fs::read(format!("{windir}/Fonts/arial.ttf")) else {
        eprintln!("Arial unavailable; nothing to draw");
        return;
    };
    let font = Font::parse(&data).expect("arial");
    println!("{}", font.describe());
    println!("kerning available: {}", font.has_kerning());

    let dim = Color::from_hex("#6E6E6E").unwrap();
    let white = Color::WHITE;
    let hot = Color::from_hex("#F6906D").unwrap();
    let guide = Color::from_hex("#3A3A3A").unwrap();

    let mut scene = Scene::new();
    let size = 54.0;
    let samples = ["AVATAR", "To Yo LT P."];

    for (row, text) in samples.iter().enumerate() {
        let top = 70.0 + row as f64 * 130.0;
        // Nominal advances, in grey.
        let nominal = Style { kern: false, plain: dim, kerned: dim };
        let loose =
            draw(&mut scene, &font, text, Point::new(Abs::pt(30.0), Abs::pt(top)), size, &nominal);
        // Kerned, in white with the adjusted pairs picked out.
        let shaped = Style { kern: true, plain: white, kerned: hot };
        let tight = draw(
            &mut scene,
            &font,
            text,
            Point::new(Abs::pt(30.0), Abs::pt(top + 62.0)),
            size,
            &shaped,
        );

        rule(&mut scene, loose, top - 44.0, top + 72.0, guide);
        println!(
            "{text:<12} unkerned {:.1}pt, kerned {:.1}pt, tighter by {:.1}pt ({:.1}%)",
            loose - 30.0,
            tight - 30.0,
            loose - tight,
            (loose - tight) / (loose - 30.0) * 100.0
        );
    }

    let mut canvas = Canvas::filled(760, 300, Color::BLACK);
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} shapes drawn", stats.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
