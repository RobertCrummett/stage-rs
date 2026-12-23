//! A plot that can be looked into (§25).
//!
//! What a presenter does to a plot with a hand, and what a deck says about one
//! with a step. The assertions are about **the plot's own ranges** rather than
//! about pixels: "the wheel zoomed it" is a claim that it now shows from here
//! to there in its own units, and a picture that merely got bigger would
//! satisfy a pixel test while being the exact thing this feature is not.
//!
//! Two properties run through all of it. The frame does not move — a plot is a
//! window onto data, and looking somewhere else in the data is not moving the
//! window. And nothing here touches the slide's camera unless it was asked
//! for by name, with control.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_live::Value;
use stage_runtime::plots::{PlotLook, Window};
use stage_runtime::{Action, Compiled, FontRequest, Session};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle { size: Some(Abs::pt(28.0)), ..TextStyle::default() },
    }
}

fn viewport() -> Size {
    Size::new(Abs::inches(16.0), Abs::inches(9.0))
}

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(".")
}

/// A decaying curve from nought to six, sampled every tenth.
fn decay() -> Vec<[f64; 2]> {
    (0..=60).map(|n| f64::from(n) / 10.0).map(|x| [x, (-x / 2.4_f64).exp()]).collect()
}

/// A plot of it, six inches by four, over stated ranges.
fn amplitude() -> PlotBuilder {
    plot()
        .size(inches(6.0), inches(4.0))
        .x_range(0.0, 6.0)
        .y_range(0.0, 1.0)
        .grid()
        .series(curve("modelled", &decay()).colour(Color::RED))
}

/// Slides, compiled into a session — or `None` on a machine with no font to
/// set a tick label in.
fn session_of(slides: Vec<Slide>) -> Option<Session> {
    let compiled = Compiled::compile_slides(&slides, page(), &root(), &FontRequest::default());
    if compiled.is_empty() {
        stage_testkit::skip("no font on this machine to set a plot's numbers in");
        return None;
    }
    let mut session = Session::new(compiled);
    session.set_viewport(viewport());
    Some(session)
}

/// One slide holding one plot an inch in and two down, and a second slide so
/// that leaving the first is a slide change.
fn one_plot(plot: PlotBuilder) -> Option<Session> {
    session_of(vec![
        Slide::new(content![place(Top + Left).at(inches(1.0), inches(2.0)).body(plot)]),
        Slide::new(content![place(Horizon + Center).body(text("elsewhere"))]),
    ])
}

fn plot_of(session: &Session, key: &str) -> Window {
    session.plots().into_iter().find(|plot| plot.key == key).unwrap_or_else(|| {
        panic!(
            "no plot is known as {key:?}: {:?}",
            session.plots().iter().map(|p| &p.key).collect::<Vec<_>>()
        )
    })
}

/// The screen point over a place in a plot's data area, as fractions of it
/// across and up.
fn over(session: &Session, key: &str, across: f64, up: f64) -> Point {
    let plot = plot_of(session, key);
    let area = plot.drawn.area;
    let local = Point::new(area.min.x + area.width() * across, area.max.y - area.height() * up);
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let world = scene.world_transform(plot.node).apply(local);
    session.camera().view(viewport()).apply(world)
}

/// Lets every ease in flight arrive.
fn settle(session: &mut Session) {
    for _ in 0..40 {
        session.tick(Duration::from_millis(50));
    }
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

// --- by hand ------------------------------------------------------------------

#[test]
fn the_wheel_over_a_plot_narrows_its_ranges_and_leaves_the_slide_alone() {
    let Some(mut session) = one_plot(amplitude()) else { return };
    let camera = session.camera();
    let before = plot_of(&session, "1").drawn;

    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);

    let after = plot_of(&session, "1").drawn;
    assert!(near(after.x, (1.5, 4.5)), "half as much, about the middle: {:?}", after.x);
    assert!(near(after.y, (0.25, 0.75)), "{:?}", after.y);
    // The frame is where the deck put it, and the slide has not moved.
    assert_eq!(after.frame, before.frame);
    assert!(session.camera().close_to(&camera, 1e-9), "the slide's camera moved");
    assert_eq!(after.home, ((0.0, 6.0), (0.0, 1.0)), "and it still knows where home is");
}

#[test]
fn what_was_under_the_pointer_stays_under_it() {
    // Which is what makes the zoom feel attached to the hand. A quarter of the
    // way across is 1.5, and after two notches it is still a quarter of the
    // way across.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let at = over(&session, "1", 0.25, 0.8);
    session.act(&Action::ZoomBy { factor: 1.5, at });
    session.act(&Action::ZoomBy { factor: 1.5, at });
    settle(&mut session);

    let seen = plot_of(&session, "1").drawn;
    let under = seen.x.0 + (seen.x.1 - seen.x.0) * 0.25;
    assert!((under - 1.5).abs() < 1e-9, "{under} is under the pointer now");
    let under = seen.y.0 + (seen.y.1 - seen.y.0) * 0.8;
    assert!((under - 0.8).abs() < 1e-9, "{under}");
}

#[test]
fn a_notch_eases_and_the_ticks_change_on_the_way() {
    // A notch is a discrete event with nothing to follow, so it eases -- and
    // because easing a plot means drawing it again at each range in between,
    // the numbers along its axes change as it goes rather than once it has
    // arrived.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 4.0, at });
    assert!(near(plot_of(&session, "1").drawn.x, (0.0, 6.0)), "it has not left yet");

    assert!(session.tick(Duration::from_millis(30)), "something is moving");
    let part_way = plot_of(&session, "1").drawn.x;
    assert!(part_way.0 > 0.0 && part_way.0 < 2.25, "{part_way:?}");

    settle(&mut session);
    assert!(near(plot_of(&session, "1").drawn.x, (2.25, 3.75)));
    assert!(!session.tick(Duration::from_millis(16)), "and then it is still");
}

#[test]
fn a_run_of_notches_lands_in_the_same_place_however_fast_it_arrives() {
    let Some(mut slow) = one_plot(amplitude()) else { return };
    let Some(mut fast) = one_plot(amplitude()) else { return };
    let at = over(&slow, "1", 0.3, 0.6);
    for _ in 0..4 {
        slow.act(&Action::ZoomBy { factor: 1.1, at });
        settle(&mut slow);
        fast.act(&Action::ZoomBy { factor: 1.1, at });
    }
    settle(&mut fast);
    let (slow, fast) = (plot_of(&slow, "1").drawn, plot_of(&fast, "1").drawn);
    assert!((slow.x.0 - fast.x.0).abs() < 1e-9 && (slow.x.1 - fast.x.1).abs() < 1e-9);
    assert!((slow.y.0 - fast.y.0).abs() < 1e-9 && (slow.y.1 - fast.y.1).abs() < 1e-9);
}

#[test]
fn over_the_numbers_the_wheel_stretches_that_axis_alone() {
    // Stretching a curve along its offsets without losing its height, with no
    // modifier to remember.
    let Some(mut session) = one_plot(amplitude()) else { return };
    // Under the data area, half way along it.
    let below = over(&session, "1", 0.5, -0.06);
    session.act(&Action::ZoomBy { factor: 2.0, at: below });
    settle(&mut session);
    let seen = plot_of(&session, "1").drawn;
    assert!(near(seen.x, (1.5, 4.5)), "{:?}", seen.x);
    assert!(near(seen.y, (0.0, 1.0)), "y was not asked about: {:?}", seen.y);

    // And beside it, half way up.
    let beside = over(&session, "1", -0.04, 0.5);
    session.act(&Action::ZoomBy { factor: 2.0, at: beside });
    settle(&mut session);
    let seen = plot_of(&session, "1").drawn;
    assert!(near(seen.x, (1.5, 4.5)), "x was left where it was: {:?}", seen.x);
    assert!(near(seen.y, (0.25, 0.75)), "{:?}", seen.y);
}

#[test]
fn the_wheel_away_from_a_plot_is_the_slides() {
    let Some(mut session) = one_plot(amplitude()) else { return };
    let camera = session.camera();
    // The page's far corner, which the plot is nowhere near.
    let at = Point::new(Abs::inches(15.5), Abs::inches(8.5));
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    assert!(!session.camera().close_to(&camera, 1e-9), "the slide should have zoomed");
    assert!(near(plot_of(&session, "1").drawn.x, (0.0, 6.0)), "and the plot should not");
}

#[test]
fn control_wheel_is_the_slides_even_over_a_plot() {
    // The way out: a plot magnified like any other figure, when that is what
    // is wanted.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let camera = session.camera();
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomSlideBy { factor: 2.0, at });
    settle(&mut session);
    assert!(!session.camera().close_to(&camera, 1e-9), "the slide should have zoomed");
    assert!(
        near(plot_of(&session, "1").drawn.x, (0.0, 6.0)),
        "the plot's ranges were not asked about"
    );
}

#[test]
fn a_plot_the_deck_fixed_leaves_the_wheel_to_the_slide() {
    let Some(mut session) = one_plot(amplitude().fixed()) else { return };
    let camera = session.camera();
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    assert!(near(plot_of(&session, "1").drawn.x, (0.0, 6.0)));
    assert!(!session.camera().close_to(&camera, 1e-9), "the gesture went to the slide instead");
}

#[test]
fn a_drag_slides_the_data_at_once() {
    // At once, because a drag tracks the hand and easing would slide the data
    // out from under the pointer.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let camera = session.camera();
    let area = plot_of(&session, "1").drawn.area;
    let at = over(&session, "1", 0.5, 0.5);
    // The hand moves a tenth of the area to the left and a tenth up; the action
    // carries the view's movement, which is the other way.
    let (dx, dy) = (area.width() * 0.1, area.height() * 0.1);
    let to = Point::new(at.x - dx, at.y - dy);
    session.act(&Action::PanBy { dx, dy, at: Some(to) });

    let seen = plot_of(&session, "1").drawn;
    assert!((seen.x.0 - 0.6).abs() < 1e-9 && (seen.x.1 - 6.6).abs() < 1e-9, "{:?}", seen.x);
    assert!((seen.y.0 + 0.1).abs() < 1e-9 && (seen.y.1 - 0.9).abs() < 1e-9, "{:?}", seen.y);
    assert!(session.camera().close_to(&camera, 1e-9), "the slide did not move");
}

#[test]
fn a_drag_belongs_to_what_it_began_on() {
    let Some(mut session) = one_plot(amplitude()) else { return };
    let camera = session.camera();
    let step = Abs::inches(1.0);

    // Begun on the plot, and carried a long way off it: still the plot's.
    let mut hand = over(&session, "1", 0.9, 0.5);
    for _ in 0..8 {
        let to = Point::new(hand.x + step, hand.y);
        session.act(&Action::PanBy { dx: -step, dy: Abs::ZERO, at: Some(to) });
        hand = to;
    }
    assert!(hand.x > Abs::inches(12.0), "the hand is well off the plot by now");
    assert!(plot_of(&session, "1").drawn.x.0 < -5.0, "and the plot followed it all the way");
    assert!(session.camera().close_to(&camera, 1e-9), "the slide never took over");

    // The button comes up; the pointer moves. A new drag begun out here on the
    // slide and carried across the plot is the slide's throughout.
    session.act(&Action::Pointer(hand));
    let seen = plot_of(&session, "1").drawn.x;
    for _ in 0..12 {
        let to = Point::new(hand.x - step, hand.y);
        session.act(&Action::PanBy { dx: step, dy: Abs::ZERO, at: Some(to) });
        hand = to;
    }
    assert_eq!(plot_of(&session, "1").drawn.x, seen, "the plot was crossed, not taken hold of");
    assert!(!session.camera().close_to(&camera, 1e-9), "the slide is what moved");
}

#[test]
fn escape_over_a_plot_puts_that_plot_back_and_then_means_the_slide() {
    let Some(mut session) = one_plot(amplitude()) else { return };
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomSlideBy { factor: 2.0, at });
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    let zoomed = session.camera();
    assert!(!near(plot_of(&session, "1").drawn.x, (0.0, 6.0)));

    // The pointer has to be known to be over the plot, as it would be.
    session.act(&Action::Pointer(over(&session, "1", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(near(plot_of(&session, "1").drawn.x, (0.0, 6.0)), "the plot came back");
    assert!(session.camera().close_to(&zoomed, 1e-9), "and that press was about the plot only");
    assert!(session.plot_views().is_empty(), "nothing is being held any more");

    // Pressed again over a plot that is already home, it is the slide's.
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(!session.camera().close_to(&zoomed, 1e-9), "the slide went home");
}

#[test]
fn escape_anywhere_else_puts_every_plot_back() {
    // A stray notch in front of a room is otherwise a zoom nobody can undo
    // without knowing how far they went.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 3.0, at });
    settle(&mut session);
    session.act(&Action::Pointer(Point::new(Abs::inches(15.0), Abs::inches(8.0))));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(near(plot_of(&session, "1").drawn.x, (0.0, 6.0)));
}

#[test]
fn leaving_a_slide_keeps_its_plots_for_coming_back_and_escape_puts_them_back() {
    // It used to put them back: "if I zoom, then advance, then return, the
    // zoom stays the same on the original slide ... no reset unless I
    // explicitly press ESC" (27 October 2026). `remembered_views.rs` has the
    // rest.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 3.0, at });
    settle(&mut session);
    let zoomed = plot_of(&session, "1").drawn.x;
    assert!(!near(zoomed, (0.0, 6.0)), "the fixture is a zoom: {zoomed:?}");
    session.act(&Action::NextSlide);
    session.act(&Action::PreviousSlide);
    assert!(
        near(plot_of(&session, "1").drawn.x, zoomed),
        "{:?} against {zoomed:?}",
        plot_of(&session, "1").drawn.x
    );
    assert_eq!(session.plot_looks().len(), 1, "still the hand's: {:?}", session.plot_looks());

    session.act(&Action::Pointer(at));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    session.act(&Action::NextSlide);
    session.act(&Action::PreviousSlide);
    assert!(
        near(plot_of(&session, "1").drawn.x, (0.0, 6.0)),
        "{:?}",
        plot_of(&session, "1").drawn.x
    );
    assert!(session.plot_looks().is_empty());
}

#[test]
fn a_plot_a_step_has_hidden_does_not_take_the_wheel() {
    let Some(mut session) = session_of(vec![
        slide(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(amplitude().name("decay")),
        ])
        .step(hide("decay")),
    ]) else {
        return;
    };
    let at = over(&session, "decay", 0.5, 0.5);
    session.act(&Action::Advance);
    settle(&mut session);
    let camera = session.camera();
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    assert!(near(plot_of(&session, "decay").drawn.x, (0.0, 6.0)), "a plot nobody can see zoomed");
    assert!(!session.camera().close_to(&camera, 1e-9), "the gesture was the slide's");
}

// --- by a step ----------------------------------------------------------------

/// A named plot and a caption beside it, with steps that look into it.
fn stepped() -> Option<Session> {
    session_of(vec![
        slide(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(amplitude().name("decay")),
            place(Top + Left).at(inches(9.0), inches(2.0)).body(tag("note", text("the knee"))),
        ])
        .step(zoom_plot("decay", (1.8, 3.0), (0.25, 0.5)))
        .step(show("note"))
        .step(zoom_plot_y("decay", 0.0, 1.0))
        .step(whole_plot("decay")),
        Slide::new(content![place(Horizon + Center).body(text("elsewhere"))]),
    ])
}

#[test]
fn a_step_shows_part_of_a_plot_and_stepping_back_shows_it_whole() {
    let Some(mut session) = stepped() else { return };
    assert!(session.deck.diagnostics.is_empty(), "{:?}", session.deck.diagnostics);
    let frame = plot_of(&session, "decay").drawn.frame;

    session.act(&Action::Advance);
    assert!(session.is_transitioning(), "arriving at the state includes the plot getting there");
    settle(&mut session);
    assert!(!session.is_transitioning());
    let seen = plot_of(&session, "decay").drawn;
    assert_eq!((seen.x, seen.y), ((1.8, 3.0), (0.25, 0.5)), "exactly what the deck wrote");
    assert_eq!(seen.frame, frame, "in the frame it always had");

    // One axis, leaving the other where the earlier step put it.
    session.act(&Action::Advance);
    session.act(&Action::Advance);
    settle(&mut session);
    let seen = plot_of(&session, "decay").drawn;
    assert_eq!((seen.x, seen.y), ((1.8, 3.0), (0.0, 1.0)));

    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(plot_of(&session, "decay").drawn.x, (0.0, 6.0));
    assert!(session.plot_views().is_empty(), "whole is whole, and nothing is held");

    // And back again lands where forward did: a state is a property, not an
    // instruction.
    session.act(&Action::Retreat);
    settle(&mut session);
    let seen = plot_of(&session, "decay").drawn;
    assert_eq!((seen.x, seen.y), ((1.8, 3.0), (0.0, 1.0)));
    for _ in 0..3 {
        session.act(&Action::Retreat);
    }
    settle(&mut session);
    assert_eq!(plot_of(&session, "decay").drawn.x, (0.0, 6.0), "the first state is the whole plot");
}

#[test]
fn a_steps_zoom_is_there_when_a_slide_is_entered_from_the_end() {
    // Coming back from the next slide lands on the last state, with no easing
    // and no time passing -- which is also what a page of a handout is.
    let Some(mut session) = session_of(vec![
        slide(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(amplitude().name("decay")),
        ])
        .step(zoom_plot("decay", (2.0, 3.0), (0.2, 0.5))),
        Slide::new(content![place(Horizon + Center).body(text("elsewhere"))]),
    ]) else {
        return;
    };
    session.act(&Action::NextSlide);
    session.act(&Action::Retreat);
    assert_eq!(session.position(), (1, 2), "the first slide's second state");
    assert_eq!(plot_of(&session, "decay").drawn.x, (2.0, 3.0), "at once, with nothing ticked");
}

#[test]
fn a_step_about_something_else_leaves_a_plot_a_hand_has_zoomed_alone() {
    // Stepping forward to reveal a note must not put the curve back under it.
    let Some(mut session) = stepped() else { return };
    session.act(&Action::Advance);
    settle(&mut session);

    let at = over(&session, "decay", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    let by_hand = plot_of(&session, "decay").drawn.x;
    assert!(!near(by_hand, (1.8, 3.0)));

    // `show("note")` says nothing about the plot.
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(plot_of(&session, "decay").drawn.x, by_hand, "the hand's view was thrown away");

    // The step after it does, and wins.
    session.act(&Action::Advance);
    settle(&mut session);
    let seen = plot_of(&session, "decay").drawn;
    assert_eq!((seen.x, seen.y), ((1.8, 3.0), (0.0, 1.0)));
    assert!(session.plot_looks().is_empty(), "and it is the step's now, so it does not travel");
}

#[test]
fn escape_on_a_stepped_plot_goes_back_to_what_the_step_showed() {
    let Some(mut session) = stepped() else { return };
    session.act(&Action::Advance);
    settle(&mut session);
    let at = over(&session, "decay", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 3.0, at });
    settle(&mut session);

    session.act(&Action::Pointer(over(&session, "decay", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    let seen = plot_of(&session, "decay").drawn;
    assert_eq!((seen.x, seen.y), ((1.8, 3.0), (0.25, 0.5)), "the state's view, not the deck's");
}

#[test]
fn a_tag_round_a_plot_names_it_for_a_step_too() {
    // The name a step uses goes round whatever the author put it round.
    let Some(mut session) = session_of(vec![
        slide(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(tag("figure", amplitude())),
        ])
        .step(zoom_plot_x("figure", 2.0, 4.0)),
    ]) else {
        return;
    };
    assert!(session.deck.diagnostics.is_empty(), "{:?}", session.deck.diagnostics);
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(plot_of(&session, "1").drawn.x, (2.0, 4.0));
}

#[test]
fn a_step_that_cannot_mean_anything_says_so() {
    let Some(session) = session_of(vec![
        slide(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(amplitude().name("decay")),
            place(Top + Left).at(inches(9.0), inches(2.0)).body(tag("note", text("words"))),
        ])
        .step(zoom_plot("note", (0.0, 1.0), (0.0, 1.0)))
        .step(zoom_plot_x("decay", 3.0, 3.0))
        .step(zoom_plot_x("decya", 0.0, 1.0)),
    ]) else {
        return;
    };
    let said: Vec<String> =
        session.deck.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    let said = said.join("\n");
    assert!(said.contains("\"note\", which is on this slide but is not a plot"), "{said}");
    assert!(said.contains("from 3 to 3 along x, which is not a range"), "{said}");
    assert!(said.contains("\"decya\", which is not on this slide"), "{said}");
}

// --- live, and across a rebuild -----------------------------------------------

#[test]
fn a_live_update_does_not_put_a_zoomed_plot_back() {
    // The deck owns the axes and a solver owns the data, and a presenter who
    // has zoomed into the tail of a converging misfit must not have it spring
    // back on every value that arrives.
    let residual = plot()
        .size(inches(6.0), inches(4.0))
        .x_range(0.0, 20.0)
        .y_range(0.0, 1.0)
        .series(curve("residual", &[[0.0, 1.0], [1.0, 0.5]]).colour(Color::RED));
    let Some(mut session) = session_of(vec![Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(2.0)).body(live("residual", residual)),
    ])]) else {
        return;
    };
    let at = over(&session, "1", 0.5, 0.5);
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    let zoomed = plot_of(&session, "1").drawn;
    assert!(near(zoomed.x, (5.0, 15.0)));

    let points: Vec<[f64; 2]> =
        (0..12).map(|n| [f64::from(n), 1.0 / (1.0 + f64::from(n))]).collect();
    assert!(session.update_live("residual", &Value::Series(points)).expect("ok"));

    let after = plot_of(&session, "1");
    assert!(near(after.drawn.x, (5.0, 15.0)), "the view was lost: {:?}", after.drawn.x);
    // And it is still the same plot as far as the hand is concerned: another
    // notch compounds from where it was.
    session.act(&Action::ZoomBy { factor: 2.0, at });
    settle(&mut session);
    assert!(near(plot_of(&session, "1").drawn.x, (7.5, 12.5)));
}

/// What a session would print to resume, read back into a fresh one.
fn rebuilt(from: &Session, slides: Vec<Slide>) -> Option<Session> {
    use stage_runtime::{LeftAt, Overlays, Resume};

    let (slide, step) = from.position();
    let left = LeftAt {
        slide,
        step,
        overlays: Overlays::default(),
        camera: (1.0, 8.0, 4.5),
        home: (1.0, 8.0, 4.5),
        software: false,
        adapter: None,
        present: false,
        fit: None,
        keep_view: None,
        panes: from.pane_looks(),
        blends: from.blend_looks(),
        plots: from.plot_looks(),
        spotlight: None,
        moved: Vec::new(),
        window: None,
        focused: true,
        fullscreen: false,
        reload: false,
        failed: None,
    };
    let line = left.arguments();
    let resume = Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    assert_eq!(resume.plots.len(), left.plots.len(), "a plot was spoken and not heard: {line}");
    for (heard, spoken) in resume.plots.iter().zip(&left.plots) {
        assert_eq!(heard.plot, spoken.plot, "{line}");
        assert!(near(heard.x, spoken.x) && near(heard.y, spoken.y), "{heard:?} from {line}");
    }
    // The dust a wheel notch's arithmetic leaves in the sixteenth figure is
    // not on a line a person may have to read.
    assert!(!line.contains("999999999"), "{line}");

    let mut next = session_of(slides)?;
    let (slide, step) = resume.at.expect("the line carries a position");
    next.open_at(slide - 1, step - 1);
    next.look_plots_at(&resume.plots);
    Some(next)
}

#[test]
fn a_view_found_by_hand_comes_back_after_a_rebuild() {
    let slides = || {
        vec![Slide::new(content![
            place(Top + Left).at(inches(1.0), inches(2.0)).body(amplitude()),
            place(Top + Left).at(inches(8.5), inches(2.0)).body(amplitude().name("second")),
        ])]
    };
    let Some(mut session) = session_of(slides()) else { return };
    assert!(session.plot_looks().is_empty(), "nothing has been touched yet");

    // One with no name, known by its place; one with a name.
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "1", 0.5, 0.5) });
    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "second", 0.5, 0.5) });
    // Asked while they are still easing: the line has to carry where they are
    // *going*, or a rebuild that caught one half way would resume somewhere
    // nobody asked to be.
    session.tick(Duration::from_millis(20));
    let looks = session.plot_looks();
    assert_eq!(looks.len(), 2);
    assert_eq!((looks[0].plot.as_str(), looks[1].plot.as_str()), ("1", "second"));
    assert!(near(looks[0].x, (1.5, 4.5)) && near(looks[0].y, (0.25, 0.75)), "{:?}", looks[0]);
    assert!(near(looks[1].x, (2.25, 3.75)) && near(looks[1].y, (0.375, 0.625)), "{:?}", looks[1]);

    let Some(next) = rebuilt(&session, slides()) else { return };
    assert!(near(plot_of(&next, "1").drawn.x, (1.5, 4.5)));
    assert!(near(plot_of(&next, "second").drawn.y, (0.375, 0.625)));
    // And it is still the hand's in the new run, so the rebuild after that
    // carries it too.
    assert_eq!(next.plot_looks().len(), 2);
}

#[test]
fn a_view_from_a_line_that_names_nothing_here_is_skipped() {
    // The line is being applied to a deck somebody has just edited.
    let Some(mut session) = one_plot(amplitude()) else { return };
    let asked = [
        PlotLook { plot: "gone".into(), x: (0.0, 1.0), y: (0.0, 1.0) },
        PlotLook { plot: "7".into(), x: (0.0, 1.0), y: (0.0, 1.0) },
        PlotLook { plot: "1".into(), x: (2.0, 3.0), y: (0.1, 0.2) },
    ];
    assert_eq!(session.look_plots_at(&asked), 1);
    assert_eq!(plot_of(&session, "1").drawn.x, (2.0, 3.0));
}

// --- kinds of axis ------------------------------------------------------------

#[test]
fn a_logarithmic_axis_zooms_by_ratio() {
    let spectrum: Vec<[f64; 2]> =
        (0..=40).map(|n| 10f64.powf(f64::from(n) / 10.0)).map(|f| [f, 1.0 / f]).collect();
    let Some(mut session) =
        one_plot(plot().size(inches(6.0), inches(4.0)).x_log().y_log().series(line(&spectrum)))
    else {
        return;
    };
    assert_eq!(plot_of(&session, "1").drawn.x, (1.0, 10_000.0));
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "1", 0.5, 0.5) });
    settle(&mut session);
    // Four decades, halved about the middle one: ten to a thousand.
    let (lo, hi) = plot_of(&session, "1").drawn.x;
    assert!((lo - 10.0).abs() < 1e-6 && (hi - 1000.0).abs() < 1e-4, "{lo} to {hi}");
}

#[test]
fn a_reversed_axis_stays_the_way_up_it_was() {
    // A depth axis: nought at the top. Zooming must not turn it over.
    let log = [[0.0, 0.0], [1.0, 10.0]];
    let Some(mut session) =
        one_plot(plot().size(inches(6.0), inches(4.0)).y_range(10.0, 0.0).series(line(&log)))
    else {
        return;
    };
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "1", 0.5, 0.5) });
    settle(&mut session);
    assert!(
        near(plot_of(&session, "1").drawn.y, (7.5, 2.5)),
        "{:?}",
        plot_of(&session, "1").drawn.y
    );
}

// --- what it costs (§68) ------------------------------------------------------

/// How long drawing a plot again takes, which is what every frame of a zoom
/// pays.
///
/// A wheel notch eases, and easing a plot means lowering it at each range in
/// between, so this is a per-frame cost for a tenth of a second at a time. It
/// has to be measured rather than assumed, because the first guess — "a dozen
/// tick labels is nothing" — says nothing about the curve.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_looking_into_a_plot_costs() {
    for points in [100usize, 1_000, 10_000, 100_000] {
        let data: Vec<[f64; 2]> = (0..points)
            .map(|n| n as f64 / points as f64 * 6.0)
            .map(|x| [x, (-x / 2.4_f64).exp() * (1.0 + 0.1 * (x * 40.0).sin())])
            .collect();
        for (what, series) in [
            ("a curve", curve("modelled", &data).colour(Color::RED)),
            ("a dashed curve", curve("modelled", &data).colour(Color::RED).dashed()),
            ("a scatter", scatter("observed", &data).colour(Color::RED)),
        ] {
            let Some(mut session) = one_plot(
                plot()
                    .size(inches(9.0), inches(5.0))
                    .x_range(0.0, 6.0)
                    .y_range(0.0, 1.2)
                    .grid()
                    .legend()
                    .series(series),
            ) else {
                return;
            };
            let node = plot_of(&session, "1").node;
            let slide = session.slide();
            let time = |session: &mut Session, view: stage_doc::plot::View| {
                let began = std::time::Instant::now();
                let rounds = 20;
                for _ in 0..rounds {
                    session.deck.replot(slide, node, &view);
                }
                began.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds)
            };
            let whole = time(&mut session, stage_doc::plot::View::WHOLE);
            let close = time(
                &mut session,
                stage_doc::plot::View { x: Some((2.0, 2.3)), y: Some((0.3, 0.6)) },
            );
            println!(
                "{points:>7} points, {what:<15} whole {whole:7.3} ms   a twentieth of it {close:7.3} ms"
            );
        }
    }
}

#[test]
fn a_plot_sets_its_words_as_it_would_alone_whatever_plot_came_before() {
    // A label that is not plain words -- an equation, a style of its own -- is
    // measured through layout, whose cache knows content by its address. A
    // plot's labels are not all the deck's own: a plot with a series nobody
    // coloured is drawn from a copy made on the stack, so the next such plot's
    // copy can sit at the same address, and its title was taken to be as wide
    // as the first one's and centred by that.
    let titled = |title: &str| {
        plot()
            .size(inches(5.0), inches(3.0))
            .x_range(0.0, 6.0)
            .y_range(0.0, 1.0)
            .series(line(&decay()))
            .title(math(title))
    };
    let wide = "x + y + z + w + v + u";
    let Some(session) = session_of(vec![
        Slide::new(content![
            place(Top + Left).at(inches(1.0), inches(1.5)).body(titled("x")),
            place(Top + Left).at(inches(8.5), inches(1.5)).body(titled(wide)),
        ]),
        Slide::new(content![place(Top + Left).at(inches(8.5), inches(1.5)).body(titled(wide))]),
    ]) else {
        return;
    };
    // Where everything under the wide plot is, in order: its title among it.
    let laid_out = |slide: usize| {
        let plots = stage_runtime::plots::windows(&session.deck, slide);
        let scene = session.deck.slide(slide).expect("a slide");
        let mut all = Vec::new();
        let mut pending = vec![plots.last().expect("a plot").node];
        while let Some(id) = pending.pop() {
            all.push(scene.world_bounds(id));
            pending.extend(scene.get(id).expect("a node").children.iter().rev().copied());
        }
        all
    };
    assert_eq!(laid_out(0), laid_out(1), "the wide plot is laid out as it is alone");
}
