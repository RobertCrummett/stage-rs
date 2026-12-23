//! Where inline mathematics sits in a line of prose.
//!
//! An equation in a sentence shares the sentence's **baseline**. That is the
//! whole requirement, and it is the one thing a reader notices instantly when
//! it is wrong: a sigma hanging below the words it belongs to.
//!
//! It was wrong. An expression taller than a capital — `sigma^2` is, because
//! the superscript rises above the cap — had its shift clamped to zero on the
//! reasoning that a line cannot grow upwards once the line above it has been
//! placed. True, and the wrong conclusion: clamping hangs the expression from
//! the *top* of the line and drops its baseline below the sentence. A line
//! grows upward by moving its own baseline down, which is what every
//! typesetter does.
//!
//! Measured in ink, because "sits on the baseline" is a claim about where the
//! marks are and nothing weaker settles it.

use stage_core::{Abs, Color, Transform};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, MathFont, NoAssets, render};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_text::{Cut, Font, FontChain, MathTable, Role};

const WIDTH: u32 = 900;
const HEIGHT: u32 = 300;
/// Big enough that a point of misplacement is several pixels.
const TEXT: f64 = 72.0;

/// The system's Arial, or `None` where there is not one.
fn text_face() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// The mathematics font, which travels with this project.
fn math_face() -> Option<Vec<u8>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).ok()
}

/// Lays a line out and draws it, or `None` without the fonts.
fn draw(body: Content) -> Option<Canvas> {
    let (text_bytes, math_bytes) = (text_face()?, math_face()?);
    let text_font = Font::parse(&text_bytes).ok()?;
    let math_font = Font::parse(&math_bytes).ok()?;
    let table = MathTable::parse(math_font.directory())?;

    let mut chain = FontChain::new();
    chain.push_cut(text_font, Role::Text, Cut::REGULAR);
    let math = MathFont { font: &math_font, table: &table };

    let page = Page {
        width: Abs::pt(f64::from(WIDTH)),
        height: Abs::pt(f64::from(HEIGHT)),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(TEXT)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: Some(&math) };
    let content = content![place(Top + Left).at(Abs::pt(20.0), Abs::pt(60.0)).body(body)];
    let out = render(&content, &page, &fonts, &mut NoAssets);
    let scene = out.slides.into_iter().next()?;

    let mut canvas = Canvas::filled(WIDTH, HEIGHT, Color::BLACK);
    scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    Some(canvas)
}

/// The lowest inked row in a band of columns, and the highest.
///
/// Columns rather than the whole canvas, so the words on the left and the
/// equation in the middle can be measured against each other.
fn ink(canvas: &Canvas, columns: std::ops::Range<u32>) -> Option<(u32, u32)> {
    let mut top = None;
    let mut bottom = 0;
    for y in 0..canvas.height() {
        for x in columns.clone() {
            if canvas.pixels()[(y * canvas.width() + x) as usize].to_rgba8()[..3] != [0, 0, 0] {
                top = Some(top.map_or(y, |t: u32| t.min(y)));
                bottom = bottom.max(y);
                break;
            }
        }
    }
    top.map(|t| (t, bottom))
}

/// Where the words end and the equation begins, in columns.
///
/// Found from the ink rather than computed: the first gap of blank columns
/// after the leading `H` is the space before the equation.
fn columns_of_the_equation(canvas: &Canvas) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
    let inked = |x: u32| {
        (0..canvas.height()).any(|y| {
            canvas.pixels()[(y * canvas.width() + x) as usize].to_rgba8()[..3] != [0, 0, 0]
        })
    };
    let first = (0..canvas.width()).find(|x| inked(*x)).expect("some ink");
    let gap = (first..canvas.width()).find(|x| !inked(*x)).expect("a gap after the word");
    let second = (gap..canvas.width()).find(|x| inked(*x)).expect("ink after the gap");
    let end = (second..canvas.width()).find(|x| !inked(*x)).unwrap_or(canvas.width());
    (first..gap, second..end)
}

/// How far the equation's baseline sits below the words', in pixels.
///
/// Both `H` and every expression tested here rest *on* the baseline with no
/// descender, so the bottom of the ink is the baseline for both.
fn baseline_drop(source: &str) -> Option<f64> {
    let canvas = draw(text("H ") + math(source) + text(" H"))?;
    let (word, equation) = columns_of_the_equation(&canvas);
    let (_, word_bottom) = ink(&canvas, word).expect("the word has ink");
    let (_, equation_bottom) = ink(&canvas, equation).expect("the equation has ink");
    Some(f64::from(equation_bottom) - f64::from(word_bottom))
}

#[test]
fn a_short_expression_sits_on_the_line() {
    // The case that always worked: `x` is no taller than a capital, so nothing
    // had to grow and nothing was clamped.
    let Some(drop) = baseline_drop("x") else { return };
    assert!(drop.abs() <= 2.0, "an inline `x` sits {drop} pixels off the baseline");
}

#[test]
fn an_expression_taller_than_a_capital_still_sits_on_the_line() {
    // The case that did not. `sigma^2` is a superscript above a Greek letter,
    // which reaches past the cap height of the words around it -- and it used
    // to be pushed down by the whole of the excess.
    let Some(drop) = baseline_drop("sigma^2") else { return };
    assert!(drop.abs() <= 2.0, "`sigma^2` sits {drop} pixels below the baseline of its sentence");
}

#[test]
fn a_subscript_hangs_below_the_line_rather_than_pushing_the_expression_up() {
    // `x_i^2` reaches above the cap *and* below the baseline. The subscript
    // descends, exactly as a `g` in the prose would, and the `x` itself stays
    // on the line.
    let Some(canvas) = draw(text("H ") + math("x_i^2") + text(" H")) else { return };
    let (word, equation) = columns_of_the_equation(&canvas);
    let (word_top, word_bottom) = ink(&canvas, word).expect("the word has ink");
    let (equation_top, equation_bottom) = ink(&canvas, equation).expect("the equation has ink");

    // The subscript is below the words' baseline. That is the point: the `x`
    // is on the line and its script hangs off it, rather than the whole
    // expression being pushed down until its top fits.
    assert!(equation_bottom > word_bottom, "the subscript should hang below the baseline");

    // And it hangs by a script's worth, not an expression's. How far a
    // superscript reaches *above* is a fact about the font's design rather
    // than about layout, so it is not asserted here; `x^2` below tests the
    // thing that is layout's, which is that the baseline did not move.
    let cap = f64::from(word_bottom - word_top);
    let hang = f64::from(equation_bottom - word_bottom);
    assert!(hang < cap, "the subscript hangs {hang} below a baseline, of a cap height of {cap}");
    let _ = equation_top;
    let _ = word_top;
}

#[test]
fn a_superscript_does_not_move_the_baseline_it_sits_over() {
    // The narrow version of the same fix, on the plainest expression that
    // shows it. Anything with a script is taller than its base.
    let Some(drop) = baseline_drop("x^2") else { return };
    assert!(drop.abs() <= 2.0, "`x^2` sits {drop} pixels off the baseline of its sentence");
}

#[test]
fn a_tall_expression_pushes_the_line_down_rather_than_into_the_one_above() {
    // The line grows by moving its own baseline down. So the sentence with an
    // equation in it sits *lower* than the same sentence without one -- and
    // never higher, which would put the equation over whatever is above.
    let (Some(plain), Some(tall)) =
        (draw(text("H ") + math("x") + text(" H")), draw(text("H ") + math("x^2") + text(" H")))
    else {
        return;
    };
    let (plain_top, _) = ink(&plain, 0..WIDTH).expect("ink");
    let (tall_top, _) = ink(&tall, 0..WIDTH).expect("ink");
    assert!(
        tall_top >= plain_top,
        "a taller line must not reach above where the plain one started: {tall_top} against {plain_top}",
    );
}

#[test]
fn a_displayed_equation_stays_on_the_line_it_was_written_on() {
    // `display_math` chooses the style and nothing about where the equation
    // goes. Its documentation said "on its own line" and layout never did
    // that; the documentation is what was wrong, because a label beside a
    // displayed equation is a row decks write on purpose. This pins the
    // reading the two now share: the words either side are on one row, with
    // the equation between them.
    let Some(canvas) = draw(text("H ") + display_math("x") + text(" H")) else {
        return;
    };
    let (word, equation) = columns_of_the_equation(&canvas);
    let (word_top, word_bottom) = ink(&canvas, word).expect("the first word has ink");
    let (after_top, after_bottom) =
        ink(&canvas, equation.end..WIDTH).expect("the word after the equation is drawn");
    assert_eq!(
        (word_top, word_bottom),
        (after_top, after_bottom),
        "the words either side of a displayed equation are on one line"
    );
    // And it is hung from the top of that line, as a figure is, rather than
    // from the baseline: that is the half `math` does and this does not.
    let (equation_top, _) = ink(&canvas, equation).expect("the equation has ink");
    assert!(
        equation_top >= word_top,
        "a displayed equation starts at the top of its line: {equation_top} against {word_top}"
    );
}
