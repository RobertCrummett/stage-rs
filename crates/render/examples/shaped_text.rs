//! The text pipeline end to end, through one `shape()` call per run.
//!
//! §6's pipeline is font file → parser → glyph selection → metrics → shaping →
//! positions → rasterization. Everything up to "positions" now lives behind
//! `stage_text::shape`, and this is what comes out the other side: a list of
//! glyphs with offsets and colours that the renderer draws like any other
//! vector content.
//!
//! Each line exercises something different in one call:
//!
//! 1. Latin with kerning, and the same line unkerned for comparison.
//! 2. An equation shaped as `Role::Math`, which must come out in one typeface.
//! 3. Emoji inline with prose, expanding into COLR layers mid-run.
//! 4. A character no font covers, reported rather than silently dropped.

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Font, FontChain, Role, ShapedRun, shape};

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/{name}")).ok()
}

/// Draws a shaped run at a baseline. This is the whole renderer-side story:
/// the run already knows where every glyph goes and what colour it is.
fn draw(scene: &mut Scene, chain: &FontChain<'_>, run: &ShapedRun, x: f64, y: f64, text: Color) {
    for glyph in &run.glyphs {
        let Some(font) = chain.font(glyph.font) else { continue };
        let Some(path) = font.outline(glyph.glyph) else { continue };
        let colour = glyph.color.unwrap_or(text);
        let node = scene.add_shape(None, Shape::filled(path, Paint::solid(colour)));
        scene.set_transform(
            node,
            Transform::translate(Abs::pt(x + glyph.x), Abs::pt(y))
                .pre_concat(Transform::uniform_scale(font.scale(glyph.size))),
        );
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "shaped_text.png".into());
    let math_path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let sources: Vec<(Role, Vec<u8>)> = [
        (Role::Text, system_font("arial.ttf")),
        (Role::Math, std::fs::read(math_path).ok()),
        (Role::Emoji, system_font("seguiemj.ttf")),
    ]
    .into_iter()
    .filter_map(|(role, data)| data.map(|d| (role, d)))
    .collect();

    let mut chain = FontChain::new();
    for (role, bytes) in &sources {
        if let Ok(font) = Font::parse(bytes) {
            println!("  {role:?}: {}", font.describe());
            chain.push(font, *role);
        }
    }
    if chain.is_empty() {
        eprintln!("no fonts available");
        return;
    }

    let white = Color::WHITE;
    let mut scene = Scene::new();

    let lines: [(&str, Role, f64); 4] = [
        ("Wave AVATAR To Yo \u{2014} kerned", Role::Text, 34.0),
        ("\u{210B}(\u{03BE}) = \u{2211} \u{222B} f \u{2264} \u{221E}", Role::Math, 34.0),
        ("bullets \u{2705} \u{26A1} \u{1F30A} inline", Role::Text, 34.0),
        ("subscript W\u{2081} is uncovered", Role::Text, 34.0),
    ];

    for (i, (text, role, size)) in lines.iter().enumerate() {
        let run = shape(&chain, text, *size, *role);
        draw(&mut scene, &chain, &run, 28.0, 62.0 + i as f64 * 58.0, white);
        println!(
            "{:<7?} {:>3} glyphs, {:>6.1}pt wide, {} font(s){}",
            role,
            run.glyphs.len(),
            run.width,
            run.fonts_used(),
            if run.missing.is_empty() {
                String::new()
            } else {
                format!(", missing {:?}", run.missing.iter().map(|m| m.ch).collect::<Vec<_>>())
            }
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
