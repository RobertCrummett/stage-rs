//! How a wheel notch reaches the camera.
//!
//! The rule that shapes this: a **drag** tracks the hand, so it must be
//! instant — easing it slides the content out from under the pointer, which
//! reads as lag. A **wheel notch** has no hand position to follow, so easing it
//! is what turns a run of notches into one continuous movement instead of a
//! staircase.
//!
//! The property that matters most is not smoothness but *arrival*: however fast
//! the notches come, the same number of them must land in the same place.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Size};
use stage_doc::{Content, Page, TextStyle};
use stage_runtime::{Action, Compiled, FontRequest, Session};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

fn session() -> Session {
    let body = Content::from("A slide".to_string());
    Session::new(Compiled::compile_content(
        &body,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ))
}

/// The middle of the page, which is where a presenter's pointer usually is.
fn middle() -> Point {
    Point::new(Abs::inches(8.0), Abs::inches(4.5))
}

/// Runs the clock until nothing is moving.
fn settle(session: &mut Session) {
    for _ in 0..600 {
        if !session.tick(Duration::from_millis(8)) {
            return;
        }
    }
}

#[test]
fn a_wheel_notch_eases_rather_than_jumping() {
    let mut session = session();
    let before = session.camera().zoom;
    session.act(&Action::ZoomBy { factor: 2.0, at: middle() });

    // Immediately after the notch the camera has barely moved: it is on its
    // way, not there.
    let straight_away = session.camera().zoom;
    assert!(
        straight_away < before * 1.5,
        "a notch should start a movement, not complete one: {before} then {straight_away}"
    );

    settle(&mut session);
    let arrived = session.camera().zoom;
    assert!(
        (arrived - before * 2.0).abs() < 1e-6,
        "and it must arrive exactly where it was sent: wanted {}, got {arrived}",
        before * 2.0
    );
}

#[test]
fn notches_arriving_quickly_land_where_notches_arriving_slowly_would() {
    // The property that makes an eased wheel usable. Compounding from where the
    // easing has *reached* would make a fast spin fall short of a slow one, and
    // the presenter would have to keep spinning to get anywhere.
    let mut fast = session();
    for _ in 0..8 {
        fast.act(&Action::ZoomBy { factor: 1.2, at: middle() });
    }
    settle(&mut fast);

    let mut slow = session();
    for _ in 0..8 {
        slow.act(&Action::ZoomBy { factor: 1.2, at: middle() });
        settle(&mut slow);
    }

    let (a, b) = (fast.camera().zoom, slow.camera().zoom);
    assert!(
        (a - b).abs() < 1e-6,
        "eight notches must land in one place however fast they came: {a} against {b}"
    );
}

#[test]
fn a_drag_still_tracks_the_hand_exactly() {
    let mut session = session();
    let before = session.camera().centre;
    session.act(&Action::PanBy { dx: Abs::inches(1.0), dy: Abs::ZERO, at: None });
    let after = session.camera().centre;
    assert!(
        (after.x - before.x - Abs::inches(1.0)).to_pt().abs() < 1e-9,
        "a drag must move the camera the whole way this frame, not ease into it"
    );
}

#[test]
fn a_drag_after_a_notch_takes_the_camera_from_where_it_is() {
    // The wheel's target is abandoned rather than blended into: a presenter who
    // starts dragging mid-zoom is telling the camera to stop where it is.
    let mut session = session();
    session.act(&Action::ZoomBy { factor: 4.0, at: middle() });
    session.tick(Duration::from_millis(20));
    let midway = session.camera();
    session.act(&Action::PanBy { dx: Abs::inches(1.0), dy: Abs::ZERO, at: None });
    settle(&mut session);
    let after = session.camera();
    assert!(
        (after.zoom - midway.zoom).abs() < 1e-6,
        "the abandoned zoom must not carry on: {} then {}",
        midway.zoom,
        after.zoom
    );
}

#[test]
fn zooming_holds_the_point_under_the_pointer_once_it_arrives() {
    let mut session = session();
    let viewport = Size::new(Abs::inches(16.0), Abs::inches(9.0));
    // A point well away from the centre, so holding it fixed is a real claim.
    let at = Point::new(Abs::inches(3.0), Abs::inches(2.0));
    let world_before = session.camera().world_at(at, viewport);

    for _ in 0..6 {
        session.act(&Action::ZoomBy { factor: 1.3, at });
    }
    settle(&mut session);

    let world_after = session.camera().world_at(at, viewport);
    assert!(
        (world_after.x - world_before.x).to_pt().abs() < 0.01
            && (world_after.y - world_before.y).to_pt().abs() < 0.01,
        "the world point under the pointer must not drift: {world_before:?} then {world_after:?}"
    );
}

#[test]
fn easing_can_be_turned_off() {
    let mut session = session();
    session.zoom_duration = Duration::ZERO;
    let before = session.camera().zoom;
    session.act(&Action::ZoomBy { factor: 2.0, at: middle() });
    assert!(
        (session.camera().zoom - before * 2.0).abs() < 1e-6,
        "with no duration a notch arrives at once"
    );
}

#[test]
fn a_notch_in_and_a_notch_out_in_one_batch_net_to_nothing() {
    // Two notches that cancel arrive in one batch of events, which is what a
    // free-spinning wheel produces. The second must be compared against where
    // the camera is *heading* — comparing it against where the camera has
    // reached, a fraction of a frame into the first notch's ease, read it as a
    // no-op and left the first one gliding in.
    let mut session = session();
    let before = session.camera();
    session.act(&Action::ZoomBy { factor: 1.1, at: middle() });
    session.act(&Action::ZoomBy { factor: 1.0 / 1.1, at: middle() });
    settle(&mut session);
    let after = session.camera();
    assert!(
        (after.zoom - before.zoom).abs() < 1e-9,
        "the gesture was worth nothing: {} then {}",
        before.zoom,
        after.zoom,
    );
}

/// A slide whose one step frames a label away in the corner.
fn framed() -> Session {
    use stage_deck::prelude::*;
    let body = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("here", text("Here"))),
        place(Bottom + Right).at(inches(-1.0), inches(-1.0)).body(tag("there", text("There"))),
    ];
    let mut session = Session::new(Compiled::compile_slides(
        &[slide(body).step(look_at("there"))],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

#[test]
fn a_notch_after_a_step_compounds_from_where_the_step_is_taking_the_camera() {
    // A state's framing is a camera move like any other, and it replaces
    // whatever the wheel was heading towards. Keeping the wheel's goal across it
    // meant the next notch was computed from a view the presenter had already
    // stepped away from -- so one notch after advancing threw the camera back to
    // roughly where it had been before the step, and the figure the step framed
    // went off screen.
    let mut session = framed();
    if session.deck.is_empty() || session.states() < 2 {
        stage_testkit::skip("the framed deck did not compile here");
        return;
    }
    // Out rather than in, so that the stale goal and the live camera are far
    // apart and the two answers cannot be confused. Not settled: a notch that
    // *arrives* clears its own goal on the tick it lands, so the case worth
    // testing is the one where the step interrupts it -- which is also the one a
    // presenter produces, by spinning the wheel and then pressing forward.
    session.act(&Action::ZoomBy { factor: 0.25, at: middle() });
    session.tick(Duration::from_millis(8));

    session.act(&Action::Advance);
    // Well into the glide, and deliberately not at the end of it: the stale goal
    // is only distinguishable from the live camera while the state's move is
    // still running.
    for _ in 0..25 {
        session.tick(Duration::from_millis(8));
    }
    assert!(session.is_camera_moving(), "the state's move should still be running");
    let midway = session.camera();
    assert!(midway.zoom > 0.5, "the step should be taking the camera in: {}", midway.zoom);

    session.act(&Action::ZoomBy { factor: 2.0, at: middle() });
    settle(&mut session);
    let after = session.camera().zoom;
    assert!(
        (after - midway.zoom * 2.0).abs() < 1e-6,
        "a notch must compound from the state's framing, not from the abandoned goal: \
         wanted {}, got {after}",
        midway.zoom * 2.0,
    );
}

#[test]
fn a_control_notch_eases_like_a_bare_one() {
    // Control-wheel is the same gesture aimed at the slide (§19b), so it
    // arrives the same way. It used to land at once, which on a deck of panes
    // is a jump every time a presenter pulls back to the whole slide.
    let mut session = session();
    let before = session.camera().zoom;
    session.act(&Action::ZoomSlideBy { factor: 2.0, at: middle() });

    let straight_away = session.camera().zoom;
    assert!(
        straight_away < before * 1.5,
        "a notch should start a movement, not complete one: {before} then {straight_away}",
    );
    settle(&mut session);
    assert!((session.camera().zoom - before * 2.0).abs() < 1e-6, "and it arrives");
}
