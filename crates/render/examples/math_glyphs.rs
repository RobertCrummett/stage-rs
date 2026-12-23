//! Renders New Computer Modern Math through the CFF interpreter.
//!
//! The visual confirmation for ADR-0006's claim: without this font's CFF
//! outlines no equation in either reference deck can render at all.

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{CffOutlines, Cmap, Directory, HorizontalMetrics, Metrics};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "math.png".into());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(path).expect("math font");

    let directory = Directory::parse(&data).expect("parses");
    let metrics = Metrics::parse(&directory).expect("metrics");
    let hmtx = HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");
    let cmap = Cmap::parse(&directory).expect("cmap");
    let cff = CffOutlines::parse(&directory).expect("ok").expect("CFF");

    let mut scene = Scene::new();
    let draw = |scene: &mut Scene, text: &str, x: f64, y: f64, size: f64, colour: Color| {
        let scale = metrics.scale(size);
        let mut pen = 0.0f64;
        for ch in text.chars() {
            let Some(glyph) = cmap.glyph(ch) else { continue };
            if let Some(outline) = cff.outline(glyph) {
                let node = scene.add_shape(None, Shape::filled(outline, Paint::solid(colour)));
                scene.set_transform(
                    node,
                    Transform::translate(Abs::pt(x + pen * scale), Abs::pt(y))
                        .pre_concat(Transform::uniform_scale(scale)),
                );
            }
            pen += f64::from(hmtx.advance(glyph).unwrap_or(0));
        }
    };

    let cgem = Color::from_hex("#90C5FB").unwrap();
    // The Greek pres1's objective function is written in.
    draw(&mut scene, "α β γ μ ξ Λ Ψ", 30.0, 70.0, 48.0, Color::WHITE);
    // Operators and relations an equation needs.
    draw(&mut scene, "∫ ∑ √ ∞ ± × ÷ ≤ ≥ ≠ ≈", 30.0, 140.0, 44.0, cgem);
    // Delimiters, which Phase 8 will need to stretch.
    draw(&mut scene, "( ) [ ] { } | ⟨ ⟩", 30.0, 210.0, 44.0, Color::WHITE);
    // Roman and italic maths letters plus digits.
    draw(&mut scene, "Wasserstein 0123456789", 30.0, 275.0, 36.0, Color::WHITE);
    // Something close to the real thing: pres1's Wasserstein term.
    draw(&mut scene, "W₁(α, α₀) + μ₀ℋ(ξ)", 30.0, 345.0, 44.0, cgem);
    // Blackboard bold and calligraphic, both used in the decks.
    draw(&mut scene, "ℝ ℕ ℤ 𝒢ℱ ℋ", 30.0, 410.0, 44.0, Color::WHITE);

    let mut canvas = Canvas::filled(760, 450, Color::BLACK);
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} glyph nodes, {} shapes drawn", scene.len(), stats.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
