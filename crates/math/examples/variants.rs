//! What the maths font actually has for the mathematical alphabets.
use stage_math::variant::{Variant, map};
use stage_text::Font;

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let bytes = std::fs::read(path).expect("the bundled maths font");
    let font = Font::parse(&bytes).expect("parses");
    let upem = f64::from(font.units_per_em());

    println!("{:<6} {:<12} {:>7} {:>10} {:>10}", "char", "mapped", "glyph", "above", "below");
    for ch in ['x', 'd', 'i', 'm', 'n', 'h', 'A', '\u{03C3}', '\u{03BB}', '\u{03A6}'] {
        for variant in [Variant::Upright, Variant::Italic] {
            let mapped = map(ch, variant);
            let glyph = font.glyph(mapped);
            let bounds = glyph
                .and_then(|g| font.outline(g))
                .map(|p| p.tight_bounds(stage_core::Transform::IDENTITY, 0.1));
            let (above, below) = match &bounds {
                Some(b) if !b.is_empty() => (-b.min.y.to_pt() / upem, b.max.y.to_pt() / upem),
                _ => (0.0, 0.0),
            };
            println!(
                "{:<6} U+{:<10X} {:>7} {:>10.3} {:>10.3}",
                ch,
                mapped as u32,
                glyph.map(|g| g.0.to_string()).unwrap_or_else(|| "-".into()),
                above,
                below,
            );
        }
    }
}
