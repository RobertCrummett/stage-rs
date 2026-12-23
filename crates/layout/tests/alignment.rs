//! Where lines sit inside the thing that holds them.
//!
//! Alignment is the part of layout a reader notices instantly and a test
//! notices only if it asks about pixels. These render short stacks of lines and
//! measure the ink, because "centred" is a claim about where the marks are and
//! nothing weaker will catch a container quietly overriding an author.

use stage_core::{Abs, Color, Transform};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_text::{Cut, Font, FontChain, Role};

const SIZE: u32 = 400;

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
            size: Some(Abs::pt(24.0)),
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

/// The first and last inked columns of one row band, or `None` if it is empty.
fn span(canvas: &Canvas, rows: std::ops::Range<u32>) -> Option<(u32, u32)> {
    let mut first = None;
    let mut last = 0;
    for y in rows {
        for x in 0..canvas.width() {
            let px = canvas.pixels()[(y * canvas.width() + x) as usize];
            if px.to_rgba8()[..3] != [0, 0, 0] {
                first = Some(first.map_or(x, |f: u32| f.min(x)));
                last = last.max(x);
            }
        }
    }
    first.map(|f| (f, last))
}

/// Two lines, the second much shorter, so the alignment is unmistakable.
fn two_lines() -> Content {
    text("WWWWWWWWWW") + linebreak() + text("ii")
}

#[test]
fn a_centred_style_is_not_overridden_by_the_placement_it_sits_in() {
    // The reference deck's author panel is `place(bottom + right)` holding a
    // box holding centred lines. A container's alignment is a *default* --
    // `place(top + center)` centring its own lines is a convenience -- and an
    // explicit `align` in scope has to beat it, or the author has no way to say
    // what they mean.
    let Some(canvas) = draw(content![
        place(Bottom + Right).body(boxed().body(styled().align(Center).body(two_lines()))),
    ]) else {
        return;
    };

    // Two lines at 24pt: the long one first, the short one under it.
    let long = span(&canvas, 0..(SIZE - 26)).expect("the long line");
    let short = span(&canvas, (SIZE - 26)..SIZE).expect("the short line");

    let long_mid = f64::from(long.0 + long.1) / 2.0;
    let short_mid = f64::from(short.0 + short.1) / 2.0;
    assert!(
        (long_mid - short_mid).abs() < 6.0,
        "centred lines must share a centre: long {long:?} short {short:?}"
    );
}

#[test]
fn a_placement_still_supplies_the_alignment_when_nobody_asks() {
    // The other half of the rule: with no `align` in scope, the container's
    // own alignment is what a line gets. This is what makes
    // `place(top + center)[a \ b]` centre both lines.
    let Some(canvas) = draw(content![place(Top + Center).body(boxed().body(two_lines()))]) else {
        return;
    };
    let long = span(&canvas, 0..26).expect("the long line");
    let short = span(&canvas, 26..60).expect("the short line");
    let long_mid = f64::from(long.0 + long.1) / 2.0;
    let short_mid = f64::from(short.0 + short.1) / 2.0;
    assert!((long_mid - short_mid).abs() < 6.0, "long {long:?} short {short:?}");
}

/// The first and last inked rows of one column band, or `None` if it is empty.
fn rows(canvas: &Canvas, cols: std::ops::Range<u32>) -> Option<(u32, u32)> {
    let mut first = None;
    let mut last = 0;
    for y in 0..canvas.height() {
        for x in cols.clone() {
            let px = canvas.pixels()[(y * canvas.width() + x) as usize];
            if px.to_rgba8()[..3] != [0, 0, 0] {
                first = Some(first.map_or(y, |f: u32| f.min(y)));
                last = last.max(y);
            }
        }
    }
    first.map(|f| (f, last))
}

/// A tall panel with a word beside it, aligned however the caller says.
fn panel_and_word(align: impl Into<stage_doc::Align>) -> Content {
    content![place(Top + Left).at(Abs::pt(20.0), Abs::pt(20.0)).body(styled().align(align).body(
        boxed().width(Abs::pt(40.0)).height(Abs::pt(120.0)).fill(Color::WHITE)
            + space()
            + text("x"),
    )),]
}

#[test]
fn a_line_hangs_its_contents_from_the_top_unless_told_otherwise() {
    // The default, and the one the decks' inline boxes want: a panel or a
    // picture in a sentence starts where the line starts.
    let Some(canvas) = draw(panel_and_word(Left)) else {
        return;
    };
    let panel = rows(&canvas, 20..60).expect("the panel");
    let word = rows(&canvas, 62..120).expect("the word");
    assert!(
        word.0 < panel.0 + 30,
        "the word should sit at the top of the line: panel {panel:?} word {word:?}"
    );
}

#[test]
fn horizon_sits_a_line_on_a_shared_centre() {
    // §5.3's alignment on the other axis, and what the reference deck's
    // geologic legends ask for: a colour swatch level with the words beside it.
    let Some(canvas) = draw(panel_and_word(Left + Horizon)) else {
        return;
    };
    let panel = rows(&canvas, 20..60).expect("the panel");
    let word = rows(&canvas, 62..120).expect("the word");

    let middle = |(a, b): (u32, u32)| f64::from(a + b) / 2.0;
    assert!(
        (middle(panel) - middle(word)).abs() < 8.0,
        "centred, the two should share a middle: panel {panel:?} word {word:?}"
    );
}

#[test]
fn every_line_of_a_wrapped_paragraph_takes_the_alignment_in_scope() {
    // A left-aligned paragraph inside a right-placed box. Wrapping used to
    // start each new line with no alignment claimed, so the *last* line -- the
    // one nothing wrapped after -- fell back to the container's alignment and
    // flew off to the right on its own, while every line above it stayed left.
    //
    // Found by looking at a rendered slide, which is the only way to see it:
    // the block is the right width either way, and only one line inside it
    // moves.
    let content = place(Top + Right).body(boxed().width(Abs::pt(220.0)).body(
        styled().align(Left).size(Abs::pt(20.0)).body(text("wwww wwww wwww wwww wwww wwww ii")),
    ));
    let Some(canvas) = draw(content) else { return };

    // Every band that has ink must start at the same column.
    let mut starts = Vec::new();
    let mut y = 0;
    while y < SIZE {
        if let Some((first, _)) = span(&canvas, y..(y + 26).min(SIZE)) {
            starts.push(first);
        }
        y += 26;
    }
    assert!(starts.len() >= 2, "the paragraph must have wrapped: {starts:?}");
    let left = starts[0];
    for (i, start) in starts.iter().enumerate() {
        assert!(
            start.abs_diff(left) <= 2,
            "line {i} starts at {start}, the first at {left}: {starts:?}",
        );
    }
}
