//! Parses New Computer Modern Math, the font ADR-0006 named as the reason a
//! CFF interpreter is not optional.

use stage_text::{CffOutlines, Cmap, Directory, Metrics, Outlines, tags};

fn font() -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

#[test]
fn the_math_font_has_cff_outlines_and_no_glyf() {
    // The concrete justification for the CFF interpreter existing.
    let data = font();
    let directory = Directory::parse(&data).expect("parses");
    assert!(directory.has(tags::CFF), "expected CFF outlines");
    assert!(!directory.has(tags::GLYF), "a CFF font should have no glyf");
    assert!(directory.has(tags::MATH), "expected a MATH table for Phase 8");

    let metrics = Metrics::parse(&directory).expect("metrics");
    assert!(
        Outlines::parse(&directory, &metrics).expect("no error").is_none(),
        "TrueType outline reader should decline a CFF font rather than fail"
    );
}

#[test]
fn math_glyphs_have_outlines() {
    let data = font();
    let directory = Directory::parse(&data).expect("parses");
    let cff = CffOutlines::parse(&directory).expect("no error").expect("CFF present");
    let cmap = Cmap::parse(&directory).expect("cmap");

    assert!(cff.glyph_count() > 1000, "only {} glyphs", cff.glyph_count());
    assert!((cff.units_per_em() - 1000.0).abs() < 1.0, "unexpected em size {}", cff.units_per_em());

    // Every character the reference decks' equations need.
    let required = [
        'α', 'β', 'γ', 'μ', 'ξ', 'Λ', 'Ψ', // Greek
        '∫', '∑', '√', '∞', // operators
        '=', '+', '−', '·', '×', // relations
        '(', ')', '{', '}', '|', // delimiters
        'x', 'W', '0', '1', // latin and digits
    ];
    let mut missing = Vec::new();
    let mut empty = Vec::new();
    for ch in required {
        match cmap.glyph(ch) {
            None => missing.push(ch),
            Some(glyph) => {
                if cff.outline(glyph).is_none() {
                    empty.push(ch);
                }
            }
        }
    }
    assert!(missing.is_empty(), "not in the font's cmap: {missing:?}");
    assert!(empty.is_empty(), "mapped but produced no outline: {empty:?}");
}

#[test]
fn outlines_are_plausibly_sized_and_positioned() {
    // A charstring bug usually shows as coordinates that are wildly wrong
    // rather than absent, so check the shape actually occupies an em.
    let data = font();
    let directory = Directory::parse(&data).expect("parses");
    let cff = CffOutlines::parse(&directory).expect("no error").expect("CFF");
    let cmap = Cmap::parse(&directory).expect("cmap");

    let glyph = cmap.glyph('W').expect("W is mapped");
    let path = cff.outline(glyph).expect("W has an outline");
    let bounds = path.control_bounds();

    let em = cff.units_per_em();
    assert!(bounds.width().to_pt() > em * 0.4, "W is only {:?} wide", bounds.width());
    assert!(bounds.width().to_pt() < em * 2.0, "W is implausibly wide: {:?}", bounds.width());
    // y is flipped, so a capital sits at negative y above the baseline.
    assert!(bounds.min.y.to_pt() < 0.0, "W does not rise above the baseline");
    assert!(bounds.max.y.to_pt() < em * 0.1, "W hangs too far below the baseline");
}

#[test]
fn every_glyph_in_the_font_parses_without_panicking() {
    // 4000+ real charstrings exercising every operator combination a real
    // font emits -- far more coverage than hand-written cases can give.
    let data = font();
    let directory = Directory::parse(&data).expect("parses");
    let cff = CffOutlines::parse(&directory).expect("no error").expect("CFF");

    let mut drawn = 0usize;
    let mut blank = 0usize;
    for i in 0..cff.glyph_count() {
        match cff.outline(stage_text::GlyphId(i as u16)) {
            Some(path) => {
                assert!(!path.verbs().is_empty());
                drawn += 1;
            }
            None => blank += 1,
        }
    }
    eprintln!("{drawn} glyphs with outlines, {blank} blank");
    // The overwhelming majority of a math font's glyphs draw something.
    assert!(drawn > cff.glyph_count() * 8 / 10, "only {drawn} of {} drew", cff.glyph_count());
}
