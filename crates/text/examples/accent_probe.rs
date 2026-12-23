//! Metrics of accent glyphs. Fact-finding, not a test.
use stage_core::Transform;
use stage_text::{Font, MathTable};

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(path).expect("math font");
    let font = Font::parse(&data).expect("parse");
    let math = MathTable::parse(font.directory()).expect("MATH");

    println!(
        "{:<10} {:>6} {:>8} {:>8} {:>8} {:>7} {:>6}",
        "char", "glyph", "advance", "bbox_w", "attach", "horiz", "vert"
    );
    let probe = [
        ('\u{0302}', "comb circumflex"),
        ('\u{0303}', "comb tilde"),
        ('\u{0304}', "comb macron"),
        ('\u{20D7}', "comb arrow"),
        ('\u{005E}', "ascii caret"),
        ('\u{007E}', "ascii tilde"),
        ('\u{00AF}', "macron"),
        ('\u{203E}', "overline"),
        ('\u{2192}', "rightarrow"),
        ('\u{23DE}', "top brace"),
        ('x', "letter x"),
        ('f', "letter f"),
    ];
    for (ch, label) in probe {
        let Some(g) = font.glyph(ch) else {
            println!("{label:<10} -- not mapped");
            continue;
        };
        let adv = font.advance(g).unwrap_or(0);
        let bw = font.outline(g).map_or(0.0, |p| {
            let b = p.tight_bounds(Transform::IDENTITY, 1.0);
            if b.is_empty() { 0.0 } else { b.max.x.to_pt() - b.min.x.to_pt() }
        });
        let attach = math.top_accent_attachment(g).map_or("-".into(), |v| v.to_string());
        let h = math.horizontal(g).map_or("no".into(), |c| format!("{}v", c.variant_count()));
        let v = math.vertical(g).map_or("no".into(), |c| format!("{}v", c.variant_count()));
        println!("{label:<10} {:>6} {adv:>8} {bw:>8.0} {attach:>8} {h:>7} {v:>6}", g.0);
    }
}
