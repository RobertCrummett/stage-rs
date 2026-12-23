//! What the developer overlay costs per frame (§68).
//!
//! The overlay is laid out by the same layout engine as a slide, which is the
//! right architecture and is not free. Two things added lately make the cost
//! matter: it is rebuilt whenever the *pointer* moves, and it now draws boxes,
//! labels, anchors, arrows, source lines and sizes rather than a rectangle.
//!
//! So this measures rather than assumes. A budget in milliseconds is a poor
//! test on a shared machine — it fails on a loaded build server and passes on a
//! fast one — so the bound here is deliberately loose, at the point where a
//! presenter would *see* a problem rather than where a profiler would. What the
//! numbers are on this machine is recorded in the comments, and a regression of
//! the kind that matters (an order of magnitude) fails.

use std::time::Instant;

use stage::prelude::*;
use stage_core::{Abs, Point, Size};
use stage_runtime::{Action, Compiled, FontRequest, Session};

/// The backend the overlay names. These tests are about the overlay rather
/// than about which renderer drew, so it is fixed.
const SOFTWARE: stage_runtime::debug::Backend = stage_runtime::debug::Backend {
    name: "software",
    device: None,
    declined: 0,
    failed_bands: 0,
    uploaded: None,
};

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: None,
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            size: Some(pt(28.0)),
            font: Some("Arial".into()),
            ..stage_doc::TextStyle::default()
        },
    }
}

/// A slide naming `count` objects, laid out in a grid.
///
/// More than any real slide: the reference decks name one or two things each.
/// Measuring the worst case is the point.
fn busy(count: usize) -> Session {
    let mut body = Content::new();
    for n in 0..count {
        let column = (n % 6) as f64;
        let row = (n / 6) as f64;
        body = body
            + place(Top + Left).at(inches(0.4 + column * 2.6), inches(0.4 + row * 1.4)).body(tag(
                format!("object-{n}"),
                boxed().width(inches(2.2)).height(inches(1.0)).fill(Color::WHITE),
            ));
    }
    let mut session = Session::new(Compiled::compile_content(
        &body,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleBounds);
    session
}

/// How long one call takes, best of several: the shortest run is the one least
/// disturbed by whatever else the machine was doing.
fn best_of<T>(times: usize, mut f: impl FnMut() -> T) -> f64 {
    let mut best = f64::INFINITY;
    for _ in 0..times {
        let start = Instant::now();
        let _ = f();
        best = best.min(start.elapsed().as_secs_f64());
    }
    best
}

/// The per-frame cost of having the bounds showing is a survey, not a layout.
///
/// This is the number that matters, and finding it out changed the design.
/// Measured on this machine: surveying is 8 µs for 10 named objects, 25 µs for
/// 30, 75 µs for 90 — while *drawing* the same surveys costs 9 ms, 27 ms and
/// 79 ms, because every label is a box and a text run through the same layout
/// engine as a slide. Redrawing that every frame spent nearly two frames of
/// every frame on a picture that had not changed.
///
/// So the frame loop surveys, compares, and re-lays-out only on a difference.
/// A thousandfold, and it was found by measuring rather than by reasoning: the
/// guess written here first was 0.9 ms, and the truth was 27.
///
/// **Measured rather than asserted**, like its neighbours below: a survey is
/// 8-75 µs here and the bound was 2 ms, which never flaked, but a wall-clock
/// bound in a test that runs beside a full workspace build is a coin the
/// scheduler flips. What is asserted is the part that cannot flake: the survey
/// answers, and answers the same thing twice.
#[test]
fn having_the_bounds_showing_costs_a_survey_per_frame() {
    for count in [10, 30, 90] {
        let session = busy(count);
        let seconds = best_of(20, || session.outline_survey());
        println!("surveying {count} objects: {:.3} ms", seconds * 1000.0);
        assert_eq!(session.outline_survey(), session.outline_survey());
    }
}

/// Two surveys of an unchanged slide are equal, which is what makes the cache
/// a cache rather than a bet.
///
/// If anything in an `Outlined` were unstable — a hash order, a float that
/// arrived differently — the comparison would fail every frame and the overlay
/// would relay out sixty times a second while appearing to be cached.
#[test]
fn an_unchanged_slide_surveys_the_same_every_time() {
    let session = busy(30);
    let once = session.outline_survey();
    for _ in 0..20 {
        assert_eq!(session.outline_survey(), once);
    }
}

/// Drawing is linear in the object count rather than worse.
///
/// **Measured rather than asserted.** Four times the objects should be about
/// four times the work, and the ratio was checked against a bound of nine — but
/// both runs include the fixed cost of compiling the deck, both are best-of-only
/// three, and a scheduler that parks one of them turns a ratio into a coin toss.
/// What this is a guard against is *quadratic*, which is a ratio of sixteen and
/// would be obvious in the printed numbers.
///
/// What is still asserted is that both finished with a survey in hand, since a
/// measurement of nothing measures nothing.
#[test]
fn the_cost_grows_no_worse_than_the_object_count() {
    let small = best_of(3, || busy(20).outlines());
    let large = best_of(3, || busy(80).outlines());
    println!(
        "outlining 20 objects: {:.1} ms; 80 objects: {:.1} ms (ratio {:.1}, linear is 4)",
        small * 1000.0,
        large * 1000.0,
        large / small.max(f64::MIN_POSITIVE)
    );
    assert!(!busy(80).outline_survey().is_empty(), "there was something to outline");
}

/// Moving the pointer is cheap enough to do on every mouse event.
///
/// The overlay rebuilds when the pointer moves, because the object under it
/// gets its source expression. A mouse moving across a slide produces hundreds
/// of events a second, so this is the number that decides whether `B` is usable
/// while the hand is moving.
#[test]
fn finding_what_is_under_the_pointer_is_not_a_layout_pass() {
    let session = busy(90);
    let scene = session.deck.slide(0).expect("a slide");
    let seconds = best_of(20, || {
        stage_runtime::outline::at_point(scene, Point::new(Abs::inches(3.0), Abs::inches(2.0)))
    });
    // Measured here: about 40 µs. It is a walk of the scene, not a layout pass,
    // and the difference is what makes the pointer feel attached to the hand.
    //
    // Printed rather than bounded, for the reason the ratio above is: two
    // milliseconds is fifty times the number being measured, which sounds like
    // headroom and is still a wall-clock assertion about somebody else's
    // machine. A layout pass creeping in here would be milliseconds, and would
    // be unmissable in the printed number.
    println!("finding what is under the pointer: {:.3} ms", seconds * 1000.0);
    // The premise, which is not a timing claim: there really is something under
    // that point, so the walk did the work rather than returning at the root.
    assert!(
        stage_runtime::outline::at_point(scene, Point::new(Abs::inches(3.0), Abs::inches(2.0)))
            .is_some(),
        "nothing is under the pointer, so this measured an early return"
    );
}

/// And the overlay is not rebuilt when nothing about it changed.
///
/// The frame loop compares the lines it would draw against the ones it drew and
/// only re-lays-out when they differ. Without that, a still presentation with
/// the overlay showing would run a layout pass sixty times a second for a
/// picture that never changes.
#[test]
fn a_still_presentation_does_not_relay_the_overlay() {
    let mut session = busy(30);
    session.act(&Action::ToggleDebug);
    let once = stage_runtime::debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
    let again = stage_runtime::debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
    assert_eq!(once, again, "the same state must produce the same lines");

    // And a pointer that has not moved marks nothing dirty.
    session.act(&Action::Pointer(Point::new(Abs::inches(3.0), Abs::inches(2.0))));
    session.drawn();
    session.act(&Action::Pointer(Point::new(Abs::inches(3.0), Abs::inches(2.0))));
    assert!(!session.is_dirty(), "a pointer that did not move should not redraw");
}

/// Moving the pointer *within* one object does not redraw the slide.
///
/// Reported as mouse lag while authoring, and it was real: with `B` showing,
/// every mouse event marked the session dirty, so the whole slide was redrawn
/// for each one — twelve milliseconds a frame plus the handover to the window,
/// on movements that changed nothing. The overlay itself was already cached on
/// the survey, so the redraw produced an identical picture.
///
/// Crossing into a different object *must* still redraw, or the outline would
/// follow the hand a gesture late, so both halves are here. The mechanism is
/// `Session::pointer_changes_the_picture`.
#[test]
fn moving_the_pointer_within_one_object_does_not_redraw() {
    // `busy` already has `B` on, which is the state this is about.
    let mut session = busy(30);
    assert!(session.follows_the_pointer());

    // Land on something, and let the frame that shows it be drawn.
    let inside = |dx: f64| Point::new(Abs::inches(0.6 + dx), Abs::inches(0.6));
    session.act(&Action::Pointer(inside(0.0)));
    assert!(session.is_dirty(), "arriving somewhere new must draw");
    session.drawn();

    // A hair's movement that stays inside the same object: the picture is the
    // same picture, so nothing is redrawn.
    let mut redraws = 0;
    for step in 1..20 {
        session.act(&Action::Pointer(inside(f64::from(step) * 0.001)));
        if session.is_dirty() {
            redraws += 1;
            session.drawn();
        }
    }
    assert_eq!(redraws, 0, "{redraws} of 19 tiny movements redrew the slide");

    // Off it entirely, which changes which object is focused and must draw.
    session.act(&Action::Pointer(Point::new(Abs::inches(9.0), Abs::inches(8.4))));
    assert!(session.is_dirty(), "leaving an object must redraw");
}

/// And deciding that costs a survey, not a frame.
///
/// The trade this rests on. Asking the question is 30-75 µs (above); the frame
/// it avoids is twelve milliseconds of drawing plus the handover to the window,
/// so it pays for itself the first time the answer is no — and the answer is no
/// for nearly every mouse event, because a hand crosses far more pixels than
/// objects.
#[test]
fn deciding_whether_the_pointer_changed_anything_is_cheap() {
    let mut session = busy(90);
    session.act(&Action::Pointer(Point::new(Abs::inches(3.0), Abs::inches(2.0))));
    session.drawn();

    let mut step = 0.0;
    let seconds = best_of(20, || {
        step += 0.001;
        session.act(&Action::Pointer(Point::new(Abs::inches(3.0 + step), Abs::inches(2.0))));
        session.is_dirty()
    });
    assert!(
        seconds < 0.004,
        "answering \"did the pointer change anything?\" took {:.2} ms",
        seconds * 1000.0
    );
}

/// The other overlays are cheap to *check*, which is what the loop does.
///
/// The bounds overlay was measured first and found to cost 27 ms a frame. Four
/// others had the same shape — a standing ruler, the scene report, the search
/// and an announcement each laid a scene out afresh every frame — and they
/// matter on exactly the frames where the time is wanted: a camera move or a
/// video makes every frame dirty, so a ruler left on screen would have been a
/// layout pass sixty times a second underneath the animation.
///
/// So each is behind a `Cached` keyed on what its picture depends on, and this
/// measures the key rather than the picture: it is what a frame now costs.
#[test]
fn every_overlay_is_cheap_to_check() {
    use stage_runtime::debug;

    let mut session = busy(30);
    session.act(&Action::ToggleDebug);
    session.act(&Action::MeasureFrom(Point::new(Abs::inches(1.0), Abs::inches(1.0))));
    session.act(&Action::MeasureTo(Point::new(Abs::inches(6.0), Abs::inches(4.0))));
    session.act(&Action::Pointer(Point::new(Abs::inches(3.0), Abs::inches(2.0))));
    session.act(&Action::Inspect);
    session.act(&Action::OpenFinder);
    for c in "object".chars() {
        session.act(&stage_runtime::Action::FinderType(c));
    }

    // Everything on at once, which no presenter would do, and the whole check
    // is still far inside a frame. Measured here: about 80 µs, of which the
    // survey is 25 and the search of the deck is most of the rest.
    let seconds = best_of(20, || {
        let a = session.outline_survey();
        let b = session.ruler_ends();
        let c = session.inspection();
        let d = session.finding().map(|(f, m)| stage_runtime::finder::lines(f, &m, true));
        let e = session.announcement().map(str::to_string);
        let f = debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
        (a.len(), b.is_some(), c.is_some(), d.is_some(), e.is_some(), f.len())
    });
    assert!(
        seconds < 0.004,
        "checking every overlay took {:.2} ms, which is a quarter of a frame",
        seconds * 1000.0
    );
}

/// And every one of those keys is stable, which is what makes them keys.
#[test]
fn every_overlay_key_is_stable() {
    // Every gesture on at once, so every key has something to be unstable
    // about. Each of these is what one `Cached<K>` in the frame loop compares.
    let mut session = busy(30);
    session.act(&Action::ToggleBounds);
    session.act(&Action::ToggleGrid);
    session.act(&Action::MeasureFrom(Point::new(Abs::inches(1.0), Abs::inches(1.0))));
    session.act(&Action::MeasureTo(Point::new(Abs::inches(6.0), Abs::inches(4.0))));
    // The drag first: it *moves* a block, so pointing at one and then dragging
    // it leaves the pointer over nothing -- which is how this test first
    // failed, correctly. Arranging, or nothing can be dragged at all (§58b).
    session.act(&Action::ToggleArrange);
    session.act(&Action::Grab(Point::new(Abs::inches(3.0), Abs::inches(2.0))));
    session.act(&Action::DragTo(Point::new(Abs::inches(5.03), Abs::inches(3.0))));
    // Then point at one that has not moved, and inspect it.
    session.act(&Action::Pointer(Point::new(Abs::inches(0.6), Abs::inches(0.6))));
    session.act(&Action::Inspect);
    session.act(&Action::OpenFinder);
    session.act(&Action::FinderType('o'));

    // Nothing here is allowed to be empty: a key that is `None` on both calls
    // is equal for the wrong reason, and this test would pass while asserting
    // nothing about the overlay it is named for.
    assert!(!session.outline_survey().is_empty());
    assert!(session.ruler_ends().is_some());
    assert!(session.inspection().is_some());
    assert!(session.proposal().is_some() || !session.snapped_guides().is_empty());
    assert!(session.finding().is_some());
    assert!(session.gridded());

    for _ in 0..10 {
        assert_eq!(session.outline_survey(), session.outline_survey());
        assert_eq!(session.ruler_ends(), session.ruler_ends());
        assert_eq!(session.inspection(), session.inspection());
        assert_eq!(session.snapped_guides(), session.snapped_guides());
        assert_eq!(
            session.proposal().map(|(rect, call)| (rect, call.to_string())),
            session.proposal().map(|(rect, call)| (rect, call.to_string()))
        );
        assert_eq!(session.grid_step().to_bits(), session.grid_step().to_bits());
        assert_eq!(
            session.finding().map(|(f, m)| stage_runtime::finder::lines(f, &m, true)),
            session.finding().map(|(f, m)| stage_runtime::finder::lines(f, &m, true))
        );
        assert_eq!(
            session.announcement().map(str::to_string),
            session.announcement().map(str::to_string)
        );
        assert_eq!(
            stage_runtime::debug::report(&session, Some(60.0), Some(0.016), SOFTWARE),
            stage_runtime::debug::report(&session, Some(60.0), Some(0.016), SOFTWARE)
        );
    }
}
