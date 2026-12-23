//! A plot that boxes what another is showing (`Plot::locates`).
//!
//! A whole survey beside a close-up of part of it: the close-up's ground is
//! boxed on the whole, a drag on the whole moves the box and the close-up
//! with it, the wheel there makes the box larger or smaller, and looking into
//! the close-up by any means moves the box. The assertions are on the box as
//! the deck holds it and on the close-up's own ranges, in data units, which is
//! what "the box is where the close-up is looking" means; the two plots are
//! drawn at different sizes so that nothing passes by their transforms merely
//! being equal.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::plots::Window;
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

/// A hundred across and eighty up, a station every ten.
fn ground() -> Vec<[f64; 2]> {
    (0..=10)
        .flat_map(|i| (0..=8).map(move |j| [f64::from(i) * 10.0, f64::from(j) * 10.0]))
        .collect()
}

/// The whole survey, boxing the close-up, and the close-up of twenty by twenty.
fn slide_of_survey() -> Slide {
    let whole = plot()
        .name("whole")
        .size(inches(7.0), inches(5.6))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &ground()))
        .locates("closeup");
    let close_up = plot()
        .name("closeup")
        .size(inches(5.0), inches(5.0))
        .size_is_area()
        .x_range(20.0, 40.0)
        .y_range(10.0, 30.0)
        .keep_aspect()
        .series(scatter("stations", &ground()));
    Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(whole),
        place(Top + Left).at(inches(9.5), inches(1.0)).body(close_up),
    ])
}

fn session_of(slides: Vec<Slide>) -> Option<Session> {
    let compiled = Compiled::compile_slides(
        &slides,
        page(),
        &std::path::PathBuf::from("."),
        &FontRequest::default(),
    );
    if compiled.is_empty() {
        stage_testkit::skip("no font on this machine to set a plot's numbers in");
        return None;
    }
    let mut session = Session::new(compiled);
    session.set_viewport(viewport());
    Some(session)
}

fn plot_of(session: &Session, key: &str) -> Window {
    session.plots().into_iter().find(|plot| plot.key == key).expect("a plot of that name")
}

/// The screen point over a place in a plot's data area, as fractions of it.
fn over(session: &Session, key: &str, across: f64, up: f64) -> Point {
    let plot = plot_of(session, key);
    let area = plot.drawn.area;
    let local = Point::new(area.min.x + area.width() * across, area.max.y - area.height() * up);
    let scene = session.deck.slide(session.slide()).expect("a slide");
    session.camera().view(viewport()).apply(scene.world_transform(plot.node).apply(local))
}

fn settle(session: &mut Session) {
    for _ in 0..40 {
        session.tick(Duration::from_millis(50));
    }
}

/// The box the whole survey draws, as the deck holds it: left, right, bottom, top.
fn boxed(session: &Session) -> [f64; 4] {
    session
        .deck
        .plots_on(session.slide())
        .find(|slot| slot.plot.name.as_deref() == Some("whole"))
        .and_then(|slot| slot.plot.located)
        .expect("the survey boxes something")
}

/// What the close-up is showing, in the box's order.
fn looking_at(session: &Session) -> [f64; 4] {
    let drawn = plot_of(session, "closeup").drawn;
    [drawn.x.0, drawn.x.1, drawn.y.0, drawn.y.1]
}

fn near(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

const HOME: [f64; 4] = [20.0, 40.0, 10.0, 30.0];

/// A hand moving from one place to another, as the action that says so: the
/// action carries the view's movement, which is the opposite of the hand's.
fn hand(from: Point, to: Point) -> Action {
    Action::PanBy { dx: from.x - to.x, dy: from.y - to.y, at: Some(to) }
}

#[test]
fn the_box_starts_around_what_the_close_up_shows() {
    let Some(session) = session_of(vec![slide_of_survey()]) else { return };
    assert!(near(boxed(&session), HOME), "{:?}", boxed(&session));
    assert!(near(looking_at(&session), HOME), "{:?}", looking_at(&session));
}

#[test]
fn dragging_the_box_moves_the_close_up_by_as_much_of_the_survey() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    // From the middle of the box -- (30, 20), which is three tenths across and
    // a quarter up -- a tenth of the survey right and a twentieth down: ten
    // across and four down, in the survey's units, whatever size either plot
    // is drawn at.
    let from = over(&session, "whole", 0.3, 0.25);
    let to = over(&session, "whole", 0.4, 0.2);
    session.act(&hand(from, to));
    let want = [30.0, 50.0, 6.0, 26.0];
    assert!(near(looking_at(&session), want), "the close-up, at once: {:?}", looking_at(&session));
    assert!(near(boxed(&session), want), "and the box with it: {:?}", boxed(&session));
    let whole = plot_of(&session, "whole").drawn;
    assert_eq!((whole.x, whole.y), ((0.0, 100.0), (0.0, 80.0)), "the survey itself never moves");

    // The rest of the same drag carries on from there, wherever the hand goes.
    let further = over(&session, "whole", 0.5, 0.2);
    session.act(&hand(to, further));
    assert!(near(looking_at(&session), [40.0, 60.0, 6.0, 26.0]), "{:?}", looking_at(&session));
}

#[test]
fn a_drag_that_takes_hold_outside_the_box_brings_it_to_the_hand() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    // Nowhere near the box, at (80, 60), and then a hundredth across.
    let from = over(&session, "whole", 0.8, 0.75);
    let to = over(&session, "whole", 0.81, 0.75);
    session.act(&hand(from, to));
    assert!(near(looking_at(&session), [71.0, 91.0, 50.0, 70.0]), "{:?}", looking_at(&session));
    assert!(near(boxed(&session), looking_at(&session)));
}

#[test]
fn looking_into_the_close_up_moves_the_box() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "closeup", 0.5, 0.5) });
    // Part way through the ease, the box is part way with it.
    session.tick(Duration::from_millis(30));
    assert!(
        near(boxed(&session), looking_at(&session)),
        "{:?} {:?}",
        boxed(&session),
        looking_at(&session)
    );
    settle(&mut session);
    assert!(near(looking_at(&session), [25.0, 35.0, 15.0, 25.0]), "{:?}", looking_at(&session));
    assert!(near(boxed(&session), [25.0, 35.0, 15.0, 25.0]), "{:?}", boxed(&session));
}

#[test]
fn the_wheel_over_the_survey_sizes_the_box_where_it_is() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    // Anywhere over the survey: the close-up zooms about its own middle, not
    // about wherever the pointer happens to be.
    session.act(&Action::ZoomBy { factor: 0.5, at: over(&session, "whole", 0.9, 0.9) });
    settle(&mut session);
    assert!(near(looking_at(&session), [10.0, 50.0, 0.0, 40.0]), "{:?}", looking_at(&session));
    assert!(near(boxed(&session), [10.0, 50.0, 0.0, 40.0]), "{:?}", boxed(&session));
    let whole = plot_of(&session, "whole").drawn;
    assert_eq!((whole.x, whole.y), ((0.0, 100.0), (0.0, 80.0)), "and the survey did not zoom");
}

#[test]
fn escape_brings_the_box_home_from_either_plot() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    let from = over(&session, "whole", 0.3, 0.25);
    session.act(&hand(from, over(&session, "whole", 0.6, 0.5)));
    assert!(!near(boxed(&session), HOME), "the fixture is a box moved away");

    session.act(&Action::Pointer(over(&session, "closeup", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(
        near(looking_at(&session), HOME) && near(boxed(&session), HOME),
        "{:?}",
        boxed(&session)
    );

    // And from over the survey, which means the close-up too.
    let from = over(&session, "whole", 0.3, 0.25);
    session.act(&hand(from, over(&session, "whole", 0.6, 0.5)));
    session.act(&Action::Pointer(over(&session, "whole", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(
        near(looking_at(&session), HOME) && near(boxed(&session), HOME),
        "{:?}",
        boxed(&session)
    );
}

#[test]
fn a_moved_box_travels_as_the_close_ups_view() {
    // What a hand found survives a rebuild as the close-up's view (§58), and
    // the box is drawn from that: there is nothing of the box's own to carry.
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    let from = over(&session, "whole", 0.3, 0.25);
    session.act(&hand(from, over(&session, "whole", 0.4, 0.2)));
    let looks = session.plot_looks();
    let keys: Vec<&str> = looks.iter().map(|look| look.plot.as_str()).collect();
    assert_eq!(keys, ["closeup"], "{looks:?}");

    let Some(mut next) = session_of(vec![slide_of_survey()]) else { return };
    next.look_plots_at(&looks);
    assert!(near(boxed(&next), [30.0, 50.0, 6.0, 26.0]), "{:?}", boxed(&next));
}

// --- through a map (`locates_mapped`) -------------------------------------------

/// The close-up's own frame turned by -39.3 degrees and moved to (50, 40) on
/// the survey: a survey's lines run straight across a close-up of them, and
/// are boxed on a map where they run at an angle.
fn turned() -> stage_doc::LocateMap {
    let (s, c) = (-39.3f64).to_radians().sin_cos();
    stage_doc::LocateMap { matrix: [[c, -s], [s, c]], offset: [50.0, 40.0] }
}

/// The whole survey, boxing a close-up twenty by ten in the close-up's own frame.
fn slide_of_turned_survey() -> Slide {
    let carry = turned();
    let whole = plot()
        .name("whole")
        .size(inches(7.0), inches(5.6))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &ground()))
        .locates_mapped("closeup", carry.matrix, carry.offset);
    let close_up = plot()
        .name("closeup")
        .size(inches(6.0), inches(3.0))
        .size_is_area()
        .x_range(-10.0, 10.0)
        .y_range(-5.0, 5.0)
        .keep_aspect()
        .series(scatter("stations", &ground()));
    Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(whole),
        place(Top + Left).at(inches(9.0), inches(1.0)).body(close_up),
    ])
}

const TURNED_HOME: [f64; 4] = [-10.0, 10.0, -5.0, 5.0];

/// The screen point over a place in the survey's own units.
fn over_survey(session: &Session, x: f64, y: f64) -> Point {
    over(session, "whole", x / 100.0, y / 80.0)
}

fn moved_by(view: [f64; 4], (dx, dy): (f64, f64)) -> [f64; 4] {
    [view[0] + dx, view[1] + dx, view[2] + dy, view[3] + dy]
}

#[test]
fn a_drag_on_a_turned_box_moves_the_close_up_by_the_drag_turned_back() {
    let Some(mut session) = session_of(vec![slide_of_turned_survey()]) else { return };
    assert!(near(boxed(&session), TURNED_HOME), "the box holds the close-up's own view");
    // From the box's middle, eight straight down the survey.
    let from = over_survey(&session, 50.0, 40.0);
    let to = over_survey(&session, 50.0, 32.0);
    session.act(&hand(from, to));
    let delta = turned().undo_delta((0.0, -8.0)).expect("a turn can be undone");
    let want = moved_by(TURNED_HOME, delta);
    assert!(near(looking_at(&session), want), "{:?} against {want:?}", looking_at(&session));
    assert!(near(boxed(&session), want), "and the box with it: {:?}", boxed(&session));
    // The turn is the difference: along the close-up as well as down it.
    assert!(delta.0 > 4.0 && delta.1 > -7.0, "{delta:?}");
    let whole = plot_of(&session, "whole").drawn;
    assert_eq!((whole.x, whole.y), ((0.0, 100.0), (0.0, 80.0)), "the survey itself never moves");

    // Escape over the survey takes the close-up home, and the box with it.
    session.act(&Action::Pointer(over_survey(&session, 50.0, 40.0)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(near(looking_at(&session), TURNED_HOME) && near(boxed(&session), TURNED_HOME));
}

#[test]
fn a_hand_outside_a_turned_box_but_inside_its_bounds_does_not_take_hold_of_it() {
    let Some(mut session) = session_of(vec![slide_of_turned_survey()]) else { return };
    let carry = turned();
    let corners = [(-10.0, -5.0), (10.0, -5.0), (10.0, 5.0), (-10.0, 5.0)].map(|c| carry.apply(c));
    let top = corners.iter().map(|c| c.1).fold(f64::MIN, f64::max);
    let right = corners.iter().map(|c| c.0).fold(f64::MIN, f64::max);
    // Inside the corner of the bounds the turn leaves empty.
    let at = (right - 0.5, top - 0.5);
    let back = carry.undo(at).expect("a turn can be undone");
    assert!(back.0.abs() > 10.0 || back.1.abs() > 5.0, "outside the turned box: {back:?}");
    let to = (at.0 + 1.0, at.1);
    session.act(&hand(over_survey(&session, at.0, at.1), over_survey(&session, to.0, to.1)));
    // Brought to the hand, centred where the hand now is, rather than dragged
    // from where it was by a single unit.
    let centre = carry.undo(to).expect("a turn can be undone");
    let want = [centre.0 - 10.0, centre.0 + 10.0, centre.1 - 5.0, centre.1 + 5.0];
    assert!(near(looking_at(&session), want), "{:?} against {want:?}", looking_at(&session));
    let dragged = moved_by(TURNED_HOME, carry.undo_delta((1.0, 0.0)).expect("undone"));
    assert!(!near(looking_at(&session), dragged), "not taken hold of where it was");
}

#[test]
fn a_cross_on_a_turned_survey_marks_the_same_ground_on_the_close_up() {
    let Some(mut session) = session_of(vec![slide_of_turned_survey()]) else { return };
    // Over the close-up at (4, -2) in its own frame.
    session.act(&Action::Pointer(over(&session, "closeup", 0.7, 0.3)));
    let hover = session.hover().expect("the close-up is joined to the survey");
    let cross = hover.crosses.iter().find(|cross| cross.plot == "whole").expect("a cross there");
    let close =
        |a: Point, b: Point| (a.x - b.x).to_pt().abs() < 1e-6 && (a.y - b.y).to_pt().abs() < 1e-6;
    let want = turned().apply((4.0, -2.0));
    let screen = over_survey(&session, want.0, want.1);
    let world = session.camera().world_at(screen, viewport());
    assert!(close(cross.centre, world), "{:?} against {world:?}", cross.centre);
}
