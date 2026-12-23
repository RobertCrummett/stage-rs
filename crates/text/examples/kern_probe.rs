//! Prints kerning values for well-known pairs. A fact-finding tool, not a test.

use stage_text::{Font, Gpos, gpos};

fn main() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let math: String =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();
    let paths = [
        ("Arial", format!("{windir}/Fonts/arial.ttf")),
        ("Times", format!("{windir}/Fonts/times.ttf")),
        ("SegoeUI", format!("{windir}/Fonts/segoeui.ttf")),
        ("NCMMath", math),
    ];

    let pairs = [
        ("AV", 'A', 'V'),
        ("To", 'T', 'o'),
        ("Yo", 'Y', 'o'),
        ("LT", 'L', 'T'),
        ("P.", 'P', '.'),
        ("f)", 'f', ')'),
        ("nn", 'n', 'n'),
    ];

    for (label, path) in paths {
        let Ok(data) = std::fs::read(&path) else {
            eprintln!("skipping {label}");
            continue;
        };
        let Ok(font) = Font::parse(&data) else { continue };
        let gpos: Option<Gpos<'_>> = gpos::parse(font.directory());
        let Some(gpos) = gpos else {
            println!("{label}: no GPOS");
            continue;
        };
        let upem = f64::from(font.units_per_em());
        print!("{label:<9} subtables={} kerning={}", gpos.subtable_count(), gpos.has_kerning());
        for (name, a, b) in pairs {
            let (Some(l), Some(r)) = (font.glyph(a), font.glyph(b)) else {
                print!("  {name}=?");
                continue;
            };
            let k = gpos.kern(l, r);
            // Per mille of the em, so fonts with different upem compare.
            print!("  {name}={k}({:+.0}/1000)", f64::from(k) / upem * 1000.0);
        }
        println!();
        scan(label, &gpos, 500);
    }
}

/// Brute-forces a glyph-id square looking for any non-zero pair.
///
/// A font that reports subtables but kerns nothing is either a font with very
/// sparse kerning or a parser that is silently failing. This tells them apart.
fn scan(label: &str, gpos: &Gpos<'_>, limit: u16) {
    use stage_text::GlyphId;
    let mut hits = 0usize;
    let mut examples: Vec<(u16, u16, i16)> = Vec::new();
    for a in 1..limit {
        for b in 1..limit {
            let k = gpos.kern(GlyphId(a), GlyphId(b));
            if k != 0 {
                hits += 1;
                if examples.len() < 6 {
                    examples.push((a, b, k));
                }
            }
        }
    }
    println!("  {label}: {hits} kerning pairs among {}x{} glyph ids", limit - 1, limit - 1);
    for (a, b, k) in examples {
        println!("    glyph {a} + glyph {b} = {k}");
    }
}
