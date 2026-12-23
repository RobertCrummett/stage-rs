//! Two windows on the same ground, moving together (§19b).
//!
//! Stages two and three: a pane is a window with a view of its own, and two
//! panes whose figures declare the same coordinate plane track each other.
//!
//! What these assert is deliberately about *the plane* rather than about
//! pixels. A test that checked "both views have the same zoom" would pass for
//! two figures printed at different sizes while the pictures showed different
//! ground, which is the exact failure the feature exists to prevent. So every
//! assertion below reads a place back out through each pane's own map and
//! compares eastings and northings.

use std::time::Duration;

use stage_core::{Abs, Color, PlanePoint, Point, Size, extent};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::panes::{self, Move, Views};
use stage_runtime::{Action, Compiled, FontRequest, Session};
use stage_scene::Scene;

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

fn compile(body: Content) -> Compiled {
    let mut compiled = Compiled::compile_content(&body, page(), &root(), &FontRequest::default());
    compiled.finish_loading();
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
    compiled
}

/// The survey: six kilometres east by three north.
fn survey() -> stage_core::Extent {
    extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0)
}

/// Two windows side by side, each holding a figure over the same ground.
///
/// `magnetics.png` and `gravity.png` are two responses of one set of buried
/// bodies, written by `examples/assets/generate.py` over exactly the extent
/// below — so "the same place in both" is a claim a person can check by
/// looking, not only an arithmetic identity.
///
/// The figures are **different sizes on the page** — seven inches and five —
/// so nothing below can pass by the two views happening to be identical.
fn side_by_side() -> Compiled {
    compile(content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("west")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey()),),
        ),
        place(Top + Left).at(inches(8.5), inches(1.5)).body(
            pane("east")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("gravity.png").width(inches(5.0)).plane("survey", survey()),),
        ),
        // A second slide, so that leaving the first is a slide change: `go_to`
        // returns early when the index it is given is the one already showing,
        // and a one-slide deck would make that test assert nothing.
        stage_doc::Item::Pagebreak,
        place(Horizon + Center).body(text("elsewhere")),
    ])
}

fn pane_named(scene: &Scene, name: &str) -> panes::Window {
    panes::windows(scene)
        .into_iter()
        .find(|pane| pane.name.as_str() == name)
        .unwrap_or_else(|| panic!("a pane called {name}"))
}

/// What is in the middle of a pane, on the plane.
fn middle_of(scene: &Scene, views: &Views, name: &str) -> PlanePoint {
    let pane = pane_named(scene, name);
    let linked = panes::linked(scene, &pane).expect("the pane is on a plane");
    linked.to_plane(views.get(&pane).centre).expect("a place")
}

/// How many plane units one inch of the window covers.
fn plane_units_per_inch(scene: &Scene, views: &Views, name: &str) -> f64 {
    let pane = pane_named(scene, name);
    let linked = panes::linked(scene, &pane).expect("the pane is on a plane");
    // Content units per plane unit, then pane units per content unit.
    let per_pane_unit = 1.0 / (linked.content_per_plane() * views.get(&pane).zoom);
    per_pane_unit * Abs::inches(1.0).to_pt()
}

#[test]
fn a_pane_lowers_to_a_window_with_a_view_under_it() {
    let compiled = side_by_side();
    let scene = compiled.slide(0).expect("a slide");
    let found = panes::windows(scene);
    assert_eq!(found.len(), 2);

    for pane in &found {
        // The window is clipped and the view is not: the clip must stay put
        // while what is under it moves.
        let window = scene.get(pane.window).expect("a node");
        assert!(window.clip.is_some(), "the window clips");
        assert!(window.name.is_some(), "the window is the named thing");
        assert_eq!(
            scene.get(pane.view).expect("a node").clip,
            None,
            "the view must not carry the clip, or it would move with the content",
        );
        assert_eq!(pane.size, Size::new(Abs::inches(7.0), Abs::inches(3.6)));
    }
}

#[test]
fn a_pane_starts_showing_all_of_itself() {
    let compiled = side_by_side();
    let scene = compiled.slide(0).expect("a slide");
    let views = Views::new();
    for name in ["west", "east"] {
        assert!(!views.moved(&pane_named(scene, name)), "{name} has not been moved");
    }
}

#[test]
fn zooming_one_pane_moves_the_other_to_the_same_ground() {
    // The feature, stated as directly as it can be.
    let mut compiled = side_by_side();
    let scene = compiled.slide_mut(0).expect("a slide");
    let mut views = Views::new();
    let west = pane_named(scene, "west");

    // Look at a spot in the north-east of the survey, magnified six times.
    let target = PlanePoint::new(517_000.0, 4_312_500.0);
    let linked = panes::linked(scene, &west).expect("on a plane");
    let want = stage_runtime::camera::Camera::new(linked.to_content(target), 6.0);
    views.set(scene, &west, want);
    assert_eq!(panes::match_others(scene, &mut views, &west, Move::Now), 1);

    // Both windows are now looking at the same easting and northing...
    for name in ["west", "east"] {
        let at = middle_of(scene, &views, name);
        assert!((at.x - target.x).abs() < 1e-3, "{name} is at {at:?}");
        assert!((at.y - target.y).abs() < 1e-3, "{name} is at {at:?}");
    }
    // ...at the same scale, which is the half that a matching centre alone
    // would not give. Note the two figures are drawn at different sizes, so
    // the two *zooms* differ; it is the ground per inch that agrees.
    let west_scale = plane_units_per_inch(scene, &views, "west");
    let east_scale = plane_units_per_inch(scene, &views, "east");
    assert!(
        (west_scale - east_scale).abs() / west_scale < 1e-9,
        "{west_scale} against {east_scale} metres per inch",
    );
    // And they really are different zooms, or this test would prove nothing.
    let zooms: Vec<f64> =
        ["west", "east"].map(|n| views.get(&pane_named(scene, n)).zoom).into_iter().collect();
    assert!((zooms[0] - zooms[1]).abs() > 0.1, "{zooms:?} should differ: the figures do");
}

#[test]
fn the_match_holds_outside_the_extent() {
    // What the user asked for by name: zooming at the edge must not break.
    // An extent calibrates and does not bound, so a view centred well outside
    // the surveyed ground is an ordinary view and its partner follows it there.
    let mut compiled = side_by_side();
    let scene = compiled.slide_mut(0).expect("a slide");
    let mut views = Views::new();
    let west = pane_named(scene, "west");

    let beyond = PlanePoint::new(505_000.0, 4_320_000.0);
    let linked = panes::linked(scene, &west).expect("on a plane");
    views.set(scene, &west, stage_runtime::camera::Camera::new(linked.to_content(beyond), 12.0));
    assert_eq!(panes::match_others(scene, &mut views, &west, Move::Now), 1);

    for name in ["west", "east"] {
        let at = middle_of(scene, &views, name);
        assert!(at.x.is_finite() && at.y.is_finite(), "{name} is at {at:?}");
        assert!((at.x - beyond.x).abs() < 1e-3, "{name} is at {at:?}");
        assert!((at.y - beyond.y).abs() < 1e-3, "{name} is at {at:?}");
    }
}

#[test]
fn panes_on_different_planes_do_not_follow_each_other() {
    let mut compiled = compile(content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("west")
                .width(inches(7.0))
                .height(inches(6.0))
                .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey()),),
        ),
        place(Top + Left).at(inches(8.5), inches(1.5)).body(
            pane("east")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("gravity.png").width(inches(5.0)).plane("elsewhere", survey()),),
        ),
    ]);
    let scene = compiled.slide_mut(0).expect("a slide");
    let mut views = Views::new();
    let west = pane_named(scene, "west");
    views.set(scene, &west, stage_runtime::camera::Camera::new(Point::ZERO, 6.0));
    assert_eq!(panes::match_others(scene, &mut views, &west, Move::Now), 0);
    assert!(!views.moved(&pane_named(scene, "east")));
}

#[test]
fn a_pane_with_no_plane_is_still_a_pane() {
    // Panes are useful on their own: a window onto a large figure that a
    // presenter can explore. Nothing about declaring a plane may be required
    // for that to work.
    let mut compiled = compile(content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("window")
                .width(inches(7.0))
                .height(inches(6.0))
                .body(image("spiral.png").width(inches(20.0))),
        ),
    ]);
    let scene = compiled.slide_mut(0).expect("a slide");
    let mut views = Views::new();
    let pane = pane_named(scene, "window");
    assert!(panes::linked(scene, &pane).is_none());

    views.set(scene, &pane, stage_runtime::camera::Camera::new(Point::ZERO, 4.0));
    assert!(views.moved(&pane));
    assert_eq!(panes::match_others(scene, &mut views, &pane, Move::Now), 0, "nothing to match");
}

// --- through the session, which is how a presenter reaches any of it ---------

/// The viewport these tests present into: the whole page, unmagnified.
fn viewport() -> Size {
    Size::new(Abs::inches(16.0), Abs::inches(9.0))
}

/// A session showing the two windows.
fn session() -> Session {
    let mut session = Session::new(side_by_side());
    session.set_viewport(viewport());
    session
}

/// The screen point over the middle of a named pane.
fn over(session: &Session, name: &str) -> Point {
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let pane = pane_named(scene, name);
    let middle = Point::new(pane.size.width / 2.0, pane.size.height / 2.0);
    let world = scene.world_transform(pane.window).apply(middle);
    session.camera().view(viewport()).apply(world)
}

#[test]
fn the_wheel_over_a_pane_zooms_that_pane_and_not_the_slide() {
    let mut session = session();
    let before = session.camera();
    let at = over(&session, "west");

    session.act(&Action::ZoomBy { factor: 2.0, at });
    // A pane's wheel zoom eases, like the session camera's, so it is part way
    // there on the frame after the notch rather than at the notch itself.
    session.tick(Duration::from_millis(400));

    assert!(
        session.camera().close_to(&before, 1e-9),
        "the slide's own camera must not move: {:?}",
        session.camera(),
    );
    let scene = session.deck.slide(0).expect("a slide");
    let view = scene.get(pane_named(scene, "west").view).expect("a node").transform;
    assert_ne!(view, stage_core::Transform::IDENTITY, "the pane's view moved");
}

#[test]
fn the_wheel_away_from_every_pane_zooms_the_slide() {
    let mut session = session();
    let before = session.camera();
    // The top-left corner of the page, which is above both windows.
    session.act(&Action::ZoomBy { factor: 2.0, at: Point::new(Abs::pt(4.0), Abs::pt(4.0)) });
    // A wheel notch on the session camera is *eased*, so the camera reaches its
    // new pose over the next tenth of a second rather than at the keystroke.
    // (A pane's view is not eased: it is written straight in, which is why the
    // test above needs no tick.)
    session.tick(std::time::Duration::from_millis(400));
    assert!(!session.camera().close_to(&before, 1e-9), "the slide's camera should have moved");

    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert_eq!(
            scene.get(pane_named(scene, name).view).expect("a node").transform,
            stage_core::Transform::IDENTITY,
            "{name} should not have moved",
        );
    }
}

#[test]
fn zooming_one_window_moves_the_other_through_the_session_too() {
    let mut session = session();
    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "west") });
    session.tick(Duration::from_millis(400));

    let scene = session.deck.slide(0).expect("a slide");
    let east = scene.get(pane_named(scene, "east").view).expect("a node").transform;
    assert_ne!(east, stage_core::Transform::IDENTITY, "the other window followed");
}

#[test]
fn leaving_a_slide_puts_its_windows_back() {
    let mut session = session();
    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "west") });
    session.act(&Action::NextSlide);
    session.act(&Action::PreviousSlide);

    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert_eq!(
            scene.get(pane_named(scene, name).view).expect("a node").transform,
            stage_core::Transform::IDENTITY,
            "{name} should be back where the deck put it",
        );
    }
}

// --- easing ------------------------------------------------------------------

#[test]
fn a_wheel_notch_eases_a_pane_rather_than_jumping_it() {
    // A notch is a discrete event with no hand position to follow, so it eases
    // — the same reasoning the session camera has used since the wheel was
    // wired up, and the difference between a zoom and a staircase.
    let mut session = session();
    let at = over(&session, "west");
    session.act(&Action::ZoomBy { factor: 4.0, at });

    let part_way = zoom_of(&session, "west");
    assert!(part_way < 3.9, "the pane should not have arrived yet: {part_way}");

    // And it arrives.
    assert!(session.tick(Duration::from_millis(500)));
    let arrived = zoom_of(&session, "west");
    assert!((arrived - 4.0).abs() < 1e-6, "{arrived}");
}

#[test]
fn a_drag_lands_at_once_because_it_tracks_the_hand() {
    // Easing a drag would slide the content out from under the pointer, which
    // reads as lag rather than as smoothing.
    //
    // A drag is a delta, so the pane it moves is chosen by the position it
    // carries — where the hand was when it moved. Without one it falls through
    // to the session camera, which is correct for the keyboard and is not what
    // this is about.
    let mut session = session();
    let at = over(&session, "west");
    session.act(&Action::Pointer(at));
    session.act(&Action::PanBy { dx: Abs::pt(20.0), dy: Abs::pt(0.0), at: Some(at) });

    let scene = session.deck.slide(0).expect("a slide");
    let west = pane_named(scene, "west");
    let moved = scene.get(west.view).expect("a node").transform;
    assert_ne!(moved, stage_core::Transform::IDENTITY, "the pane moved on the first frame");
}

#[test]
fn a_drag_keeps_the_ground_under_the_hand_at_any_zoom() {
    // A view's centre is in its content's units and a drag arrives in the
    // window's, so a window zoomed five times moved its content five times as
    // far as the hand had gone -- and a hundred times, a hundred: deep in a
    // zoom the map ran away from the pointer. What is under the hand when it
    // takes hold is under it wherever it goes, at any zoom.
    let mut session = session();
    let start = over(&session, "west");
    session.act(&Action::ZoomBy { factor: 5.0, at: start });
    session.tick(Duration::from_secs(2));
    assert!(
        (zoom_of(&session, "west") - 5.0).abs() < 1e-6,
        "the fixture is a window zoomed five times"
    );

    let under = |session: &Session, at: Point| {
        let scene = session.deck.slide(0).expect("a slide");
        let view = pane_named(scene, "west").view;
        let world = session.camera().world_at(at, viewport());
        scene.world_transform(view).invert().expect("a view that can be undone").apply(world)
    };
    let held = under(&session, start);
    let mut hand = start;
    for (dx, dy) in [(30.0, -12.0), (-7.0, 21.0), (16.0, 4.0)] {
        let to = Point::new(hand.x + Abs::pt(dx), hand.y + Abs::pt(dy));
        session.act(&Action::PanBy { dx: hand.x - to.x, dy: hand.y - to.y, at: Some(to) });
        hand = to;
        let now = under(&session, hand);
        assert!(
            (now.x - held.x).to_pt().abs() < 1e-6 && (now.y - held.y).to_pt().abs() < 1e-6,
            "the ground under the hand moved: {held:?} became {now:?}",
        );
    }
}

#[test]
fn a_partner_aims_at_where_the_source_is_going_not_where_it_has_reached() {
    // Matching the source's *current* value would set the partner chasing a
    // moving target, and it would land short by however far the source
    // travelled after being read. Both must be heading for the same ground.
    let mut session = session();
    session.act(&Action::ZoomBy { factor: 6.0, at: over(&session, "west") });
    // Part way through the ease, and then all the way.
    session.tick(Duration::from_millis(30));
    session.tick(Duration::from_secs(2));

    let scene = session.deck.slide(0).expect("a slide");
    let views = session.pane_views();
    let west = middle_of(scene, views, "west");
    let east = middle_of(scene, views, "east");
    assert!((west.x - east.x).abs() < 1e-3, "{west:?} against {east:?}");
    assert!((west.y - east.y).abs() < 1e-3, "{west:?} against {east:?}");
}

/// How far a named pane is magnified, right now.
fn zoom_of(session: &Session, name: &str) -> f64 {
    let scene = session.deck.slide(session.slide()).expect("a slide");
    session.pane_views().get(&pane_named(scene, name)).zoom
}

// --- control-wheel -----------------------------------------------------------

#[test]
fn control_wheel_zooms_the_slide_even_over_a_pane() {
    // The reason this exists: with panes filling the screen there is nowhere to
    // put the pointer that is not a pane, so the bare wheel could never reach
    // the slide again.
    let mut session = session();
    let before = session.camera();
    session.act(&Action::ZoomSlideBy { factor: 2.0, at: over(&session, "west") });
    session.tick(Duration::from_millis(400));

    assert!(!session.camera().close_to(&before, 1e-9), "the slide's camera moved");
    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert_eq!(
            scene.get(pane_named(scene, name).view).expect("a node").transform,
            stage_core::Transform::IDENTITY,
            "{name} should not have moved",
        );
    }
}

// --- what routes where -------------------------------------------------------

#[test]
fn escape_over_a_pane_that_is_already_home_resets_the_slide() {
    // A split view can fill the screen, so there is nowhere to put the pointer
    // that is *not* a pane. If Escape over a resting pane were swallowed, the
    // session camera would be unreachable from the keyboard after a
    // control-wheel zoom — which is the one gesture that put it there.
    let mut session = session();
    let at = over(&session, "west");
    session.act(&Action::Pointer(at));
    session.act(&Action::ZoomSlideBy { factor: 3.0, at });
    session.tick(Duration::from_secs(2));
    let zoomed = session.camera();
    assert!(!zoomed.close_to(&session.home(), 1e-9), "the slide is zoomed in to start with");

    // Every pane is where the deck put it, and the pointer is over one.
    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert!(!session.pane_views().moved(&pane_named(scene, name)), "{name} is at rest");
    }

    session.act(&Action::ResetCamera);
    session.tick(Duration::from_secs(2));
    assert!(
        session.camera().close_to(&session.home(), 1e-6),
        "Escape over a resting pane must reach the slide: {:?}",
        session.camera(),
    );
}

#[test]
fn escape_over_a_moved_pane_still_puts_that_pane_back_first() {
    // The other half of the rule, and the reason the first cannot simply be
    // "Escape always means the slide": a window zoomed in with no way out would
    // be a key that half worked.
    let mut session = session();
    let at = over(&session, "west");
    session.act(&Action::Pointer(at));
    session.act(&Action::ZoomSlideBy { factor: 3.0, at });
    session.act(&Action::ZoomBy { factor: 4.0, at });
    session.tick(Duration::from_secs(2));
    let zoomed = session.camera();

    session.act(&Action::ResetCamera);
    session.tick(Duration::from_secs(2));
    let scene = session.deck.slide(0).expect("a slide");
    assert!(
        !session.pane_views().moved(&pane_named(scene, "west")),
        "the pane under the pointer went back",
    );
    // Its partner *follows* it rather than jumping to its own identity view:
    // the two are matched, and west showing all of itself is a statement about
    // the ground, which east shows at whatever zoom that takes.
    assert!(
        session.camera().close_to(&zoomed, 1e-6),
        "the slide's camera stays where it was while a pane still had somewhere to go",
    );
}

#[test]
fn a_keyboard_pan_moves_the_slide_even_with_the_pointer_over_a_pane() {
    // A pane is chosen by where the *hand* is, and a control-arrow pan has no
    // hand. Routing it by the last known pointer handed every keyboard pan to
    // whichever window the mouse happened to be resting over.
    let mut session = session();
    let at = over(&session, "west");
    session.act(&Action::Pointer(at));
    let before = session.camera();

    session.act(&Action::PanBy { dx: Abs::inches(1.0), dy: Abs::ZERO, at: None });

    assert!(!session.camera().close_to(&before, 1e-9), "the slide's camera moved");
    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert_eq!(
            scene.get(pane_named(scene, name).view).expect("a node").transform,
            stage_core::Transform::IDENTITY,
            "{name} should not have moved",
        );
    }
}

#[test]
fn control_wheel_eases_and_compounds_rather_than_cancelling_a_move() {
    // Control-wheel is the same gesture as the bare wheel, aimed at the slide,
    // so it arrives the same way (§19b). It used to land at once and to throw
    // away whatever move was in flight, which during a glide to a figure is a
    // jump in the middle of a sentence.
    let mut session = session();
    let at = over(&session, "west");
    let start = session.camera();
    let target = stage_runtime::Camera::new(Point::new(Abs::inches(4.0), Abs::inches(3.0)), 4.0);

    // Half way through a glide to that pose, which is what framing a figure
    // starts (§19).
    session.glide_to(target);
    session.tick(session.move_duration / 2);
    let midway = session.camera();
    assert!(!midway.close_to(&start, 1e-9) && !midway.close_to(&target, 1e-9), "part way");

    session.act(&Action::ZoomSlideBy { factor: 1.1, at });
    let straight_after = session.camera();
    assert!(
        straight_after.close_to(&midway, 1e-6),
        "a notch must not jump: {midway:?} then {straight_after:?}",
    );
    assert!(session.tick(Duration::from_millis(8)), "and it is still moving");
}

#[test]
fn a_control_notch_in_and_out_in_one_batch_leaves_the_camera_alone() {
    // Two notches that cancel are two events arriving in one batch, which is
    // what a wheel with a free-spinning flywheel produces. Comparing the new
    // goal against where the camera has *reached* — barely anywhere, a
    // fraction of a frame in — read the second notch as a no-op and left the
    // first one gliding.
    let mut session = session();
    let at = over(&session, "west");
    let before = session.camera();
    session.act(&Action::ZoomSlideBy { factor: 1.1, at });
    session.act(&Action::ZoomSlideBy { factor: 1.0 / 1.1, at });
    session.tick(Duration::from_secs(2));
    let after = session.camera();
    assert!(
        after.close_to(&before, 1e-9),
        "a notch in and a notch out net to nothing: {before:?} then {after:?}",
    );
}

#[test]
fn resetting_panes_that_are_already_at_rest_starts_no_animation() {
    // A tween from rest to rest draws nothing and still keeps the frame loop
    // redrawing for its whole duration, which on a deck whose panes have not
    // been touched is what every Escape cost. Counted in frames, because that
    // is the cost.
    let mut session = session();
    session.tick(Duration::from_millis(16));

    session.act(&Action::ResetCamera);
    let mut awake = 0;
    for _ in 0..60 {
        if session.tick(Duration::from_millis(16)) {
            awake += 1;
        }
    }
    assert_eq!(awake, 0, "nothing had moved, so nothing had to move back");

    // And a pane that really has moved still eases back, or this would be a
    // test that the feature had been removed.
    let at = over(&session, "west");
    session.act(&Action::ZoomBy { factor: 4.0, at });
    session.tick(Duration::from_secs(2));
    session.act(&Action::ResetCamera);
    assert!(session.tick(Duration::from_millis(16)), "a moved pane is on its way back");
}

// --- a step drives the panes -------------------------------------------------

/// The same two windows, with steps that drive them.
fn stepped() -> Compiled {
    let body = content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("west")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey()),),
        ),
        place(Top + Left).at(inches(8.5), inches(1.5)).body(
            pane("east")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("gravity.png").width(inches(5.0)).plane("survey", survey()),),
        ),
    ];
    let slide = stage_doc::Slide::new(body)
        .step(stage_doc::Step::default().look_on("survey", ANOMALY, 1_500.0))
        .step(stage_doc::Step::default().whole_slide());
    let mut compiled = Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        &root(),
        &FontRequest::default(),
    );
    compiled.finish_loading();
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
    compiled
}

/// The dense, reversely magnetised body: a low in one map, a high in the other.
const ANOMALY: (f64, f64) = (515_100.0, 4_310_800.0);

/// One window and one step onto the anomaly, at a stated pace or none.
fn paced(taking: Option<f64>) -> Session {
    let body = content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("west")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey())),
        )
    ];
    let mut step = stage_doc::Step::default().look_on("survey", ANOMALY, 1_500.0);
    if let Some(seconds) = taking {
        step = step.taking(seconds);
    }
    let slide = stage_doc::Slide::new(body).step(step);
    let mut compiled = Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        &root(),
        &FontRequest::default(),
    );
    compiled.finish_loading();
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
    let mut session = Session::new(compiled);
    session.set_viewport(viewport());
    session
}

#[test]
fn a_step_that_says_how_long_it_takes_moves_the_windows_that_long_both_ways() {
    // Where it ends up, measured at the presentation's own pace.
    let mut quick = paced(None);
    quick.act(&Action::Advance);
    quick.tick(Duration::from_millis(600));
    let there = zoom_of(&quick, "west");
    assert!(there > 2.0, "the fixture zooms in: {there}");
    quick.tick(Duration::from_secs(2));
    assert!(
        (zoom_of(&quick, "west") - there).abs() < 1e-9,
        "at its own pace it had arrived by 0.6 s"
    );

    // Taking 1.2 s, it is on its way at 0.6 s and there by 1.3 s ...
    let mut slow = paced(Some(1.2));
    slow.act(&Action::Advance);
    slow.tick(Duration::from_millis(600));
    let part_way = zoom_of(&slow, "west");
    assert!(part_way > 1.0 + 1e-6 && part_way < there - 1e-6, "{part_way} at 0.6 s, of {there}");
    slow.tick(Duration::from_millis(700));
    assert!((zoom_of(&slow, "west") - there).abs() < 1e-6, "arrived by 1.3 s");

    // ... and coming back takes as long as going.
    slow.act(&Action::Retreat);
    slow.tick(Duration::from_millis(600));
    let back_part = zoom_of(&slow, "west");
    assert!(
        back_part > 1.0 + 1e-6 && back_part < there - 1e-6,
        "{back_part} at 0.6 s on the way back"
    );
    slow.tick(Duration::from_millis(700));
    assert!((zoom_of(&slow, "west") - 1.0).abs() < 1e-6, "home by 1.3 s");

    // A pace that is not a time is no pace: the step moves at the presentation's.
    let mut odd = paced(Some(f64::NAN));
    odd.act(&Action::Advance);
    odd.tick(Duration::from_millis(600));
    assert!((zoom_of(&odd, "west") - there).abs() < 1e-9);
}

#[test]
fn a_step_puts_both_windows_on_a_place_at_a_stated_amount_of_ground() {
    let mut session = Session::new(stepped());
    session.set_viewport(viewport());
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));

    let scene = session.deck.slide(0).expect("a slide");
    let views = session.pane_views();
    for name in ["west", "east"] {
        // On the place...
        let at = middle_of(scene, views, name);
        assert!((at.x - ANOMALY.0).abs() < 1e-3, "{name} is at {at:?}");
        assert!((at.y - ANOMALY.1).abs() < 1e-3, "{name} is at {at:?}");
        // ...showing the ground asked for, which is the half a matching centre
        // alone would not give and the half that has to be in plane units.
        let pane = pane_named(scene, name);
        let linked = panes::linked(scene, &pane).expect("on a plane");
        let ground = pane.size.width.to_pt() / (linked.content_per_plane() * views.get(&pane).zoom);
        assert!((ground - 1_500.0).abs() < 1e-6, "{name} shows {ground} metres");
    }
}

#[test]
fn returning_to_the_whole_slide_puts_the_windows_back() {
    let mut session = Session::new(stepped());
    session.set_viewport(viewport());
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));

    let scene = session.deck.slide(0).expect("a slide");
    for name in ["west", "east"] {
        assert!(
            !session.pane_views().moved(&pane_named(scene, name)),
            "{name} should be showing all of itself again",
        );
    }
}

#[test]
fn stepping_back_lands_where_stepping_forward_did() {
    // A state carries where the panes look, so it does not matter how the
    // presenter arrived — including by pressing back, and including after
    // spinning the wheel in between.
    let mut session = Session::new(stepped());
    session.set_viewport(viewport());
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));
    let forward = {
        let scene = session.deck.slide(0).expect("a slide");
        middle_of(scene, session.pane_views(), "west")
    };

    session.act(&Action::ZoomBy { factor: 3.0, at: over(&session, "west") });
    session.tick(Duration::from_secs(2));
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));
    session.act(&Action::Retreat);
    session.tick(Duration::from_secs(2));

    let scene = session.deck.slide(0).expect("a slide");
    let back = middle_of(scene, session.pane_views(), "west");
    assert!((back.x - forward.x).abs() < 1e-3, "{back:?} against {forward:?}");
    assert!((back.y - forward.y).abs() < 1e-3, "{back:?} against {forward:?}");
}

#[test]
fn a_step_looking_across_no_ground_at_all_says_so() {
    // `across` is ground, and zero of it is not a zoom. The step still centres
    // the panes -- the point it named is good -- and says why the zoom stayed.
    for ground in [0.0, -1_500.0, f64::NAN] {
        let body = content![
            place(Top + Left).at(inches(0.5), inches(1.5)).body(
                pane("west")
                    .width(inches(7.0))
                    .height(inches(3.6))
                    .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey()),),
            ),
        ];
        let slide = stage_doc::Slide::new(body)
            .step(stage_doc::Step::default().look_on("survey", ANOMALY, ground));
        let compiled = Compiled::compile_slides(
            std::slice::from_ref(&slide),
            page(),
            &root(),
            &FontRequest::default(),
        );
        let said: Vec<String> =
            compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
        assert_eq!(said.len(), 1, "across {ground}: {said:?}");
        assert!(said[0].contains("not a positive distance"), "across {ground}: {said:?}");
    }
}

#[test]
fn a_step_scaling_by_nothing_says_so() {
    // The builder clamps a factor that is not a scale to the smallest usable
    // one so the transform keeps an inverse; only the runtime can say that it
    // did, because a step carries no diagnostics of its own (§34).
    for factor in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        let body = content![
            place(Top + Left).at(inches(0.5), inches(1.5)).body(tag("fig", text("Figure"))),
        ];
        let slide =
            stage_doc::Slide::new(body).step(stage_doc::Step::default().scale("fig", factor));
        let compiled = Compiled::compile_slides(
            std::slice::from_ref(&slide),
            page(),
            &root(),
            &FontRequest::default(),
        );
        let said: Vec<String> = compiled
            .diagnostics
            .items()
            .iter()
            .map(|d| d.message.clone())
            .filter(|m| m.contains("scales"))
            .collect();
        assert_eq!(said.len(), 1, "factor {factor}: {said:?}");
        assert!(said[0].contains("\"fig\""), "factor {factor}: {said:?}");
    }
    // And an ordinary factor says nothing.
    let body =
        content![place(Top + Left).at(inches(0.5), inches(1.5)).body(tag("fig", text("Figure"))),];
    let slide = stage_doc::Slide::new(body).step(stage_doc::Step::default().scale("fig", 2.0));
    let compiled = Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        &root(),
        &FontRequest::default(),
    );
    assert!(
        !compiled.diagnostics.items().iter().any(|d| d.message.contains("scales")),
        "{:?}",
        compiled.diagnostics.items()
    );
}

#[test]
fn a_step_naming_a_plane_no_pane_is_on_says_so() {
    // §34, and the same error a mistyped tag makes: without this the step does
    // nothing at all, in silence.
    let body = content![
        place(Top + Left).at(inches(0.5), inches(1.5)).body(
            pane("west")
                .width(inches(7.0))
                .height(inches(3.6))
                .body(image("magnetics.png").width(inches(7.0)).plane("survey", survey()),),
        ),
    ];
    let slide = stage_doc::Slide::new(body)
        .step(stage_doc::Step::default().look_on("servey", ANOMALY, 1_500.0));
    let compiled = Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        &root(),
        &FontRequest::default(),
    );
    let said: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("servey"), "{said:?}");
    // And it says what is here, which is what makes it actionable.
    assert!(said[0].contains("survey"), "{said:?}");
}

// --- a window larger than the figure in it ------------------------------------

#[test]
fn a_window_larger_than_its_figure_still_matches() {
    // The split-view shape: each pane is a whole half of the screen and the
    // figure inside is smaller, so zooming fills the half rather than running
    // out of picture. Nothing may assume a pane is the size of its figure.
    let body = content![
        place(Top + Left).at(inches(0.4), inches(1.4)).body(
            pane("west").width(inches(7.5)).height(inches(5.6)).body(
                place(Horizon + Center)
                    .body(image("magnetics.png").width(inches(6.6)).plane("survey", survey())),
            ),
        ),
        place(Top + Left).at(inches(8.1), inches(1.4)).body(
            pane("east").width(inches(7.5)).height(inches(5.6)).body(
                place(Horizon + Center)
                    .body(image("gravity.png").width(inches(5.2)).plane("survey", survey())),
            ),
        ),
    ];
    let mut compiled = compile(body);
    let scene = compiled.slide_mut(0).expect("a slide");
    let mut views = Views::new();

    assert_eq!(
        panes::look_on(
            scene,
            &mut views,
            &stage_core::Name::new("survey").expect("a name"),
            PlanePoint::new(ANOMALY.0, ANOMALY.1),
            Some(1_200.0),
            Move::Now,
        ),
        2,
    );
    for name in ["west", "east"] {
        let at = middle_of(scene, &views, name);
        assert!((at.x - ANOMALY.0).abs() < 1e-3, "{name} is at {at:?}");
        assert!((at.y - ANOMALY.1).abs() < 1e-3, "{name} is at {at:?}");
        let pane = pane_named(scene, name);
        let linked = panes::linked(scene, &pane).expect("on a plane");
        let ground = pane.size.width.to_pt() / (linked.content_per_plane() * views.get(&pane).zoom);
        assert!((ground - 1_200.0).abs() < 1e-6, "{name} shows {ground} metres");
    }
}

/// Writes a matched zoom to a PNG, for looking at.
///
/// Ignored: it asserts nothing the tests above do not. Run it with
///
///     cargo test -p stage-runtime --test matched_zoom -- --ignored --nocapture
///
/// when changing any of this. The assertions above compare eastings and
/// northings, which is the right thing to compare and is also unreadable; a
/// picture is what catches whatever they cannot describe.
#[test]
#[ignore = "a picture, not an assertion"]
fn draw_a_matched_zoom() {
    let mut session = session();
    session.act(&Action::ZoomBy { factor: 5.0, at: over(&session, "west") });

    let scene = session.deck.slide(0).expect("a slide");
    let (width, height) = (1600u32, 900u32);
    let scale = f64::from(width) / page().width.to_pt();
    let mut canvas = stage_render::Canvas::filled(width, height, Color::BLACK);
    stage_render::scene_render::render(
        scene,
        &mut canvas,
        stage_core::Transform::uniform_scale(scale),
        None,
        &session.deck.textures,
    );

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(width, height, &bytes).expect("encodable");
    let out = std::env::var("STAGE_OUT").unwrap_or_else(|_| ".".into());
    let path = std::path::Path::new(&out).join("matched-zoom.png");
    std::fs::write(&path, png).expect("writable");
    println!("wrote {}", path.display());
}

// --- a hand-driven view survives a rebuild (§58) ------------------------------
//
// A pane driven by a *step* already came back, because entering the state
// reapplies it. A pane somebody had zoomed with the wheel did not, so an author
// adjusting a figure in a split view lost both windows on every save while the
// slide camera came back — which is the friction §58's watch loop exists to
// remove, arriving through the one door nobody had closed.

/// Where a resume line would put a fresh session, driven end to end.
///
/// This is the whole loop rather than a field comparison: the views are read
/// off one session, printed as the arguments a deck prints, parsed back the way
/// `stage watch` feeds them in, and applied to a session built from a *fresh*
/// compilation — which is what a rebuild is.
fn through_a_resume_line(from: &Session) -> Session {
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
    // Same panes, same views to the three decimals the line carries — a
    // thousandth of an inch of a pane, which is finer than a pixel anywhere.
    assert_eq!(resume.panes.len(), left.panes.len(), "a pane was spoken and not heard: {line}");
    for (heard, spoken) in resume.panes.iter().zip(&left.panes) {
        assert_eq!(heard.pane, spoken.pane, "{line}");
        let ((z, x, y), (sz, sx, sy)) = (heard.view, spoken.view);
        assert!(
            (z - sz).abs() < 1e-3 && (x - sx).abs() < 1e-3 && (y - sy).abs() < 1e-3,
            "{} came back as {:?} rather than {:?} from {line}",
            heard.pane,
            heard.view,
            spoken.view,
        );
    }

    let mut next = Session::new(side_by_side());
    next.set_viewport(viewport());
    let (slide, step) = resume.at.expect("the line carries a position");
    next.open_at(slide - 1, step - 1);
    next.look_panes_at(&resume.panes);
    next
}

#[test]
fn a_hand_zoomed_pane_comes_back_after_a_rebuild() {
    let mut session = session();
    // A zoom and then a drag, so what has to come back is a centre as well as a
    // magnification — a test that only zoomed would pass with the pan dropped.
    let at = over(&session, "west");
    session.act(&Action::ZoomBy { factor: 5.0, at });
    session.tick(Duration::from_secs(2));
    session.act(&Action::PanBy { dx: Abs::pt(40.0), dy: Abs::pt(-25.0), at: Some(at) });
    session.tick(Duration::from_secs(2));

    let before: Vec<(PlanePoint, f64)> = ["west", "east"]
        .iter()
        .map(|name| {
            let scene = session.deck.slide(0).expect("a slide");
            let views = session.pane_views();
            (middle_of(scene, views, name), plane_units_per_inch(scene, views, name))
        })
        .collect();

    let resumed = through_a_resume_line(&session);

    for (name, (was, was_scale)) in ["west", "east"].iter().zip(&before) {
        let scene = resumed.deck.slide(0).expect("a slide");
        let views = resumed.pane_views();
        let now = middle_of(scene, views, name);
        // Compared on the plane rather than on the transform: what has to be
        // the same after a rebuild is the *ground* in the middle of the window.
        // Three decimals of an inch on the line is well under a metre here.
        assert!(
            (now.x - was.x).abs() < 5.0 && (now.y - was.y).abs() < 5.0,
            "{name} came back looking at {now:?} rather than {was:?}",
        );
        let scale = plane_units_per_inch(scene, views, name);
        assert!(
            (scale - was_scale).abs() / was_scale < 1e-3,
            "{name} came back at {scale} plane units to the inch rather than {was_scale}",
        );
    }
}

#[test]
fn a_pane_nobody_moved_says_nothing_on_the_line() {
    // The rule the camera follows: the common case is a line somebody can read,
    // so a deck whose panes are untouched adds nothing at all.
    let mut session = session();
    assert!(session.pane_looks().is_empty(), "nothing has been touched yet");

    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "west") });
    session.tick(Duration::from_secs(2));
    let looks = session.pane_looks();
    // Both, because the second followed the first onto the same ground (§19b) —
    // and each carries its own view, since matching equalises magnification
    // rather than ground-across and the two panes hold figures drawn at
    // different sizes.
    assert_eq!(looks.len(), 2, "{looks:?}");
    assert_eq!(looks[0].pane, "east", "sorted by name, so the line is the same every time");
    assert_eq!(looks[1].pane, "west");
    assert_ne!(looks[0].view, looks[1].view, "two panes, two views");

    // And Escape empties it again, so a presenter who put the windows back does
    // not resume into a zoom they had already undone.
    session.act(&Action::ResetCamera);
    session.tick(Duration::from_secs(2));
    assert!(session.pane_looks().is_empty(), "{:?}", session.pane_looks());
}

#[test]
fn a_pane_a_step_pointed_says_nothing_on_the_line() {
    // A view a step set comes back because `--at` enters the state again, and
    // saying it twice is how the two come to disagree: the line was written
    // before the rebuild and the step may have been edited since. An author
    // changing `look_on(.., 1_500.0)` to `1_200.0` saved and saw fifteen
    // hundred, because the line carried the old view and was applied last.
    let mut session = Session::new(stepped());
    session.set_viewport(viewport());
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));
    {
        let scene = session.deck.slide(0).expect("a slide");
        assert!(session.pane_views().moved(&pane_named(scene, "west")), "the step moved it");
    }
    assert!(session.pane_looks().is_empty(), "{:?}", session.pane_looks());

    // A hand on one of them makes both the hand's: the other follows it onto
    // the same ground, and neither is where the step left it any more.
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "west") });
    session.tick(Duration::from_secs(2));
    assert_eq!(session.pane_looks().len(), 2, "{:?}", session.pane_looks());

    // And stepping back onto the state makes them the step's again.
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(2));
    session.act(&Action::Retreat);
    session.tick(Duration::from_secs(2));
    assert!(session.pane_looks().is_empty(), "{:?}", session.pane_looks());
}

#[test]
fn a_pane_the_rebuilt_deck_no_longer_has_is_skipped() {
    use stage_runtime::panes::PaneLook;

    // The case this has to survive: the author renamed or deleted the pane in
    // the edit that caused the rebuild. Skipped rather than reported — a
    // complaint on every save would be noise on the one window they are
    // watching, and it is the same rule as `--at` clamping to a deck that lost
    // a slide.
    let mut session = session();
    let asked = [
        PaneLook { pane: "north".into(), view: (4.0, 1.0, 1.0) },
        PaneLook { pane: "west".into(), view: (2.0, 2.0, 1.0) },
    ];
    assert_eq!(session.look_panes_at(&asked), 1, "one of the two names a pane on this slide");
    assert_eq!(session.pane_looks().len(), 1, "and nothing else moved");
}
