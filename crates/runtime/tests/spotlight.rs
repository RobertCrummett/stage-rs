//! The light on the pointer (§18b).
//!
//! A layer over the view: the screen goes dark around where a presenter is
//! pointing, and the view they found does not move. Most of what is asserted
//! here is therefore about what does **not** happen -- the camera staying
//! where it was, a plot keeping its ranges, a slide change leaving the light
//! on -- because the feature is the zoom being held while a hand points.
//!
//! What the shadow looks like is `spotlight.rs`'s own tests and a reference
//! image (`stage/tests/overlay_look.rs`). This is what the keys and the wheel
//! do.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Rect, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_platform::{Key, Modifiers, PlatformEvent};
use stage_runtime::spotlight::{SHADE, SMALLEST};
use stage_runtime::{Action, Compiled, FontRequest, Input, Session};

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

/// The window, when it is the page's shape: what the frame loop calls `seen`.
fn window() -> Rect {
    Rect::from_corners(Point::ZERO, Point::new(Abs::inches(16.0), Abs::inches(9.0)))
}

fn at(x: f64, y: f64) -> Point {
    Point::new(Abs::inches(x), Abs::inches(y))
}

fn session_of(slides: Vec<Slide>) -> Option<Session> {
    let compiled = Compiled::compile_slides(
        &slides,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    if compiled.is_empty() {
        stage_testkit::skip("no font on this machine to set a slide in");
        return None;
    }
    let mut session = Session::new(compiled);
    session.set_viewport(viewport());
    Some(session)
}

/// Three slides with a box on each, which is all a light needs under it.
fn talk() -> Option<Session> {
    let slide = |word: &str| {
        Slide::new(content![
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(boxed().width(inches(5.0)).height(inches(3.0)).fill(Color::rgb(40, 60, 90))),
            place(Bottom + Center).dy(inches(-1.0)).body(text(word)),
        ])
    };
    session_of(vec![slide("one"), slide("two"), slide("three")])
}

/// Lets everything in flight arrive.
fn settle(session: &mut Session) {
    for _ in 0..60 {
        session.tick(Duration::from_millis(50));
    }
}

fn wheel(factor: f64, over: Point) -> Action {
    Action::ZoomBy { factor, at: over }
}

fn radius(session: &Session) -> f64 {
    session.spotlight().radius().to_inches()
}

// --- on and off ---------------------------------------------------------------

#[test]
fn s_turns_the_light_on_and_again_turns_it_off() {
    let Some(mut session) = talk() else { return };
    let mut input = Input::default();
    let mut press = |session: &mut Session| {
        let mut actions = Vec::new();
        input.handle(
            PlatformEvent::KeyDown {
                key: Key::Letter('S'),
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            &mut actions,
        );
        assert_eq!(actions, [Action::ToggleSpotlight]);
        for action in &actions {
            session.act(action);
        }
    };
    assert!(!session.spotlight().is_on());
    press(&mut session);
    assert!(session.spotlight().is_on());
    press(&mut session);
    assert!(!session.spotlight().is_on());
}

#[test]
fn a_held_key_does_not_flicker_it() {
    let mut input = Input::default();
    let mut actions = Vec::new();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Letter('S'), repeat: true, modifiers: Modifiers::NONE },
        &mut actions,
    );
    assert!(actions.is_empty(), "auto-repeat would switch it thirty times a second: {actions:?}");
}

#[test]
fn it_is_for_the_room_so_a_talk_keeps_it() {
    // `--present` takes away everything that is for building a deck. This is
    // the one thing drawn over a slide that is for the people watching.
    assert!(!Action::ToggleSpotlight.is_authoring());
    let mut input = Input::default();
    input.present_only();
    let mut actions = Vec::new();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Letter('S'), repeat: false, modifiers: Modifiers::NONE },
        &mut actions,
    );
    assert_eq!(actions, [Action::ToggleSpotlight]);
}

#[test]
fn it_comes_on_over_time_and_then_asks_for_no_more_frames() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(5.0, 4.0)));
    session.drawn();
    session.act(&Action::ToggleSpotlight);
    assert!(session.is_dirty(), "the key has to draw a frame");

    assert!(session.tick(Duration::from_millis(100)), "it is still arriving");
    let part = session.light(window()).expect("some of it");
    assert!(part.shade > 0.0 && part.shade < SHADE, "{part:?}");

    settle(&mut session);
    let whole = session.light(window()).expect("all of it");
    assert_eq!(whole.shade, SHADE);
    assert_eq!(whole.at, at(5.0, 4.0));
    assert!((whole.radius.to_inches() - 1.5).abs() < 1e-9, "{whole:?}");
    assert!(!session.tick(Duration::from_millis(16)), "at rest it is not an animation");
}

#[test]
fn it_goes_out_over_time_too() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.act(&Action::ToggleSpotlight);
    assert!(!session.spotlight().is_on());
    session.tick(Duration::from_millis(60));
    let going = session.light(window()).expect("still some of it");
    assert!(going.shade > 0.0 && going.shade < SHADE, "{going:?}");
    settle(&mut session);
    assert_eq!(session.light(window()), None);
}

#[test]
fn before_a_pointer_has_been_seen_it_is_in_the_middle() {
    // The key can be pressed before the mouse has moved over the window. A
    // screen gone dark with no light anywhere in it would look like a fault.
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    assert_eq!(session.light(window()).expect("lit").at, at(8.0, 4.5));
}

// --- the view is held ---------------------------------------------------------

#[test]
fn turning_it_on_does_not_move_the_view() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ZoomSlideBy { factor: 3.0, at: at(4.0, 3.0) });
    settle(&mut session);
    let found = session.camera();
    assert!(found.zoom > 2.9);

    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    assert!(session.camera().close_to(&found, 1e-12), "the light is a layer over the view");
}

#[test]
fn with_the_light_on_the_wheel_sizes_it_and_the_view_stays() {
    let Some(mut session) = talk() else { return };
    session.act(&wheel(2.0, at(4.0, 3.0)));
    settle(&mut session);
    let found = session.camera();
    assert!(found.zoom > 1.9, "off, the bare wheel is the view's");

    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.drawn();
    for _ in 0..3 {
        session.act(&wheel(1.1, at(4.0, 3.0)));
    }
    assert!(session.is_dirty(), "a notch has to draw a frame");
    settle(&mut session);

    assert!(session.camera().close_to(&found, 1e-12), "the zoom is held while a hand points");
    assert!((radius(&session) - 1.5 * 1.1f64.powi(3)).abs() < 1e-9, "{}", radius(&session));
    // And what is drawn got there.
    let lit = session.light(window()).expect("lit");
    assert!((lit.radius.to_inches() - radius(&session)).abs() < 1e-9, "{lit:?}");

    // Back the other way: the wheel towards the hand makes it smaller.
    session.act(&wheel(1.0 / 1.1, at(4.0, 3.0)));
    assert!((radius(&session) - 1.5 * 1.1f64.powi(2)).abs() < 1e-9);
}

#[test]
fn control_wheel_is_still_the_slide() {
    // The zoom is held, not locked: the deliberate gesture still reaches it,
    // as it does from over a pane (§19b).
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    let before = (session.camera(), radius(&session));

    session.act(&Action::ZoomSlideBy { factor: 2.0, at: at(8.0, 4.5) });
    settle(&mut session);
    assert!((session.camera().zoom - before.0.zoom * 2.0).abs() < 1e-9);
    assert_eq!(radius(&session), before.1, "and the light is as wide as it was");
}

#[test]
fn it_is_as_wide_on_screen_however_far_in_the_view_is() {
    // Screen space: a light that grew with the zoom would be a hole in a
    // picture of a shadow, and at six times it would be the whole screen.
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(6.0, 3.0)));
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    let at_rest = session.light(window()).expect("lit");

    session.act(&Action::ZoomSlideBy { factor: 6.0, at: at(6.0, 3.0) });
    settle(&mut session);
    assert_eq!(session.light(window()).expect("lit"), at_rest);
}

#[test]
fn put_out_the_wheel_is_the_views_again() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.act(&Action::ToggleSpotlight);
    // At once, not when it has finished fading: it was dismissed.
    session.act(&wheel(2.0, at(8.0, 4.5)));
    settle(&mut session);
    assert!((session.camera().zoom - 2.0).abs() < 1e-9);
    assert!((radius(&session) - 1.5).abs() < 1e-9);
}

#[test]
fn its_size_is_remembered_while_it_is_off() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    session.act(&wheel(0.5, at(8.0, 4.5)));
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    assert!((session.light(window()).expect("lit").radius.to_inches() - 0.75).abs() < 1e-9);
}

#[test]
fn it_stops_at_a_dot_and_at_the_height_of_the_page() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    for _ in 0..100 {
        session.act(&wheel(1.0 / 1.1, at(8.0, 4.5)));
    }
    assert_eq!(session.spotlight().radius(), SMALLEST);
    for _ in 0..100 {
        session.act(&wheel(1.1, at(8.0, 4.5)));
    }
    assert!((radius(&session) - 4.5).abs() < 1e-9, "{}", radius(&session));
}

// --- what is under it ---------------------------------------------------------

/// A decaying curve, six inches by four, an inch in and two down.
fn with_a_plot() -> Option<Session> {
    let decay: Vec<[f64; 2]> =
        (0..=60).map(|n| f64::from(n) / 10.0).map(|x| [x, (-x / 2.4_f64).exp()]).collect();
    session_of(vec![Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(2.0)).body(
            plot()
                .name("decay")
                .size(inches(6.0), inches(4.0))
                .x_range(0.0, 6.0)
                .y_range(0.0, 1.0)
                .series(curve("modelled", &decay)),
        )
    ])])
}

fn showing(session: &Session) -> ((f64, f64), (f64, f64)) {
    let plot = session.plots().into_iter().find(|plot| plot.key == "decay").expect("the plot");
    (plot.drawn.x, plot.drawn.y)
}

#[test]
fn over_a_plot_the_wheel_sizes_the_light_and_the_plot_keeps_its_ranges() {
    // The bare wheel over a plot narrows its ranges (§19d). With the light on
    // a hand is pointing at the curve, and a wheel brushed while pointing must
    // not change what the axes say.
    let Some(mut session) = with_a_plot() else { return };
    let whole = showing(&session);
    let middle = at(4.0, 4.0);

    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.act(&wheel(1.1, middle));
    settle(&mut session);
    assert_eq!(showing(&session), whole, "the plot is as it was");
    assert!((radius(&session) - 1.65).abs() < 1e-9, "and the light took the notch");

    // Put out, the same notch in the same place is the plot's.
    session.act(&Action::ToggleSpotlight);
    session.act(&wheel(1.1, middle));
    settle(&mut session);
    assert_ne!(showing(&session), whole, "off, the wheel over a plot is about its data");
}

#[test]
fn a_drag_still_slides_the_view_and_the_light_goes_with_the_hand() {
    // `Pointer` is only sent with no button held, so a light that listened
    // only to that stayed where the drag began while the slide slid out from
    // under it.
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(5.0, 4.0)));
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    let before = session.camera();
    session.drawn();

    session.act(&Action::PanBy { dx: Abs::inches(-1.0), dy: Abs::ZERO, at: Some(at(6.0, 4.0)) });
    assert!(session.is_dirty());
    assert!(!session.camera().close_to(&before, 1e-9), "a drag is deliberate, and still pans");
    assert_eq!(session.light(window()).expect("lit").at, at(6.0, 4.0));
}

#[test]
fn a_pan_from_the_keyboard_leaves_the_light_where_the_hand_is() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(5.0, 4.0)));
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.act(&Action::PanBy { dx: Abs::inches(1.0), dy: Abs::ZERO, at: None });
    assert_eq!(session.light(window()).expect("lit").at, at(5.0, 4.0));
}

#[test]
fn moving_the_pointer_draws_again_only_while_there_is_a_light() {
    // A talk spends most of its life with the mouse moving over a slide that
    // has nothing drawn from it, and must not redraw for that (§68).
    let Some(mut session) = talk() else { return };
    session.drawn();
    session.act(&Action::Pointer(at(3.0, 3.0)));
    assert!(!session.is_dirty(), "nothing is drawn from the pointer");

    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    session.drawn();
    session.act(&Action::Pointer(at(3.5, 3.0)));
    assert!(session.is_dirty(), "the light is");
    // A frame of the light alone: it is drawn over a slide that has not moved,
    // so the frame loop begins from the frame under it as the renderer kept it.
    assert!(session.only_the_pointer_moved());
    assert_eq!(session.light(window()).expect("lit").at, at(3.5, 3.0));

    // And the same place twice is not a movement.
    session.drawn();
    session.act(&Action::Pointer(at(3.5, 3.0)));
    assert!(!session.is_dirty());

    // On its way out it is still on screen, and still follows.
    session.act(&Action::ToggleSpotlight);
    session.tick(Duration::from_millis(30));
    session.drawn();
    session.act(&Action::Pointer(at(4.0, 3.0)));
    assert!(session.is_dirty());

    // Gone, the pointer is free again.
    settle(&mut session);
    session.drawn();
    session.act(&Action::Pointer(at(4.5, 3.0)));
    assert!(!session.is_dirty());
}

// --- escape, and moving on ----------------------------------------------------

#[test]
fn escape_puts_the_light_out_and_leaves_the_view_for_the_next_press() {
    let Some(mut session) = talk() else { return };
    session.act(&Action::ZoomSlideBy { factor: 3.0, at: at(4.0, 3.0) });
    settle(&mut session);
    let found = session.camera();
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);

    // The top layer first: the light goes, and what was found is still there.
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(!session.spotlight().is_on());
    assert_eq!(session.light(window()), None);
    assert!(session.camera().close_to(&found, 1e-12), "one press, one layer");

    // And again is what it always was.
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(session.camera().close_to(&session.home(), 1e-9));
}

#[test]
fn it_stays_on_when_the_slide_changes() {
    // It is a way of presenting, not a view of one slide: somebody walking
    // through three figures with it should not turn it on three times.
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(5.0, 4.0)));
    session.act(&Action::ToggleSpotlight);
    session.act(&wheel(1.1, at(5.0, 4.0)));
    settle(&mut session);
    let lit = session.light(window()).expect("lit");

    session.act(&Action::NextSlide);
    settle(&mut session);
    assert_eq!(session.slide(), 1);
    assert_eq!(session.light(window()), Some(lit));
    session.act(&Action::Retreat);
    settle(&mut session);
    assert_eq!(session.light(window()), Some(lit));
}

#[test]
fn it_is_not_part_of_arriving_at_a_state() {
    // `record` draws until the change into a state has finished (§59). The
    // light is a hand's, a recording has no hand, and a session that counted
    // it would be one a stray key could make record a quarter second more.
    let Some(mut session) = talk() else { return };
    session.act(&Action::ToggleSpotlight);
    assert!(!session.is_transitioning());
}

// --- across a rebuild ---------------------------------------------------------

#[test]
fn a_light_left_on_comes_back_where_it_was_pointing() {
    let Some(mut session) = talk() else { return };
    assert_eq!(session.spot_look(), None, "off, there is nothing to carry");

    session.act(&Action::Pointer(at(5.25, 3.125)));
    session.act(&Action::ToggleSpotlight);
    session.act(&wheel(2.0, at(5.25, 3.125)));
    settle(&mut session);
    let look = session.spot_look().expect("on");
    assert_eq!((look.radius, look.at), (3.0, (5.25, 3.125)));

    // The deck that replaces it: a fresh session, and a mouse that has not
    // moved over its window.
    let Some(mut rebuilt) = talk() else { return };
    rebuilt.light_up(&look);
    assert!(rebuilt.is_dirty());
    // At once: a rebuild is not a reason for an iris to close.
    let lit = rebuilt.light(window()).expect("lit at once");
    assert_eq!((lit.shade, lit.at), (SHADE, at(5.25, 3.125)));
    assert!((lit.radius.to_inches() - 3.0).abs() < 1e-9);
    assert_eq!(rebuilt.spot_look(), Some(look), "and the next rebuild carries it too");
}

// --- what it costs -------------------------------------------------------------

/// What the shadow costs to draw, on the renderer that has to work for it.
///
/// Not an assertion: a number for `docs/architecture/spotlight.md`, taken the
/// way §68 asks. The light is drawn again on every movement of the mouse while
/// it is on, over a slide that is drawn again with it, so what matters is what
/// it *adds* to a frame.
///
/// ```sh
/// cargo test -p stage-runtime --test spotlight -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement, not a check"]
fn what_the_shadow_costs() {
    use stage_core::Transform;
    use stage_render::{Canvas, TextureCache, scene_render};
    use std::time::Instant;

    const WIDE: u32 = 1920;
    const TALL: u32 = 1080;
    let Some(mut session) = talk() else { return };
    session.act(&Action::Pointer(at(5.0, 4.0)));
    session.act(&Action::ToggleSpotlight);
    settle(&mut session);
    let scale = f64::from(WIDE) / Abs::inches(16.0).to_pt();
    let onto = Transform::uniform_scale(scale);
    let textures = TextureCache::new();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);

    let mut best = (f64::MAX, f64::MAX);
    for round in 0..40 {
        // A new place every time, as a hand moving would give it.
        session.act(&Action::Pointer(at(3.0 + f64::from(round) * 0.2, 4.0)));
        let began = Instant::now();
        let scene = session.light(window()).expect("lit").scene();
        let built = began.elapsed().as_secs_f64() * 1e3;
        let mut canvas = Canvas::filled(WIDE, TALL, Color::WHITE);
        let began = Instant::now();
        scene_render::render_across(&scene, &mut canvas, onto, None, &textures, threads);
        let drawn = began.elapsed().as_secs_f64() * 1e3;
        best = (best.0.min(built), best.1.min(drawn));
    }
    println!(
        "the shadow at {WIDE}x{TALL}: {:.3} ms to build, {:.2} ms to draw in software across \
         {threads} threads",
        best.0, best.1
    );
}
