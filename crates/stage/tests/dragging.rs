//! Moving a named object with the mouse, and reading off where it went.
//!
//! The last piece of the developer overlay. Finding the right offset by typing
//! a number, rebuilding and looking is slow enough that people stop doing it
//! and settle for nearly right; dragging the thing and reading the number off
//! is not.
//!
//! Nothing here edits the deck — it is a Rust program and its text is the
//! truth. What moves is the scene, until the deck is rebuilt, and what comes
//! out is the line to change.
//!
//! Every session here is **being arranged** (§58b), which is the only time
//! anything can be moved. What the mode itself does -- what a press takes when
//! things overlap, what a click chooses, what happens with it off -- is in
//! `crates/runtime/tests/arranging.rs`.

use stage::prelude::*;
use stage_core::{Abs, Point, Size};
use stage_runtime::{Action, Compiled, FontRequest, Session, outline};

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
            size: Some(pt(40.0)),
            font: Some("Arial".into()),
            ..stage_doc::TextStyle::default()
        },
    }
}

/// A block of an exact size, so its edges are round numbers.
fn block(name: &str, at: impl Into<stage_doc::Align>, dx: f64, dy: f64, w: f64, h: f64) -> Content {
    place(at)
        .at(inches(dx), inches(dy))
        .body(tag(name, boxed().width(inches(w)).height(inches(h)).fill(Color::WHITE)))
}

fn session(content: Content) -> Session {
    let mut session = Session::new(Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    // Viewport the size of the page, so viewport units are page units and a
    // test can name a point in inches.
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    // Being arranged, which is the only time anything can be moved (§58b).
    // `crates/runtime/tests/arranging.rs` has what happens when it is not.
    session.act(&Action::ToggleArrange);
    session
}

/// A session over one slide that has steps.
///
/// The plain [`session`] takes bare content, which cannot carry a step: `.step`
/// hangs off a slide.
fn session_of(slide: impl Into<Slide>) -> Session {
    let slide = slide.into();
    let mut session = Session::new(Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

fn at(x: f64, y: f64) -> Point {
    Point::new(Abs::inches(x), Abs::inches(y))
}

fn round(value: Abs) -> f64 {
    (value.to_inches() * 100.0).round() / 100.0
}

/// The offset of the one named object, as the overlay would report it.
fn offset(session: &Session) -> (f64, f64) {
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let placement = outline::survey(scene)
        .into_iter()
        .find_map(|object| object.placement)
        .expect("a placement");
    (round(placement.offset.0), round(placement.offset.1))
}

/// Dragging changes the offset by exactly how far the pointer went.
#[test]
fn dragging_moves_the_offset_by_the_distance_dragged() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    assert_eq!(offset(&session), (1.0, 2.0));

    // Take hold in the middle of it and move down and right, well clear of
    // anything that could snap.
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    assert_eq!(offset(&session), (4.4, 3.6));
}

/// The anchor stays where it was. Moving the content must not move the point
/// the offset is measured from, or the offset would never change.
#[test]
fn the_anchor_does_not_move_with_the_content() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    let anchor = |session: &Session| {
        let scene = session.deck.slide(session.slide()).expect("a slide");
        let placement =
            outline::survey(scene).into_iter().find_map(|o| o.placement).expect("a placement");
        (round(placement.anchor.x), round(placement.anchor.y))
    };
    let before = anchor(&session);

    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    assert_eq!(anchor(&session), before);
}

/// And the object really moves on screen, not only in the arithmetic.
#[test]
fn the_object_itself_moves() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    let bounds = |session: &Session| {
        let scene = session.deck.slide(session.slide()).expect("a slide");
        let object = outline::survey(scene).into_iter().next().expect("the object");
        (round(object.bounds.min.x), round(object.bounds.min.y))
    };
    assert_eq!(bounds(&session), (1.0, 2.0));

    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    assert_eq!(bounds(&session), (4.4, 3.6));
}

/// A drag snaps to what is already on the slide.
///
/// Dragging a figure until its left edge lines up with another figure's is the
/// thing this is for; eyeballing that to within a point is what the tool exists
/// to replace.
#[test]
fn a_drag_snaps_to_another_object() {
    let mut session = session(content![
        block("upper", Top + Left, 3.0, 0.5, 4.0, 2.0),
        block("lower", Top + Left, 1.0, 5.0, 4.0, 2.0),
    ]);

    // Take the lower one and drag it to *almost* under the upper one: its left
    // edge would land at 2.96, three hundredths shy of the upper's 3.00.
    session.act(&Action::Grab(at(3.0, 6.0)));
    session.act(&Action::DragTo(at(4.96, 6.0)));
    session.act(&Action::Drop);

    let scene = session.deck.slide(session.slide()).expect("a slide");
    let lower = outline::survey(scene)
        .into_iter()
        .find(|object| object.name == "lower")
        .expect("the lower object");
    assert_eq!(round(lower.bounds.min.x), 3.0, "it should have snapped to the upper's left edge");
}

/// It does not snap to its own edges, or it could never move at all.
#[test]
fn an_object_does_not_snap_to_itself() {
    let mut session = session(block("figure", Top + Left, 4.0, 4.0, 3.0, 2.0));
    // A tiny drag, far smaller than the snapping distance. If the object's own
    // edges were guides it would be pulled straight back and go nowhere.
    session.act(&Action::Grab(at(5.5, 5.0)));
    session.act(&Action::DragTo(at(5.53, 5.0)));
    session.act(&Action::Drop);
    assert_ne!(offset(&session), (4.0, 4.0), "it did not move at all");
}

/// Dragging the same thing twice does not compound.
///
/// Every drag is measured from the offset the *deck* gave it, so taking hold
/// again and moving back to where you started returns the original number
/// rather than doubling the first move.
#[test]
fn a_second_drag_starts_from_where_the_deck_put_it() {
    let mut session = session(block("figure", Top + Left, 2.0, 2.0, 3.0, 2.0));

    session.act(&Action::Grab(at(3.5, 3.0)));
    session.act(&Action::DragTo(at(6.5, 3.0)));
    session.act(&Action::Drop);
    assert_eq!(offset(&session), (5.0, 2.0));

    // Hold it where it now is, and put it back where it was.
    session.act(&Action::Grab(at(6.5, 3.0)));
    session.act(&Action::DragTo(at(3.5, 3.0)));
    session.act(&Action::Drop);
    assert_eq!(offset(&session), (2.0, 2.0));
}

/// Shift-`u` puts everything back where the deck put it.
#[test]
fn everything_can_be_put_back() {
    let mut session = session(content![
        block("one", Top + Left, 1.0, 1.0, 2.0, 1.0),
        block("two", Top + Left, 8.0, 5.0, 2.0, 1.0),
    ]);
    assert!(!session.has_moved_anything());

    session.act(&Action::Grab(at(2.0, 1.5)));
    session.act(&Action::DragTo(at(5.4, 3.3)));
    session.act(&Action::Drop);
    session.act(&Action::Grab(at(9.0, 5.5)));
    session.act(&Action::DragTo(at(11.7, 7.4)));
    session.act(&Action::Drop);
    assert!(session.has_moved_anything());

    session.act(&Action::Release);
    assert!(!session.has_moved_anything());

    let scene = session.deck.slide(session.slide()).expect("a slide");
    let mut where_they_are: Vec<(f64, f64)> = outline::survey(scene)
        .into_iter()
        .map(|object| (round(object.bounds.min.x), round(object.bounds.min.y)))
        .collect();
    where_they_are.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(where_they_are, vec![(1.0, 1.0), (8.0, 5.0)]);
}

/// Grabbing empty space says so rather than doing nothing.
#[test]
fn a_press_on_nothing_takes_hold_of_nothing_and_says_nothing() {
    // It used to explain itself, when the button that did it did nothing else.
    // It is the left button now, and a press on the background is the start of
    // a pan: remarking on every one would be remarking on the ordinary.
    let mut session = session(block("figure", Top + Left, 1.0, 1.0, 2.0, 1.0));
    session.act(&Action::Grab(at(12.0, 8.0)));
    session.act(&Action::DragTo(at(13.0, 8.5)));
    session.act(&Action::Drop);
    assert_eq!(session.announcement(), None);
    assert!(!session.has_moved_anything());
    assert_eq!(offset(&session), (1.0, 1.0));
}

/// Letting go says where the thing ended up, in the line you would write.
#[test]
fn letting_go_says_the_new_line() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    // Exactly what `y` would copy, size included: announcing one thing and
    // copying another is worse than either.
    let said = session.announcement().unwrap_or_default().to_string();
    assert_eq!(
        said,
        "place(Top + Left).at(inches(4.40), inches(3.60)).width(inches(4.00)).height(inches(3.00))"
    );
}

/// And `y` copies exactly that.
#[test]
fn the_new_line_can_be_yanked() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    // The pointer is where the drag left it, over the object.
    session.act(&Action::Pointer(at(6.4, 5.1)));
    session.act(&Action::Yank);
    // The size comes with it: `block` states one, and a stated size is a
    // number somebody can edit rather than a measurement.
    assert_eq!(
        session.take_yanked().as_deref(),
        Some(
            "place(Top + Left).at(inches(4.40), inches(3.60)).width(inches(4.00)).height(inches(3.00))"
        )
    );
}

/// A right-anchored object keeps its anchor, so its number stays negative.
///
/// The case that would break if the drag worked on absolute position rather
/// than on the offset: `place(Top + Right)` measures inward, and a figure
/// dragged left should read a *more* negative `dx`.
#[test]
fn a_right_anchored_object_reads_inward() {
    let mut session = session(block("figure", Top + Right, -1.0, 2.0, 4.0, 3.0));
    let (dx, _) = offset(&session);
    assert_eq!(dx, -1.0);

    // Its box runs from 11.0 to 15.0; take hold in the middle and pull left.
    session.act(&Action::Grab(at(13.0, 3.5)));
    session.act(&Action::DragTo(at(11.4, 3.5)));
    session.act(&Action::Drop);

    let (dx, _) = offset(&session);
    assert_eq!(dx, -2.6, "inward from the right edge");
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.starts_with("place(Top + Right)"), "{said}");
}

/// Two slides, each with one named block.
fn two_slides() -> Session {
    let slides = [
        stage_doc::Slide::from(block("first", Top + Left, 1.0, 1.0, 3.0, 2.0)),
        stage_doc::Slide::from(block("second", Top + Left, 6.0, 4.0, 3.0, 2.0)),
    ];
    let mut session = Session::new(Compiled::compile_slides(
        &slides,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleArrange);
    session
}

/// A drag on one slide is put back on that slide, not on whichever is showing.
///
/// A `NodeId` is a handle into *one* scene, and generations make a foreign one
/// a silent wrong answer rather than a miss — so shift-`u` from another slide would
/// have moved something nobody touched.
#[test]
fn putting_back_finds_the_slide_it_was_moved_on() {
    let mut session = two_slides();

    // Move something on slide one.
    session.act(&Action::Grab(at(2.5, 2.0)));
    session.act(&Action::DragTo(at(5.9, 3.8)));
    session.act(&Action::Drop);
    assert!(session.has_moved_anything());

    // Walk to slide two and put everything back from there.
    session.act(&Action::NextSlide);
    assert_eq!(session.slide(), 1);
    session.act(&Action::Release);
    assert!(!session.has_moved_anything());

    // Slide two is untouched...
    let second = session.deck.slide(1).expect("the second slide");
    let object = outline::survey(second).into_iter().next().expect("the object");
    assert_eq!((round(object.bounds.min.x), round(object.bounds.min.y)), (6.0, 4.0));

    // ...and slide one is back where the deck put it.
    let first = session.deck.slide(0).expect("the first slide");
    let object = outline::survey(first).into_iter().next().expect("the object");
    assert_eq!((round(object.bounds.min.x), round(object.bounds.min.y)), (1.0, 1.0));
}

/// Changing slides mid-drag ends the drag rather than moving something else.
#[test]
fn a_drag_does_not_outlive_its_slide() {
    let mut session = two_slides();

    session.act(&Action::Grab(at(2.5, 2.0)));
    session.act(&Action::NextSlide);
    session.act(&Action::DragTo(at(9.0, 8.0)));
    session.act(&Action::Drop);

    let second = session.deck.slide(1).expect("the second slide");
    let object = outline::survey(second).into_iter().next().expect("the object");
    assert_eq!((round(object.bounds.min.x), round(object.bounds.min.y)), (6.0, 4.0));
}

/// A placement the deck never named can still be moved.
///
/// Every `place(..)` leaves a placement in the scene, and a heading or a page
/// number is exactly the sort of thing whose offset gets fiddled with. Having
/// to `tag` it first, rebuild, and only then be able to nudge it is a step
/// nobody should have to take.
#[test]
fn an_unnamed_placement_can_be_dragged() {
    let mut session = session(
        place(Top + Left)
            .at(inches(1.0), inches(2.0))
            .body(boxed().width(inches(4.0)).height(inches(3.0)).fill(Color::WHITE)),
    );
    // Nothing is named, so the bounds overlay on its own shows nothing.
    let scene = session.deck.slide(0).expect("a slide");
    assert!(outline::survey(scene).is_empty());

    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    // Exactly what `y` would copy, size included: announcing one thing and
    // copying another is worse than either.
    let said = session.announcement().unwrap_or_default().to_string();
    assert_eq!(
        said,
        "place(Top + Left).at(inches(4.40), inches(3.60)).width(inches(4.00)).height(inches(3.00))"
    );
}

/// And pointing at one outlines it, with the line that wrote it for a name.
#[test]
fn an_unnamed_placement_is_outlined_when_pointed_at() {
    let mut session = session(
        place(Top + Left)
            .at(inches(1.0), inches(2.0))
            .body(boxed().width(inches(4.0)).height(inches(3.0)).fill(Color::WHITE)),
    );
    session.act(&Action::ToggleBounds);
    assert!(session.outlines().is_none(), "nothing named and nothing pointed at");

    session.act(&Action::Pointer(at(3.0, 3.5)));
    let scene = session.outlines().expect("the thing under the pointer");
    let words: String = scene
        .nodes()
        .iter()
        .filter_map(|node| node.text.as_ref().map(|run| run.text.clone()))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(words.contains("place(Top + Left).at(inches(1.00), inches(2.00))"), "{words}");
    // The file and line stand in for a name it does not have.
    assert!(words.contains("dragging.rs:"), "{words}");
}

/// Pointing at a *named* object still outlines it once, not twice.
#[test]
fn a_named_object_under_the_pointer_is_not_drawn_twice() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::ToggleBounds);
    session.act(&Action::Pointer(at(3.0, 3.5)));

    let scene = session.outlines().expect("an outline");
    let words: Vec<String> = scene
        .nodes()
        .iter()
        .filter_map(|node| node.text.as_ref().map(|run| run.text.clone()))
        .collect();
    // Its name once, not once for the survey and again for the pointer.
    assert_eq!(words.iter().filter(|word| *word == "figure").count(), 1, "{words:?}");
    // And its expression once, because it is the thing being pointed at.
    assert_eq!(words.iter().filter(|word| word.starts_with("place(")).count(), 1, "{words:?}");
}

/// Shift-Y copies every object moved, with the line that wrote each.
///
/// Nudging one thing and rebuilding is the small loop; nudging three and then
/// rebuilding once is the loop people are actually in, and copying them one at
/// a time means going back to the window twice more.
#[test]
fn everything_moved_can_be_copied_at_once() {
    let mut session = session(content![
        block("one", Top + Left, 1.0, 1.0, 2.0, 1.0),
        block("two", Top + Left, 8.0, 5.0, 2.0, 1.0),
    ]);

    session.act(&Action::Yank);
    // Nothing has been moved and nothing is under the pointer.
    assert!(session.take_yanked().is_none());

    session.act(&Action::Grab(at(2.0, 1.5)));
    session.act(&Action::DragTo(at(5.4, 3.3)));
    session.act(&Action::Drop);
    session.act(&Action::Grab(at(9.0, 5.5)));
    session.act(&Action::DragTo(at(11.7, 7.4)));
    session.act(&Action::Drop);

    session.act(&Action::YankAll);
    let copied = session.take_yanked().expect("both of them");
    // Each is a place, what it should now say, what it said, and anything to
    // know before changing it.
    let entries: Vec<&str> = copied.split("\ncrates").collect();
    assert_eq!(entries.len(), 2, "{copied}");
    let lines: Vec<&str> = entries[0].lines().collect();

    // The place first, written so that an editor can open it, and the name.
    assert!(lines[0].contains("dragging.rs:"), "{}", lines[0]);
    assert!(lines[0].ends_with("   one"), "{}", lines[0]);
    // What the line should now say, and under it what it said and how far
    // that is.
    // Only the `place(..)`: the size the deck states is on the box inside
    // it, which is another call and has not changed.
    assert_eq!(lines[1].trim(), "place(Top + Left).at(inches(4.40), inches(2.80))");
    assert_eq!(lines[2].trim(), "was .at(inches(1.00), inches(1.00))   dx +3.40  dy +1.80");

    // And the thing this file would have got wrong without being told: both
    // blocks come from `block`, which is not `#[track_caller]`, so both report
    // its line. Changing the number there moves the pair.
    assert!(lines[3].contains("that line places 2 things on this slide"), "{}", lines[3]);

    // In the order they were moved, which is the order they were thought about.
    assert!(entries[1].contains("   two"), "{}", entries[1]);
    assert!(entries[1].contains(".at(inches(10.70), inches(6.90))"), "{}", entries[1]);
}

/// With nothing moved it says so rather than doing nothing.
#[test]
fn copying_everything_moved_when_nothing_was_says_so() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::YankAll);
    assert!(session.take_yanked().is_none());
    assert!(session.announcement().is_some_and(|a| a.contains("nothing has been moved")));
}

/// Dragging an object's right edge chooses a width without resizing anything.
///
/// A width is a layout *input*, and re-laying a slide out is a compile step
/// this runtime does not have. A figure that appeared to reflow here would be
/// showing something a rebuild might not produce, which is the one thing the
/// overlay must never do. So what a resize drag produces is a ghost outline and
/// a number to type.
#[test]
fn dragging_an_edge_proposes_a_width_and_moves_nothing() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    let before = offset(&session);
    // Chosen first: the handles belong to what is selected, and are drawn
    // only on it (§58b).
    session.act(&Action::Activate(at(3.0, 3.5)));

    // The right edge is at 5.0; take hold of it and pull out to 6.35.
    session.act(&Action::Grab(at(5.0, 3.5)));
    session.act(&Action::DragTo(at(6.35, 3.5)));

    let (ghost, call) = session.proposal().expect("a size being chosen");
    assert_eq!(call, ".width(inches(5.35)).height(inches(3.00))");
    assert_eq!(round(ghost.max.x - ghost.min.x), 5.35);

    // And nothing moved: the offset is what it was, and so is the object.
    assert_eq!(offset(&session), before);
    let scene = session.deck.slide(0).expect("a slide");
    let object = outline::survey(scene).into_iter().next().expect("the object");
    assert_eq!(round(object.bounds.width()), 4.0, "the figure itself must not resize");
}

/// The bottom edge chooses a height, and the other axis comes with it.
#[test]
fn dragging_the_bottom_edge_proposes_a_height() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Chosen first: the handles belong to what is selected, and are drawn
    // only on it (§58b).
    session.act(&Action::Activate(at(3.0, 3.5)));
    session.act(&Action::Grab(at(3.0, 5.0)));
    session.act(&Action::DragTo(at(3.0, 6.25)));

    let (_, call) = session.proposal().expect("a size being chosen");
    assert_eq!(call, ".width(inches(4.00)).height(inches(4.25))");
}

/// Pressing away from an edge still moves it.
#[test]
fn pressing_inside_still_moves() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.4, 5.1)));
    session.act(&Action::Drop);

    assert!(session.proposal().is_none(), "a move is not a resize");
    assert_eq!(offset(&session), (4.4, 3.6));
}

/// Letting go says the number, and `y` copies it.
#[test]
fn a_chosen_size_can_be_yanked() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Chosen first: the handles belong to what is selected, and are drawn
    // only on it (§58b).
    session.act(&Action::Activate(at(3.0, 3.5)));
    session.act(&Action::Grab(at(5.0, 3.5)));
    session.act(&Action::DragTo(at(6.35, 3.5)));
    session.act(&Action::Drop);

    let said = session.announcement().unwrap_or_default().to_string();
    assert_eq!(said, ".width(inches(5.35)).height(inches(3.00))");

    session.act(&Action::Yank);
    assert_eq!(session.take_yanked().as_deref(), Some(".width(inches(5.35)).height(inches(3.00))"));
}

/// An edge is a handle only on what has been chosen.
///
/// It resized whatever it happened to belong to, which made every press near
/// any edge a gamble on whether the thing would move or grow a ghost. The
/// handles are drawn on the selection and nowhere else, so that is where they
/// are.
#[test]
fn the_edge_of_something_not_chosen_is_not_a_handle() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Just inside the right edge of a figure nobody has clicked.
    session.act(&Action::Grab(at(4.95, 3.5)));
    session.act(&Action::DragTo(at(6.3, 3.5)));
    session.act(&Action::Drop);
    assert!(session.proposal().is_none(), "it was moved, not sized");
    assert_eq!(offset(&session), (2.35, 2.0));
}

/// Something with no stated size has no handle: there is no number to change.
#[test]
fn an_object_with_no_stated_size_is_only_moved() {
    let mut session = session(
        place(Top + Left).at(inches(1.0), inches(2.0)).body(tag("caption", text("some words"))),
    );
    let scene = session.deck.slide(0).expect("a slide");
    let object = outline::survey(scene).into_iter().next().expect("the object");
    let (right, middle) = (object.bounds.max.x, (object.bounds.min.y + object.bounds.max.y) / 2.0);

    session.act(&Action::Grab(Point::new(right, middle)));
    session.act(&Action::DragTo(Point::new(right + Abs::inches(1.0), middle)));
    assert!(session.proposal().is_none(), "nothing states a width, so nothing can choose one");
}

/// A click dismisses a standing proposal, like a measurement.
#[test]
fn a_click_dismisses_a_chosen_size() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Chosen first: the handles belong to what is selected, and are drawn
    // only on it (§58b).
    session.act(&Action::Activate(at(3.0, 3.5)));
    session.act(&Action::Grab(at(5.0, 3.5)));
    session.act(&Action::DragTo(at(6.35, 3.5)));
    session.act(&Action::Drop);
    assert!(session.proposal().is_some());

    session.act(&Action::Activate(at(12.0, 8.0)));
    assert!(session.proposal().is_none());
}

/// Shift-`u` clears a chosen size as well as the moves.
///
/// It says "put everything back", and leaving a ghost on screen afterwards
/// would be a key that half did what it says.
#[test]
fn putting_back_also_clears_a_chosen_size() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Chosen first: the handles belong to what is selected, and are drawn
    // only on it (§58b).
    session.act(&Action::Activate(at(3.0, 3.5)));
    session.act(&Action::Grab(at(5.0, 3.5)));
    session.act(&Action::DragTo(at(6.35, 3.5)));
    session.act(&Action::Drop);
    assert!(session.proposal().is_some());

    session.act(&Action::Release);
    assert!(session.proposal().is_none());
}

/// The overlay says what the audit found about the slide being looked at.
///
/// The audit's whole subject is mistakes whose symptom is an *absence*, which
/// is the situation somebody is in when they turn the overlay on: looking at a
/// slide, wondering where the figure went.
#[test]
fn the_overlay_reports_what_the_audit_found_here() {
    let wrong = session(
        place(Top + Left)
            .at(inches(-9.0), inches(1.0))
            .body(boxed().width(inches(3.0)).height(inches(2.0)).fill(Color::WHITE)),
    );
    let lines = stage_runtime::debug::report(&wrong, Some(60.0), Some(0.016), SOFTWARE).join(
        "
",
    );
    assert!(lines.contains("off the left edge"), "{lines}");

    // And a slide with nothing wrong says nothing about it.
    let clean = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    let lines = stage_runtime::debug::report(&clean, Some(60.0), Some(0.016), SOFTWARE).join(
        "
",
    );
    assert!(!lines.contains("off the"), "{lines}");
}

/// A drag that snaps shows the line it snapped to.
///
/// Snapping was invisible: an object stopped where a guide was and nothing said
/// which one, so the number it landed on looked arbitrary rather than chosen.
#[test]
fn a_snapping_drag_shows_what_it_lined_up_with() {
    let mut session = session(content![
        block("upper", Top + Left, 3.0, 0.5, 4.0, 2.0),
        block("lower", Top + Left, 1.0, 5.0, 4.0, 2.0),
    ]);
    assert!(session.snapped_guides().is_empty(), "nothing is being dragged yet");

    // Drag the lower one to *almost* under the upper one.
    session.act(&Action::Grab(at(3.0, 6.0)));
    session.act(&Action::DragTo(at(4.96, 6.0)));

    let guides = session.snapped_guides();
    assert_eq!(guides.len(), 1, "{guides:?}");
    assert_eq!(guides[0].2, "upper left", "it should name what it lined up with");
    assert_eq!(round(guides[0].1), 3.0);
    let scene = session.guide_scene().expect("and draw it");
    let shapes =
        scene.nodes().iter().filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_))).count();
    let words: Vec<String> =
        scene.nodes().iter().filter_map(|n| n.text.as_ref().map(|r| r.text.clone())).collect();
    assert!(shapes > 0, "the guide line itself: {shapes} shapes, words {words:?}");
    assert!(words.iter().any(|w| w == "upper"), "and its name: {words:?}");

    // And they go with the hand: a line left on screen afterwards would be one
    // nobody can get rid of.
    session.act(&Action::Drop);
    assert!(session.snapped_guides().is_empty());
    assert!(session.guide_scene().is_none());
}

/// A drag in open space shows none.
#[test]
fn a_drag_that_snaps_to_nothing_shows_nothing() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(6.43, 5.17)));
    assert!(session.snapped_guides().is_empty(), "{:?}", session.snapped_guides());
}

/// A measuring drag shows them too, and lets go of them when it ends.
#[test]
fn a_measurement_shows_what_each_end_snapped_to() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // The page's left edge, and the figure's left edge a hair away.
    session.act(&Action::MeasureFrom(at(0.02, 3.1)));
    session.act(&Action::MeasureTo(at(1.03, 3.1)));

    let guides = session.snapped_guides();
    assert!(!guides.is_empty(), "an end that snapped should show its line");
    assert!(guides.iter().any(|(_, _, what)| what == "figure left"), "{guides:?}");

    // The measurement stays after the button comes up; the guides do not.
    session.act(&Action::ClearGuides);
    assert!(session.ruler().is_some(), "the measurement is the answer and stays");
    assert!(session.snapped_guides().is_empty(), "the guides were an aid to aiming");
}

/// With the grid showing, its lines are snap targets too.
///
/// The two tools compose: with the grid up, half an inch is a place you can
/// land on, which is what a grid is for in every other program that has one.
#[test]
fn a_drag_snaps_to_the_grid_when_the_grid_is_showing() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));

    // Without the grid: a nudge to 3.04 stays at 3.04, because nothing is there.
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(5.04, 3.5)));
    session.act(&Action::Drop);
    assert_eq!(offset(&session).0, 3.04);
    session.act(&Action::Release);

    // With it: the same nudge lands on the inch, and says so.
    session.act(&Action::ToggleGrid);
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(5.04, 3.5)));
    let guides = session.snapped_guides();
    assert!(guides.iter().any(|(_, _, what)| what.ends_with(" in")), "{guides:?}");
    session.act(&Action::Drop);
    assert_eq!(offset(&session).0, 3.0, "it should have landed on the inch");
}

/// With the page's edge alone -- `shift-B` twice -- there are no lines to land
/// on, so nothing snaps to them.
#[test]
fn a_drag_does_not_snap_to_grid_lines_that_are_not_drawn() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::ToggleGrid);
    session.act(&Action::ToggleGrid);
    session.act(&Action::Grab(at(3.0, 3.5)));
    session.act(&Action::DragTo(at(5.04, 3.5)));
    let guides = session.snapped_guides();
    assert!(!guides.iter().any(|(_, _, what)| what.ends_with(" in")), "{guides:?}");
    session.act(&Action::Drop);
    assert_eq!(offset(&session).0, 3.04, "nothing is drawn there to land on");
}

/// An object's edge beats a grid line when both are the same distance away.
///
/// Lining up with the figure above is a stronger intention than landing on a
/// round number, and the two coincide often enough for it to matter.
#[test]
fn an_object_edge_wins_a_tie_against_a_grid_line() {
    let mut session = session(content![
        // Its left edge is at exactly 5.0, where a grid line also is.
        block("upper", Top + Left, 5.0, 0.5, 3.0, 1.5),
        block("lower", Top + Left, 1.0, 5.0, 3.0, 1.5),
    ]);
    session.act(&Action::ToggleGrid);
    session.act(&Action::Grab(at(2.0, 5.5)));
    session.act(&Action::DragTo(at(6.03, 5.5)));

    // The horizontal one is the tie: `upper left` and `5 in` are both at 5.0.
    // (The vertical axis also snaps, to the grid line the lower block already
    // sits on, which is not what this is about.)
    let guides = session.snapped_guides();
    let horizontal = guides
        .iter()
        .find(|(axis, _, _)| *axis == stage_runtime::outline::Axis::X)
        .expect("something to snap to horizontally");
    assert_eq!(horizontal.2, "upper left", "the object, not `5 in`: {guides:?}");
}

// --- nudging ---------------------------------------------------------------
//
// The complement to dragging. A hand is right for "somewhere over there" and
// hopeless for "a tenth of an inch left", which is most of what moving a thing
// on a slide actually is.

/// A nudge moves by exactly its step, and lands on a number somebody would type.
#[test]
fn a_nudge_moves_by_its_step() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Pointer(at(3.0, 3.5)));

    let step = Abs::inches(0.05);
    session.act(&Action::NudgeBy { dx: step, dy: Abs::ZERO });
    assert_eq!(offset(&session), (1.05, 2.0));

    session.act(&Action::NudgeBy { dx: Abs::ZERO, dy: -step });
    assert_eq!(offset(&session), (1.05, 1.95));
}

/// Repeated nudges accumulate rather than each measuring from the deck.
///
/// The bug this guards is the one dragging had: keeping only the deck's
/// original offset and adding to *that* makes every press after the first a
/// no-op, and the object sits one step away however long the key is held.
#[test]
fn nudges_accumulate() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Pointer(at(3.0, 3.5)));
    for _ in 0..8 {
        session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    }
    assert_eq!(offset(&session), (1.4, 2.0));
}

/// A nudge is a move, so shift-`u` puts it back and `y` reports it.
///
/// This is the whole reason it goes through the same list as a drag: a gesture
/// that could not be undone or copied out would be a different feature wearing
/// the same name.
#[test]
fn a_nudge_is_undone_and_reported_like_a_drag() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::Pointer(at(3.0, 3.5)));
    session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::inches(0.05) });

    session.act(&Action::YankAll);
    let reported = session.take_yanked().expect("a moved object to report");
    assert!(reported.contains("1.05"), "{reported}");
    assert!(reported.contains("2.05"), "{reported}");

    session.act(&Action::Release);
    assert_eq!(offset(&session), (1.0, 2.0), "shift-`u` puts a nudge back like any other move");
}

/// With no pointer, the nudge follows whatever `Tab` framed.
///
/// One rule for the mouse and the keyboard: what moves is what is lit up.
#[test]
fn without_a_pointer_a_nudge_follows_the_focused_object() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    session.act(&Action::FocusNext);
    assert_eq!(session.attention(), Some("figure"), "Tab framed it");

    session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });
    assert_eq!(offset(&session), (1.05, 2.0));
}

/// And with neither, it says so rather than doing nothing quietly.
#[test]
fn a_nudge_with_nothing_to_move_says_so() {
    let mut session = session(block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0));
    // Pointer well away from the block, and nothing focused.
    session.act(&Action::Pointer(at(14.0, 8.0)));
    session.act(&Action::NudgeBy { dx: Abs::inches(0.05), dy: Abs::ZERO });

    assert_eq!(offset(&session), (1.0, 2.0), "nothing moved");
    let said = session.announcement().unwrap_or_default();
    assert!(said.contains("nothing to nudge"), "{said:?}");
}

/// A nudge does not snap.
///
/// A drag does, because a hand cannot land on an edge. A nudge is the gesture
/// for when snapping is exactly what you do not want, and if both jumped to the
/// same edge there would be no way to say "a hair off it".
#[test]
fn a_nudge_does_not_snap_to_a_guide() {
    let mut session = session(content![
        block("figure", Top + Left, 1.0, 2.0, 4.0, 3.0),
        block("other", Top + Left, 6.0, 2.0, 4.0, 3.0),
    ]);
    session.act(&Action::Pointer(at(3.0, 3.5)));
    // One step from lining its top edge up with the other block's, which a drag
    // would snap to.
    session.act(&Action::NudgeBy { dx: Abs::ZERO, dy: Abs::inches(0.05) });
    assert_eq!(offset(&session), (1.0, 2.05), "it went where it was told, not to the edge");
}

// --- when, as well as where -------------------------------------------------

/// The words the overlay would draw for the object under the pointer.
fn overlay_words(session: &Session) -> String {
    let scene = session.outlines().expect("something to outline");
    scene
        .nodes()
        .iter()
        .filter_map(|node| node.text.as_ref().map(|run| run.text.clone()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A stepped object says which steps it is in.
///
/// "Which step does this appear at?" was otherwise answered by stepping through
/// and watching, which is exactly the guess-and-look loop the rest of the
/// overlay replaces.
#[test]
fn the_overlay_says_which_steps_an_object_lives_in() {
    let mut session = session_of(
        slide(content![
            block("claim", Top + Left, 1.0, 2.0, 4.0, 3.0),
            block("proof", Top + Left, 7.0, 2.0, 4.0, 3.0),
        ])
        .step(show("proof"))
        .step(whole_slide().dim("claim", 0.4)),
    );
    // Two steps, three states: a slide starts in the state it was laid out in,
    // and each `.step` adds one after it.
    assert_eq!(session.states(), 3);

    session.act(&Action::ToggleBounds);
    session.act(&Action::Pointer(at(9.0, 3.5)));

    let words = overlay_words(&session);
    assert!(words.contains("steps: hidden 1, shown 2-3"), "{words}");

    // And the other one, whose story is the opposite.
    session.act(&Action::Pointer(at(3.0, 3.5)));
    let words = overlay_words(&session);
    assert!(words.contains("steps: shown 1-2, dim 3"), "{words}");
}

/// An object no step touches says nothing about steps.
#[test]
fn an_untouched_object_gets_no_step_phrase() {
    let mut session = session_of(
        slide(content![
            block("claim", Top + Left, 1.0, 2.0, 4.0, 3.0),
            block("fixed", Top + Left, 7.0, 2.0, 4.0, 3.0),
        ])
        .step(whole_slide().dim("claim", 0.4)),
    );
    session.act(&Action::ToggleBounds);
    session.act(&Action::Pointer(at(9.0, 3.5)));

    let words = overlay_words(&session);
    assert!(words.contains("place(Top + Left)"), "the object is outlined at all: {words}");
    assert!(!words.contains("steps:"), "nothing changes about it, so nothing is said: {words}");
}

/// The longest label the overlay can produce still fits on one line.
///
/// `overlay_on_real_decks::no_label_wraps` checks every label on ninety real
/// slides, but sets no pointer — and the two longest labels there are, the
/// source expression and the step phrase, are drawn only for the object being
/// pointed at. Together they run to about a hundred and thirty characters,
/// which at sixteen points is fourteen inches. On one line they would wrap for
/// anything not placed hard against the left edge, which is why they are two.
#[test]
fn the_longest_overlay_label_does_not_wrap() {
    let mut session = session_of(
        slide(content![
            block("claim", Top + Left, 1.0, 2.0, 4.0, 3.0),
            block("proof", Top + Left, 7.0, 2.0, 4.0, 3.0),
        ])
        .step(show("proof"))
        .step(whole_slide().dim("claim", 0.4)),
    );
    session.act(&Action::ToggleBounds);
    // Well to the right, where a label has least room to lay out in.
    session.act(&Action::Pointer(at(9.0, 3.5)));

    let scene = session.outlines().expect("something to outline");
    let mut checked = 0;
    for node in scene.nodes().iter().filter(|node| node.placement.is_some()) {
        let bounds = scene.world_bounds(node.id);
        if bounds.width() <= Abs::ZERO {
            continue;
        }
        checked += 1;
        // Sixteen-point type on a plate is about 24 pt for one line; two would
        // be past 40.
        assert!(
            bounds.height() <= Abs::pt(34.0),
            "a label is {:.0} pt tall, so it wrapped",
            bounds.height().to_pt(),
        );
    }
    assert!(checked > 3, "only {checked} label(s) were checked");
}
