//! Moving a placed object in more than one go.
//!
//! `stage/tests/dragging.rs` holds what dragging *means*: the offset it reports,
//! the guides it snaps to, the line `y` copies. This holds the one thing those
//! tests could not see, because each of them moved an object exactly once and
//! then looked: that the **picture** and the **number** stay together over a
//! second movement, and a third.
//!
//! They did not. The number an object reports is where it is; the transform
//! that draws it there is measured from where layout put it; and each movement
//! wrote the transform as the distance from the *last* place rather than adding
//! to it. One movement cannot tell the two apart. A real drag is a hundred.

use std::path::Path;

use stage_core::{Abs, Point, Size};
use stage_deck::prelude::*;
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Action, Session, outline};

fn request() -> FontRequest {
    FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    }
}

/// A block of an exact size at an exact place, so its edges are round numbers.
fn block(name: &str, dx: f64, dy: f64, w: f64, h: f64) -> Content {
    place(Top + Left)
        .at(inches(dx), inches(dy))
        .body(tag(name, boxed().width(inches(w)).height(inches(h)).fill(Color::WHITE)))
}

/// A session over one block, or `None` where the deck could not be compiled.
fn session(content: Content) -> Option<Session> {
    let page = stage_doc::Page { width: inches(16.0), height: inches(9.0), ..Default::default() };
    let compiled = Compiled::compile_content(&content, page, Path::new("."), &request());
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return None;
    }
    let mut session = Session::new(compiled);
    // Viewport the size of the page, so viewport units are page units and a
    // test can name a point in inches.
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    // Being arranged, which is the only time anything can be moved (§58b).
    session.act(&Action::ToggleArrange);
    Some(session)
}

fn at(x: f64, y: f64) -> Point {
    Point::new(Abs::inches(x), Abs::inches(y))
}

fn round(value: Abs) -> f64 {
    (value.to_inches() * 100.0).round() / 100.0
}

/// Where the one object says it is, and where it is drawn: the offset the
/// overlay would report, and the top-left corner of its box on the page.
fn said_and_drawn(session: &Session) -> ((f64, f64), (f64, f64)) {
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let object = outline::survey(scene).into_iter().next().expect("the object");
    let placement = object.placement.expect("a placement");
    (
        (round(placement.offset.0), round(placement.offset.1)),
        (round(object.bounds.min.x), round(object.bounds.min.y)),
    )
}

#[test]
fn a_drag_made_of_many_movements_ends_where_the_hand_does() {
    // What a mouse sends: not one movement but a run of them. Placed top-left
    // at the page's corner, the offset and the box's corner are one number, so
    // they can be asserted against each other directly.
    let Some(mut session) = session(block("figure", 1.0, 2.0, 4.0, 3.0)) else { return };
    assert_eq!(said_and_drawn(&session), ((1.0, 2.0), (1.0, 2.0)));

    session.act(&Action::Grab(at(3.0, 3.5)));
    for step in 1..=17 {
        let along = f64::from(step) / 17.0;
        session.act(&Action::DragTo(at(3.0 + 3.4 * along, 3.5 + 1.6 * along)));
        let (said, drawn) = said_and_drawn(&session);
        assert_eq!(said, drawn, "part way, the box is where the number says");
    }
    session.act(&Action::Drop);

    assert_eq!(said_and_drawn(&session), ((4.4, 3.6), (4.4, 3.6)));
}

#[test]
fn nudges_move_the_object_as_far_as_they_say() {
    // Eight presses of a twentieth of an inch. The number went to 1.40 and the
    // box went to 1.05, because each press drew it one press from the last.
    let Some(mut session) = session(block("figure", 1.0, 2.0, 4.0, 3.0)) else { return };
    session.act(&Action::Pointer(at(3.0, 3.5)));
    for _ in 0..8 {
        session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    }
    assert_eq!(said_and_drawn(&session), ((1.4, 2.0), (1.4, 2.0)));
}

#[test]
fn an_object_dragged_away_and_back_is_drawn_where_it_started() {
    // The number came back to what the deck said and the box did not: the
    // second drag was drawn as its own distance from where layout put it.
    let Some(mut session) = session(block("figure", 2.0, 2.0, 3.0, 2.0)) else { return };

    session.act(&Action::Grab(at(3.5, 3.0)));
    session.act(&Action::DragTo(at(6.5, 3.0)));
    session.act(&Action::Drop);
    assert_eq!(said_and_drawn(&session), ((5.0, 2.0), (5.0, 2.0)));

    session.act(&Action::Grab(at(6.5, 3.0)));
    session.act(&Action::DragTo(at(3.5, 3.0)));
    session.act(&Action::Drop);
    assert_eq!(said_and_drawn(&session), ((2.0, 2.0), (2.0, 2.0)));

    // And shift-`u` still puts back what has been moved in several goes.
    session.act(&Action::Grab(at(3.5, 3.0)));
    session.act(&Action::DragTo(at(4.5, 4.0)));
    session.act(&Action::DragTo(at(7.5, 5.0)));
    session.act(&Action::Drop);
    session.act(&Action::Release);
    assert_eq!(said_and_drawn(&session), ((2.0, 2.0), (2.0, 2.0)));
}
