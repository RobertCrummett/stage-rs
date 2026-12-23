//! Enumerating a font's character map, and checking it against the forward one.

use stage_text::Font;

fn face(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/{name}")).ok()
}

/// New Computer Modern Math, vendored under `assets/fonts` (ADR-0006).
///
/// **Not an `Option`.** This file is committed to this repository, so a
/// stand-down for its absence is a stand-down for a file that is right there —
/// which is a rename or a bad checkout, not a machine without the font.
/// `stage_testkit::required_assets` lists it and `crates/testkit/tests/
/// assets.rs` guards it.
fn maths() -> Vec<u8> {
    let path = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts"))
        .join("NewCMMath-Regular.otf");
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// Everything enumerated must agree with what `glyph` answers for it.
fn check(bytes: &[u8], label: &str) {
    let font = Font::parse(bytes).expect("parses");
    let listed = font.characters();
    assert!(!listed.is_empty(), "{label} enumerated nothing");
    for (ch, glyph) in &listed {
        assert_eq!(
            font.glyph(*ch),
            Some(*glyph),
            "{label}: enumeration says U+{:04X} draws glyph {}, lookup disagrees",
            *ch as u32,
            glyph.0
        );
    }
    println!("{label}: {} characters agree", listed.len());
}

#[test]
fn a_format_4_font_enumerates_what_it_looks_up() {
    let Some(bytes) = face("arial.ttf") else {
        stage_testkit::skip("no Arial here");
        return;
    };
    check(&bytes, "Arial");
}

#[test]
fn a_format_12_font_enumerates_what_it_looks_up() {
    let Some(bytes) = face("seguiemj.ttf") else {
        stage_testkit::skip("no Segoe UI Emoji here");
        return;
    };
    check(&bytes, "Segoe UI Emoji");
}

#[test]
fn the_maths_font_enumerates_the_symbols_the_decks_use() {
    let bytes = maths();
    check(&bytes, "New Computer Modern Math");

    let font = Font::parse(&bytes).expect("parses");
    let listed = font.characters();
    // A reverse map, which is what PDF's ToUnicode needs.
    let mut back = std::collections::HashMap::new();
    for (ch, glyph) in &listed {
        back.entry(glyph.0).or_insert(*ch);
    }
    for wanted in ['\u{222B}', '\u{03B1}', '\u{03A3}', '\u{221A}', '\u{2211}', 'x', '='] {
        let glyph = font.glyph(wanted).unwrap_or_else(|| panic!("no glyph for {wanted:?}"));
        assert!(
            back.contains_key(&glyph.0),
            "{wanted:?} draws glyph {} which maps back to nothing",
            glyph.0
        );
    }
}

#[test]
fn enumeration_never_reports_the_notdef_glyph() {
    let Some(bytes) = face("arial.ttf") else { return };
    let font = Font::parse(&bytes).expect("parses");
    assert!(
        font.characters().iter().all(|(_, glyph)| glyph.0 != 0),
        "a character mapped to .notdef is a character the font does not have"
    );
}
