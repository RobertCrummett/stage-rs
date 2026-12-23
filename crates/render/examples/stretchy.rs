//! Stretchy delimiters: variants, then assembly.
//!
//! The reference deck writes `lr({, size: #500%)`. A brace that large is not a
//! scaled brace -- scaling would thicken the strokes with the height. The font
//! supplies progressively larger pre-drawn variants, and past the largest, a
//! recipe for assembling one from a top hook, a repeatable arm, a middle cusp
//! and a bottom hook.
//!
//! Each brace here is drawn at a different requested height. The colour says
//! which mechanism produced it: white for a pre-drawn variant, orange for an
//! assembly. The transition between the two is the thing to look at -- if the
//! stroke weight jumps, or a seam shows, the assembly is wrong.

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{AssemblyPart, Font, MathTable};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "stretchy.png".into());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let Ok(data) = std::fs::read(path) else {
        eprintln!("maths font unavailable");
        return;
    };
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    let overlap = math.min_connector_overlap();
    let upem = f64::from(font.units_per_em());

    let brace = font.glyph('{').expect("left brace");
    let construction = math.vertical(brace).expect("a brace stretches");
    let parts: Vec<AssemblyPart> = construction.parts().collect();

    // Render at a fixed scale so the glyphs are comparable; the *requested*
    // height is what varies.
    let size = 24.0;
    let scale = font.scale(size);
    let variant_colour = Color::WHITE;
    let assembly_colour = Color::from_hex("#F6906D").unwrap();

    // Size the canvas from the tallest request rather than guessing. The first
    // attempt used a fixed 440px and clipped the largest brace at the top --
    // which showed up as a 10% vertical asymmetry and looked like an assembly
    // bug until the pixels were measured.
    let targets = [800u16, 1400, 2000, 3000, 4500, 7000, 11000, 16000];
    let tallest = f64::from(*targets.iter().max().expect("non-empty")) * scale;
    let baseline = tallest + 30.0;

    let mut scene = Scene::new();
    let mut x = 40.0;

    println!("brace variants: {}", construction.variant_count());
    for v in construction.variants() {
        println!("  glyph {} advance {}", v.glyph.0, v.advance);
    }
    println!("assembly parts (bottom to top):");
    for p in &parts {
        println!(
            "  glyph {:>5} advance {:>5} connectors {}/{} {}",
            p.glyph.0,
            p.full_advance,
            p.start_connector,
            p.end_connector,
            if p.extender { "[extender]" } else { "" }
        );
    }
    println!("min connector overlap: {overlap}");

    for target in targets {
        let (colour, drawn) = match construction.best_fit(target) {
            // A pre-drawn variant exists at this size.
            Some(v) => {
                let mut placed = Vec::new();
                if let Some(path) = font.outline(v.glyph) {
                    // A variant is an ordinary glyph, so it descends below the
                    // baseline like any parenthesis does. Assembly parts do
                    // not -- their boxes run from -height to 0. Bottom-align
                    // the variant so the two mechanisms are comparable; drawing
                    // it at the raw baseline made the largest variant hang off
                    // the canvas, which read as an assembly bug until the
                    // bounding boxes were measured.
                    // In font units, like an assembly offset -- the draw
                    // below applies the scale. Dividing by it here applied it
                    // twice and threw the larger variants off the canvas.
                    let descent = path.control_bounds().max.y.to_pt();
                    placed.push((path, descent));
                }
                (variant_colour, placed)
            }
            // Too big for any variant: assemble it.
            None => {
                let pieces = construction.assemble(target, overlap).expect("assembly");
                let mut placed = Vec::new();
                for piece in &pieces {
                    if let Some(path) = font.outline(piece.glyph) {
                        placed.push((path, f64::from(piece.offset)));
                    }
                }
                (assembly_colour, placed)
            }
        };

        let mechanism = if colour == variant_colour { "variant " } else { "assembly" };
        println!("target {target:>6} -> {mechanism} ({} piece(s))", drawn.len());

        for (path, offset) in drawn {
            // Assembly offsets run bottom to top, and our y axis points down.
            let y = baseline - offset * scale;
            let node = scene.add_shape(None, Shape::filled(path, Paint::solid(colour)));
            scene.set_transform(
                node,
                Transform::translate(Abs::pt(x), Abs::pt(y))
                    .pre_concat(Transform::uniform_scale(scale)),
            );
        }
        x += 70.0;
    }

    let mut canvas = Canvas::filled(x as u32 + 20, baseline as u32 + 20, Color::BLACK);
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} shapes drawn", stats.shapes_drawn);
    let _ = upem;

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
