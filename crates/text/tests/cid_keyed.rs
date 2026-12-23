//! Converting the real maths font to CID-keyed, and proving nothing moved.
//!
//! The conversion copies charstrings byte for byte, so in principle no outline
//! can change. "In principle" is not evidence: an off-by-one in an INDEX offset
//! or a misplaced private dictionary would leave the subroutines biased wrongly
//! and every glyph would draw a *different* shape rather than fail. So this
//! draws all of them, both ways, and compares.

use stage_text::{Font, to_cid_keyed};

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

/// The bare `CFF ` table out of an OpenType container.
fn cff_table(bytes: &[u8]) -> Option<Vec<u8>> {
    let count = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    for n in 0..count {
        let at = 12 + n * 16;
        let tag = &bytes[at..at + 4];
        if tag == b"CFF " {
            let offset = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().ok()?) as usize;
            let length = u32::from_be_bytes(bytes[at + 12..at + 16].try_into().ok()?) as usize;
            return bytes.get(offset..offset + length).map(<[u8]>::to_vec);
        }
    }
    None
}

/// Wraps a `CFF ` table back into a minimal OpenType container.
///
/// So the converted table can be read by the same `Font` the rest of the engine
/// uses, rather than by a second code path written only for this test.
fn wrap(cff: &[u8], original: &[u8]) -> Vec<u8> {
    // Keep every table but `CFF `, and append the new one.
    let count = u16::from_be_bytes([original[4], original[5]]) as usize;
    let mut tables: Vec<(&[u8], Vec<u8>)> = Vec::new();
    for n in 0..count {
        let at = 12 + n * 16;
        let tag = &original[at..at + 4];
        let offset = u32::from_be_bytes(original[at + 8..at + 12].try_into().unwrap()) as usize;
        let length = u32::from_be_bytes(original[at + 12..at + 16].try_into().unwrap()) as usize;
        if tag == b"CFF " {
            tables.push((tag, cff.to_vec()));
        } else {
            tables.push((tag, original[offset..offset + length].to_vec()));
        }
    }
    tables.sort_by_key(|(tag, _)| *tag);

    let n = tables.len();
    let mut out = Vec::new();
    out.extend_from_slice(&original[0..4]);
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&original[6..12]);
    let mut offset = 12 + n * 16;
    let mut directory = Vec::new();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        directory.extend_from_slice(tag);
        directory.extend_from_slice(&0u32.to_be_bytes());
        directory.extend_from_slice(&(offset as u32).to_be_bytes());
        directory.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        let padding = (4 - data.len() % 4) % 4;
        body.extend(std::iter::repeat_n(0u8, padding));
        offset += data.len() + padding;
    }
    out.extend_from_slice(&directory);
    out.extend_from_slice(&body);
    out
}

#[test]
fn every_glyph_of_the_maths_font_survives_the_conversion() {
    let bytes = maths();
    let table = cff_table(&bytes).expect("the font has a CFF table");
    let converted = to_cid_keyed(&table).expect("a name-keyed table converts");
    let rewrapped = wrap(&converted, &bytes);

    let before = Font::parse(&bytes).expect("the original parses");
    let after = Font::parse(&rewrapped).expect("the converted font parses");
    assert_eq!(after.glyph_count(), before.glyph_count(), "glyph count changed");

    let mut drawn = 0;
    let mut empty = 0;
    for glyph in 0..before.glyph_count() {
        let id = stage_text::GlyphId(glyph);
        match (before.outline(id), after.outline(id)) {
            (Some(a), Some(b)) => {
                assert_eq!(
                    a.verbs().len(),
                    b.verbs().len(),
                    "glyph {glyph} has a different number of segments"
                );
                assert_eq!(a.points(), b.points(), "glyph {glyph} draws a different shape");
                drawn += 1;
            }
            (None, None) => empty += 1,
            (a, b) => panic!(
                "glyph {glyph}: the original {} an outline and the converted one {}",
                if a.is_some() { "has" } else { "has no" },
                if b.is_some() { "has" } else { "has none" }
            ),
        }
    }
    println!("{drawn} glyphs identical, {empty} empty in both");
    assert!(drawn > 8000, "only {drawn} glyphs were compared; the font should have thousands");
}

#[test]
fn a_table_that_is_already_cid_keyed_is_left_alone() {
    let bytes = maths();
    let table = cff_table(&bytes).expect("the font has a CFF table");
    let converted = to_cid_keyed(&table).expect("converts once");
    assert!(
        to_cid_keyed(&converted).is_none(),
        "converting a CID-keyed table again must be refused, not done twice"
    );
}

#[test]
fn rubbish_is_refused_rather_than_producing_a_font() {
    assert!(to_cid_keyed(&[]).is_none());
    assert!(to_cid_keyed(b"not a font at all").is_none());
    assert!(to_cid_keyed(&[1, 0, 4, 4]).is_none());
}
