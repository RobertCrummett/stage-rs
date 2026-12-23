//! Mixed-font text, and why the fallback chain needs to know what it is setting.
//!
//! No single font covers what the reference decks contain. Arial has Latin and
//! Greek but no script capitals; New Computer Modern Math has the mathematical
//! alphabets; Segoe UI Emoji has the emoji. §6 requires a per-codepoint
//! fallback chain, and a run must be splittable *mid-paragraph* — pres1's
//! bullet list mixes Arial text with emoji in a single line.
//!
//! The interesting part is the middle pair of lines. Arial covers ∫ ∑ √ ∞ ≤ ≥ ≠
//! but not ℋ, so a first-match chain led by Arial sets the operators in Arial
//! and reaches the maths font for exactly one character — an equation in two
//! typefaces, with no error raised anywhere. Rendering both resolutions side by
//! side makes that visible instead of arguable.
//!
//! This is also a composition test for the `Font` facade: the chain holds
//! TrueType and CFF fonts side by side and never asks which is which.

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Font, FontChain, Role};

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/{name}")).ok()
}

/// Colour a glyph by the role of the font that supplied it, so the fallback
/// decision is visible rather than inferred.
fn colour_for(role: Option<Role>) -> Color {
    match role {
        Some(Role::Math) => Color::from_hex("#90C5FB").unwrap(),
        Some(Role::Emoji) => Color::from_hex("#F6906D").unwrap(),
        _ => Color::WHITE,
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "fallback.png".into());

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
        match Font::parse(bytes) {
            Ok(font) => {
                println!("  {:?}: {}", role, font.describe());
                chain.push(font, *role);
            }
            Err(e) => eprintln!("warning: a {role:?} font failed to parse: {e}"),
        }
    }
    if chain.is_empty() {
        eprintln!("no fonts available; nothing to draw");
        return;
    }

    let mut scene = Scene::new();
    let mut usage = vec![0usize; chain.len()];

    let draw = |scene: &mut Scene, usage: &mut Vec<usize>, text: &str, y: f64, want: Role| {
        let size = 34.0;
        let mut pen = 25.0;
        for ch in text.chars() {
            if ch == ' ' {
                // Space from the primary font of the run, so gaps stay
                // consistent even when neighbouring glyphs come from elsewhere.
                pen += chain
                    .resolve(' ', want)
                    .and_then(|r| chain.font(r.font).unwrap().char_advance(' ', size))
                    .unwrap_or(size * 0.25);
                continue;
            }
            let Some(found) = chain.resolve(ch, want) else {
                pen += size * 0.5;
                continue;
            };
            let font = chain.font(found.font).expect("resolved index is in range");
            usage[found.font] += 1;

            if let Some(path) = font.outline(found.glyph) {
                let node = scene.add_shape(
                    None,
                    Shape::filled(path, Paint::solid(colour_for(chain.role(found.font)))),
                );
                scene.set_transform(
                    node,
                    Transform::translate(Abs::pt(pen), Abs::pt(y))
                        .pre_concat(Transform::uniform_scale(font.scale(size))),
                );
            }
            pen += f64::from(font.advance(found.glyph).unwrap_or(0)) * font.scale(size);
        }
    };

    // Each line deliberately spans more than one font.
    let equation = "\u{210B}(\u{03BE}) = \u{2211} \u{222B} f \u{2264} \u{221E}";
    draw(
        &mut scene,
        &mut usage,
        "Latin text and Greek \u{3B1}\u{3B2}\u{3B3}\u{3BC}\u{3BE}",
        60.0,
        Role::Text,
    );
    draw(&mut scene, &mut usage, equation, 118.0, Role::Text);
    draw(&mut scene, &mut usage, equation, 176.0, Role::Math);
    draw(
        &mut scene,
        &mut usage,
        "emoji \u{26D4} \u{26A1} \u{1F517} \u{1F30A} \u{2705} inline",
        234.0,
        Role::Text,
    );

    println!("glyphs drawn per font:");
    for (i, count) in usage.iter().enumerate() {
        let font = chain.font(i).expect("index from usage is in range");
        let name = font.family().unwrap_or_else(|| "<unnamed>".into());
        println!("  {name} [{:?}]: {count}", chain.role(i).unwrap());
    }
    let missing = chain.uncovered(equation, Role::Math);
    if !missing.is_empty() {
        println!("not covered by any font in the chain: {missing:?}");
    }
    println!("line 2 is the equation as a text run, line 3 as a maths run");

    let mut canvas = Canvas::filled(720, 280, Color::BLACK);
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} shapes drawn", stats.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
