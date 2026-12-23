//! The presentation session: compiling a deck and moving through it.
//!
//! Everything here runs without a window. That is the point of `Session`
//! holding no window handle: the frame loop is four lines of plumbing around
//! decisions that are all testable headlessly.
//!
//! The decks are built here rather than read from disk, because a deck is a
//! Rust program (§15b) and these are the smallest programs that exercise each
//! decision. They need the machine's fonts, and are skipped rather than failed
//! without them — the reason `real_fonts.rs` gives.

use std::path::{Path, PathBuf};

use stage_core::{Abs, Color, Link, Point, Size, Transform};
use stage_deck::prelude::*;
use stage_doc::{Item, Page, TextStyle};
use stage_render::{Canvas, scene_render};
use stage_runtime::action::Action;
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Camera, Session};

/// Where figures resolve from: the demonstration deck's own directory.
fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets")
}

fn request() -> FontRequest {
    FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    }
}

/// A page with white text at a stated size on black, which is what every deck
/// in this file wants and none of them is about.
fn page(size: f64) -> Page {
    Page {
        fill: Some(Color::BLACK),
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(size)),
            ..TextStyle::default()
        },
        ..Page::default()
    }
}

/// Lays out content the way the runtime does.
fn compile(content: impl IntoContent, page: Page) -> Compiled {
    Compiled::compile_content(&content.into_content(), page, &assets(), &request())
}

/// Two slides with something on each: a title, prose, a figure, an equation.
///
/// Stands in for a real deck in the tests that only need *a* deck — navigation,
/// dirtiness, camera framing. Deliberately not a copy of `examples/demo`: a
/// fixture that has to keep up with a deck somebody is editing is a fixture
/// that breaks for no reason.
fn sample() -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Ergodic").size(pt(96.0))),
        place(Top + Left)
            .at(inches(1.0), inches(2.6))
            .body(text("Optimised survey design.").size(pt(48.0))),
        Item::Pagebreak,
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Results").size(pt(96.0))),
        place(Top + Right)
            .at(inches(-1.0), inches(2.4))
            .body(tag("figure", image("mars.jpg").width(inches(6.5)),)),
    ]
}

/// A compiled deck, or `None` if this machine cannot set it.
///
/// The condition used to be "it produced no slides", which can never be true:
/// layout lays an empty document out as one empty page, and a machine with no
/// fonts at all produces a deck of blank slides rather than no slides. So the
/// skip never fired, and a machine without the fonts these tests need failed
/// them instead — asserting on text bounds that were all zero.
///
/// The two conditions that actually mean "not the deck this test is about" are
/// an error while compiling and a font chain that resolved nothing. Everything
/// here is prose in a typeface; without one there is nothing to measure.
fn usable(deck: Compiled) -> Option<Compiled> {
    if deck.diagnostics.has_errors() || deck.fonts.iter().all(|font| font.resolved.is_none()) {
        return None;
    }
    (!deck.is_empty()).then_some(deck)
}

/// The sample deck, or `None` if this machine cannot set it.
fn sample_deck() -> Option<Compiled> {
    usable(compile(sample(), page(60.0)))
}

macro_rules! deck_or_skip {
    () => {
        match sample_deck() {
            Some(deck) => deck,
            None => {
                stage_testkit::skip("the sample deck did not compile here");
                return;
            }
        }
    };
}

#[test]
fn the_sample_deck_compiles_without_errors() {
    let deck = compile(sample(), page(60.0));
    let errors: Vec<_> = deck
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.severity == stage_core::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(!deck.is_empty(), "the sample deck should produce slides");
}

#[test]
fn a_figure_that_is_not_there_is_a_diagnostic_rather_than_a_panic() {
    // §34: never crash on a malformed presentation if a useful diagnostic will
    // do. A deck is checked by `rustc` before it runs, so what is left for this
    // runtime to complain about is the world outside the program — and a
    // figure that has been moved or renamed is the most ordinary case of all.
    let deck =
        compile(place(Top + Left).body(image("no-such-figure.png").width(inches(3.0))), page(60.0));
    let text: String = deck.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(text.contains("no-such-figure.png"), "{text}");
}

#[test]
fn a_fresh_session_shows_the_first_slide_framed_whole() {
    let deck = deck_or_skip!();
    let page = Size::new(deck.page.width, deck.page.height);
    let session = Session::new(deck);
    assert_eq!(session.slide(), 0);
    assert!(session.camera().close_to(&Camera::framing(page), 1e-9));
    assert!(session.is_dirty(), "the first frame has not been drawn yet");
}

#[test]
fn advancing_moves_forward_and_stops_at_the_end() {
    // Clamping rather than wrapping: pressing forward after the last slide
    // means the talk is over, not start again.
    let deck = deck_or_skip!();
    let last = deck.len() - 1;
    let mut session = Session::new(deck);
    for _ in 0..last {
        session.act(&Action::Advance);
    }
    assert_eq!(session.slide(), last);
    session.act(&Action::Advance);
    assert_eq!(session.slide(), last, "the deck must not wrap");
}

#[test]
fn retreating_stops_at_the_first_slide() {
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Retreat);
    assert_eq!(session.slide(), 0);
}

#[test]
fn home_and_end_reach_both_ends() {
    let deck = deck_or_skip!();
    let last = deck.len() - 1;
    let mut session = Session::new(deck);
    session.act(&Action::LastSlide);
    assert_eq!(session.slide(), last);
    session.act(&Action::FirstSlide);
    assert_eq!(session.slide(), 0);
}

#[test]
fn a_window_with_no_pixels_in_it_still_has_a_usable_view() {
    // A window minimised, or dragged to nothing, or opened before the compositor
    // has given it a size, arrives as a 0x0 client area. The frame loop divides
    // the width by the page to get the device scale, so that frame is drawn at
    // scale zero -- and every transform built from it has to stay finite, or the
    // next frame at a real size inherits a `NaN` and draws an empty window with
    // nothing to say why (the same argument `--camera` refuses an infinity for).
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.set_viewport(Size::new(Abs::ZERO, Abs::ZERO));
    let finite = |t: Transform| {
        t.a.is_finite()
            && t.b.is_finite()
            && t.c.is_finite()
            && t.d.is_finite()
            && t.e.to_pt().is_finite()
            && t.f.to_pt().is_finite()
    };
    assert!(finite(session.view(0.0)), "{:?}", session.view(0.0));
    // And the actions a frame loop would still be delivering.
    session.act(&Action::ZoomBy { factor: 2.0, at: Point::ZERO });
    session.act(&Action::ResetCamera);
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_millis(16));
    assert!(finite(session.view(1.0)));
    // Then back to a real window, which must be drawable again.
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    assert!(finite(session.view(1.5)));
    assert!(session.camera().zoom.is_finite());
}

#[test]
fn home_on_the_first_slide_goes_to_the_top_of_it() {
    // Naming the slide already showing still means something: `Home` on the
    // first slide and `End` on the last both mean "take me to the top of this
    // one", and both did nothing at all -- the slide index was unchanged, so
    // the step was never reset and the key was indistinguishable from a broken
    // one on a deck of one slide.
    // Spelt out rather than through `staged_or_skip!`, which is defined further
    // down the file and so is not in scope here.
    let Some(deck) = staged_deck() else {
        stage_testkit::skip("the staged deck did not compile here");
        return;
    };
    let mut session = Session::new(deck);
    assert_eq!(session.states(), 4, "the staged slide has three steps");
    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    assert_eq!(session.state(), 3);

    session.act(&Action::FirstSlide);
    assert_eq!((session.slide(), session.state()), (0, 0), "Home reaches the top of the slide");

    session.act(&Action::LastSlide);
    assert_eq!(session.state(), 0, "End on the only slide is its first state, not its last");
}

#[test]
fn advancing_past_the_end_of_the_deck_stays_where_it_is() {
    // The other half of the same decision, and the reason the edge is applied
    // only when the index asked for was a real one: a presenter who reaches the
    // end and presses forward means "the talk is over". Stepping back to the
    // first state of the last slide is wrapping by another name.
    let Some(deck) = staged_deck() else {
        stage_testkit::skip("the staged deck did not compile here");
        return;
    };
    let mut session = Session::new(deck);
    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    assert_eq!(session.state(), 3);
    session.act(&Action::Advance);
    assert_eq!((session.slide(), session.state()), (0, 3), "the end of the talk is the end");
    session.act(&Action::NextSlide);
    assert_eq!((session.slide(), session.state()), (0, 3));
}

/// Runs the clock until the camera has stopped moving.
///
/// A wheel notch is eased rather than applied at once (see
/// `a_drag_applies_at_once_and_a_wheel_notch_eases`), so a test that cares
/// where the camera *ended up* has to let it get there.
fn settle(session: &mut Session) {
    for _ in 0..600 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            return;
        }
    }
    panic!("the camera never stopped moving");
}

#[test]
fn changing_slide_keeps_the_camera_until_escape() {
    // Where the presenter put the camera, it stays: a slide that jumps back to
    // where it began on every step is what a presenter called the bug (26
    // October 2026: "We should only restore to initial position when I press
    // ESC"). Framing each slide whole is still there to be asked for.
    let deck = deck_or_skip!();
    assert!(deck.len() >= 2, "the sample deck has two slides");
    let page = Size::new(deck.page.width, deck.page.height);
    let mut session = Session::new(deck);
    session.act(&Action::ZoomBy { factor: 4.0, at: Point::new(Abs::pt(10.0), Abs::pt(10.0)) });
    settle(&mut session);
    let zoomed = session.camera();
    assert!(zoomed.zoom > 1.5, "the zoom should have taken");

    session.act(&Action::Advance);
    assert_eq!(session.slide(), 1);
    assert!(
        session.camera().close_to(&zoomed, 1e-9),
        "the zoom was dropped: {:?}",
        session.camera()
    );

    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(session.camera().close_to(&Camera::framing(page), 1e-6), "{:?}", session.camera());

    // Asked for the other way, a new slide is framed whole.
    session.set_keep_view(false);
    session.act(&Action::ZoomBy { factor: 4.0, at: Point::new(Abs::pt(10.0), Abs::pt(10.0)) });
    settle(&mut session);
    session.act(&Action::Retreat);
    assert_eq!(session.slide(), 0);
    assert!(
        session.camera().close_to(&Camera::framing(page), 1e-9),
        "a new slide is framed whole: {:?}",
        session.camera()
    );
}

#[test]
fn a_camera_action_never_changes_the_slide() {
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    let slide = session.slide();
    for action in [
        Action::ZoomBy { factor: 2.0, at: Point::ZERO },
        Action::PanBy { dx: Abs::pt(50.0), dy: Abs::pt(20.0), at: None },
        Action::ResetCamera,
    ] {
        session.act(&action);
        assert_eq!(session.slide(), slide, "{action:?} changed the slide");
    }
}

#[test]
fn the_frame_is_only_dirty_when_something_changed() {
    // The loop sleeps on a clean frame, so a session that is always dirty
    // costs a core doing nothing and one that is never dirty shows a stale
    // slide. Both are silent.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.drawn();
    assert!(!session.is_dirty());

    session.act(&Action::ZoomBy { factor: 1.0, at: Point::ZERO });
    assert!(!session.is_dirty(), "a zoom of exactly 1 changes nothing");

    session.act(&Action::ZoomBy { factor: 2.0, at: Point::ZERO });
    assert!(session.is_dirty(), "a real zoom must ask for a redraw");

    session.drawn();
    session.act(&Action::FirstSlide);
    assert!(!session.is_dirty(), "already on the first slide");
}

#[test]
fn quitting_is_reported_rather_than_exiting() {
    // The loop decides when to stop; an action that called `exit` would take
    // the process down from inside a library.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    assert!(!session.is_quitting());
    session.act(&Action::Quit);
    assert!(session.is_quitting());
}

#[test]
fn the_sessions_view_matches_a_plain_render_when_the_camera_is_home() {
    // The claim the whole frame loop rests on: drawing through the camera is
    // the same operation the offline renderer already verifies, with a
    // different transform. At the home framing the transform is the identity,
    // so the pixels must be identical — not merely similar.
    let deck = deck_or_skip!();
    let scale = 640.0 / deck.page.width.to_pt();

    let mut through_camera = Canvas::filled(640, 360, Color::BLACK);
    let mut directly = Canvas::filled(640, 360, Color::BLACK);
    let scene = deck.slide(0).expect("a first slide").clone();

    let session = Session::new(deck);
    let textures = &session.deck.textures;
    scene_render::render(&scene, &mut through_camera, session.view(scale), None, textures);
    scene_render::render(&scene, &mut directly, Transform::uniform_scale(scale), None, textures);

    let differing = through_camera
        .pixels()
        .iter()
        .zip(directly.pixels())
        .filter(|(a, b)| a.to_rgba8() != b.to_rgba8())
        .count();
    assert_eq!(differing, 0, "{differing} pixels differ between the camera and plain paths");
}

#[test]
fn zooming_in_draws_more_ink_not_the_same_ink_larger() {
    // §18, at the session level. A scaled screenshot would keep the ink area
    // roughly constant as a fraction of the frame; re-rasterising a magnified
    // slide covers more of it, because more of each glyph is on screen.
    let deck = deck_or_skip!();
    let scale = 640.0 / deck.page.width.to_pt();
    let scene = deck.slide(0).expect("a first slide").clone();

    let mut session = Session::new(deck);
    let mut wide = Canvas::filled(640, 360, Color::BLACK);
    scene_render::render(&scene, &mut wide, session.view(scale), None, &session.deck.textures);

    session.act(&Action::ZoomBy { factor: 3.0, at: Point::new(Abs::pt(320.0), Abs::pt(180.0)) });
    settle(&mut session);
    let mut close = Canvas::filled(640, 360, Color::BLACK);
    scene_render::render(&scene, &mut close, session.view(scale), None, &session.deck.textures);

    let ink = |canvas: &Canvas| canvas.pixels().iter().filter(|c| c.to_rgba8()[0] > 8).count();
    assert!(
        ink(&close) > ink(&wide),
        "zoomed in covers {} pixels, out covers {}",
        ink(&close),
        ink(&wide)
    );
}

#[test]
fn resetting_the_camera_glides_rather_than_jumping() {
    // §19's point is the sense of where a detail sits relative to the whole.
    // A cut loses it; that is what the animation is for.
    let deck = deck_or_skip!();
    let page = Size::new(deck.page.width, deck.page.height);
    let mut session = Session::new(deck);
    session.act(&Action::ZoomBy { factor: 6.0, at: Point::new(Abs::pt(100.0), Abs::pt(80.0)) });
    settle(&mut session);
    let zoomed = session.camera();

    session.act(&Action::ResetCamera);
    assert!(session.is_animating(), "the reset should have started a move");
    assert!(
        session.camera().close_to(&zoomed, 1e-6),
        "the move must begin where the camera is, not at its destination"
    );

    // Run it out at 60 fps.
    let mut frames = 0;
    while session.tick(std::time::Duration::from_millis(16)) {
        frames += 1;
        assert!(frames < 600, "the move never finished");
    }
    assert!(frames > 5, "a move this long should take more than {frames} frames");
    assert!(session.camera().close_to(&Camera::framing(page), 1e-6));
    assert!(!session.is_animating());
}

#[test]
fn a_drag_applies_at_once_and_a_wheel_notch_eases() {
    // The two are not the same gesture, and used to be treated as one.
    //
    // A drag tracks a hand: the content must stay under the pointer, so easing
    // it slides the picture out from beneath the finger and reads as lag. A
    // wheel notch has no hand position to follow -- it is a discrete event --
    // and easing it is what makes a run of notches one movement rather than a
    // staircase. `tests/wheel.rs` covers the rest.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);

    session.act(&Action::PanBy { dx: Abs::pt(30.0), dy: Abs::ZERO, at: None });
    assert!(!session.is_animating(), "drag pan must apply at once");

    let before = session.camera().zoom;
    session.act(&Action::ZoomBy { factor: 2.0, at: Point::ZERO });
    assert!(session.is_animating(), "a wheel notch starts a movement");
    settle(&mut session);
    assert!(
        (session.camera().zoom - before * 2.0).abs() < 1e-6,
        "and finishes exactly where it was sent"
    );
}

#[test]
fn a_move_interrupted_by_a_wheel_zoom_stops_where_it_is() {
    // Otherwise the camera keeps gliding to the old destination while the
    // presenter is trying to zoom somewhere else.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::ZoomBy { factor: 8.0, at: Point::ZERO });
    settle(&mut session);
    let zoomed = session.camera();

    session.act(&Action::ResetCamera);
    session.tick(std::time::Duration::from_millis(100));
    assert!(session.is_animating());

    // The wheel now eases too, so "took control back" cannot be read off
    // `is_animating`. What it means is where the camera *ends up*: heading
    // somewhere near where it was, not carrying on to the whole page.
    session.act(&Action::ZoomBy { factor: 1.5, at: Point::ZERO });
    settle(&mut session);
    assert!(
        session.camera().zoom > zoomed.zoom / 4.0,
        "the abandoned reset must not carry on: was {}, now {}",
        zoomed.zoom,
        session.camera().zoom
    );
}

#[test]
fn ticking_with_nothing_moving_costs_nothing() {
    // The loop sleeps on this. A session that always claims to be animating
    // spins a core; one that never does freezes an animation mid-move.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    assert!(!session.tick(std::time::Duration::from_millis(16)));
    session.drawn();
    assert!(!session.tick(std::time::Duration::from_millis(16)));
    assert!(!session.is_dirty(), "an idle tick must not dirty the frame");
}

#[test]
fn a_slide_change_cuts_rather_than_gliding() {
    // The outgoing and incoming slides are different scenes, so an animated
    // move between their framings would slide the new slide in from the old
    // slide's zoom.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::ZoomBy { factor: 5.0, at: Point::ZERO });
    session.act(&Action::Advance);
    assert!(!session.is_animating(), "a slide change is a cut");
}

// --- states (§20) -----------------------------------------------------------

/// A slide that reveals a caption, dims the title, then pulls back.
///
/// Small enough to reason about and shaped like a real one: two tagged objects,
/// a reveal, a dim, and a camera move that returns.
fn staged() -> stage_doc::Slide {
    slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("title", "Ergodic")),
        place(Top + Left).at(inches(1.0), inches(4.0)).body(tag("caption", "why it matters")),
    ])
    .step(show("caption").look_at("caption"))
    .step(dim("title", 0.2))
    .step(whole_slide())
}

fn staged_deck() -> Option<Compiled> {
    let deck = Compiled::compile_slides(&[staged()], page(60.0), &assets(), &request());
    usable(deck)
}

macro_rules! staged_or_skip {
    () => {
        match staged_deck() {
            Some(deck) => deck,
            None => {
                stage_testkit::skip("the staged deck did not compile here");
                return;
            }
        }
    };
}

/// A deck of the staged slide followed by a plain one.
fn two_slide_deck() -> Option<Compiled> {
    let deck = Compiled::compile_slides(
        &[staged(), Content::from("second").into()],
        page(60.0),
        &assets(),
        &request(),
    );
    usable(deck)
}

/// How much ink a session's current state puts on a 640-wide canvas.
fn ink_of(session: &Session) -> usize {
    let scale = 640.0 / session.deck.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    canvas.pixels().iter().filter(|c| c.to_rgba8()[0] > 40).count()
}

#[test]
fn a_slide_without_steps_still_has_exactly_one_state() {
    // The property that lets every deck written so far keep working without
    // knowing states exist.
    let deck = deck_or_skip!();
    let session = Session::new(deck);
    assert_eq!(session.states(), 1);
    assert_eq!(session.state(), 0);
}

#[test]
fn each_step_is_one_more_state() {
    let deck = staged_or_skip!();
    let session = Session::new(deck);
    assert_eq!(session.states(), 4, "three steps, four states");
}

#[test]
fn advancing_walks_the_states_before_the_slides() {
    // §20 treats a slide's states and the deck's slides as one sequence, which
    // is what lets a presenter's remote be one button.
    let Some(deck) = two_slide_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    for expected in 1..4 {
        session.act(&Action::Advance);
        assert_eq!(session.slide(), 0, "still on the first slide");
        assert_eq!(session.state(), expected);
    }
    session.act(&Action::Advance);
    assert_eq!(session.slide(), 1, "out of states, so on to the next slide");
    assert_eq!(session.state(), 0);
}

#[test]
fn going_back_lands_on_the_last_state_of_the_previous_slide() {
    // Otherwise back-then-forward skips everything the previous slide built up,
    // which is exactly when a presenter is going back to point at it again.
    let Some(deck) = two_slide_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    session.act(&Action::GoToSlide(1));
    session.act(&Action::Retreat);
    assert_eq!(session.slide(), 0);
    assert_eq!(session.state(), 3, "the last state, not the first");
}

#[test]
fn the_down_arrow_skips_whatever_states_remain() {
    let Some(deck) = two_slide_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    assert_eq!(session.state(), 0);
}

#[test]
fn an_object_a_step_shows_is_not_drawn_before_it() {
    // The rule that makes an incremental reveal read the way a deck writes it.
    // Measured as ink, which is what "not drawn" looks like from outside.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    let before = ink_of(&session);

    session.act(&Action::Advance);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let after = ink_of(&session);
    assert!(after > before, "the caption should have appeared: {before} then {after}");
}

/// How much ink there is in the top third of the frame, where the title sits.
fn title_ink(session: &Session) -> usize {
    let scale = 640.0 / session.deck.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    (0..120)
        .flat_map(|y| (0..640).map(move |x| (x, y)))
        .filter(|&(x, y)| canvas.pixel(x, y).to_rgba8()[0] > 40)
        .count()
}

#[test]
fn dimming_reduces_ink_without_removing_it() {
    // A dim is a subtree opacity, not a colour change and not a hide: the object
    // stays where it is and stays legible. Measured over the title alone,
    // because the caption appears in between and would confuse a total.
    //
    // The first and last states both frame the whole slide, so the camera is not
    // what changed.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    let bright = title_ink(&session);

    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(session.state(), 3, "the state that pulls back out");

    let dimmed = title_ink(&session);
    assert!(dimmed > 0, "dimming is not hiding");
    assert!(dimmed < bright, "the dimmed title should show less ink: {bright} then {dimmed}");
}

#[test]
fn a_states_camera_is_the_same_however_it_was_reached() {
    // The camera is a property of the state, not of the key that got there.
    // Otherwise pressing back into a framed state leaves the camera wherever
    // the presenter last dragged it.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let forwards = session.camera();
    assert!(forwards.zoom > 1.5, "framing the caption moves closer: {forwards:?}");

    session.act(&Action::Advance);
    session.act(&Action::Advance);
    session.act(&Action::Retreat);
    session.act(&Action::Retreat);
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(session.state(), 1);
    assert!(
        session.camera().close_to(&forwards, 1e-6),
        "arriving backwards framed something else: {:?}",
        session.camera()
    );
}

#[test]
fn a_state_reached_backwards_looks_the_same_as_one_reached_forwards() {
    // The property that makes states total: each carries the final value of
    // every node any step touches, so nothing has to be undone and no order of
    // arrival is special.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let forwards = ink_of(&session);

    for _ in 0..2 {
        session.act(&Action::Advance);
    }
    session.act(&Action::Retreat);
    session.act(&Action::Retreat);
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(session.state(), 1);
    assert_eq!(ink_of(&session), forwards, "the same state must draw the same thing");
}

/// A shift after a scale moves by the distance the deck asked for.
///
/// The two compose, and the order they compose in is the whole of this test. A
/// page-space movement has to be applied **over** whatever the earlier changes
/// built, not underneath them: applied underneath, a shift of one inch after a
/// scale of two moves the object two inches, because the scale is still waiting
/// to be applied to it.
///
/// Asserted against the *scale alone* rather than against an absolute
/// rectangle, so it says the one thing it is about — the shift moved it by an
/// inch — and stays true if anything else about the layout changes.
#[test]
fn a_shift_after_a_scale_moves_by_the_stated_distance() {
    let body = content![
        place(Top + Left)
            .at(inches(2.0), inches(2.0))
            .body(tag("thing", text("hello").size(pt(60.0))))
    ];
    let bounds_after = |steps: Vec<stage_doc::Step>| {
        let mut built = slide(body.clone());
        for step in steps {
            built = built.step(step);
        }
        let deck = Compiled::compile_slides(&[built], page(60.0), &assets(), &request());
        if deck.is_empty() {
            return None;
        }
        let mut session = Session::new(deck);
        // No fade: the state's final values, not a frame part way there.
        session.fade_duration = std::time::Duration::ZERO;
        for _ in 0..session.states() {
            session.act(&Action::Advance);
        }
        while session.tick(std::time::Duration::from_millis(16)) {}
        let scene = session.deck.slide(0).expect("a slide");
        let id = scene.find(&stage_core::Name::new("thing").expect("a name")).expect("the tag");
        Some(scene.world_bounds(id))
    };

    let Some(scaled) = bounds_after(vec![scale("thing", 2.0)]) else {
        stage_testkit::skip("could not compile");
        return;
    };
    let both = bounds_after(vec![scale("thing", 2.0), shift("thing", inches(1.0), inches(0.0))])
        .expect("it compiled once already");

    let moved = both.min.x - scaled.min.x;
    assert!(
        (moved - Abs::inches(1.0)).to_pt().abs() < 0.01,
        "an inch after a scale of two must be an inch, not {} inches",
        moved.to_inches(),
    );
    assert!(
        (both.width() - scaled.width()).to_pt().abs() < 0.01,
        "and a shift must not resize anything",
    );
}

#[test]
fn a_step_may_be_given_a_name() {
    let deck = Compiled::compile_slides(
        &[slide(content![place(Top + Left).body(tag("x", "hello"))])
            .step(dim("x", 0.5).label("dimmed"))],
        page(60.0),
        &assets(),
        &request(),
    );
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    assert_eq!(session.state_label(), None, "the slide as written has no label");
    session.act(&Action::Advance);
    assert_eq!(session.state_label(), Some("dimmed"));
}

#[test]
fn a_step_naming_something_that_is_not_there_is_reported() {
    // §17 and §34: a tag renamed in the body and not in the steps is the exact
    // failure stable identity exists to catch, and it must not be a key press
    // that quietly does nothing.
    let deck = Compiled::compile_slides(
        &[slide(content![place(Top + Left).body(tag("here", "hello"))]).step(show("elsewhere"))],
        page(60.0),
        &assets(),
        &request(),
    );
    let text: String = deck.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(text.contains("elsewhere"), "{text}");
}

#[test]
fn a_slide_with_steps_still_lays_out_once() {
    // §24: a state change is a property change, not a layout change. If the
    // states were separate scenes this would be four of them.
    let deck = staged_or_skip!();
    assert_eq!(deck.len(), 1, "one slide");
    assert_eq!(deck.states(0).len(), 4, "four states of it");
}

// --- animated state changes (§21, §51) --------------------------------------

/// What a named object's opacity is on a slide, as the scene currently holds it.
fn opacity_of(session: &Session, slide: usize, name: &str) -> f32 {
    let scene = session.deck.slide(slide).expect("a slide");
    let id = scene.find(&stage_core::Name::new(name).expect("a valid name")).expect("named");
    scene.get(id).expect("a node").opacity
}

#[test]
fn a_revealed_object_fades_in_rather_than_appearing() {
    // §21 at the state level. Visibility is a step and there is no value half
    // way between drawn and not drawn, so the fade is what the eye reads.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    assert_eq!(opacity_of(&session, 0, "caption"), 1.0, "hidden, at its own opacity");

    session.act(&Action::Advance);
    assert_eq!(opacity_of(&session, 0, "caption"), 0.0, "on screen, invisible");
    assert!(session.is_animating());

    session.tick(std::time::Duration::from_millis(60));
    let part_way = opacity_of(&session, 0, "caption");
    assert!(part_way > 0.0 && part_way < 1.0, "part way through: {part_way}");

    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(opacity_of(&session, 0, "caption"), 1.0, "landed exactly");
}

#[test]
fn a_dim_eases_to_exactly_the_opacity_the_deck_asked_for() {
    // Exactly, because a fade that stops a shade short is invisible on screen
    // and a difference in an exported image. It stopped one frame short once.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    for _ in 0..2 {
        session.act(&Action::Advance);
    }
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(session.state(), 2);
    assert_eq!(opacity_of(&session, 0, "title"), 0.2);
}

#[test]
fn nothing_is_animating_once_a_state_has_settled() {
    // The loop sleeps on this. A session that always claims to be moving spins
    // a core drawing the same frame.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert!(!session.is_animating());
    assert!(!session.tick(std::time::Duration::from_millis(16)));
}

#[test]
fn a_state_arrived_at_without_animating_does_not_fade() {
    // The first frame of a presentation, and every slide change. A deck whose
    // opening slide reveals things must open with them hidden rather than
    // fading them all in at once.
    let deck = staged_or_skip!();
    let session = Session::new(deck);
    assert!(!session.is_animating(), "the first state is not an animation");
}

#[test]
fn a_finished_animation_is_reported() {
    // §51 asks for completion callbacks; this is that, reported rather than
    // called back into the caller mid-frame.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    assert!(session.just_finished().is_empty(), "nothing has finished yet");

    while session.tick(std::time::Duration::from_millis(16)) {}
    assert_eq!(session.just_finished().len(), 1, "the caption landed");
}

#[test]
fn changing_slide_lands_whatever_was_fading() {
    // A fade abandoned half way would leave that slide showing a ghost for
    // good, and the presenter would find it on the way back.
    let deck = Compiled::compile_slides(
        &[staged(), Content::from("second").into()],
        page(60.0),
        &assets(),
        &request(),
    );
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_millis(30));
    assert!(session.is_animating(), "mid-fade");

    session.act(&Action::NextSlide);
    assert!(!session.is_animating(), "the fade does not follow us to the next slide");
    assert_eq!(opacity_of(&session, 0, "caption"), 1.0, "it landed rather than freezing");
}

#[test]
fn stepping_again_mid_fade_carries_on_from_where_it_is() {
    // §51 interruption. Restarting from the state before would make a presenter
    // stepping quickly watch everything snap backwards first.
    let deck = staged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_millis(60));
    let mid = opacity_of(&session, 0, "caption");
    assert!(mid > 0.0 && mid < 1.0);

    // The next step does not mention the caption, so the caption should simply
    // finish arriving rather than restart.
    session.act(&Action::Advance);
    assert!(
        opacity_of(&session, 0, "caption") >= mid,
        "the caption jumped backwards: {mid} then {}",
        opacity_of(&session, 0, "caption")
    );
}

#[test]
fn an_animated_state_settles_where_an_unanimated_one_would() {
    // The property that makes an exported deck and a presented one the same
    // thing: animation is how a state is *reached*, never what it is.
    let deck = staged_or_skip!();
    let mut animated = Session::new(deck);
    for _ in 0..2 {
        animated.act(&Action::Advance);
    }
    while animated.tick(std::time::Duration::from_millis(16)) {}

    let mut cut = Session::new(staged_deck().expect("compiled once already"));
    // Arriving by a slide jump rather than a step, which does not animate.
    cut.act(&Action::LastSlide);
    cut.act(&Action::Advance);
    cut.act(&Action::Advance);
    while cut.tick(std::time::Duration::from_millis(16)) {}

    assert_eq!(animated.state(), cut.state());
    assert_eq!(opacity_of(&animated, 0, "title"), opacity_of(&cut, 0, "title"));
    assert_eq!(opacity_of(&animated, 0, "caption"), opacity_of(&cut, 0, "caption"));
}

/// A deck with two tagged regions: a short line of large type above a longer
/// line of small type.
fn tagged_deck() -> Option<Compiled> {
    let deck = compile(
        content![
            place(Top + Left)
                .at(inches(1.0), inches(1.0))
                .body(tag("title", text("Ergodic").size(pt(90.0)))),
            place(Top + Left)
                .at(inches(2.0), inches(5.0))
                .body(tag("caption", "a much smaller line of prose")),
        ],
        page(40.0),
    );
    usable(deck)
}

macro_rules! tagged_or_skip {
    () => {
        match tagged_deck() {
            Some(deck) => deck,
            None => {
                stage_testkit::skip("the tagged deck did not compile here");
                return;
            }
        }
    };
}

#[test]
fn focusing_a_tagged_object_frames_it() {
    // §19 end to end: the deck names a region, the scene records the name, the
    // camera derives its framing from that region's bounds. Nothing about the
    // camera is written down in the deck.
    let deck = tagged_or_skip!();
    let mut session = Session::new(deck);
    let name = stage_core::Name::new("title").expect("a valid name");

    session.act(&Action::FocusOn(name));
    assert!(session.take_unresolved().is_none(), "the tag should have resolved");
    assert!(session.is_animating(), "framing an object glides");

    while session.tick(std::time::Duration::from_millis(16)) {}
    assert!(
        session.camera().zoom > 1.5,
        "framing a small region moves closer: {:?}",
        session.camera()
    );
}

#[test]
fn two_tags_frame_two_different_things() {
    // A single tag proving "the camera moved" would also pass if every tag
    // resolved to the whole page.
    let deck = tagged_or_skip!();
    let mut session = Session::new(deck);

    let mut framing_of = |tag: &str| {
        let name = stage_core::Name::new(tag).expect("a valid name");
        session.act(&Action::FocusOn(name));
        while session.tick(std::time::Duration::from_millis(16)) {}
        session.camera()
    };
    let title = framing_of("title");
    let caption = framing_of("caption");

    assert!(
        !title.close_to(&caption, 1e-3),
        "both tags framed the same thing: {title:?} vs {caption:?}"
    );
    // The deck puts the title at dy 1in and the caption at dy 5in, so the
    // framings must be centred in that order. This is the assertion that fails
    // if every tag resolves to the same node or to the whole page.
    assert!(
        caption.centre.y > title.centre.y,
        "the caption sits below the title, so its framing should too: title y={:?}, caption y={:?}",
        title.centre.y,
        caption.centre.y
    );
    // Both regions are smaller than the page, so both frame closer than the
    // whole slide. Note it is the *title* that frames tighter: a long line of
    // small text has a wider bounding box than a short line of large text, and
    // framing follows bounds rather than font size.
    assert!(title.zoom > 1.0 && caption.zoom > 1.0, "{title:?} {caption:?}");
    assert!(
        title.zoom > caption.zoom,
        "the narrower region frames tighter: title {:.2}x, caption {:.2}x",
        title.zoom,
        caption.zoom
    );
}

#[test]
fn focusing_a_tag_that_is_not_there_is_reported() {
    // §34: a name that used to exist and no longer does must say so, not
    // silently leave the camera where it was.
    let deck = tagged_or_skip!();
    let mut session = Session::new(deck);
    let before = session.camera();
    let name = stage_core::Name::new("nonesuch").expect("a valid name");

    session.act(&Action::FocusOn(name.clone()));
    assert_eq!(session.take_unresolved(), Some(Action::FocusOn(name)));
    assert!(session.camera().close_to(&before, 1e-9), "the camera must not have moved");
    assert!(!session.is_animating());
}

#[test]
fn a_tag_does_not_move_what_it_names() {
    // Naming a thing must not lay it out differently, or adding a camera
    // target would change the slide.
    let at = || place(Top + Left).at(inches(1.0), inches(1.0));
    let a = compile(at().body("Ergodic"), page(40.0));
    let b = compile(at().body(tag("t", "Ergodic")), page(40.0));
    if a.is_empty() || b.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }

    let scale = 640.0 / a.page.width.to_pt();
    let render = |deck: &Compiled| {
        let mut canvas = Canvas::filled(640, 360, Color::BLACK);
        scene_render::render(
            deck.slide(0).expect("a slide"),
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &deck.textures,
        );
        canvas
    };
    let differing = render(&a)
        .pixels()
        .iter()
        .zip(render(&b).pixels())
        .filter(|(x, y)| x.to_rgba8() != y.to_rgba8())
        .count();
    assert_eq!(differing, 0, "tagging moved {differing} pixels");
}

#[test]
fn tab_walks_the_slides_named_objects_in_document_order() {
    // A key binding cannot carry a name, and a talk should not need one
    // binding per figure. Tab resolves against whatever this slide contains.
    let deck = tagged_or_skip!();
    let mut session = Session::new(deck);

    session.act(&Action::FocusNext);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let first = session.camera();

    session.act(&Action::FocusNext);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let second = session.camera();

    assert!(!first.close_to(&second, 1e-3), "tab framed the same thing twice");
    // The title is written first and sits above the caption.
    assert!(first.centre.y < second.centre.y, "{first:?} then {second:?}");

    // And it wraps.
    session.act(&Action::FocusNext);
    while session.tick(std::time::Duration::from_millis(16)) {}
    assert!(session.camera().close_to(&first, 1e-6), "the cycle should wrap to the first");
}

#[test]
fn shift_tab_walks_backwards_and_starts_at_the_end() {
    let deck = tagged_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::FocusPrevious);
    while session.tick(std::time::Duration::from_millis(16)) {}
    let last = session.camera();

    session.act(&Action::FocusNext);
    while session.tick(std::time::Duration::from_millis(16)) {}
    // Forward from the last wraps to the first, which is above it.
    assert!(session.camera().centre.y < last.centre.y, "{:?}", session.camera());
}

#[test]
fn changing_slide_restarts_the_cycle() {
    // Otherwise tab on a new slide frames its third figure because the
    // previous slide was left on its second.
    let deck = deck_or_skip!();
    let mut session = Session::new(deck);
    session.act(&Action::FocusNext);
    session.act(&Action::Advance);
    session.act(&Action::FocusNext);
    assert_eq!(session.slide(), 1);
}

#[test]
fn tab_on_a_slide_with_nothing_named_is_reported_not_swallowed() {
    // A keystroke that does nothing and says nothing is how an author
    // concludes the feature is broken.
    let deck = compile(place(Top + Left).body("no tags here"), page(60.0));
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    session.act(&Action::FocusNext);
    assert_eq!(session.take_unresolved(), Some(Action::FocusNext));
    assert!(!session.is_animating());
}

/// The leftmost inked column of each band of rows that contains ink.
///
/// Enough to tell where each line of text starts without decoding glyphs.
fn line_starts(canvas: &Canvas) -> Vec<u32> {
    let mut starts = Vec::new();
    let mut current: Option<u32> = None;
    for y in 0..canvas.height() {
        let leftmost = (0..canvas.width()).find(|&x| canvas.pixel(x, y).to_rgba8()[0] > 40);
        match (leftmost, current) {
            (Some(x), Some(existing)) => current = Some(existing.min(x)),
            (Some(x), None) => current = Some(x),
            (None, Some(existing)) => {
                starts.push(existing);
                current = None;
            }
            (None, None) => {}
        }
    }
    if let Some(existing) = current {
        starts.push(existing);
    }
    starts
}

/// Renders one slide of content at 1280 across, or `None` if it did not set.
fn render_content(content: impl IntoContent, size: f64) -> Option<Canvas> {
    let deck = compile(content, page(size));
    if deck.is_empty() {
        return None;
    }
    let scale = 1280.0 / deck.page.width.to_pt();
    let mut canvas = Canvas::filled(1280, 720, Color::BLACK);
    scene_render::render(
        deck.slide(0)?,
        &mut canvas,
        Transform::uniform_scale(scale),
        None,
        &deck.textures,
    );
    Some(canvas)
}

#[test]
fn a_centred_placement_centres_the_lines_inside_it() {
    // §4.2: `place(Top + Center)` centres the block *and* the lines within it,
    // which is what the reference decks' title slide relies on. A short line
    // under a long one is the shape that tells the two apart.
    let body = || boxed().body(text("a much longer first line") + linebreak() + text("short"));
    let left = render_content(place(Top + Left).at(inches(1.0), inches(1.0)).body(body()), 50.0);
    let centred = render_content(place(Top + Center).dy(inches(1.0)).body(body()), 50.0);

    let (Some(left), Some(centred)) = (left, centred) else {
        stage_testkit::skip("could not render");
        return;
    };
    let left_starts = line_starts(&left);
    let centred_starts = line_starts(&centred);
    assert_eq!(left_starts.len(), 2, "expected two lines: {left_starts:?}");
    assert_eq!(centred_starts.len(), 2, "expected two lines: {centred_starts:?}");

    // Left-aligned, both lines begin at the same column.
    assert!(
        left_starts[0].abs_diff(left_starts[1]) <= 2,
        "left-aligned lines should start together: {left_starts:?}"
    );
    // Centred, the short line is inset from the long one.
    assert!(
        centred_starts[1] > centred_starts[0] + 20,
        "the short line should be inset when centred: {centred_starts:?}"
    );
}

#[test]
fn a_hard_break_starts_a_new_line() {
    let content = place(Top + Left)
        .at(inches(1.0), inches(1.0))
        .body(text("one") + linebreak() + text("two") + linebreak() + text("three"));
    let Some(canvas) = render_content(content, 50.0) else {
        stage_testkit::skip("could not render");
        return;
    };
    assert_eq!(line_starts(&canvas).len(), 3, "three words, two breaks, three lines");
}

#[test]
fn a_right_placement_does_not_push_its_text_off_the_page() {
    // A placed block is laid out in the space left to the page edge, which is
    // not a width to align within. Aligning against it pushed the decks'
    // bottom-right page number clean off the page.
    let content = place(Bottom + Right).at(inches(-0.6), inches(-0.5)).body(counter("page"));
    let Some(canvas) = render_content(content, 40.0) else {
        stage_testkit::skip("could not render");
        return;
    };
    let inked = canvas.pixels().iter().filter(|c| c.to_rgba8()[0] > 40).count();
    assert!(inked > 0, "the page number was pushed off the page entirely");
}

#[test]
fn a_style_scope_inside_a_placed_block_applies_to_it() {
    // The payoff from style scopes over ambient stamping. Content passed as an
    // argument is built before the helper that will style it is called, so it
    // cannot be stamped — and a deck's helpers are written exactly that way.
    let at = || place(Top + Left).at(inches(1.0), inches(1.0));
    let small = render_content(at().body(styled().size(pt(20.0)).body("small")), 60.0);
    let big = render_content(at().body("small"), 60.0);

    let (Some(small), Some(big)) = (small, big) else {
        stage_testkit::skip("could not render");
        return;
    };
    let ink = |c: &Canvas| c.pixels().iter().filter(|p| p.to_rgba8()[0] > 40).count();
    assert!(
        ink(&small) * 3 < ink(&big),
        "the inner scope should have shrunk the text: {} vs {}",
        ink(&small),
        ink(&big)
    );
}

#[test]
fn a_box_confines_its_contents_when_asked_to() {
    // §10. A figure wider than the box it sits in is the case that matters, and
    // the one the authoring API had no way to express until clipping existed.
    let figure = || image("mars.jpg").width(inches(12.0));
    let loose = render_content(
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(boxed().width(inches(4.0)).height(inches(2.0)).body(figure())),
        40.0,
    );
    let confined = render_content(
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(boxed().width(inches(4.0)).height(inches(2.0)).clip().body(figure())),
        40.0,
    );

    let (Some(loose), Some(confined)) = (loose, confined) else {
        stage_testkit::skip("could not render");
        return;
    };
    let ink = |c: &Canvas| c.pixels().iter().filter(|p| p.to_rgba8()[..3] != [0, 0, 0]).count();
    assert!(ink(&loose) > 0, "the figure should draw at all");
    assert!(
        ink(&confined) < ink(&loose),
        "the clip should have cut the overhang: {} confined against {} loose",
        ink(&confined),
        ink(&loose)
    );
}

#[test]
fn a_clipped_box_still_draws_its_own_border() {
    // A stroke straddles the edge, so clipping the box by its own shape would
    // take half the border with it. The clip goes on the contents.
    let bordered = |clip: bool| {
        // `.body` is last, because it is what finishes a builder: everything
        // conditional comes before it.
        let mut boxed =
            boxed().width(inches(4.0)).height(inches(2.0)).stroke(Color::WHITE, inches(0.05));
        if clip {
            boxed = boxed.clip();
        }
        place(Top + Left).at(inches(1.0), inches(1.0)).body(boxed.body("x"))
    };
    let (Some(plain), Some(clipped)) =
        (render_content(bordered(false), 40.0), render_content(bordered(true), 40.0))
    else {
        stage_testkit::skip("could not render");
        return;
    };
    let ink = |c: &Canvas| c.pixels().iter().filter(|p| p.to_rgba8()[0] > 40).count();
    assert_eq!(ink(&plain), ink(&clipped), "the border must survive the clip");
}

#[test]
fn a_centred_box_is_still_measured_at_its_natural_width() {
    // Alignment shifts finished lines within their container, so measuring with
    // it in force asks how wide the content is *after* being pushed across the
    // container -- which is the container width, whatever the content. A
    // centred box then measured as wide as the page, and a bottom-right
    // placement put it in the middle of the slide.
    let content = place(Bottom + Right).at(inches(-1.0), inches(-1.0)).body(
        boxed()
            .stroke(Color::WHITE, inches(0.02))
            .inset(inches(0.3))
            .body(styled().align(Center).body("R Nate Crummett")),
    );
    let Some(canvas) = render_content(content, 32.0) else {
        stage_testkit::skip("could not render");
        return;
    };
    // The rightmost ink should be near the right edge, an inch in.
    let rightmost = (0..canvas.width())
        .rev()
        .find(|&x| (0..canvas.height()).any(|y| canvas.pixel(x, y).to_rgba8()[0] > 40))
        .expect("some ink");
    assert!(
        rightmost > canvas.width() * 4 / 5,
        "the box was placed as though it were page-wide: rightmost ink at {rightmost}"
    );
}

// `set align(horizon)` used to need a diagnostic: it is a vertical alignment
// and means nothing for a line of text inside a block, and the markup let it be
// written. `styled().align(...)` takes an `HAlign`, so the mistake no longer
// typechecks and there is nothing left to report. That is §15's principle
// paying for itself — a diagnostic replaced by a compile error.

#[test]
fn a_coloured_phrase_flows_with_the_prose_around_it() {
    // A style scope has no size: its contents belong to the line the prose is
    // on. Treated as an inline box it is measured as a unit, placed at the pen,
    // and its own lines aligned against a frame anchored there — so a centred
    // sentence drew its emphasis on top of its own prose.
    //
    // Asserted as one band of ink rather than two, which is what overlapping
    // and non-overlapping look like from outside.
    let content = place(Top + Left).at(inches(1.0), inches(1.0)).body(
        boxed().width(inches(12.0)).body(
            styled()
                .align(Center)
                .body(text("one two ") + text("three").fill(hex("#90C5FB")) + text(" four five")),
        ),
    );
    let Some(canvas) = render_content(content, 40.0) else {
        stage_testkit::skip("could not render");
        return;
    };
    assert_eq!(line_starts(&canvas).len(), 1, "the sentence should be one line");

    // The blue phrase must sit between the white words, not on top of them.
    // Columns holding blue ink should be a contiguous run with white on both
    // sides of it.
    let blue: Vec<u32> = (0..canvas.width())
        .filter(|&x| {
            (0..canvas.height()).any(|y| {
                let [r, _, b, _] = canvas.pixel(x, y).to_rgba8();
                b > 120 && r < 180 && b > r + 30
            })
        })
        .collect();
    assert!(!blue.is_empty(), "the coloured phrase should be visible");
    let white: Vec<u32> = (0..canvas.width())
        .filter(|&x| {
            (0..canvas.height()).any(|y| {
                let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
                r > 200 && g > 200 && b > 200
            })
        })
        .collect();
    let (first_blue, last_blue) = (blue[0], blue[blue.len() - 1]);
    assert!(
        white.iter().any(|&x| x < first_blue) && white.iter().any(|&x| x > last_blue),
        "the phrase should sit between the prose, not over it: blue {first_blue}..{last_blue}"
    );
}

/// The reference this deck links to.
const URL: &str = "https://doi.org/10.1109/TIT.2006.871582";

/// A deck with a link on the lower half of the slide.
fn linked_deck() -> Option<Compiled> {
    let deck = compile(
        content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body("not a link"),
            place(Top + Left).at(inches(1.0), inches(3.0)).body(link(URL, "Online Reference")),
        ],
        page(40.0),
    );
    usable(deck)
}

#[test]
fn a_click_on_a_link_reports_where_it_leads() {
    // §13. This never worked: the link was recorded as a `Name`, and a `Name`
    // may hold only letters, digits, `-` and `_` — so `Name::new` returned
    // `None` for every URL ever written and the link was silently not set.
    let Some(deck) = linked_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    // Just inside the linked text, which sits at 1in, 3in.
    let inside = Point::new(Abs::inches(1.4), Abs::inches(3.3));
    assert_eq!(
        session.link_at(inside).and_then(Link::url),
        Some(URL),
        "the link should cover its own text"
    );

    session.act(&Action::Activate(inside));
    assert_eq!(session.take_activated().as_deref(), Some(URL));
    // Taken, not read: one click follows one link.
    assert!(session.take_activated().is_none());
}

#[test]
fn a_click_away_from_a_link_follows_nothing() {
    let Some(deck) = linked_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    let elsewhere = Point::new(Abs::inches(1.4), Abs::inches(1.2));
    assert_eq!(session.link_at(elsewhere), None);
    session.act(&Action::Activate(elsewhere));
    assert!(session.take_activated().is_none());
}

#[test]
fn a_link_stays_clickable_after_the_camera_moves() {
    // The click arrives in viewport units and the scene is in world units; the
    // camera relates them. Skipping that conversion works exactly until
    // somebody zooms, which is the whole point of this runtime.
    let Some(deck) = linked_deck() else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    let inside = Point::new(Abs::inches(1.4), Abs::inches(3.3));
    let expected = session.link_at(inside).map(ToString::to_string);
    assert!(expected.is_some(), "the link should be found before zooming");

    // Zoom about that very point, which leaves the world under it unchanged.
    session.act(&Action::ZoomBy { factor: 3.0, at: inside });
    assert_eq!(
        session.link_at(inside).map(ToString::to_string),
        expected,
        "zooming about a point must leave the link under it"
    );
}

/// Three slides: a citation on a slide with two steps, a slide of something
/// else, and the references.
fn cited_deck(cited: &str) -> Option<Compiled> {
    let citing = slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("title", "Results")),
        place(Top + Left)
            .at(inches(1.0), inches(3.0))
            .body(link_to(cited, "Weihermann et al. 2021")),
    ])
    .step(dim("title", 0.5))
    .step(dim("title", 0.2));
    let between = slide(content![place(Top + Left).at(inches(1.0), inches(1.0)).body("Methods")]);
    let references = slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("references", "References")),
    ]);
    usable(Compiled::compile_slides(
        &[citing, between, references],
        page(40.0),
        &assets(),
        &request(),
    ))
}

#[test]
fn a_link_within_the_deck_goes_to_the_slide_carrying_the_name_and_ctrl_o_comes_back() {
    // §13. A citation followed to the references and back is a detour, and it
    // has to come back to the step it left: a slide part way through its
    // steps, returned to at its first, has undone what the presenter built.
    let Some(deck) = cited_deck("references") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    assert_eq!((session.slide(), session.state()), (0, 1));

    let inside = Point::new(Abs::inches(1.4), Abs::inches(3.3));
    assert_eq!(
        session.link_at(inside).and_then(Link::name).map(|name| name.as_str()),
        Some("references"),
        "the link should cover its own text and lead within the deck"
    );
    session.act(&Action::Activate(inside));
    assert_eq!((session.slide(), session.state()), (2, 0), "to the first step of the references");
    assert!(session.take_activated().is_none(), "a link within the deck opens nothing outside it");

    session.act(&Action::JumpBack);
    assert_eq!((session.slide(), session.state()), (0, 1), "back to the step it was followed from");
}

#[test]
fn a_link_to_a_name_nothing_carries_stays_put_and_says_so() {
    let Some(deck) = cited_deck("refernces") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    session.act(&Action::Activate(Point::new(Abs::inches(1.4), Abs::inches(3.3))));
    assert_eq!((session.slide(), session.state()), (0, 0), "nowhere to go, so nowhere gone");
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("<refernces>"), "a click that does nothing should say why: {said:?}");

    // And with nothing followed there is nothing to come back from.
    session.act(&Action::JumpBack);
    assert_eq!((session.slide(), session.state()), (0, 0));
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("no link has been followed"), "{said:?}");
}

#[test]
fn g_and_a_number_goes_to_that_slide_and_ctrl_o_comes_back() {
    // The user, 18 Nov 2026: "I often know exactly what slide I want to go to,
    // but I end up having to click my way through a dozen to get there".
    let Some(deck) = cited_deck("references") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    session.act(&Action::Advance);
    assert_eq!((session.slide(), session.state()), (0, 1));

    session.act(&Action::GoToType('3'));
    assert_eq!(session.going_to(), Some("3"), "the number is shown as it is typed");
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (2, 0), "to slide 3, at its first step");
    assert_eq!(session.going_to(), None);

    // Back to where it was, step and all, as from a link.
    session.act(&Action::JumpBack);
    assert_eq!((session.slide(), session.state()), (0, 1));

    // A step after a `.`.
    for c in ['1', '.', '1'] {
        session.act(&Action::GoToType(c));
    }
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (0, 0), "slide 1, step 1");
}

#[test]
fn a_slide_number_past_the_end_or_given_up_goes_nowhere() {
    let Some(deck) = cited_deck("references") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    for c in ['9', '9'] {
        session.act(&Action::GoToType(c));
    }
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (0, 0), "a typo goes nowhere");
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("the deck has 3"), "and says how many there are: {said:?}");

    session.act(&Action::GoToType('2'));
    session.act(&Action::GoToCancel);
    assert_eq!((session.slide(), session.state()), (0, 0));
    assert_eq!(session.going_to(), None);

    // Backspace takes a digit back.
    for c in ['2', '3'] {
        session.act(&Action::GoToType(c));
    }
    session.act(&Action::GoToBackspace);
    assert_eq!(session.going_to(), Some("2"));
    session.act(&Action::GoToAccept);
    assert_eq!(session.slide(), 1);
}

// --- page numbers (§50) -----------------------------------------------------

/// A deck of one stepped slide and one plain one, numbered by `name`.
fn numbered_deck(name: &str) -> Option<Compiled> {
    let numbered = |name: &str| {
        place(Bottom + Right)
            .at(inches(-0.5), inches(-0.5))
            .body(styled().size(pt(96.0)).body(counter(name)))
    };
    let stepped = slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("a", "one")),
        numbered(name),
    ])
    .step(show("a"))
    .step(hold());
    let plain = slide(content![numbered(name)]);
    let deck = Compiled::compile_slides(&[stepped, plain], page(60.0), &assets(), &request());
    usable(deck)
}

/// The bottom-right corner of the current state, where the number sits.
fn corner(session: &Session) -> Vec<u8> {
    let scale = 640.0 / session.deck.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    let mut out = Vec::new();
    for y in 280..360 {
        for x in 540..640 {
            out.push(canvas.pixels()[(y * 640 + x) as usize].to_rgba8()[0]);
        }
    }
    out
}

#[test]
fn a_step_turns_the_page() {
    // §50 claims a static deck and a live presentation are two representations
    // of one scene. A page is what a reader turns, and a stepped slide is
    // several pages of the handout the exporter writes -- so a number that
    // stood still while the slide advanced would make the two disagree.
    let Some(deck) = numbered_deck("page") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    let first = corner(&session);
    session.act(&Action::Advance);
    let second = corner(&session);
    assert_ne!(first, second, "the page number should have advanced with the step");

    // And the slide after a three-state slide is page four, not page two: two
    // more advances reach it.
    session.act(&Action::Advance);
    session.act(&Action::Advance);
    assert_eq!(session.slide(), 1, "the fourth state is the second slide");
    let fourth = corner(&session);
    assert_ne!(fourth, first);
    assert_ne!(fourth, second);
}

#[test]
fn a_slide_counter_does_not_move_between_steps() {
    // The other reading, and the one a deck asks for by name: one number for a
    // slide and all its reveals, which is what a presenter counts.
    let Some(deck) = numbered_deck("slide") else {
        stage_testkit::skip("could not compile");
        return;
    };
    let mut session = Session::new(deck);
    let first = corner(&session);
    session.act(&Action::Advance);
    assert_eq!(session.slide(), 0, "still the same slide");
    assert_eq!(corner(&session), first, "a slide number must not move between steps");
}

#[test]
fn in_a_deck_that_prints_page_numbers_g_goes_to_the_page_that_says_it() {
    // The number a presenter knows is the one on the slide. In a deck that
    // prints `counter("page")` every state is a page, so the slide that says
    // 34 may be the twenty-seventh in the deck (one real talk's is).
    let Some(deck) = numbered_deck("page") else {
        stage_testkit::skip("could not compile");
        return;
    };
    assert!(deck.numbers_pages());
    assert_eq!(deck.page_count(), 4, "three states of the stepped slide, and the plain one");
    let mut session = Session::new(deck);
    session.act(&Action::GoToType('4'));
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (1, 0), "page 4 is the second slide");
    session.act(&Action::GoToType('2'));
    session.act(&Action::GoToAccept);
    assert_eq!(
        (session.slide(), session.state()),
        (0, 1),
        "page 2 is the first slide's second state"
    );

    // A page already names its step, so a `.` is not taken.
    session.act(&Action::GoToType('3'));
    session.act(&Action::GoToType('.'));
    assert_eq!(session.going_to(), Some("3"));
    session.act(&Action::GoToCancel);

    session.act(&Action::GoToType('5'));
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (0, 1), "past the end goes nowhere");
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("no page 5") && said.contains("has 4"), "{said:?}");
}

#[test]
fn in_a_deck_that_numbers_its_slides_g_goes_by_the_slide() {
    let Some(deck) = numbered_deck("slide") else {
        stage_testkit::skip("could not compile");
        return;
    };
    assert!(!deck.numbers_pages(), "`slide` is one number for a slide and its reveals");
    let mut session = Session::new(deck);
    session.act(&Action::GoToType('2'));
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (1, 0));
    for c in ['1', '.', '3'] {
        session.act(&Action::GoToType(c));
    }
    session.act(&Action::GoToAccept);
    assert_eq!((session.slide(), session.state()), (0, 2), "slide 1, step 3");
}
