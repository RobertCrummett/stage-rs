//! Colour emoji from COLR/CPAL, drawn as layered vector glyphs.
//!
//! The reference decks use emoji in running text and as list markers, so §5.3's
//! "where technically feasible" is settled: they have to work. A colour glyph
//! is not a bitmap -- COLR gives an ordered list of ordinary glyphs, each with
//! a palette colour -- so this draws them the same way it draws text, and they
//! stay scalable, transformable and exportable (§63).
//!
//! The top row is what we rendered before COLR: the base outline only. The
//! bottom row is the layered form. The palette test is the point -- CPAL stores
//! colours as BGRA, and reading them as RGBA swaps red and blue, which looks
//! plausible until a lightning bolt comes out blue.

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::Font;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "color_emoji.png".into());
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let Ok(data) = std::fs::read(format!("{windir}/Fonts/seguiemj.ttf")) else {
        eprintln!("Segoe UI Emoji unavailable; nothing to draw");
        return;
    };
    let font = Font::parse(&data).expect("emoji font");
    println!("{}", font.describe());

    let samples = ['\u{26D4}', '\u{26A1}', '\u{1F517}', '\u{1F30A}', '\u{2705}', '\u{1F4BB}'];
    let size = 76.0;
    let scale = font.scale(size);
    let mut scene = Scene::new();
    let flat = Color::from_hex("#6E6E6E").unwrap();

    let mut pen = 30.0;
    for ch in samples {
        let Some(glyph) = font.glyph(ch) else { continue };
        let advance = f64::from(font.advance(glyph).unwrap_or(0)) * scale;

        // Row 1: the base outline, which is all we had before COLR.
        if let Some(path) = font.outline(glyph) {
            let node = scene.add_shape(None, Shape::filled(path, Paint::solid(flat)));
            scene.set_transform(
                node,
                Transform::translate(Abs::pt(pen), Abs::pt(100.0))
                    .pre_concat(Transform::uniform_scale(scale)),
            );
        }

        // Row 2: every layer, in paint order, each in its palette colour.
        match font.color_layers(glyph) {
            Some(layers) => {
                let mut described = Vec::new();
                for layer in &layers {
                    let colour = layer.color.unwrap_or(Color::WHITE);
                    if described.len() < 3 {
                        let [r, g, b, _] = colour.to_rgba8();
                        described.push(format!("#{r:02X}{g:02X}{b:02X}"));
                    }
                    if let Some(path) = font.outline(layer.glyph) {
                        let node = scene.add_shape(None, Shape::filled(path, Paint::solid(colour)));
                        scene.set_transform(
                            node,
                            Transform::translate(Abs::pt(pen), Abs::pt(210.0))
                                .pre_concat(Transform::uniform_scale(scale)),
                        );
                    }
                }
                println!(
                    "U+{:04X}: {} layers, first colours {}",
                    ch as u32,
                    layers.len(),
                    described.join(" ")
                );
            }
            None => println!("U+{:04X}: no colour form", ch as u32),
        }
        pen += advance + 8.0;
    }

    let mut canvas = Canvas::filled(pen as u32 + 30, 260, Color::from_hex("#101010").unwrap());
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} shapes drawn", stats.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
