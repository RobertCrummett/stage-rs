//! What an exported equation can say about itself.
//!
//! A maths glyph is placed individually by the equation rather than gathered
//! into a run, so each one carries its own claim about which character it is.
//! That claim is what makes an exported PDF selectable, searchable and
//! copyable, and §56 requires mathematics to export as text rather than as
//! outlines.
//!
//! The claim is built by turning the font's character map round, and **a maths
//! font has glyphs no character map can reach**. Every large operator, every
//! delimiter and every radical sign is drawn at two or more sizes; only the
//! ordinary one is in the `cmap`, and the rest are reachable through `MATH`
//! alone. So a lookup by character found the ordinary glyph and nothing else,
//! and every enlarged one exported as an anonymous outline.
//!
//! Nobody noticed while displayed operators were being set at their ordinary
//! size, because then the only glyphs affected were stretched brackets — and no
//! test asked a bracket to come back out of a PDF. Setting sums at their
//! display size (§7) made the summation sign one of them, and the export test
//! failed the same afternoon.

use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, MathFont, NoAssets, render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, MathTable, Role};

/// The mathematics font, which travels with this project.
fn math_face() -> Option<Vec<u8>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).ok()
}

/// The system's Arial, or `None` where there is not one.
///
/// Needed only because a page wants a text font; nothing here is prose.
fn text_face() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// Lays out one equation and hands back the scene, or `None` without the fonts.
fn scene_of(body: Content) -> Option<Scene> {
    let (text_bytes, math_bytes) = (text_face()?, math_face()?);
    let text_font = Font::parse(&text_bytes).ok()?;
    let math_font = Font::parse(&math_bytes).ok()?;

    // The maths font goes into the *chain* as well as being handed over as the
    // maths font. That is how a deck is put together, and it is load-bearing
    // here: what a glyph says is looked up through the chain, so a maths font
    // that is only on the side produces an equation that says nothing at all.
    let mut chain = FontChain::new();
    chain.push_cut(text_font, Role::Text, Cut::REGULAR);
    chain.push_cut(math_font, Role::Math, Cut::REGULAR);
    let font = chain.font(1)?;
    let table = MathTable::parse(font.directory())?;
    let math = MathFont { font, table: &table };

    let page = Page {
        width: Abs::inches(8.0),
        height: Abs::inches(4.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(48.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: Some(&math) };
    let content = content![place(Top + Left).at(Abs::inches(0.5), Abs::inches(1.0)).body(body)];
    render(&content, &page, &fonts, &mut NoAssets).slides.into_iter().next()
}

/// Every character the scene's glyphs claim to be.
///
/// Read off the scene rather than out of the exporter, because this is the
/// claim the exporter writes down — a test that asked the PDF would need
/// `pdftotext` and would be testing poppler's decoding as much as this.
fn spoken(scene: &Scene) -> String {
    scene.nodes().iter().filter_map(|node| node.text.as_ref()).map(|run| run.text.clone()).collect()
}

/// A displayed summation says it is a summation, at its display size.
///
/// The regression that started this: the display sigma is glyph 6872 in New
/// Computer Modern and the `cmap` maps U+2211 to glyph 992, so the drawn glyph
/// was in no lookup and the exported equation had a hole where its operator
/// should be.
#[test]
fn a_displayed_summation_exports_as_a_summation() {
    let Some(scene) = scene_of(display_math("sum_(i=1)^n a_i")) else { return };
    let said = spoken(&scene);
    assert!(
        said.contains('\u{2211}'),
        "the summation sign is not in what the equation says it is: {said:?}",
    );
}

/// And so does a delimiter that had to grow.
///
/// This was already broken before display operators were, and by the same
/// cause. A fraction inside parentheses stretches them past anything in the
/// character map, so a reader copying the equation out of a PDF got the
/// fraction without its brackets — which is not the same equation.
#[test]
fn a_stretched_delimiter_exports_as_its_delimiter() {
    // Tall enough that the brackets cannot be the ordinary ones: a fraction
    // whose halves are themselves scripted.
    let Some(scene) = scene_of(display_math("(a^2/b_1)")) else { return };
    let said = spoken(&scene);
    for (bracket, which) in [('(', "opening"), (')', "closing")] {
        assert!(
            said.contains(bracket),
            "the {which} bracket is not in what the equation says it is: {said:?}",
        );
    }
}

/// A brace assembled out of pieces stays silent, and deliberately so.
///
/// An extensible brace is one character drawn as a hook, a run of extenders and
/// a cusp. Each piece is a *fragment*, and giving every fragment the character
/// would put four or five copies of it into the extracted text — worse than the
/// gap it would be filling. Only whole pre-drawn variants speak.
#[test]
fn the_pieces_of_an_assembled_glyph_do_not_each_claim_the_character() {
    let Some(scene) = scene_of(display_math("overbrace(a + b + c + d + e + f)^n")) else {
        return;
    };
    let said = spoken(&scene);
    let braces = said.chars().filter(|c| *c == '\u{23DE}' || *c == '\u{FE37}').count();
    assert!(braces <= 1, "an assembled brace spoke {braces} times: {said:?}");
}

/// Ordinary glyphs were never affected and still are not.
///
/// The guard on the change above: it only ever adds to what a glyph can say,
/// and a character map entry always wins over a variant.
///
/// A *variable* comes back as its mathematical-italic codepoint rather than as
/// the letter that was typed, which is not a defect: `a` in an equation is
/// U+1D44E and a different character from `a` in prose, for the reasons
/// `variant.rs` sets out. What the glyph says is what the glyph is.
#[test]
fn ordinary_glyphs_still_say_what_they_are() {
    let Some(scene) = scene_of(display_math("a + b = c")) else { return };
    let said = spoken(&scene);
    for symbol in ['+', '=', '\u{1D44E}', '\u{1D44F}', '\u{1D450}'] {
        assert!(said.contains(symbol), "U+{:04X} went missing: {said:?}", symbol as u32);
    }
}
