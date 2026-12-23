//! Where font coverages overlap, and which font wins when they do.
//!
//! Font fallback is usually described as "try each font until one has the
//! character". That is only correct when the chain is ordered so the right font
//! is tried first, and this file exists because it is easy to assume it always
//! is. The hazard was found by rendering a mixed-font line and colouring each
//! glyph by its source font: an equation came out with Arial's operators beside
//! the maths font's script capital H.
//!
//! Every test degrades to a no-op when its fonts are absent, so the suite stays
//! green on a machine without the Windows font set. These pin down the
//! behaviour of a *chain*; the parser has its own tests.

use stage_text::{Font, FontChain, Role};

fn system_font(name: &str) -> Option<Vec<u8>> {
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
fn math_font() -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

/// Operators the reference decks actually set in mathematics.
const OPERATORS: [char; 7] = [
    '\u{222B}', // INTEGRAL
    '\u{2211}', // N-ARY SUMMATION
    '\u{221A}', // SQUARE ROOT
    '\u{221E}', // INFINITY
    '\u{2264}', // LESS-THAN OR EQUAL TO
    '\u{2265}', // GREATER-THAN OR EQUAL TO
    '\u{2260}', // NOT EQUAL TO
];

#[test]
fn the_body_font_contests_the_maths_font_for_operators() {
    // The starving font is the *primary* one, not some exotic late entry.
    // Arial covers every operator in this list, so a first-match chain led by
    // Arial never reaches the maths font for any of them.
    let Some(arial_data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let math_data = math_font();
    let arial = Font::parse(&arial_data).expect("arial");
    let math = Font::parse(&math_data).expect("math font");

    let contested: Vec<char> =
        OPERATORS.iter().copied().filter(|&c| arial.covers(c) && math.covers(c)).collect();

    assert_eq!(
        contested.len(),
        OPERATORS.len(),
        "expected Arial to contest every operator; got {contested:?}"
    );
}

#[test]
fn a_role_aware_chain_sends_operators_to_the_maths_font() {
    // Same font set, same order, different question asked of it. This is the
    // fix: the run's role decides who is consulted first.
    let (Some(arial_data), Some(emoji_data)) =
        (system_font("arial.ttf"), system_font("seguiemj.ttf"))
    else {
        stage_testkit::skip("arial.ttf and seguiemj.ttf are not both installed");
        return;
    };
    let math_data = math_font();
    let mut chain = FontChain::new();
    chain.push(Font::parse(&arial_data).expect("arial"), Role::Text);
    chain.push(Font::parse(&math_data).expect("math"), Role::Math);
    chain.push(Font::parse(&emoji_data).expect("emoji"), Role::Emoji);

    for ch in OPERATORS {
        let in_math = chain.resolve(ch, Role::Math).expect("covered");
        assert_eq!(chain.role(in_math.font), Some(Role::Math), "{ch:?} in a maths run");

        // And prose still gets the body typeface for the same character, which
        // is what makes this a preference rather than a remapping.
        let in_text = chain.resolve(ch, Role::Text).expect("covered");
        assert_eq!(chain.role(in_text.font), Some(Role::Text), "{ch:?} in a text run");
    }
}

#[test]
fn an_equation_resolves_to_a_single_typeface() {
    // The actual defect, stated as a property: every glyph of an equation
    // should come from one font. Before roles existed this failed, because
    // U+210B is the one character in the string Arial lacks.
    let Some(arial_data) = system_font("arial.ttf") else {
        stage_testkit::skip("arial.ttf not installed");
        return;
    };
    let math_data = math_font();
    let mut chain = FontChain::new();
    chain.push(Font::parse(&arial_data).expect("arial"), Role::Text);
    chain.push(Font::parse(&math_data).expect("math"), Role::Math);

    let equation = "\u{210B}(\u{03BE})=\u{2211}\u{222B}f\u{2264}\u{221E}";
    let used: Vec<usize> =
        equation.chars().filter_map(|c| chain.resolve(c, Role::Math)).map(|r| r.font).collect();

    assert!(!used.is_empty(), "nothing resolved");
    let first = used[0];
    assert!(
        used.iter().all(|&f| f == first),
        "equation split across fonts {used:?}; every glyph should come from one"
    );
    assert_eq!(chain.role(first), Some(Role::Math), "and that one should be the maths font");
}

#[test]
fn no_font_in_the_chain_covers_unicode_subscripts() {
    // Another finding from the same render: 'W\u{2081}' lost its subscript
    // entirely. The maths font does not map U+2081, and that is correct — maths
    // layout positions a scaled-down regular digit rather than reaching for the
    // subscript codepoint, which is Phase 8's job. Recorded so this is not
    // re-diagnosed as a cmap bug later.
    let math_data = math_font();
    let math = Font::parse(&math_data).expect("math font");
    assert!(!math.covers('\u{2081}'), "if this changes, the Phase 8 note can be revisited");
    assert!(math.covers('1'), "the regular digit is what maths layout will scale down");
}

#[test]
fn the_emoji_font_has_outlines_under_its_colour_layers() {
    // Written when COLR was not implemented, to show that the work would be
    // additive rather than a rewrite. It is implemented now — `colr.rs`, v0
    // layer records — and this still earns its place for the other reason: a
    // base glyph with no outline of its own would draw as nothing wherever
    // colour is unavailable, which is every PDF export of a monochrome glyph
    // and every font whose palette cannot be resolved.
    let Some(data) = system_font("seguiemj.ttf") else {
        stage_testkit::skip("seguiemj.ttf not installed");
        return;
    };
    let font = Font::parse(&data).expect("emoji font");
    assert!(font.has_color(), "should advertise COLR/CPAL");

    for ch in ['\u{26D4}', '\u{26A1}', '\u{1F517}', '\u{1F30A}', '\u{2705}'] {
        let glyph = font.glyph(ch).unwrap_or_else(|| panic!("{ch:?} is not mapped"));
        assert!(
            font.outline(glyph).is_some(),
            "{ch:?} has no base outline, so it would draw as nothing today"
        );
    }
}
