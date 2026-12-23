//! Prints the vertical extent of each assembly part. Fact-finding, not a test.
use stage_text::{Font, MathTable};

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(path).expect("math font");
    let font = Font::parse(&data).expect("parse");
    let math = MathTable::parse(font.directory()).expect("MATH");
    let brace = font.glyph('{').expect("brace");
    let c = math.vertical(brace).expect("stretchy");

    println!(
        "{:>6} {:>8} {:>10} {:>10} {:>10}",
        "glyph", "advance", "bbox_top", "bbox_bot", "height"
    );
    for p in c.parts() {
        let Some(outline) = font.outline(p.glyph) else { continue };
        let b = outline.control_bounds();
        let (top, bot) = (b.min.y.to_pt(), b.max.y.to_pt());
        println!(
            "{:>6} {:>8} {:>10.0} {:>10.0} {:>10.0}  {}",
            p.glyph.0,
            p.full_advance,
            top,
            bot,
            bot - top,
            if p.extender { "[extender]" } else { "" }
        );
    }
}
