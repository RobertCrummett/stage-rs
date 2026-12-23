//! Measuring a distance on the slide (§58).
//!
//! The bounds overlay says what offset an author *wrote*. This says what offset
//! they *want*, which is otherwise a matter of guessing a number, rebuilding,
//! and looking again. These check the numbers, the snapping that makes them
//! quotable, and that a measurement follows the camera rather than the screen.

use stage_core::{Abs, Point, Size};
use stage_doc::{Align, Content, HAlign, Item, Page, Relative, TextStyle, VAlign};
use stage_platform::{MouseButton, PlatformEvent};
use stage_runtime::{Action, Bindings, Compiled, FontRequest, Input, Session, outline};

/// The backend the overlay names. These tests are about the overlay rather
/// than about which renderer drew, so it is fixed.
const SOFTWARE: stage_runtime::debug::Backend = stage_runtime::debug::Backend {
    name: "software",
    device: None,
    declined: 0,
    failed_bands: 0,
    uploaded: None,
};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            size: Some(Abs::pt(60.0)),
            font: Some("Arial".into()),
            ..TextStyle::default()
        },
    }
}

/// A named block an inch in and two down, so its edges are round numbers.
fn slide() -> Session {
    let body = Content::from(vec![Item::Placed {
        align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
        dx: Relative::from(Abs::inches(1.0)),
        dy: Relative::from(Abs::inches(2.0)),
        body: Content::from(vec![Item::Tagged {
            name: "figure".to_string(),
            body: Content::from(vec![Item::Box {
                width: Some(Relative::from(Abs::inches(4.0))),
                height: Some(Relative::from(Abs::inches(3.0))),
                fill: Some(stage_core::Color::WHITE),
                stroke: None,
                radius: Abs::ZERO,
                inset: Abs::ZERO,
                clip: false,
                body: Content::new(),
            }]),
            origin: None,
        }]),
        origin: None,
    }]);
    let mut session = Session::new(Compiled::compile_content(
        &body,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    // A viewport the size of the page, so viewport units are page units and a
    // test can name a point in inches.
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

fn at(x: f64, y: f64) -> Point {
    Point::new(Abs::inches(x), Abs::inches(y))
}

fn inches(value: Abs) -> f64 {
    (value.to_inches() * 100.0).round() / 100.0
}

/// A measurement across empty space is the two points, and nothing more.
#[test]
fn a_measurement_gives_the_distance_along_each_axis() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(8.0, 7.0)));
    session.act(&Action::MeasureTo(at(11.5, 8.25)));

    let (from, to) = session.ruler().expect("a measurement");
    assert_eq!(inches(to.at.x - from.at.x), 3.5);
    assert_eq!(inches(to.at.y - from.at.y), 1.25);
}

/// Near an edge it snaps to it, and says which.
///
/// The whole point: 2.37 in from wherever the hand stopped is not a number
/// anyone types. 1.00 in from the figure's left edge is.
#[test]
fn an_end_near_a_landmark_snaps_to_it_and_says_so() {
    let mut session = slide();
    // The page's left edge, and a hair off the figure's left edge. At y = 3.1,
    // which is no guide's height -- 3.5 is the figure's middle and would snap
    // vertically too, which is right but is not what this test is about.
    session.act(&Action::MeasureFrom(at(0.02, 3.1)));
    session.act(&Action::MeasureTo(at(1.03, 3.1)));

    let (from, to) = session.ruler().expect("a measurement");
    assert_eq!(inches(from.at.x), 0.0);
    assert_eq!(inches(to.at.x), 1.0, "should have snapped to the figure's left edge");
    assert_eq!(from.what.as_deref(), Some("page left"));
    assert_eq!(to.what.as_deref(), Some("figure left"));
    assert_eq!(inches(to.at.x - from.at.x), 1.0);
}

/// Far from anything it does not snap, and does not pretend to have.
#[test]
fn an_end_in_open_space_reports_no_landmark() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(7.3, 7.4)));
    session.act(&Action::MeasureTo(at(9.1, 8.2)));
    let (from, to) = session.ruler().expect("a measurement");
    assert_eq!(from.what, None);
    assert_eq!(to.what, None);
}

/// Snapping is a distance on the *screen*, so zooming in makes it finer.
///
/// A ruler zoomed eight times should be eight times more precise, not eight
/// times more magnetic — otherwise zooming in to place something accurately
/// makes the tool worse exactly where it is needed.
#[test]
fn zooming_in_makes_the_snap_finer_rather_than_stronger() {
    let session = slide();
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let guides = outline::guides(scene, Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    // Three points to the left of the figure's edge at 1.0 in.
    let near = Point::new(Abs::inches(1.0) - Abs::pt(3.0), Abs::inches(3.5));
    assert!(outline::snap(&guides, near, 1.0).0.is_some(), "within reach unzoomed");
    assert!(outline::snap(&guides, near, 8.0).0.is_none(), "out of reach at 8x");
}

/// A measurement is in world space, so the camera carries it.
#[test]
fn a_measurement_stays_on_what_it_was_taken_across() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(1.0, 2.0)));
    session.act(&Action::MeasureTo(at(5.0, 5.0)));
    let before = session.ruler().map(|(a, b)| (a.at, b.at)).expect("a measurement");

    session.act(&Action::PanBy { dx: Abs::inches(2.0), dy: Abs::inches(1.0), at: None });
    let after = session.ruler().map(|(a, b)| (a.at, b.at)).expect("still there");
    assert_eq!(before, after, "panning must not move a measurement in the world");
}

/// A click dismisses it; a pan does not.
#[test]
fn a_click_dismisses_it_and_a_pan_does_not() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(1.0, 2.0)));
    session.act(&Action::MeasureTo(at(5.0, 5.0)));
    session.act(&Action::PanBy { dx: Abs::inches(1.0), dy: Abs::ZERO, at: None });
    assert!(session.ruler().is_some(), "a pan keeps it");

    session.act(&Action::Activate(at(9.0, 8.0)));
    assert!(session.ruler().is_none(), "a click dismisses it");
}

/// A measurement of nothing draws nothing.
#[test]
fn a_press_without_a_drag_is_not_a_measurement() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(4.0, 4.0)));
    assert!(session.measurement().is_none(), "a press alone measures nothing");

    session.act(&Action::MeasureTo(at(6.0, 4.0)));
    assert!(session.measurement().is_some(), "a drag does");
}

/// The right button measures; the left still pans.
#[test]
fn the_right_button_measures() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    let press = |button, pressed, x, y| PlatformEvent::MouseInput { button, pressed, x, y };

    input.handle(press(MouseButton::Right, true, 100, 100), &mut out);
    input.handle(PlatformEvent::MouseMoved { x: 300, y: 200 }, &mut out);
    input.handle(press(MouseButton::Right, false, 300, 200), &mut out);

    assert!(matches!(out.first(), Some(Action::MeasureFrom(_))), "{out:?}");
    assert!(out.iter().any(|a| matches!(a, Action::MeasureTo(_))), "{out:?}");
    assert!(
        !out.iter().any(|a| matches!(a, Action::PanBy { .. })),
        "the right button must not pan: {out:?}"
    );

    // And the left button still does.
    let mut out = Vec::new();
    input.handle(press(MouseButton::Left, true, 100, 100), &mut out);
    input.handle(PlatformEvent::MouseMoved { x: 300, y: 200 }, &mut out);
    assert!(out.iter().any(|a| matches!(a, Action::PanBy { .. })), "{out:?}");
    assert!(!out.iter().any(|a| matches!(a, Action::MeasureTo(_))), "{out:?}");
}

/// Losing focus ends a measuring drag, or the next mouse movement would go on
/// measuring with no button held.
#[test]
fn losing_focus_ends_a_measuring_drag() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::MouseInput { button: MouseButton::Right, pressed: true, x: 10, y: 10 },
        &mut out,
    );
    input.handle(PlatformEvent::FocusChanged { focused: false }, &mut out);
    out.clear();
    input.handle(PlatformEvent::MouseMoved { x: 400, y: 400 }, &mut out);
    assert!(!out.iter().any(|a| matches!(a, Action::MeasureTo(_))), "{out:?}");
}

/// The overlay reports it, in the numbers and in what they ran between.
#[test]
fn the_overlay_says_what_was_measured() {
    let mut session = slide();
    session.act(&Action::MeasureFrom(at(0.02, 3.1)));
    session.act(&Action::MeasureTo(at(1.03, 3.1)));
    let lines = stage_runtime::debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
    let ruler = lines.iter().find(|l| l.starts_with("ruler")).expect("a ruler line");
    assert!(ruler.contains("dx +1.00"), "{ruler}");
    assert!(ruler.contains("page left -> figure left"), "{ruler}");
}

/// The axes snap independently, which is the whole reason guides are lines.
///
/// "How far in from the left edge, and how far below the figure's top?" is two
/// questions with two answers, and a ruler that could only snap to corners
/// could answer neither unless the hand happened to be at one.
#[test]
fn each_axis_snaps_on_its_own() {
    let mut session = slide();
    // Near the page's left edge horizontally, near the figure's top vertically,
    // and nowhere near any corner.
    session.act(&Action::MeasureFrom(at(0.03, 2.02)));
    let (from, _) = session.ruler().expect("a measurement");
    assert_eq!((inches(from.at.x), inches(from.at.y)), (0.0, 2.0));
    assert_eq!(from.what.as_deref(), Some("page left, figure top"));
}

/// When both axes name the same thing, it is said once.
#[test]
fn a_corner_is_named_once_rather_than_twice() {
    let mut session = slide();
    // The figure's anchor is the page's top-left corner, which both axes of
    // `page left` / `page top` also describe -- but the anchor guide is nearer
    // to nothing, so this lands on whichever names it. Either way it must not
    // say the same words twice.
    session.act(&Action::MeasureFrom(at(0.01, 0.01)));
    let (from, _) = session.ruler().expect("a measurement");
    let what = from.what.as_deref().expect("something");
    let halves: Vec<&str> = what.split(", ").collect();
    if halves.len() == 2 {
        assert_ne!(halves[0], halves[1], "{what}");
    }
}
