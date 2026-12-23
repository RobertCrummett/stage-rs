//! Checking that a deck still looks the way it did.
//!
//! §36 asks for the reference presentations to become regression tests so that
//! a future build cannot silently break them. This is the machinery: compile a
//! deck, render every slide, compare each against a committed image.
//!
//! It lives in the facade rather than in a test file because every deck wants
//! it — `examples/demo` in this repository, and any talk somebody writes
//! later. A deck crate gets visual regression testing by writing one `#[test]`.
//!
//! # Why the images are small
//!
//! A slide at 1920 across is two megabytes of reference for a change that shows
//! at a tenth of that. The failures worth catching here are layout and colour,
//! not hinting, and those survive being shrunk.
//!
//! # Accepting a change
//!
//! ```text
//! UPDATE_GOLDEN=1 cargo test
//! ```
//!
//! Then **look at** the regenerated references before committing. One that
//! nobody inspected records the bug instead of catching it.

use stage_core::{Color, Severity};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Action, Session};
use stage_testkit::{Rgba, Tolerance, check_golden};

use crate::Deck;

/// A sensible width for a reference image: wide enough that a wrong line break
/// or a misplaced figure is unmistakable, small enough to be worth committing.
pub const REFERENCE_WIDTH: u32 = 480;

/// Renders every *state* and compares it against `{name}{n}.png`.
///
/// States, not slides, because §50 claims a static deck and a live presentation
/// are two representations of the same scene — so the images a deck exports are
/// the frames a presenter steps through. A slide with no steps has one state,
/// so a deck that does not use them is checked exactly as before.
///
/// Driven through a [`Session`], which is what makes the claim mean something:
/// the images come from the same code that shows the talk, including the state
/// machinery and the camera. Rendering the states some other way would test a
/// second implementation of them.
///
/// Returns how many states were **actually rendered and compared**, or `Ok(0)`
/// when the deck could not be compiled here for want of a font — the fonts
/// belong to the operating system, not to this repository, and a machine
/// without them should not fail a test it cannot run.
///
/// Two things this used to get wrong, both of which made a caller's assertion
/// agree with whatever happened:
///
/// - it returned `deck.state_count()`, the number it had been *asked* for, so
///   [`check`]'s `assert_eq!(count, expected)` compared a value with itself and
///   a loop that broke early would have gone unnoticed;
/// - it returned `Ok(0)` for *any* empty compilation, and the caller printed
///   `SKIP`. A deck that lays out to nothing on a machine that has every font it
///   asked for is a regression of the loudest kind, and it was reported as a
///   machine without Arial.
pub fn check_slides(deck: &Deck, name: &str, width: u32) -> Result<usize, String> {
    let compiled = deck.compile();

    // A deck that stops compiling is the loudest regression of all, and it must
    // not be reported as a set of *missing references*.
    let errors: Vec<&str> = compiled
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.as_str())
        .collect();
    if !errors.is_empty() {
        return Err(format!("{name} no longer compiles:\n  {}", errors.join("\n  ")));
    }

    if compiled.is_empty() {
        // A machine without the faces this deck names cannot answer the
        // question, and says so. A machine that has them and still laid out
        // nothing is a broken deck, and must not be able to hide behind the
        // same branch — which is how a stand-down comes to look like a pass.
        let missing = compiled.font_problems().any(|report| report.resolved.is_none());
        if missing {
            return Ok(0);
        }
        return Err(format!(
            "{name} produced no slides, and every face it asked for resolved on this \
             machine -- so this is the deck rather than the fonts"
        ));
    }

    let page_width = compiled.page.width.to_pt();
    let page_height = compiled.page.height.to_pt();
    if !(page_width.is_finite() && page_height.is_finite() && page_width > 0.0 && page_height > 0.0)
    {
        // The same guard `driver::framing` makes, for the same reason: a zero
        // width makes the scale infinite and the canvas allocation absurd.
        return Err(format!(
            "{name} has a {page_width} x {page_height} pt page, which cannot be drawn"
        ));
    }
    let scale = f64::from(width) / page_width;
    let height = (page_height * scale).round().max(1.0) as u32;
    let background = compiled.page.fill.unwrap_or(Color::WHITE);
    let expected = deck.state_count();
    let ink = background.to_rgba8();
    let mut rendered = 0usize;

    let mut session = Session::new(compiled);
    for index in 0..expected {
        // A state's camera move is animated for a presenter's benefit; an
        // exported image wants where it ends up, so any move is run out first.
        //
        // Bounded, because "until nothing is moving" is not a condition a
        // *video* ever meets: a looping clip is always about to change. Two
        // seconds of frames is far past any camera move and stops well short of
        // anything a video would do.
        for _ in 0..120 {
            if !session.tick(std::time::Duration::from_millis(16)) {
                break;
            }
        }

        let mut canvas = Canvas::filled(width, height, background);
        if let Some(scene) = session.deck.slide(session.slide()) {
            scene_render::render(
                scene,
                &mut canvas,
                session.view(scale),
                None,
                &session.deck.textures,
            );
        }
        let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        let actual =
            Rgba::new(canvas.width(), canvas.height(), bytes).ok_or("canvas size mismatch")?;

        // Before the comparison, and therefore before `UPDATE_GOLDEN` would
        // write it. A reference regenerated from a page that drew nothing agrees
        // with the bug for ever, and this repository has that scar: a golden
        // written from a blank page passed for as long as it took somebody to
        // open the file.
        let lit = actual.pixels.as_chunks::<4>().0.iter().filter(|p| p[..3] != ink[..3]).count();
        if lit == 0 {
            return Err(format!(
                "{name}, state {}: nothing was drawn -- every pixel is the page's own \
                 background. A reference written from this would record the fault \
                 rather than catch it.",
                index + 1
            ));
        }

        check_golden(&format!("{name}{}", index + 1), &actual, Tolerance::EXACT)?;
        rendered += 1;

        if index + 1 < expected {
            session.act(&Action::Advance);
        }
    }
    Ok(rendered)
}

/// [`check_slides`] at [`REFERENCE_WIDTH`], panicking with the message.
///
/// What a deck's own test calls:
///
/// ```no_run
/// # use stage::prelude::*;
/// # fn deck() -> Deck { Deck::new() }
/// #[test]
/// fn the_deck_still_looks_right() {
///     stage::regression::check(&deck(), "my_talk", 2);
/// }
/// ```
///
/// `expected` is how many *states* there should be — every press of the forward
/// key from the first slide to the last — asserted separately from the images
/// because a wrong count is a different failure and reads as several missing
/// references otherwise. That is the shape of a regression this project has
/// already had once.
#[track_caller]
pub fn check(deck: &Deck, name: &str, expected: usize) {
    assert_eq!(deck.state_count(), expected, "{name}: wrong number of states");
    match check_slides(deck, name, REFERENCE_WIDTH) {
        // The `SKIP: ` prefix is `stage_testkit::skip`'s, so a run counts the
        // same whoever printed it. Repeated rather than called: this is library
        // code, and the testkit is a dev-dependency a deck must not link.
        //
        // Reached only when a face this deck named is not on this machine;
        // `check_slides` fails rather than returning zero for anything else.
        Ok(0) => eprintln!("SKIP: {name} produced no slides here: a font it names is missing"),
        Ok(count) => assert_eq!(count, expected, "{name}: wrong number of states rendered"),
        Err(message) => panic!("{message}"),
    }
}
