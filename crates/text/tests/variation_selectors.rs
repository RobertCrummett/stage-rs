//! Variation sequences, end to end, on a font built here.
//!
//! `⛰️` is U+26F0 followed by U+FE0F, and the selector is what asks for the
//! colour rendering rather than the monochrome glyph — ADR-0006 lists cmap
//! format 14 as required for exactly that. The parser had it and shaping never
//! consulted it: the selector fell through to "no font covers this character",
//! so the sequence drew the wrong glyph *and* the diagnostic advised deleting
//! the thing that asked for the right one.
//!
//! The fonts on a machine cannot demonstrate the interesting half of this.
//! Segoe UI Emoji's format 14 carries only *default* sequences — checked, not
//! assumed — so nothing installed here maps a sequence to a distinct glyph.
//! This font does, which is why it is built rather than found: the assertion is
//! that shaping comes back with the glyph the selector names and not with the
//! one the plain mapping would have given.

use stage_text::{Cut, Font, FontChain, Role, Variation, shape};

/// Assembles a font directory from tables.
fn font(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let header = 12 + tables.len() * 16;
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0; 6]); // searchRange and friends, unread

    let mut offset = header;
    let mut body = Vec::new();
    for (tag, data) in tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&0u32.to_be_bytes()); // checksum, unread
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len();
        body.extend_from_slice(data);
    }
    out.extend_from_slice(&body);
    out
}

/// The 54-byte `head`, with the two fields anything reads.
fn head(units_per_em: u16) -> Vec<u8> {
    let mut data = vec![0u8; 54];
    data[18..20].copy_from_slice(&units_per_em.to_be_bytes());
    data[50..52].copy_from_slice(&0u16.to_be_bytes()); // short loca
    data
}

/// The 36-byte `hhea`. Only the ascender, descender and metric count matter.
fn hhea(metrics: u16) -> Vec<u8> {
    let mut data = vec![0u8; 36];
    data[4..6].copy_from_slice(&800u16.to_be_bytes());
    data[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    data[34..36].copy_from_slice(&metrics.to_be_bytes());
    data
}

fn maxp(glyphs: u16) -> Vec<u8> {
    let mut data = vec![0u8; 6];
    data[0..4].copy_from_slice(&0x0000_5000u32.to_be_bytes()); // version 0.5
    data[4..6].copy_from_slice(&glyphs.to_be_bytes());
    data
}

/// One `(advance, left side bearing)` pair per glyph.
fn hmtx(advances: &[u16]) -> Vec<u8> {
    let mut data = Vec::new();
    for &advance in advances {
        data.extend_from_slice(&advance.to_be_bytes());
        data.extend_from_slice(&0u16.to_be_bytes());
    }
    data
}

/// A format 4 subtable mapping each `(first, last, start glyph)` run.
fn format4(segments: &[(u16, u16, u16)]) -> Vec<u8> {
    // The terminating segment mapping 0xFFFF is required by the format.
    let mut segments: Vec<(u16, u16, u16)> = segments.to_vec();
    segments.push((0xFFFF, 0xFFFF, 0));
    let count = segments.len();

    let mut data = Vec::new();
    data.extend_from_slice(&4u16.to_be_bytes());
    data.extend_from_slice(&0u16.to_be_bytes()); // length, unread
    data.extend_from_slice(&0u16.to_be_bytes()); // language
    data.extend_from_slice(&((count * 2) as u16).to_be_bytes());
    data.extend_from_slice(&[0; 6]); // searchRange, entrySelector, rangeShift
    for &(_, last, _) in &segments {
        data.extend_from_slice(&last.to_be_bytes());
    }
    data.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    for &(first, _, _) in &segments {
        data.extend_from_slice(&first.to_be_bytes());
    }
    for &(first, _, glyph) in &segments {
        // idDelta maps the whole segment arithmetically.
        data.extend_from_slice(&glyph.wrapping_sub(first).to_be_bytes());
    }
    for _ in &segments {
        data.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset
    }
    data
}

/// A format 14 subtable with one selector, its non-default mappings and its
/// default ranges.
fn format14(selector: u32, non_default: &[(u32, u16)], default: &[u32]) -> Vec<u8> {
    let record_end = 10 + 11;
    let non_default_at = if non_default.is_empty() { 0 } else { record_end };
    let non_default_len = if non_default.is_empty() { 0 } else { 4 + non_default.len() * 5 };
    let default_at = if default.is_empty() { 0 } else { record_end + non_default_len };

    let mut data = Vec::new();
    data.extend_from_slice(&14u16.to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes()); // length, unread
    data.extend_from_slice(&1u32.to_be_bytes()); // one selector record
    data.extend_from_slice(&selector.to_be_bytes()[1..4]); // a 24-bit codepoint
    data.extend_from_slice(&(default_at as u32).to_be_bytes());
    data.extend_from_slice(&(non_default_at as u32).to_be_bytes());

    if !non_default.is_empty() {
        data.extend_from_slice(&(non_default.len() as u32).to_be_bytes());
        for &(value, glyph) in non_default {
            data.extend_from_slice(&value.to_be_bytes()[1..4]);
            data.extend_from_slice(&glyph.to_be_bytes());
        }
    }
    if !default.is_empty() {
        data.extend_from_slice(&(default.len() as u32).to_be_bytes());
        for &value in default {
            data.extend_from_slice(&value.to_be_bytes()[1..4]);
            data.push(0); // additionalCount: the range is this one character
        }
    }
    data
}

/// A cmap holding a format 4 subtable and a format 14 one.
fn cmap(unicode: Vec<u8>, variations: Vec<u8>) -> Vec<u8> {
    let records = 4 + 2 * 8;
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_be_bytes()); // version
    data.extend_from_slice(&2u16.to_be_bytes()); // two subtables
    data.extend_from_slice(&3u16.to_be_bytes()); // Windows platform
    data.extend_from_slice(&1u16.to_be_bytes()); // BMP encoding
    data.extend_from_slice(&(records as u32).to_be_bytes());
    data.extend_from_slice(&0u16.to_be_bytes()); // Unicode platform
    data.extend_from_slice(&5u16.to_be_bytes()); // variation sequences
    data.extend_from_slice(&((records + unicode.len()) as u32).to_be_bytes());
    data.extend_from_slice(&unicode);
    data.extend_from_slice(&variations);
    data
}

/// A font where `a` is glyph 1, and `a` followed by VS1 is glyph 2.
///
/// Glyph 2 has a different advance from glyph 1, which is what lets a caller
/// tell them apart without any outlines at all.
fn font_with_a_variation_sequence() -> Vec<u8> {
    font(&[
        (
            b"cmap",
            cmap(format4(&[(b'a'.into(), b'b'.into(), 1)]), format14(0xFE00, &[(0x61, 2)], &[])),
        ),
        (b"head", head(1000)),
        (b"hhea", hhea(3)),
        (b"hmtx", hmtx(&[500, 600, 700])),
        (b"maxp", maxp(3)),
    ])
}

#[test]
fn the_font_built_here_describes_the_sequence_it_claims_to() {
    // If this fails, every assertion below is about a font that is wrong rather
    // than about the code under test.
    let data = font_with_a_variation_sequence();
    let font = Font::parse(&data).expect("the synthetic font should parse");
    assert_eq!(font.glyph('a').map(|g| g.0), Some(1), "the plain mapping");
    assert_eq!(font.variation('a', '\u{FE00}'), Variation::Glyph(stage_text::GlyphId(2)));
    assert_eq!(font.variation('b', '\u{FE00}'), Variation::Unsupported);
}

#[test]
fn shaping_takes_the_glyph_the_selector_names() {
    let data = font_with_a_variation_sequence();
    let font = Font::parse(&data).expect("parses");
    let mut chain = FontChain::new();
    chain.push(font, Role::Text);

    let plain = shape(&chain, "a", 100.0, Role::Text);
    let varied = shape(&chain, "a\u{FE00}", 100.0, Role::Text);

    assert_eq!(plain.glyphs.len(), 1);
    assert_eq!(varied.glyphs.len(), 1, "the selector must not draw a glyph of its own");
    assert_eq!(plain.glyphs[0].glyph.0, 1);
    assert_eq!(varied.glyphs[0].glyph.0, 2, "the sequence resolved to the plain glyph");

    // And the advance follows the glyph: 600 and 700 font units of a 1000-unit
    // em, at 100pt. A selector that changed the glyph and not the width would
    // leave the following text in the wrong place.
    assert!((plain.width - 60.0).abs() < 1e-9, "got {}", plain.width);
    assert!((varied.width - 70.0).abs() < 1e-9, "got {}", varied.width);
}

#[test]
fn a_selector_is_consumed_rather_than_reported_missing() {
    // The reported symptom. U+FE0F is not a character the font is expected to
    // cover, and telling an author it is missing points them at deleting it.
    let data = font_with_a_variation_sequence();
    let font = Font::parse(&data).expect("parses");
    let mut chain = FontChain::new();
    chain.push(font, Role::Text);

    // A selector this font does not describe: the base still shapes, and the
    // selector is neither drawn nor reported.
    let run = shape(&chain, "a\u{FE0F}b", 100.0, Role::Text);
    assert!(run.missing.is_empty(), "{:?}", run.missing);
    assert_eq!(run.glyphs.iter().map(|g| g.glyph.0).collect::<Vec<_>>(), vec![1, 2]);

    assert!(chain.uncovered("a\u{FE0F}", Role::Text).is_empty());
    assert!(
        chain
            .resolve_variation('a', '\u{FE0F}', Role::Text, Cut::REGULAR, None)
            .is_some_and(|r| r.glyph.0 == 1),
        "an undescribed sequence falls back to the plain mapping"
    );
}
