//! Arranging a slide by hand (AGENTS.md §58b).
//!
//! `stage/tests/dragging.rs` holds what a move *is*: the offset it reports,
//! the guides it snaps to, the line that comes out. `moving.rs` holds that the
//! picture and the number stay together. This holds the mode they both now
//! happen in, and the things a mode has to get right that a single drag of a
//! single block never asks:
//!
//! - that **nothing moves until it is on**, which is the reverse of how it was;
//! - **which thing a hand takes** when several are under it, and how the one
//!   underneath is reached;
//! - that what is selected is what a drag moves, even from under something;
//! - that the mode takes the drag and gives back the pan, and takes the click
//!   and does not follow the link;
//! - that one gesture can be taken back without taking back the rest;
//! - that a move inside something zoomed goes as far as the hand does;
//! - and that what was moved outlives the window, until the deck says it.

use std::path::Path;

use stage_core::{Abs, Point, Size};
use stage_deck::prelude::*;
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Action, Camera, MovedLook, Overlays, Resume, Session};

fn request() -> FontRequest {
    FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    }
}

fn page() -> stage_doc::Page {
    stage_doc::Page { width: inches(16.0), height: inches(9.0), ..Default::default() }
}

/// A block of an exact size at an exact place, so its edges are round numbers.
fn block(name: &str, dx: f64, dy: f64, w: f64, h: f64) -> Content {
    place(Top + Left)
        .at(inches(dx), inches(dy))
        .body(tag(name, boxed().width(inches(w)).height(inches(h)).fill(Color::WHITE)))
}

/// A session over some slides, with nothing switched on -- or `None` where the
/// deck could not be compiled.
fn plain(slides: &[Slide]) -> Option<Session> {
    let compiled = Compiled::compile_slides(slides, page(), Path::new("."), &request());
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return None;
    }
    let mut session = Session::new(compiled);
    // Viewport the size of the page, so viewport units are page units and a
    // test can name a point in inches.
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    Some(session)
}

/// The same, being arranged.
fn arranging(content: Content) -> Option<Session> {
    let mut session = plain(&[slide(content)])?;
    session.act(&Action::ToggleArrange);
    Some(session)
}

fn at(x: f64, y: f64) -> Point {
    Point::new(Abs::inches(x), Abs::inches(y))
}

fn round(value: Abs) -> f64 {
    (value.to_inches() * 100.0).round() / 100.0 + 0.0
}

/// Where a named object's top-left corner is on the page.
fn corner(session: &Session, name: &str) -> (f64, f64) {
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let id = scene.find(&stage_core::Name::new(name).expect("a name")).expect("the object");
    let bounds = scene.world_bounds(id);
    (round(bounds.min.x), round(bounds.min.y))
}

/// What the deck calls the thing selected.
fn chosen(session: &Session) -> Option<String> {
    let scene = session.deck.slide(session.slide())?;
    stage_runtime::outline::name_placed(scene, session.selection()?)
}

/// A press and a release in one place: what the input layer sends for a click
/// while a slide is being arranged.
fn click(session: &mut Session, here: Point) {
    session.act(&Action::Grab(here));
    session.act(&Action::Drop);
    session.act(&Action::Activate(here));
}

/// A press, a movement and a release: a drag, as the input layer sends one --
/// the movement both as the pan it would otherwise be and as the drag.
fn drag(session: &mut Session, from: Point, to: Point) {
    session.act(&Action::Grab(from));
    session.act(&Action::PanBy { dx: from.x - to.x, dy: from.y - to.y, at: Some(to) });
    session.act(&Action::DragTo(to));
    session.act(&Action::Drop);
}

/// A figure, a panel drawn over its lower half, and a label drawn on the
/// panel: three things under one point, which is what a slide is (§12).
fn layered() -> Content {
    content![
        block("figure", 1.0, 1.0, 6.0, 5.0),
        block("panel", 1.5, 3.5, 5.0, 2.0),
        block("label", 2.0, 4.0, 2.0, 0.6),
        block("apart", 10.0, 1.0, 3.0, 2.0),
    ]
}

// --- nothing moves until it is on --------------------------------------------

#[test]
fn nothing_moves_until_the_slide_is_being_arranged() {
    let Some(mut session) = plain(&[slide(block("figure", 1.0, 2.0, 4.0, 3.0))]) else { return };
    assert!(!session.arranging());

    // The gesture that used to move a figure in any window not started with
    // `--present`.
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.0, 5.0)));
    session.act(&Action::Drop);
    assert_eq!(corner(&session, "figure"), (1.0, 2.0));
    assert!(!session.has_moved_anything());
    assert_eq!(session.selection(), None);
    // And it says where that went, rather than doing nothing in silence.
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("ctrl-e"), "{said}");

    // A nudge likewise, with the pointer on the figure.
    session.act(&Action::Pointer(at(3.0, 3.5)));
    session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    assert_eq!(corner(&session, "figure"), (1.0, 2.0));
    assert!(!session.has_moved_anything());
}

#[test]
fn the_mode_says_that_it_is_on_and_how_to_leave() {
    let Some(mut session) = plain(&[slide(block("figure", 1.0, 2.0, 4.0, 3.0))]) else { return };
    assert_eq!(session.arrangement(), None, "nothing is said while it is off");
    assert!(!session.outlining());

    session.act(&Action::ToggleArrange);
    assert!(session.arranging());
    assert!(session.overlays().arrange);
    let lines = session.arrangement().expect("it says so");
    assert!(lines[0].starts_with("ARRANGING"), "{lines:?}");
    assert!(lines[0].contains("ctrl-e leaves"), "the way out is the first thing said: {lines:?}");
    // Entering it says nothing more: the frame and the list are the answer.
    assert_eq!(session.announcement(), None);

    session.act(&Action::ToggleArrange);
    assert!(!session.arranging());
    assert_eq!(session.arrangement(), None);
}

#[test]
fn the_mode_is_one_of_the_things_presenting_takes_away() {
    // The switch itself and everything behind it.
    for action in [
        Action::ToggleArrange,
        Action::Undo,
        Action::Release,
        Action::Grab(at(1.0, 1.0)),
        Action::DragTo(at(1.0, 1.0)),
        Action::Drop,
        Action::NudgeBy { dx: Abs::ZERO, dy: Abs::ZERO },
    ] {
        assert!(action.is_authoring(), "{action:?} must not be reachable from in front of a room");
    }
    // And a `resume:` line that asks for it is overruled, with the rest.
    let asked = Overlays { arrange: true, ..Overlays::default() };
    assert!(!asked.unless_presenting(true).arrange);
    assert!(asked.unless_presenting(false).arrange);
}

// --- which thing a hand takes -------------------------------------------------

#[test]
fn a_press_takes_what_is_drawn_on_top() {
    let Some(mut session) = arranging(layered()) else { return };

    // On the label, which is over the panel, which is over the figure.
    session.act(&Action::Grab(at(2.5, 4.3)));
    assert_eq!(chosen(&session).as_deref(), Some("label"));
    session.act(&Action::Drop);

    // On the panel, beside the label: the panel, though the figure under it
    // is the bigger thing and the label the smaller.
    session.act(&Action::Grab(at(5.5, 5.0)));
    assert_eq!(chosen(&session).as_deref(), Some("panel"));
    session.act(&Action::Drop);

    // Where only the figure is, the figure.
    session.act(&Action::Grab(at(3.0, 2.0)));
    assert_eq!(chosen(&session).as_deref(), Some("figure"));
    session.act(&Action::Drop);
}

#[test]
fn a_second_click_in_the_same_place_takes_the_one_beneath() {
    let Some(mut session) = arranging(layered()) else { return };
    let here = at(2.5, 4.3);
    let said = |session: &Session| session.arrangement().unwrap_or_default().join("\n");

    click(&mut session, here);
    assert_eq!(chosen(&session).as_deref(), Some("label"));
    assert!(said(&session).contains("1 of 3 here: click again"), "{}", said(&session));

    click(&mut session, here);
    assert_eq!(chosen(&session).as_deref(), Some("panel"));
    assert!(said(&session).contains("2 of 3 here"), "{}", said(&session));

    click(&mut session, here);
    assert_eq!(chosen(&session).as_deref(), Some("figure"));

    // And after the last, round to the top again.
    click(&mut session, here);
    assert_eq!(chosen(&session).as_deref(), Some("label"));

    // Not quite the same place is the same place: a hand asked to click twice
    // in one spot does not, quite.
    click(&mut session, at(2.5 + 3.0 / 72.0, 4.3));
    assert_eq!(chosen(&session).as_deref(), Some("panel"));

    // Somewhere else starts from the top of whatever is there.
    click(&mut session, at(5.5, 5.0));
    assert_eq!(chosen(&session).as_deref(), Some("panel"), "the panel is on top here");
    assert!(said(&session).contains("1 of 2 here"), "{}", said(&session));

    // And where one thing is, there is nothing to say about a way down.
    click(&mut session, at(11.0, 2.0));
    assert_eq!(chosen(&session).as_deref(), Some("apart"));
    assert!(!said(&session).contains(" here:"), "{}", said(&session));
}

#[test]
fn a_drag_that_begins_inside_the_selection_moves_the_selection() {
    // How the thing underneath is moved at all. It is chosen by clicking down
    // to it; from then on a drag that begins inside it is a drag of it,
    // whatever is drawn over it where the hand comes down.
    let Some(mut session) = arranging(layered()) else { return };
    let on_the_label = at(2.5, 4.3);
    click(&mut session, on_the_label);
    click(&mut session, on_the_label);
    click(&mut session, on_the_label);
    assert_eq!(chosen(&session).as_deref(), Some("figure"));

    drag(&mut session, on_the_label, at(3.5, 4.8));
    assert_eq!(corner(&session, "figure"), (2.0, 1.5), "the figure went with the hand");
    assert_eq!(corner(&session, "panel"), (1.5, 3.5), "and what was on top of it stayed");
    assert_eq!(corner(&session, "label"), (2.0, 4.0));

    // A press *outside* what is selected takes what is there instead.
    drag(&mut session, at(11.0, 2.0), at(11.5, 2.0));
    assert_eq!(chosen(&session).as_deref(), Some("apart"));
    assert_eq!(corner(&session, "apart"), (10.5, 1.0));
}

#[test]
fn what_a_step_has_hidden_cannot_be_taken_hold_of() {
    let stepped =
        slide(content![block("claim", 1.0, 1.0, 6.0, 5.0), block("proof", 2.0, 2.0, 2.0, 1.0),])
            .step(show("proof"));
    let Some(mut session) = plain(&[stepped]) else { return };
    session.act(&Action::ToggleArrange);

    // Before the step: `proof` is drawn over `claim` and is not showing, so
    // the hand is on `claim`.
    click(&mut session, at(2.5, 2.5));
    assert_eq!(chosen(&session).as_deref(), Some("claim"));
    assert!(!session.arrangement().unwrap_or_default().join("\n").contains(" here:"));

    // After it, `proof` is what is seen there.
    session.act(&Action::Advance);
    session.tick(std::time::Duration::from_secs(2));
    click(&mut session, at(2.6, 2.6));
    assert_eq!(chosen(&session).as_deref(), Some("proof"));
}

#[test]
fn what_would_be_taken_is_outlined_before_the_button_goes_down() {
    let Some(mut session) = arranging(layered()) else { return };
    click(&mut session, at(11.0, 2.0));
    session.act(&Action::Pointer(at(2.5, 4.3)));

    let survey = session.outline_survey();
    let named = |name: &str| survey.iter().find(|object| object.name == name);
    let apart = named("apart").expect("what is selected is outlined");
    assert!(apart.focused && apart.detail && !apart.pointed, "{apart:?}");
    let label = named("label").expect("and what a press would take");
    assert!(label.pointed && !label.focused && !label.detail, "{label:?}");
    // And nothing else: this is not the bounds overlay.
    assert_eq!(survey.len(), 2, "{survey:?}");

    // With the pointer on what is selected there is only the one.
    session.act(&Action::Pointer(at(11.0, 2.0)));
    assert_eq!(session.outline_survey().len(), 1);
}

// --- the drag, the pan and the click -----------------------------------------

#[test]
fn a_press_on_the_background_is_still_a_pan() {
    let Some(mut session) = arranging(layered()) else { return };
    session.look_at(Camera::new(at(8.0, 4.5), 2.0));
    let before = session.camera();

    // On nothing: the pan the input layer sends is acted on, and the drag it
    // sends with it is not.
    drag(&mut session, at(9.5, 4.0), at(10.5, 4.0));
    assert_ne!(session.camera(), before, "the view went with the hand");
    assert!(!session.has_moved_anything());

    // On something: the other way round.
    let before = session.camera();
    let world = |session: &Session, here: Point| {
        session.camera().world_at(here, Size::new(Abs::inches(16.0), Abs::inches(9.0)))
    };
    // The middle of `apart` is at (11.5, 2) on the page; find it on screen.
    let view = session.camera().view(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    let on_apart = view.apply(at(11.5, 2.0));
    assert!((world(&session, on_apart).x.to_inches() - 11.5).abs() < 1e-9);
    drag(&mut session, on_apart, Point::new(on_apart.x + Abs::inches(1.0), on_apart.y));
    assert_eq!(session.camera(), before, "the view stayed");
    // An inch on the screen at twice is half an inch on the page.
    assert_eq!(corner(&session, "apart"), (10.5, 1.0));
}

#[test]
fn a_click_chooses_and_does_not_follow_a_link() {
    let linked = content![place(Top + Left).at(inches(1.0), inches(1.0)).body(link(
        "https://example.org",
        boxed().width(inches(4.0)).height(inches(2.0)).fill(Color::WHITE)
    )),];
    let Some(mut session) = plain(&[slide(linked)]) else { return };

    // Presenting, a click on it opens it.
    session.act(&Action::Activate(at(2.0, 2.0)));
    assert_eq!(session.take_activated().as_deref(), Some("https://example.org"));

    // Arranging, it picks the thing up: a browser opening every time a linked
    // figure was put down where it was would make the mode unusable on it.
    session.act(&Action::ToggleArrange);
    click(&mut session, at(2.0, 2.0));
    assert_eq!(session.take_activated(), None);
    assert!(session.selection().is_some());
}

#[test]
fn a_click_on_the_background_lets_go_and_one_on_flow_says_why() {
    let flowing = content![
        block("figure", 1.0, 1.0, 4.0, 3.0),
        // Nothing placed this: it is laid out where the slide's flow puts it.
        text("words nobody placed"),
    ];
    let Some(mut session) = arranging(flowing) else { return };
    click(&mut session, at(2.0, 2.0));
    assert!(session.selection().is_some());

    click(&mut session, at(14.0, 8.0));
    assert_eq!(session.selection(), None, "a click on nothing lets go");
    assert_eq!(session.announcement(), None, "and has nothing to explain");

    // Find the flowing words and click on them.
    let scene = session.deck.slide(0).expect("a slide");
    let run = scene.nodes().iter().find(|node| node.text.is_some()).expect("a run of text");
    let middle = scene.world_bounds(run.id).center();
    click(&mut session, middle);
    assert_eq!(session.selection(), None);
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("laid out in flow"), "{said}");
}

#[test]
fn escape_lets_go_of_the_selection_and_leaves_the_view() {
    let Some(mut session) = arranging(layered()) else { return };
    session.look_at(Camera::new(at(4.0, 3.0), 2.0));
    let found = session.camera();
    let view = found.view(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    click(&mut session, view.apply(at(3.0, 2.0)));
    assert!(session.selection().is_some());

    // The top layer comes off, and only it.
    session.act(&Action::ResetCamera);
    assert_eq!(session.selection(), None);
    assert_eq!(session.camera(), found, "the view somebody found is still there");
    assert!(session.arranging(), "and so is the mode: the way out of that is its own key");

    // Again, and it is the view's key as it always was.
    session.act(&Action::ResetCamera);
    session.tick(std::time::Duration::from_secs(2));
    assert_ne!(session.camera(), found);
}

#[test]
fn changing_slide_lets_go_and_keeps_the_list() {
    let Some(mut session) = plain(&[
        slide(block("first", 1.0, 1.0, 3.0, 2.0)),
        slide(block("second", 6.0, 4.0, 3.0, 2.0)),
    ]) else {
        return;
    };
    session.act(&Action::ToggleArrange);
    drag(&mut session, at(2.0, 2.0), at(3.0, 2.5));
    assert!(session.selection().is_some());

    session.act(&Action::NextSlide);
    assert_eq!(session.selection(), None, "what was chosen was chosen on the other slide");
    assert!(session.arranging(), "the mode is a way of working, not a view of a slide");
    let lines = session.arrangement().unwrap_or_default().join("\n");
    assert!(lines.contains("1 moved"), "{lines}");
    assert!(lines.contains("and 1 on other slides"), "{lines}");

    // And an arrow there, with nothing selected, nudges nothing by accident.
    session.act(&Action::PreviousSlide);
    assert_eq!(corner(&session, "first"), (2.0, 1.5));
}

#[test]
fn leaving_the_mode_leaves_what_was_moved_and_says_so() {
    let Some(mut session) = arranging(layered()) else { return };
    drag(&mut session, at(11.0, 2.0), at(12.0, 2.0));
    session.act(&Action::ToggleArrange);

    assert!(!session.arranging());
    assert_eq!(session.selection(), None);
    assert_eq!(corner(&session, "apart"), (11.0, 1.0), "to be looked at without the frame");
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("1 thing is still moved"), "{said}");

    // Putting things back needs no mode: it only ever restores.
    session.act(&Action::Release);
    assert_eq!(corner(&session, "apart"), (10.0, 1.0));
    assert!(!session.has_moved_anything());
}

// --- one gesture taken back ---------------------------------------------------

#[test]
fn undo_takes_back_one_gesture_and_not_the_rest() {
    let Some(mut session) = arranging(layered()) else { return };
    drag(&mut session, at(11.0, 2.0), at(12.0, 2.0));
    drag(&mut session, at(3.0, 2.0), at(3.0, 2.5));
    drag(&mut session, at(12.0, 2.0), at(12.0, 3.0));
    assert_eq!(corner(&session, "apart"), (11.0, 2.0));
    assert_eq!(session.changes().len(), 2);

    session.act(&Action::Undo);
    assert_eq!(corner(&session, "apart"), (11.0, 1.0), "the last drag, and only it");
    assert_eq!(corner(&session, "figure"), (1.0, 1.5));

    session.act(&Action::Undo);
    assert_eq!(corner(&session, "figure"), (1.0, 1.0));
    assert_eq!(session.changes().len(), 1, "back where the deck put it is off the list");

    session.act(&Action::Undo);
    assert_eq!(corner(&session, "apart"), (10.0, 1.0));
    assert!(!session.has_moved_anything());

    session.act(&Action::Undo);
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("nothing to undo"), "{said}");
}

#[test]
fn a_run_of_nudges_is_one_thing_to_undo() {
    let Some(mut session) = arranging(layered()) else { return };
    click(&mut session, at(11.0, 2.0));
    for _ in 0..7 {
        session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    }
    assert_eq!(corner(&session, "apart"), (10.35, 1.0));

    // Holding an arrow down is one act. Taking it back a twentieth of an inch
    // at a time would not be undoing it.
    session.act(&Action::Undo);
    assert_eq!(corner(&session, "apart"), (10.0, 1.0));
    assert!(!session.has_moved_anything());
}

#[test]
fn a_nudge_moves_what_is_selected_wherever_the_pointer_is() {
    let Some(mut session) = arranging(layered()) else { return };
    click(&mut session, at(11.0, 2.0));
    // The pointer goes off to something else -- the list of changes, usually.
    session.act(&Action::Pointer(at(3.0, 2.0)));
    session.act(&Action::NudgeBy { dx: Abs::ZERO, dy: Abs::inches(0.05) });
    assert_eq!(corner(&session, "apart"), (10.0, 1.05));
    assert_eq!(corner(&session, "figure"), (1.0, 1.0));
}

#[test]
fn a_thing_dragged_home_is_not_a_change() {
    let Some(mut session) = arranging(layered()) else { return };
    drag(&mut session, at(11.0, 2.0), at(12.0, 2.5));
    assert_eq!(session.changes().len(), 1);
    drag(&mut session, at(12.0, 2.5), at(11.0, 2.0));
    assert!(session.changes().is_empty(), "nobody should be asked to edit a line into itself");
    assert_eq!(corner(&session, "apart"), (10.0, 1.0));
}

#[test]
fn a_press_that_never_travels_changes_nothing() {
    let Some(mut session) = arranging(layered()) else { return };
    click(&mut session, at(11.0, 2.0));
    assert!(!session.has_moved_anything());
    session.act(&Action::Undo);
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("nothing to undo"), "a click left no step behind: {said}");
}

// --- what the deck would have to say -----------------------------------------

#[test]
fn letting_go_tells_the_terminal_where_and_what() {
    let Some(mut session) = arranging(layered()) else { return };
    session.take_notes();
    drag(&mut session, at(11.0, 2.0), at(11.4, 1.8));
    let notes = session.take_notes().join("\n");
    // The place written in full, with its line and column, so a terminal or
    // an editor makes it a link.
    assert!(notes.contains("moved  "), "{notes}");
    assert!(notes.contains("arranging.rs:"), "{notes}");
    assert!(notes.contains("place(Top + Left).at(inches(10.40), inches(0.80))"), "{notes}");
    assert!(notes.contains("was .at(inches(10.00), inches(1.00)), dx +0.40  dy -0.20"), "{notes}");
}

#[test]
fn a_line_that_wrote_several_things_is_said_to_have() {
    // `block` above is not `#[track_caller]`, so every block reports its line:
    // the case of a helper, which is the case that matters. A number changed
    // there is changed for all four.
    let Some(mut session) = arranging(layered()) else { return };
    drag(&mut session, at(11.0, 2.0), at(11.5, 2.0));
    let changes = session.changes();
    assert_eq!(changes[0].shares, (4, 4));
    let said = changes[0].cautions().join("\n");
    assert!(said.contains("places 4 things on this slide"), "{said}");
    assert!(said.contains("dx +0.50"), "and by how much, which is what to do there: {said}");

    // One with a line of its own is not remarked on.
    let own = content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(boxed().width(inches(2.0)).height(inches(1.0)).fill(Color::WHITE)),
        place(Top + Left)
            .at(inches(5.0), inches(1.0))
            .body(boxed().width(inches(2.0)).height(inches(1.0)).fill(Color::WHITE)),
    ];
    let Some(mut session) = arranging(own) else { return };
    drag(&mut session, at(2.0, 1.5), at(2.5, 1.5));
    let changes = session.changes();
    assert_eq!(changes[0].shares, (1, 1));
    assert!(changes[0].cautions().is_empty(), "{:?}", changes[0].cautions());
    assert_eq!(changes[0].name, "", "and it has no name to be given");
}

#[test]
fn moved_past_the_edge_of_the_page_is_remarked_on() {
    let Some(mut session) = arranging(layered()) else { return };
    // `apart` is three inches wide at ten: its right edge is at thirteen.
    drag(&mut session, at(11.0, 2.0), at(15.0, 2.0));
    let said = session.changes()[0].cautions().join("\n");
    assert!(said.contains("past the page's right edge"), "{said}");
}

// --- inside something zoomed --------------------------------------------------

#[test]
fn inside_a_zoomed_window_a_thing_goes_as_far_as_the_hand() {
    let windowed = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(
            pane("window")
                .width(inches(8.0))
                .height(inches(6.0))
                .body(block("inside", 1.0, 1.0, 2.0, 1.0),),
        ),
    ];
    let Some(mut session) = plain(&[slide(windowed)]) else { return };

    // Twice, about the window's own top-left corner, so the arithmetic below
    // is round: a point at (x, y) in the window is drawn at 1 + 2x, 1 + 2y.
    session.act(&Action::ZoomBy { factor: 2.0, at: at(1.0, 1.0) });
    session.tick(std::time::Duration::from_secs(2));
    assert_eq!(corner(&session, "inside"), (3.0, 3.0), "drawn at twice, from the corner");

    session.act(&Action::ToggleArrange);
    // Take hold of the middle of it and carry it an inch right and half down.
    drag(&mut session, at(5.0, 4.0), at(6.0, 4.5));
    assert_eq!(corner(&session, "inside"), (4.0, 3.5), "it went where the hand went");

    // And the number to type is the *window's*, where that was half as far.
    let change = &session.changes()[0];
    assert_eq!(change.line(), "place(Top + Left).at(inches(1.50), inches(1.25))");
    assert_eq!(change.delta(), "dx +0.50  dy +0.25");

    // A nudge is a round number in the deck and a direction on the page.
    session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    assert_eq!(session.changes()[0].line(), "place(Top + Left).at(inches(1.55), inches(1.25))");
}

// --- outliving the window -----------------------------------------------------

#[test]
fn what_was_moved_comes_back_in_the_window_that_replaces_this_one() {
    let Some(mut before) = arranging(layered()) else { return };
    drag(&mut before, at(11.0, 2.0), at(11.4, 1.8));
    drag(&mut before, at(2.5, 4.3), at(2.5, 4.6));
    let looks = before.moved_looks();
    assert_eq!(looks.len(), 2);

    // Out as the watcher passes it and back as the next window reads it.
    let line: String = looks.iter().map(|look| format!(" --moved {}", look.argument())).collect();
    let arguments: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let heard = Resume::parse(&arguments);
    assert_eq!(heard.moved, looks);
    assert!(Resume::unread(&arguments).is_empty(), "{:?}", Resume::unread(&arguments));

    // The same deck, rebuilt with nothing changed: both are put back, and the
    // list is what it was.
    let Some(mut after) = plain(&[slide(layered())]) else { return };
    assert_eq!(after.rearrange(&heard.moved), 2);
    assert_eq!(corner(&after, "apart"), (10.4, 0.8));
    assert_eq!(corner(&after, "label"), (2.0, 4.3));
    let (was, now) = (before.changes(), after.changes());
    assert_eq!(was.len(), now.len());
    for (a, b) in was.iter().zip(&now) {
        assert_eq!((a.line(), a.was_call()), (b.line(), b.was_call()));
    }
    // And each can still be taken back by itself.
    after.act(&Action::Undo);
    assert_eq!(corner(&after, "label"), (2.0, 4.0));
}

#[test]
fn a_move_the_deck_has_been_edited_to_make_drops_off_the_list() {
    let Some(mut before) = arranging(layered()) else { return };
    drag(&mut before, at(11.0, 2.0), at(11.4, 1.8));
    drag(&mut before, at(2.5, 4.3), at(2.5, 4.6));
    let looks = before.moved_looks();

    // The author changes one line -- `apart` now says what it was dragged to
    // -- and adds a slide in front, so every line and every slide has moved.
    let edited = content![
        block("figure", 1.0, 1.0, 6.0, 5.0),
        block("panel", 1.5, 3.5, 5.0, 2.0),
        block("label", 2.0, 4.0, 2.0, 0.6),
        block("apart", 10.4, 0.8, 3.0, 2.0),
    ];
    let Some(mut after) = plain(&[slide(edited)]) else { return };
    assert_eq!(after.rearrange(&looks), 1, "the one still to do");
    assert_eq!(corner(&after, "apart"), (10.4, 0.8), "where the deck now puts it");
    assert_eq!(corner(&after, "label"), (2.0, 4.3), "and the other, where the hand left it");
    let changes = after.changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].name, "label");
}

#[test]
fn a_move_that_is_not_one_is_ignored_and_said() {
    let arguments: Vec<String> =
        ["--moved", "3,tl,1.0,2.0", "--moved", "1,tl,10.000,1.000,0,10.400,0.800"]
            .iter()
            .map(|argument| (*argument).to_string())
            .collect();
    let heard = Resume::parse(&arguments);
    assert_eq!(heard.moved.len(), 1, "the readable one is read");
    assert_eq!(heard.moved[0], MovedLook::parse("1,tl,10.000,1.000,0,10.400,0.800").unwrap());
    let unread = Resume::unread(&arguments);
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].contains("--moved"), "{unread:?}");
}

#[test]
fn the_mode_travels_on_the_line_a_rebuild_reads() {
    let Some(session) = arranging(layered()) else { return };
    let spoken = session.overlays().arguments();
    assert_eq!(spoken, " --arrange");
    let heard = Resume::parse(&["--arrange".to_string()]);
    assert!(heard.overlays.arrange);

    let Some(mut after) = plain(&[slide(layered())]) else { return };
    after.show(&heard.overlays);
    assert!(after.arranging());
}

// --- the list keeps out of the way --------------------------------------------

#[test]
fn the_list_of_changes_goes_to_the_side_the_hand_is_not_on() {
    let Some(mut session) = arranging(layered()) else { return };
    assert!(!session.list_on_left(), "on the right until there is a reason");

    // Well into the right of the window, where the list is: it moves.
    session.act(&Action::Pointer(at(12.0, 2.0)));
    assert!(session.list_on_left());
    // Back towards the middle, and it stays where it has got to...
    session.act(&Action::Pointer(at(8.0, 2.0)));
    assert!(session.list_on_left(), "a hand near the middle does not send it back and forth");
    // ...until the hand is well into that side too.
    session.act(&Action::Pointer(at(3.0, 2.0)));
    assert!(!session.list_on_left());

    // A drag is a hand as well, though the input layer sends no `Pointer`
    // while a button is down.
    drag(&mut session, at(3.0, 2.0), at(13.0, 2.0));
    assert!(session.list_on_left());

    // The developer overlay has the top-left corner, and keeps it.
    session.act(&Action::ToggleDebug);
    assert!(!session.list_on_left());
    session.act(&Action::ToggleDebug);

    // And with the mode off there is no list to put anywhere.
    session.act(&Action::ToggleArrange);
    assert!(!session.list_on_left());
}

// --- what it costs ------------------------------------------------------------

/// What asking "what is under the pointer?" costs on a figure of many paths.
///
/// Asked on every movement of the pointer while a slide is being arranged, so
/// it is the number that decides whether the mode feels attached to the hand.
/// The tiger is 240 contours, each of which is flattened and tested when its
/// box is under the pointer.
///
/// ```sh
/// cargo test -p stage-runtime --test arranging -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement, not an assertion"]
fn what_asking_what_is_under_the_pointer_costs() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let figures = content![
        place(Top + Left).at(inches(0.8), inches(2.0)).body(image("mars.jpg").width(inches(4.2))),
        place(Top + Left).at(inches(5.6), inches(2.0)).body(
            boxed()
                .fill(Color::WHITE)
                .inset(inches(0.15))
                .body(image("tiger.svg").width(inches(4.0)))
        ),
        place(Top + Left).at(inches(10.6), inches(2.0)).body(image("earth.jpg").width(inches(4.2))),
    ];
    let compiled = Compiled::compile_content(&figures, page(), &assets, &request());
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleArrange);
    let nodes = session.deck.slide(0).map_or(0, |scene| scene.nodes().len());

    // Across the tiger, a new place each time, so nothing is answered twice.
    let mut worst = std::time::Duration::ZERO;
    let mut total = std::time::Duration::ZERO;
    let tries = 200u32;
    for n in 0..tries {
        let along = f64::from(n) / f64::from(tries);
        session.act(&Action::Pointer(at(5.8 + 3.8 * along, 2.3 + 3.4 * along)));
        let began = std::time::Instant::now();
        let survey = session.outline_survey();
        let took = began.elapsed();
        std::hint::black_box(survey);
        worst = worst.max(took);
        total += took;
    }
    println!(
        "{nodes} nodes: asking what is under the pointer takes {:.0} us on average, {:.0} at worst",
        total.as_secs_f64() * 1e6 / f64::from(tries),
        worst.as_secs_f64() * 1e6
    );
}
