//! Parses the fonts the reference presentations actually use.
//!
//! Synthetic directories prove the parser handles what it was written for; real
//! fonts prove it handles what shipped. These are skipped rather than failed on
//! a machine without them, because the font set is a property of the operating
//! system rather than of this repository — see the note in
//! `docs/design/adr-0006-font-parsing.md` about not assuming a font exists.

use stage_text::{Directory, tags};

/// Loads a system font, or `None` if this machine does not have it.
fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    std::fs::read(format!("{windir}\\Fonts\\{name}")).ok()
}

#[test]
fn parses_arial() {
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("arial should parse");

    // The tables §6 and ADR-0006 say Version 1 needs from a text font.
    for tag in [tags::HEAD, tags::HHEA, tags::MAXP, tags::HMTX, tags::CMAP] {
        assert!(directory.has(tag), "arial is missing '{tag}'");
    }
    // Arial has TrueType outlines, so glyf/loca rather than CFF.
    assert!(directory.has(tags::GLYF), "arial should have TrueType outlines");
    assert!(directory.has(tags::LOCA));
    assert!(!directory.has(tags::CFF));

    let head = directory.require(tags::HEAD).expect("head");
    assert!(head.len() >= 54, "head is {} bytes", head.len());
}

#[test]
fn parses_times_new_roman() {
    let Some(data) = system_font("times.ttf") else {
        stage_testkit::skip("skipped: times.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("times should parse");
    assert!(directory.has(tags::CMAP));
    assert!(directory.has(tags::GLYF));
}

#[test]
fn parses_segoe_ui_emoji_and_finds_its_colour_tables() {
    // ADR-0006 depends on this: the deck's emoji are COLR/CPAL layered colour
    // glyphs, not bitmaps, and a font without those tables would mean the
    // decision recorded there was wrong.
    let Some(data) = system_font("seguiemj.ttf") else {
        stage_testkit::skip("skipped: seguiemj.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("segoe ui emoji should parse");
    assert!(directory.has(tags::COLR), "expected COLR layered colour glyphs");
    assert!(directory.has(tags::CPAL), "expected a CPAL palette");
    assert!(directory.has(tags::CMAP));
}

#[test]
fn every_table_of_every_available_font_stays_in_bounds() {
    // The directory rejects out-of-range tables at parse time so the rest of
    // the parser can trust its slices. This confirms real fonts satisfy that
    // rather than the check being vacuous.
    let names = [
        "arial.ttf",
        "arialbd.ttf",
        "ariali.ttf",
        "times.ttf",
        "timesbd.ttf",
        "seguiemj.ttf",
        "segoeui.ttf",
        "cour.ttf",
    ];
    let mut parsed = 0;
    for name in names {
        let Some(data) = system_font(name) else { continue };
        let directory =
            Directory::parse(&data).unwrap_or_else(|e| panic!("{name} failed to parse: {e}"));
        assert!(!directory.is_empty(), "{name} has no tables");
        for tag in directory.tags() {
            let table = directory.table(tag);
            assert!(table.is_some(), "{name}: table '{tag}' listed but not readable");
        }
        parsed += 1;
    }
    if parsed == 0 {
        // The rest of this file skips when its font is absent; this one failed
        // instead, which makes a machine without the Windows font set look like
        // a broken parser. The font set belongs to the operating system, not to
        // this repository — the note at the top of the file, and ADR-0006's.
        stage_testkit::skip(format_args!("none of the {} fonts is installed", names.len()));
        return;
    }
    eprintln!("parsed {parsed} of {} system fonts", names.len());
}

#[test]
fn truncating_a_real_font_produces_an_error_not_a_panic() {
    // The strongest robustness check available: a real directory, cut short at
    // many different points. §34 forbids crashing on malformed input.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    for cut in [0, 1, 4, 6, 11, 12, 13, 20, 100, 500, 1000] {
        let _ = Directory::parse(&data[..cut.min(data.len())]);
    }
    // Corrupting the table count must also be survivable.
    let mut corrupt = data[..4096].to_vec();
    corrupt[4] = 0xFF;
    corrupt[5] = 0xFF;
    let _ = Directory::parse(&corrupt);
}

// ---------------------------------------------------------------------------
// Character mapping
// ---------------------------------------------------------------------------

use stage_text::{Cmap, Metrics, Variation};

#[test]
fn arial_maps_the_characters_the_decks_actually_use() {
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let cmap = Cmap::parse(&directory).expect("cmap");
    assert!(cmap.has_unicode(), "arial should have a Unicode subtable");

    // Latin, the bulk of both decks.
    for ch in "Ergodic Sampling 0123456789".chars() {
        assert!(cmap.glyph(ch).is_some(), "arial has no glyph for {ch:?}");
    }
    // Greek: pres1's objective function is written in alpha, beta, gamma, mu, xi.
    for ch in ['α', 'β', 'γ', 'μ', 'ξ', 'Λ', 'Ψ'] {
        assert!(cmap.glyph(ch).is_some(), "arial has no glyph for {ch:?}");
    }
    // Punctuation the decks rely on.
    for ch in ['~', '%', '/', '-', '\u{2013}'] {
        assert!(cmap.glyph(ch).is_some(), "arial has no glyph for {ch:?}");
    }

    // Distinct characters must map to distinct glyphs; a parser that always
    // returned the same index would pass a mere is_some() check.
    let a = cmap.glyph('A').unwrap();
    let b = cmap.glyph('B').unwrap();
    assert_ne!(a, b, "'A' and 'B' mapped to the same glyph");
    assert_ne!(cmap.glyph('α').unwrap(), a);
}

#[test]
fn an_unmapped_character_reports_a_miss_rather_than_notdef() {
    // Glyph 0 is .notdef. Reporting it as a hit would stop font fallback from
    // ever running and put boxes on the slide instead of the right glyph.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let cmap = Cmap::parse(&directory).expect("cmap");
    // A private-use codepoint Arial has no business mapping.
    assert_eq!(cmap.glyph('\u{E000}'), None);
    assert_eq!(cmap.glyph('\u{10FFFD}'), None);
}

#[test]
fn segoe_ui_emoji_maps_every_emoji_in_the_reference_decks() {
    // The concrete §5.3 requirement: pres1 uses these directly in source.
    let Some(data) = system_font("seguiemj.ttf") else {
        stage_testkit::skip("skipped: seguiemj.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let cmap = Cmap::parse(&directory).expect("cmap");

    for ch in ['⛔', '⚡', '🔗', '⛰', '🌊', '😒', '💻', '✅'] {
        assert!(cmap.glyph(ch).is_some(), "segoe ui emoji has no glyph for {ch:?}");
    }

    // Emoji above U+FFFF prove a format 12 subtable was chosen: format 4
    // physically cannot address them.
    assert!(cmap.glyph('🌊').is_some());
    assert_eq!(cmap.format(), Some(12), "expected a full-Unicode subtable");
}

#[test]
fn the_mountain_variation_sequence_resolves() {
    // pres1 writes `⛰️` as U+26F0 followed by U+FE0F. That selector is what
    // asks for the colour rendering; ignoring format 14 does not fail loudly,
    // it silently produces the monochrome glyph instead.
    let Some(data) = system_font("seguiemj.ttf") else {
        stage_testkit::skip("skipped: seguiemj.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let cmap = Cmap::parse(&directory).expect("cmap");

    assert!(cmap.has_variations(), "segoe ui emoji should describe variation sequences");
    let resolved = cmap.variation('\u{26F0}', '\u{FE0F}');
    assert_ne!(resolved, Variation::Unsupported, "U+26F0 U+FE0F should be a described sequence");
}

#[test]
fn real_font_metrics_are_plausible() {
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let metrics = Metrics::parse(&directory).expect("metrics");
    let hmtx = stage_text::HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");
    let cmap = Cmap::parse(&directory).expect("cmap");

    // TrueType fonts almost always use 2048 units per em.
    assert_eq!(metrics.units_per_em, 2048);
    assert!(metrics.ascender > 0, "ascender should be above the baseline");
    assert!(metrics.descender < 0, "descender should be below the baseline");
    assert!(metrics.glyph_count > 100, "only {} glyphs", metrics.glyph_count);

    // A space is narrower than an 'M' in any proportional font.
    let space = hmtx.advance(cmap.glyph(' ').unwrap()).unwrap();
    let em = hmtx.advance(cmap.glyph('M').unwrap()).unwrap();
    let i = hmtx.advance(cmap.glyph('i').unwrap()).unwrap();
    assert!(space < em, "space {space} should be narrower than M {em}");
    assert!(i < em, "i {i} should be narrower than M {em}");

    // 'M' at 60pt should be a few tens of points wide, not absurd.
    let width_pt = f64::from(em) * metrics.scale(60.0);
    assert!((20.0..80.0).contains(&width_pt), "M at 60pt measured {width_pt}pt");
}

#[test]
fn every_glyph_of_a_real_font_draws_or_is_deliberately_empty() {
    // The composite reader gained a component budget, and a budget set too low
    // would refuse real glyphs rather than only malformed ones. Arial has
    // thousands of composites — every accented letter is one — so a whole-font
    // sweep is the honest check. `None` is expected for spaces and for the
    // handful of genuinely empty glyphs; it must not be common.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let font = stage_text::Font::parse(&data).expect("arial");
    let count = font.metrics().glyph_count;
    let mut drawn = 0u32;
    for id in 0..count {
        if font.outline(stage_text::GlyphId(id)).is_some() {
            drawn += 1;
        }
    }
    let fraction = f64::from(drawn) / f64::from(count);
    eprintln!("{drawn} of {count} Arial glyphs draw ({fraction:.3})");
    assert!(fraction > 0.9, "only {fraction:.3} of Arial's glyphs produced an outline");
}

#[test]
fn an_accent_sits_above_the_letter_it_is_composed_onto() {
    // A composite places its components through their own transforms and then
    // through the parent's. Composing those the other way round is invisible in
    // a font whose composites only translate — which is most of them — so this
    // asserts the visible part: the accented letter is the base letter plus
    // something above it, at the same width.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("skipped: arial.ttf not installed");
        return;
    };
    let font = stage_text::Font::parse(&data).expect("arial");
    let bounds = |ch: char| {
        let glyph = font.glyph(ch).unwrap_or_else(|| panic!("{ch:?} is not mapped"));
        let path = font.outline(glyph).unwrap_or_else(|| panic!("{ch:?} has no outline"));
        path.control_bounds()
    };

    for (base, accented) in [('A', 'Á'), ('E', 'É'), ('o', 'ö'), ('c', 'ç')] {
        let (plain, marked) = (bounds(base), bounds(accented));
        // y is negative above the baseline here, so "higher" is a smaller y.
        if accented == 'ç' {
            // A cedilla hangs below instead, which is the same claim inverted.
            assert!(marked.max.y > plain.max.y, "{accented} has no mark below {base}");
        } else {
            assert!(marked.min.y < plain.min.y, "{accented} has no mark above {base}");
        }
        let widths = (plain.width().to_pt(), marked.width().to_pt());
        assert!(
            (widths.0 - widths.1).abs() < widths.0 * 0.35,
            "{accented} is a different shape from {base}: {widths:?}"
        );
    }
}

#[test]
fn courier_is_monospaced() {
    // A font where every advance is equal exercises the hmtx path where glyphs
    // past numberOfHMetrics reuse the last advance.
    let Some(data) = system_font("cour.ttf") else {
        stage_testkit::skip("skipped: cour.ttf not installed");
        return;
    };
    let directory = Directory::parse(&data).expect("parses");
    let metrics = Metrics::parse(&directory).expect("metrics");
    let hmtx = stage_text::HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");
    let cmap = Cmap::parse(&directory).expect("cmap");

    let widths: Vec<u16> =
        "iMW l.".chars().filter_map(|c| cmap.glyph(c)).filter_map(|g| hmtx.advance(g)).collect();
    assert!(widths.len() >= 5, "not enough glyphs resolved");
    assert!(
        widths.windows(2).all(|w| w[0] == w[1]),
        "courier advances should all be equal, got {widths:?}"
    );
}
