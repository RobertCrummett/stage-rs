//! Prints which fonts cover a set of characters. A fact-finding tool, not a test.

use stage_text::Font;

fn main() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let math_path: String =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();

    let mut data = Vec::new();
    for (label, path) in [
        ("Arial", format!("{windir}/Fonts/arial.ttf")),
        ("Times", format!("{windir}/Fonts/times.ttf")),
        ("SegoeUI", format!("{windir}/Fonts/segoeui.ttf")),
        ("SegoeSym", format!("{windir}/Fonts/seguisym.ttf")),
        ("SegoeEmoji", format!("{windir}/Fonts/seguiemj.ttf")),
        ("NCMMath", math_path),
    ] {
        match std::fs::read(&path) {
            Ok(bytes) => data.push((label, bytes)),
            Err(e) => eprintln!("skipping {label}: {e}"),
        }
    }

    let fonts: Vec<(&str, Font<'_>)> =
        data.iter().filter_map(|(l, d)| Font::parse(d).ok().map(|f| (*l, f))).collect();

    print!("{:<10}", "char");
    for (label, _) in &fonts {
        print!("{label:>12}");
    }
    println!();

    let probe = [
        '\u{222B}',
        '\u{2211}',
        '\u{221A}',
        '\u{221E}',
        '\u{2264}',
        '\u{2265}',
        '\u{2260}',
        '\u{210B}',
        '\u{03BE}',
        '\u{2081}',
        '\u{1F30A}',
        '\u{26A1}',
    ];
    for ch in probe {
        print!("{:<10}", format!("U+{:04X}", ch as u32));
        for (_, font) in &fonts {
            let mark = match font.glyph(ch) {
                Some(g) => format!("{}", g.0),
                None => "-".into(),
            };
            print!("{mark:>12}");
        }
        println!();
    }
}
