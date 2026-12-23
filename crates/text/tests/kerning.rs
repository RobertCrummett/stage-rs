//! GPOS pair kerning, against the real fonts the reference decks use.
//!
//! The expected values here were produced by a **separate** implementation (a
//! Python GPOS reader in the probe scripts), not by this crate. Agreement
//! across 528 pairs — Arial's class-based subtable reached through an extension
//! lookup, and New Computer Modern Math's two pair-based lookups — is what
//! justifies trusting the reader; a test written from our own output would only
//! restate whatever the parser happens to do.
//!
//! # What is asserted about a system font, and what is not
//!
//! The bundled maths font is a file in this repository, so its values are
//! pinned exactly. Arial, Times and Segoe UI are not: they arrive with Windows
//! and are replaced by it. `AV = -152` and "Segoe UI has six subtables" were
//! true of one release, would silently become an assertion about which update
//! is installed, and would fail on a machine that is not wrong about anything —
//! the same trap `colr.rs` describes for pinning a colour-glyph count.
//!
//! So the claims made about system fonts are the ones a font *designer* would
//! keep true across releases: `AV` kerns, it kerns tighter than `AB`, the
//! direction matters, and the subtables are found. A reader that returned
//! plausible nonsense still fails them.
//!
//! Every test degrades to a no-op when its font is absent.

use stage_text::{Font, GlyphId, gpos};

fn system_font(name: &str) -> Option<Vec<u8>> {
    stage_testkit::system_font(name)
}

/// New Computer Modern Math, vendored under `assets/fonts` (ADR-0006).
///
/// **Not an `Option`.** This file is committed to this repository, so a
/// stand-down for its absence is a stand-down for a file that is right there —
/// which is a rename or a bad checkout, not a machine without the font.
/// `stage_testkit::required_assets` lists it and `crates/testkit/tests/
/// assets.rs` guards it.
fn math_font() -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

#[test]
fn arial_kerns_the_classic_pairs() {
    // Arial reaches its kerning through a type-9 extension lookup wrapping a
    // class-based (format 2) subtable, so these pairs exercise both the
    // indirection and the class matrix arithmetic.
    //
    // Tightened, not by how much: the exact font units are a property of the
    // Arial this machine was shipped, and pinning them makes the test assert
    // which Windows update is installed. See the module note.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let font = Font::parse(&data).expect("arial");
    assert_eq!(font.units_per_em(), 2048, "the magnitudes below assume this");
    assert!(font.has_kerning());

    for (left, right) in [('A', 'V'), ('T', 'o'), ('Y', 'o'), ('L', 'T'), ('P', '.')] {
        let (l, r) = (font.glyph(left).unwrap(), font.glyph(right).unwrap());
        let kern = font.kern(l, r);
        assert!(kern < 0, "{left}{right} should be pulled together, got {kern}");
        // A tenth of an em would be a comically tight pair; a thousandth would
        // be invisible at 60pt. Both bounds catch a misread field far more
        // reliably than an exact value catches anything.
        let magnitude = f64::from(-kern) / f64::from(font.units_per_em());
        assert!((0.005..0.15).contains(&magnitude), "{left}{right} kerns by {magnitude:.3} em");
    }

    // A pair with a flat left side is not kerned the way a diagonal one is,
    // which is a fact about how letters fit rather than about a release.
    let (a, v, b) = (font.glyph('A').unwrap(), font.glyph('V').unwrap(), font.glyph('B').unwrap());
    assert!(font.kern(a, v) < font.kern(a, b), "AV should be tighter than AB");
}

#[test]
fn times_kerns_differently_from_arial() {
    // A guard against a reader that returns plausible constants from the wrong
    // place: the same pairs must give this font's own values, not Arial's.
    // Comparing the two fonts is the claim, so neither number has to be pinned.
    let (Some(times_data), Some(arial_data)) = (system_font("times.ttf"), system_font("arial.ttf"))
    else {
        stage_testkit::skip("times.ttf and arial.ttf are not both installed");
        return;
    };
    let times = Font::parse(&times_data).expect("times");
    let arial = Font::parse(&arial_data).expect("arial");
    assert_eq!(times.units_per_em(), arial.units_per_em(), "so the values are comparable");

    let pairs = [('A', 'V'), ('T', 'o'), ('Y', 'o'), ('L', 'T'), ('P', '.')];
    let kerns = |font: &Font<'_>| -> Vec<i16> {
        pairs
            .iter()
            .map(|&(l, r)| font.kern(font.glyph(l).unwrap(), font.glyph(r).unwrap()))
            .collect()
    };
    let (t, a) = (kerns(&times), kerns(&arial));
    assert!(t.iter().all(|&k| k < 0), "every one of these pairs kerns: {t:?}");
    assert_ne!(t, a, "two different typefaces returned identical kerning");
}

#[test]
fn unkerned_pairs_are_zero() {
    // Fonts kern a small fraction of possible pairs. A reader that returned
    // something for everything would pass the tests above and still be wrong.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let font = Font::parse(&data).expect("arial");
    for (left, right) in [('n', 'n'), ('o', 'o'), ('m', 'i'), ('x', 'z'), ('1', '2')] {
        let (l, r) = (font.glyph(left).unwrap(), font.glyph(right).unwrap());
        assert_eq!(font.kern(l, r), 0, "{left}{right} should not kern");
    }
}

#[test]
fn kerning_is_directional() {
    // Pair positioning is ordered. `AV` kerns; `VA` need not, and conflating
    // the two would be invisible in a symmetric-pair test.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let font = Font::parse(&data).expect("arial");
    let (a, v) = (font.glyph('A').unwrap(), font.glyph('V').unwrap());
    let (p, period) = (font.glyph('P').unwrap(), font.glyph('.').unwrap());
    assert!(font.kern(a, v) < 0, "AV kerns");
    assert_ne!(font.kern(p, period), font.kern(period, p), "order must matter");
}

#[test]
fn the_maths_font_kerns_through_its_own_lookups() {
    // NCM Math has no legacy `kern` table at all — GPOS is the only path — and
    // uses two format-1 lookups rather than Arial's class matrix. Its kerning
    // lives in the mathematical alphabets, well above the Latin glyph ids, so
    // scanning only low glyph ids would wrongly conclude it has none.
    let data = math_font();
    let font = Font::parse(&data).expect("math");
    assert!(font.has_kerning(), "GPOS kern feature should be found");
    assert_eq!(font.units_per_em(), 1000);

    // Verified against the independent reader.
    assert_eq!(font.kern(GlyphId(977), GlyphId(3524)), -50);
    assert_eq!(font.kern(GlyphId(977), GlyphId(3547)), -60);
    assert_eq!(font.kern(GlyphId(3525), GlyphId(15)), -20);

    // And nothing in the Latin range, which is why the first scan looked empty.
    let (a, v) = (font.glyph('A').unwrap(), font.glyph('V').unwrap());
    assert_eq!(font.kern(a, v), 0);
}

#[test]
fn every_kerning_subtable_is_reached() {
    // Structural agreement, separate from value agreement: if the feature walk
    // or the extension resolution silently dropped a lookup, values could still
    // look right for the subtables that survived.
    //
    // The maths font is a file in this repository, so its count is pinned. The
    // system fonts' counts are not: "Segoe UI has six subtables" was a fact
    // about one Windows release. What is checked instead is that the walk
    // reached something and that the pairs it found actually kern — which is
    // what a dropped lookup would break.
    for name in ["arial.ttf", "segoeui.ttf", "times.ttf"] {
        let Some(data) = system_font(name) else { continue };
        let font = Font::parse(&data).expect("font");
        let g = gpos::parse(font.directory()).expect("GPOS");
        // macOS's Times New Roman has a GPOS table with no pairs in it, and
        // kerns through the older `kern` table instead.
        let older = font.directory().table(stage_text::Tag::new(b"kern")).is_some();
        assert!(g.subtable_count() >= 1 || older, "{name}: no pair subtable was reached");
        assert!(g.lookup_count() >= 1 || older, "{name}: no lookup was reached");
        assert!(g.subtable_count() >= g.lookup_count(), "{name}: an empty lookup was kept");

        let (a, v) = (font.glyph('A').unwrap(), font.glyph('V').unwrap());
        assert!(font.kern(a, v) < 0, "{name}: the subtables were found but AV does not kern");
    }
    let data = math_font();
    let font = Font::parse(&data).expect("math");
    let g = gpos::parse(font.directory()).expect("GPOS");
    assert_eq!(g.subtable_count(), 2, "the bundled font is a file in this repository");
}

#[test]
fn kerning_visibly_shortens_a_word() {
    // The property that actually matters to layout: applying kerning must make
    // a kern-heavy word measurably narrower, and must leave a word with no
    // kern pairs exactly as it was.
    let Some(data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let font = Font::parse(&data).expect("arial");

    let width = |text: &str, kern: bool| -> i32 {
        let glyphs: Vec<GlyphId> = text.chars().filter_map(|c| font.glyph(c)).collect();
        let mut w = 0i32;
        for (i, &g) in glyphs.iter().enumerate() {
            w += i32::from(font.advance(g).unwrap_or(0));
            if kern && let Some(&next) = glyphs.get(i + 1) {
                w += i32::from(font.kern(g, next));
            }
        }
        w
    };

    let kerned = width("AVATAR", true);
    let loose = width("AVATAR", false);
    assert!(kerned < loose, "kerning should tighten AVATAR: {kerned} vs {loose}");

    // Around 3% at this size — enough to see, not so much that a sign error
    // would look plausible.
    let shrink = (loose - kerned) as f64 / loose as f64;
    assert!((0.01..0.10).contains(&shrink), "unexpected shrink {shrink:.3}");

    assert_eq!(width("minimum", true), width("minimum", false), "no pairs here kern");
}
