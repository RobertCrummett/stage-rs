//! How far apart lines and paragraphs sit.
//!
//! §5.3 lists paragraph leading and paragraph spacing separately, and the
//! reference decks set them separately and to different values on the same
//! block. Both are measured here rather than asserted structurally: the gap
//! between two lines is a claim about where the ink is, and only ink settles
//! it.

use stage_core::{Abs, Color, Transform};
use stage_deck::Styled;
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_text::{Cut, Font, FontChain, Role};

const SIZE: u32 = 400;
/// The size every line in these tests is set at.
const TEXT: f64 = 24.0;

/// How tall a capital is at [`TEXT`], which is what a line's box measures.
fn cap() -> Option<f64> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    Some(font.cap_height(TEXT))
}

/// The system's Arial, or `None` where there is not one.
fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// Lays a slide out and draws it, or `None` without a font.
fn draw(content: Content) -> Option<Canvas> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);

    let page = Page {
        width: Abs::pt(f64::from(SIZE)),
        height: Abs::pt(f64::from(SIZE)),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(TEXT)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: None };
    let out = render(&content, &page, &fonts, &mut NoAssets);
    let scene = out.slides.into_iter().next()?;

    let mut canvas = Canvas::filled(SIZE, SIZE, Color::BLACK);
    scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    Some(canvas)
}

/// The topmost inked row of each band of ink, top to bottom.
///
/// One entry per line of text, because a line of 24pt type is separated from
/// the next by blank rows however tight the leading gets.
fn bands(canvas: &Canvas) -> Vec<u32> {
    let mut tops = Vec::new();
    let mut inside = false;
    for y in 0..canvas.height() {
        let inked = (0..canvas.width()).any(|x| {
            canvas.pixels()[(y * canvas.width() + x) as usize].to_rgba8()[..3] != [0, 0, 0]
        });
        if inked && !inside {
            tops.push(y);
        }
        inside = inked;
    }
    tops
}

/// Two lines of the same word, so every band is the same shape.
fn two_lines(style: Styled) -> Content {
    content![place(Top + Left).body(style.body(text("Hxx") + linebreak() + text("Hxx")))]
}

/// Two paragraphs of it.
fn two_paragraphs(style: Styled) -> Content {
    content![place(Top + Left).body(style.body(text("Hxx") + parbreak() + text("Hxx")))]
}

/// The distance between the first two bands of ink.
fn step(canvas: &Canvas) -> f64 {
    let tops = bands(canvas);
    assert!(tops.len() >= 2, "expected two bands of ink, found {}", tops.len());
    f64::from(tops[1] - tops[0])
}

#[test]
fn leading_is_a_multiple_of_the_size_in_force() {
    // An em is what the decks write, and it is the right unit: leading that did
    // not follow the size would have to be restated wherever the size changes.
    let (Some(tight), Some(loose)) =
        (draw(two_lines(styled().leading(em(0.3)))), draw(two_lines(styled().leading(em(1.3)))))
    else {
        return;
    };
    let (tight, loose, cap) = (step(&tight), step(&loose), cap().expect("a font"));

    // A line advances by its own box -- the baseline to the capitals -- plus
    // whatever leading is asked for, and an extra em of leading adds an extra
    // size on top of that.
    assert!(
        (tight - cap - 0.3 * TEXT).abs() < 2.0,
        "0.3em of leading should advance by the cap height and a bit: {tight}"
    );
    assert!((loose - tight - TEXT).abs() < 2.0, "1em should add a size: {tight} -> {loose}");
}

#[test]
fn paragraph_spacing_is_set_separately_from_leading() {
    // The distinction §5.3 draws, and one the decks rely on: a caption with
    // tight lines and loose paragraphs. Same leading in both, different
    // spacing, so anything that came out of the leading would show up here as
    // no difference at all.
    let style = || styled().leading(em(0.3));
    let (Some(tight), Some(loose)) = (
        draw(two_paragraphs(style().spacing(em(0.3)))),
        draw(two_paragraphs(style().spacing(em(1.3)))),
    ) else {
        return;
    };
    let (tight, loose, cap) = (step(&tight), step(&loose), cap().expect("a font"));

    assert!(
        (tight - cap - 0.3 * TEXT).abs() < 2.0,
        "spacing, not leading, is what separates two paragraphs: {tight}"
    );
    assert!((loose - tight - TEXT).abs() < 2.0, "1em should add a size: {tight} -> {loose}");
}

#[test]
fn a_paragraph_break_is_still_looser_than_a_line_break_by_default() {
    // Nothing set: the behaviour that existed before the setting did, kept
    // because a deck that never mentions spacing must not change.
    let (Some(lines), Some(paragraphs)) =
        (draw(two_lines(styled())), draw(two_paragraphs(styled())))
    else {
        return;
    };
    assert!(
        step(&paragraphs) > step(&lines) + 4.0,
        "a paragraph should open up: {} vs {}",
        step(&lines),
        step(&paragraphs)
    );
}

#[test]
fn two_list_items_are_at_least_as_far_apart_as_two_lines_of_one() {
    // The items used to touch. A wrapped item's own lines are a leading apart,
    // but the advance from one item to the next was the line box alone -- so a
    // list read as *less* separated between its items than inside them, which
    // is the wrong way round and looks like a collision as soon as an item
    // wraps.
    //
    // Found by looking at a rendered slide of `examples/06-lists.rs`, where
    // three bullets of three lines each ran into one another.
    let one = styled().leading(em(0.4));
    let two = styled().leading(em(0.4));
    let (Some(lines), Some(items)) = (
        draw(two_lines(one)),
        draw(content![place(Top + Left).body(two.body(list(["Hxx", "Hxx"])))]),
    ) else {
        return;
    };
    let (within, between) = (step(&lines), step(&items));
    assert!(
        between >= within - 1.0,
        "items {between} apart, lines within one item {within}: a list must not close up \
         between its items",
    );
}

#[test]
fn a_stated_paragraph_spacing_opens_a_list_up() {
    // A list item is a block, so `spacing` is the setting that separates two of
    // them -- the same word that separates two paragraphs, meaning the same
    // thing.
    let (Some(tight), Some(loose)) = (
        draw(content![
            place(Top + Left).body(styled().leading(em(0.3)).body(list(["Hxx", "Hxx"])))
        ]),
        draw(content![
            place(Top + Left)
                .body(styled().leading(em(0.3)).spacing(em(1.5)).body(list(["Hxx", "Hxx"])))
        ]),
    ) else {
        return;
    };
    assert!(
        step(&loose) > step(&tight) + 10.0,
        "an extra 1.5em of spacing must open the list: {} against {}",
        step(&loose),
        step(&tight),
    );
}
