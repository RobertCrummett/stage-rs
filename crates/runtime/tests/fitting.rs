//! How a slide meets a window, and what a slide change does to the camera.
//!
//! Two things a presenter chooses that are not in the deck's content: which of
//! the page's dimensions is matched to a window that is not its shape
//! (`stage_runtime::fit`, whose own tests hold the arithmetic), and whether the
//! camera stays where it is when the slide changes. Both are held here where
//! they meet the session, the keys and the `resume:` line — the three places
//! they have to agree.

use std::path::Path;

use stage_core::{Abs, Color, Point, Size};
use stage_deck::prelude::*;
use stage_doc::{Item, Page, TextStyle};
use stage_platform::event::{Key, Modifiers, MouseButton, PlatformEvent};
use stage_runtime::action::Action;
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Bindings, Camera, Fit, Input, Options, Resume, Session};

fn compile(content: impl IntoContent) -> Compiled {
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    let page = Page {
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(48.0)),
            ..TextStyle::default()
        },
        ..Page::default()
    };
    Compiled::compile_content(&content.into_content(), page, &std::env::temp_dir(), &request)
}

/// Three slides, each with a named thing in the same place.
fn three() -> Session {
    let one = |word: &str| -> Content {
        place(Top + Left).at(inches(10.0), inches(5.0)).body(tag("corner", text(word)))
    };
    Session::new(compile(content![
        one("first"),
        Item::Pagebreak,
        one("second"),
        Item::Pagebreak,
        one("third"),
    ]))
}

/// Somewhere a presenter might have zoomed to.
fn close_up() -> Camera {
    Camera::new(Point::new(Abs::inches(11.0), Abs::inches(5.5)), 3.0)
}

// --- the view across a slide change ------------------------------------------

/// What a hand does to the slide: the wheel in by half again over the middle,
/// let finish easing, then a drag up and to the left. Where it left the camera.
fn by_hand(session: &mut Session) -> Camera {
    let before = session.camera();
    let at = Point::new(Abs::inches(8.0), Abs::inches(4.5));
    session.act(&Action::ZoomBy { factor: 1.5, at });
    session.tick(std::time::Duration::from_secs(1));
    session.act(&Action::PanBy { dx: Abs::inches(-2.0), dy: Abs::inches(-1.0), at: Some(at) });
    let moved = session.camera();
    assert!(!session.is_camera_moving());
    assert!(!moved.close_to(&before, 1e-3), "the hand moved nothing: {moved:?}");
    moved
}

#[test]
fn a_slide_change_leaves_the_camera_where_the_hand_put_it() {
    // 26 October 2026, the presenter: "if I drag the slide somewhere else in
    // the window, and then change slides, the slide position is restored to its
    // original position. We should only restore to initial position when I
    // press ESC." Unasked, now: no `keep_view`, no key.
    let mut session = three();
    assert_eq!(session.deck.len(), 3, "the fixture is three slides");
    assert!(session.keeps_view(), "keeping the view is the default");
    let whole = session.camera();
    let moved = by_hand(&mut session);

    // Onto the next slide: where the hand left it.
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    assert!(session.camera().close_to(&moved, 1e-9), "{:?}", session.camera());
    // And back onto the first: still there.
    session.act(&Action::PreviousSlide);
    assert_eq!(session.slide(), 0);
    assert!(session.camera().close_to(&moved, 1e-9), "{:?}", session.camera());

    // Escape, and only Escape, takes it home.
    session.act(&Action::ResetCamera);
    session.tick(std::time::Duration::from_secs(2));
    assert!(session.camera().close_to(&whole, 1e-6), "{:?}", session.camera());
    // And home stays home on the next slide.
    session.act(&Action::NextSlide);
    assert!(session.camera().close_to(&whole, 1e-9), "{:?}", session.camera());

    // Even part way home: Escape and straight on is a presenter who asked for
    // the whole slide, and the next one opens whole rather than at wherever
    // the glide had reached.
    by_hand(&mut session);
    session.act(&Action::ResetCamera);
    session.tick(std::time::Duration::from_millis(20));
    assert!(session.is_camera_moving(), "the fixture is Escape still gliding");
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 2);
    assert!(session.camera().close_to(&whole, 1e-9), "{:?}", session.camera());
}

#[test]
fn framing_each_slide_whole_is_still_there_to_ask_for() {
    // `zk`, `--view reset` or `Deck::reset_view`: the way it was, for a
    // presenter who would rather never arrive at another slide's zoom.
    let mut session = three();
    let whole = session.camera();
    session.act(&Action::ToggleKeepView);
    assert!(!session.keeps_view());
    assert_eq!(session.announcement(), Some("each slide opens whole"));
    by_hand(&mut session);
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    assert!(session.camera().close_to(&whole, 1e-9), "{:?}", session.camera());
}

#[test]
fn the_view_is_kept_across_slides_and_let_go_when_asked() {
    let mut session = three();
    let whole = session.camera();
    session.act(&Action::ToggleKeepView);
    session.act(&Action::ToggleKeepView);
    assert!(session.keeps_view());
    assert_eq!(session.announcement(), Some("the view is kept when the slide changes"));

    session.look_at(close_up());
    // Forwards, backwards, by slide and by step, and by jumping.
    for action in [
        Action::NextSlide,
        Action::Advance,
        Action::Retreat,
        Action::PreviousSlide,
        Action::LastSlide,
        Action::GoToSlide(0),
    ] {
        session.act(&action);
        assert!(
            session.camera().close_to(&close_up(), 1e-9),
            "{action:?} moved the camera: {:?}",
            session.camera()
        );
    }

    // The way back to the whole slide is the key it always was.
    session.act(&Action::ResetCamera);
    session.tick(std::time::Duration::from_secs(2));
    assert!(session.camera().close_to(&whole, 1e-6), "{:?}", session.camera());

    // And asked again, it lets go.
    session.look_at(close_up());
    session.act(&Action::ToggleKeepView);
    assert!(!session.keeps_view());
    assert_eq!(session.announcement(), Some("each slide opens whole"));
    session.act(&Action::NextSlide);
    assert!(session.camera().close_to(&whole, 1e-9));
}

#[test]
fn a_camera_still_moving_stops_where_it_is_when_the_slide_changes() {
    // Kept means where the camera *is*. A zoom half way through its glide on a
    // slide that is gone must not carry on arriving on the next one.
    let mut session = three();
    session.set_keep_view(true);
    session.act(&Action::FocusOn(stage_core::Name::new("corner").expect("a valid name")));
    session.tick(std::time::Duration::from_millis(20));
    assert!(session.is_camera_moving(), "the fixture is a move in flight");
    let part_way = session.camera();
    session.act(&Action::NextSlide);
    assert!(!session.is_camera_moving());
    session.tick(std::time::Duration::from_secs(1));
    assert!(session.camera().close_to(&part_way, 1e-9), "{:?}", session.camera());
}

#[test]
fn a_step_that_frames_something_wins_over_a_kept_view() {
    // §20: the camera is a property of the state. Keeping the view is about
    // slides that say nothing of the camera; one that does say is obeyed.
    let framed = slide(content![
        place(Top + Left).at(inches(2.0), inches(2.0)).body(tag("here", text("look"))),
    ])
    .step(look_at("here"));
    let plain = stage_doc::Slide::new(
        content![place(Top + Left).at(inches(10.0), inches(5.0)).body(text("first"))]
            .into_content(),
    );
    let compiled = {
        let request = FontRequest {
            directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
            ..FontRequest::default()
        };
        Compiled::compile_slides(
            &[plain, framed],
            Page {
                text: TextStyle {
                    fill: Some(Color::WHITE),
                    size: Some(Abs::pt(48.0)),
                    ..TextStyle::default()
                },
                ..Page::default()
            },
            &std::env::temp_dir(),
            &request,
        )
    };
    let mut session = Session::new(compiled);
    session.set_keep_view(true);
    session.look_at(close_up());

    // Onto the second slide's opening state, which frames nothing: kept.
    session.act(&Action::NextSlide);
    assert!(session.camera().close_to(&close_up(), 1e-9));
    // Its step frames `here`: the step wins.
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_secs(2));
    let now = session.camera();
    assert!(!now.close_to(&close_up(), 1e-3), "the step did not take the camera: {now:?}");
    assert!(now.centre.x < Abs::inches(8.0), "and it went to the thing named: {now:?}");
}

#[test]
fn the_view_is_kept_through_steps_that_frame_nothing() {
    // A figure whose steps fade things in, or fly a window inside it: a
    // presenter who has zoomed in on it stays there step by step, as across a
    // slide change. A step that frames something still takes the camera, and
    // one that goes back to the whole slide from there takes it back.
    let stepped = slide(content![
        place(Top + Left).at(inches(2.0), inches(2.0)).body(tag("here", text("look"))),
        place(Top + Left).at(inches(10.0), inches(5.0)).body(tag("later", text("later"))),
    ])
    .step(show("later"))
    .step(look_at("here"))
    .step(whole_slide());
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    let page = Page {
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(48.0)),
            ..TextStyle::default()
        },
        ..Page::default()
    };
    let mut session =
        Session::new(Compiled::compile_slides(&[stepped], page, &std::env::temp_dir(), &request));
    let whole = session.camera();
    let settle = |session: &mut Session, action: Action| {
        session.act(&action);
        session.tick(std::time::Duration::from_secs(2));
    };

    // Each slide framed whole, asked for: a step puts the camera back where
    // its state rests.
    session.set_keep_view(false);
    session.look_at(close_up());
    settle(&mut session, Action::Advance);
    assert!(session.camera().close_to(&whole, 1e-6), "{:?}", session.camera());
    settle(&mut session, Action::Retreat);

    // Kept, as unasked: a step that frames nothing leaves it, forwards and back.
    session.set_keep_view(true);
    session.look_at(close_up());
    for action in [Action::Advance, Action::Retreat, Action::Advance] {
        settle(&mut session, action.clone());
        assert!(
            session.camera().close_to(&close_up(), 1e-9),
            "{action:?} moved it: {:?}",
            session.camera()
        );
    }
    // The step that frames `here` wins.
    settle(&mut session, Action::Advance);
    let now = session.camera();
    assert!(now.centre.x < Abs::inches(8.0), "the step did not take the camera: {now:?}");
    // And the one back to the whole slide from there is a step that says so.
    settle(&mut session, Action::Advance);
    assert!(session.camera().close_to(&whole, 1e-6), "{:?}", session.camera());
}

#[test]
fn a_framing_a_step_made_stays_with_its_slide() {
    // Kept is where the *presenter* put the camera. A step that framed a
    // figure left it there, and that framing is its slide's: the next slide,
    // which frames nothing, opens whole rather than on the old figure's
    // coordinates. Moved by hand from there, the camera is the presenter's and
    // goes with them. And arriving at a state that frames something takes the
    // camera there, whatever a hand had done.
    let framed = slide(content![
        place(Top + Left).at(inches(2.0), inches(2.0)).body(tag("here", text("look"))),
    ])
    .step(look_at("here"));
    let plain = stage_doc::Slide::new(
        content![place(Top + Left).at(inches(10.0), inches(5.0)).body(text("next"))].into_content(),
    );
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    let page = Page {
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(48.0)),
            ..TextStyle::default()
        },
        ..Page::default()
    };
    let mut session = Session::new(Compiled::compile_slides(
        &[framed, plain],
        page,
        &std::env::temp_dir(),
        &request,
    ));
    assert!(session.keeps_view());
    let whole = session.camera();
    let settle = |session: &mut Session, action: Action| {
        session.act(&action);
        session.tick(std::time::Duration::from_secs(2));
    };

    // The step frames `here`, and nobody touches it: the next slide opens whole.
    settle(&mut session, Action::Advance);
    let figure = session.camera();
    assert!(figure.centre.x < Abs::inches(8.0), "the step did not take the camera: {figure:?}");
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    assert!(session.camera().close_to(&whole, 1e-9), "{:?}", session.camera());

    // Moved by hand, then back onto the framed state: the step's framing wins.
    by_hand(&mut session);
    settle(&mut session, Action::Retreat);
    assert_eq!((session.slide(), session.state()), (0, 1));
    assert!(session.camera().close_to(&figure, 1e-6), "{:?}", session.camera());

    // Moved by hand while the figure is framed: the presenter's, and kept.
    let moved = by_hand(&mut session);
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    assert!(session.camera().close_to(&moved, 1e-9), "{:?}", session.camera());

    // And the step's glide, still in flight when the slide changes, is the
    // state's move rather than the presenter's: not carried part way.
    session.act(&Action::ResetCamera);
    settle(&mut session, Action::GoToSlide(0));
    assert_eq!((session.slide(), session.state()), (0, 0));
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_millis(20));
    assert!(session.is_camera_moving(), "the fixture is the step's glide in flight");
    session.act(&Action::NextSlide);
    assert!(session.camera().close_to(&whole, 1e-9), "{:?}", session.camera());
}

// --- the fit -------------------------------------------------------------------

#[test]
fn a_fit_is_chosen_by_a_key_said_and_leaves_the_camera_alone() {
    let mut session = three();
    assert_eq!(session.fit(), Fit::Width, "what a presentation always did");
    session.look_at(close_up());
    for fit in [Fit::Page, Fit::Height, Fit::Width, Fit::Width] {
        session.drawn();
        session.act(&Action::FitSlide(fit));
        assert_eq!(session.fit(), fit);
        // Said even when it was already so, or the key looks dead.
        assert_eq!(session.announcement(), Some(fit.describe()));
        assert!(session.is_dirty(), "and the frame is drawn again");
        // A fit is how the page meets the window. It is not a camera move.
        assert!(session.camera().close_to(&close_up(), 1e-12));
    }
    // And a slide change does not undo it.
    session.act(&Action::FitSlide(Fit::Page));
    session.act(&Action::NextSlide);
    assert_eq!(session.fit(), Fit::Page);
}

#[test]
fn the_keys_are_under_z_with_the_rest_of_the_view() {
    let mut input = Input::new(Bindings::default());
    let mut chord = |second: char| {
        let mut out = Vec::new();
        for key in [Key::Letter('Z'), Key::Letter(second)] {
            input.handle(
                PlatformEvent::KeyDown { key, repeat: false, modifiers: Modifiers::NONE },
                &mut out,
            );
        }
        out
    };
    assert_eq!(chord('W'), [Action::FitSlide(Fit::Width)]);
    assert_eq!(chord('H'), [Action::FitSlide(Fit::Height)]);
    assert_eq!(chord('A'), [Action::FitSlide(Fit::Page)]);
    assert_eq!(chord('K'), [Action::ToggleKeepView]);
    // `zz` is what it was.
    assert_eq!(chord('Z'), [Action::ResetCamera]);
}

#[test]
fn they_are_for_a_talk_and_survive_presenting() {
    // A window of the wrong shape is found out in front of the room, on the
    // projector, which is exactly when the authoring keys are gone.
    let mut bindings = Bindings::default();
    bindings.keep_presenting_only();
    let mut input = Input::new(bindings);
    let mut out = Vec::new();
    for key in [Key::Letter('Z'), Key::Letter('A'), Key::Letter('Z'), Key::Letter('K')] {
        input.handle(
            PlatformEvent::KeyDown { key, repeat: false, modifiers: Modifiers::NONE },
            &mut out,
        );
    }
    assert_eq!(out, [Action::FitSlide(Fit::Page), Action::ToggleKeepView]);
}

#[test]
fn a_click_lands_on_the_slide_and_not_a_bar_width_away() {
    // The whole page in a window twice too wide: the slide is the middle half
    // of the window, and a click in the window's middle is the slide's middle.
    // Without the origin it would be the slide's right-hand edge.
    let page = Size::new(Abs::inches(16.0), Abs::inches(9.0));
    let placed = Fit::Page.place((1920, 540), page);
    let mut input = Input::new(Bindings::default());
    input.set_scale(placed.scale);
    input.set_origin(placed.origin);
    let mut out = Vec::new();
    for pressed in [true, false] {
        input.handle(
            PlatformEvent::MouseInput { button: MouseButton::Left, pressed, x: 960, y: 270 },
            &mut out,
        );
    }
    let Some(Action::Activate(at)) =
        out.iter().find(|action| matches!(action, Action::Activate(_)))
    else {
        panic!("a click is an activation: {out:?}");
    };
    assert!((at.x.to_inches() - 8.0).abs() < 1e-9, "{at:?}");
    assert!((at.y.to_inches() - 4.5).abs() < 1e-9, "{at:?}");

    // And the left bar is left of the page, not the page's left edge.
    out.clear();
    input.handle(PlatformEvent::MouseMoved { x: 0, y: 0 }, &mut out);
    let Some(Action::Pointer(at)) = out.first() else { panic!("{out:?}") };
    assert!((at.x.to_inches() + 8.0).abs() < 1e-9, "{at:?}");

    // Something that is not a position is not taken as one.
    input.set_origin((f64::NAN, 0.0));
    out.clear();
    input.handle(PlatformEvent::MouseMoved { x: 960, y: 270 }, &mut out);
    let Some(Action::Pointer(at)) = out.first() else { panic!("{out:?}") };
    assert!((at.x.to_inches() - 8.0).abs() < 1e-9, "{at:?}");
}

// --- the resume line -------------------------------------------------------------

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

#[test]
fn a_line_says_the_fit_and_the_view_and_they_are_read_back() {
    let read = Resume::parse(&words("--at 2.1 --fit page --view keep"));
    assert_eq!(read.fit, Some(Fit::Page));
    assert_eq!(read.keep_view, Some(true));
    assert!(Resume::unread(&words("--at 2.1 --fit page --view keep")).is_empty());

    let read = Resume::parse(&words("--fit height --view reset"));
    assert_eq!((read.fit, read.keep_view), (Some(Fit::Height), Some(false)));

    // Unsaid is unsaid, which is not the same as the default: the deck may
    // have one of its own.
    let read = Resume::parse(&words("--at 2.1"));
    assert_eq!((read.fit, read.keep_view), (None, None));
    assert_eq!(Options::default().fit, Fit::Width);
    assert!(Options::default().keep_view, "kept unless the deck says `reset_view`");
}

#[test]
fn a_fit_that_is_not_one_is_said_rather_than_swallowed() {
    // §34, and the reason `Resume::unread` exists: `--fit both` opening a deck
    // fitted by width without a word is the `--sofware` failure again.
    for (line, about) in [
        ("--fit both", "`width`, `height` or `page`"),
        ("--fit", "`width`, `height` or `page`"),
        ("--view sticky", "`keep` or `reset`"),
    ] {
        let read = Resume::parse(&words(line));
        assert_eq!((read.fit, read.keep_view), (None, None), "{line}");
        let notes = Resume::unread(&words(line));
        assert_eq!(notes.len(), 1, "{line}: {notes:?}");
        assert!(notes[0].contains(about), "{line}: {notes:?}");
    }
}

#[test]
fn only_what_a_hand_changed_travels() {
    use stage_runtime::{LeftAt, Overlays};
    let plain = LeftAt {
        slide: 3,
        step: 2,
        overlays: Overlays::default(),
        camera: (1.0, 8.0, 4.5),
        home: (1.0, 8.0, 4.5),
        software: false,
        adapter: None,
        present: false,
        fit: None,
        keep_view: None,
        panes: Vec::new(),
        blends: Vec::new(),
        plots: Vec::new(),
        spotlight: None,
        moved: Vec::new(),
        window: None,
        focused: true,
        fullscreen: false,
        reload: false,
        failed: None,
    };
    // As the deck opens: the line is as short as it always was.
    assert_eq!(plain.arguments(), "--at 3.2");

    let changed = LeftAt { fit: Some(Fit::Page), keep_view: Some(true), ..plain.clone() };
    let line = changed.arguments();
    assert_eq!(line, "--at 3.2 --fit page --view keep");
    let read = Resume::parse(&words(&line));
    assert_eq!((read.fit, read.keep_view), (Some(Fit::Page), Some(true)));

    // Back to width on a deck that opens with the whole page is also a change,
    // and is also said -- or the rebuild would undo it.
    let back = LeftAt { fit: Some(Fit::Width), keep_view: Some(false), ..plain };
    assert_eq!(back.arguments(), "--at 3.2 --fit width --view reset");
}
