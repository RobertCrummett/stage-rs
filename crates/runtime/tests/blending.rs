//! Dissolving between two co-registered pictures (§19c).
//!
//! Two ways to drive one thing, and the whole design rests on them agreeing:
//! a **step** says which layer a state shows, and the presenter's **hand**
//! scrubs it with shift-wheel. This file asserts what each does, what happens
//! when they disagree, and what a handout ends up containing.
//!
//! Everything is read back as the layers' visibility and opacity, because that
//! is where a mix lives — there is no second copy of it to assert against, and
//! that is deliberate (`crates/runtime/src/blends.rs`).
//!
//! No fonts and no figures: the layers are boxes of stated size. A blend is
//! about registration and opacity, neither of which needs a picture.

use std::path::PathBuf;
use std::time::Duration;

use stage_core::{Abs, Color, Point, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Action, Session};
use stage_scene::Scene;

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

/// A square of a stated size, standing in for a figure.
fn panel(side: f64, fill: Color) -> Content {
    boxed().width(inches(side)).height(inches(side)).fill(fill).body(content![])
}

/// The two-layer blend every test here is about, placed away from the edges.
fn field() -> Content {
    place(Top + Left).at(inches(2.0), inches(1.0)).body(
        blend("field")
            .layer("topography", panel(6.0, Color::WHITE))
            .layer("gravity", panel(6.0, hex("#F6906D"))),
    )
}

fn compiled(slides: Vec<Slide>) -> Compiled {
    Compiled::compile_slides(&slides, page(), &root(), &FontRequest::default())
}

fn session(slides: Vec<Slide>) -> Session {
    let mut compiled = compiled(slides);
    compiled.finish_loading();
    let mut session = Session::new(compiled);
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

/// How much of each layer is on screen, bottom first.
///
/// A hidden layer is nothing, whatever opacity it happens to be carrying: a
/// fade-out ends at zero opacity *and* hidden, and a state that never animated
/// leaves the opacity it started with. The two look identical to a room, so
/// asserting on the opacity of a hidden node would be asserting on which route
/// the layer took rather than on where it arrived.
fn layers(scene: &Scene, name: &str) -> Vec<f32> {
    let id = scene.find(&stage_core::Name::new(name).expect("a name")).expect("the blend");
    let node = scene.get(id).expect("the blend node");
    node.children
        .iter()
        .map(|child| {
            let layer = scene.get(*child).expect("a layer");
            if layer.visible { layer.opacity } else { 0.0 }
        })
        .collect()
}

fn showing(session: &Session, name: &str) -> Vec<f32> {
    layers(session.deck.slide(session.slide()).expect("a slide"), name)
}

/// Runs every animation to the end, as a presenter waiting a moment would.
fn settle(session: &mut Session) {
    for _ in 0..200 {
        if !session.tick(Duration::from_millis(16)) {
            break;
        }
    }
}

// --- what a step does --------------------------------------------------------

#[test]
fn a_step_about_something_else_after_a_dissolve_back_leaves_the_layer_hidden() {
    // Found by recording the blend example: `blend_to("topography")` after
    // `blend_to("gravity")` ends with the gravity layer hidden at opacity zero,
    // the next state -- `whole_slide()`, which names no blend -- records that
    // layer as hidden at opacity one, and the fade between the two showed the
    // gravity map in full for a third of a second and hid it again. A hidden
    // layer must stay hidden through a step that has nothing to do with it.
    let mut session = session(vec![
        slide(field())
            .step(blend_to("field", "gravity"))
            .step(blend_to("field", "topography"))
            .step(whole_slide()),
    ]);
    session.act(&Action::Advance);
    settle(&mut session);
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
    session.act(&Action::Advance);
    // Every frame of the step, not only the end of it.
    for _ in 0..40 {
        session.tick(Duration::from_millis(16));
        assert_eq!(showing(&session, "field"), [1.0, 0.0], "gravity showed mid-step");
    }
}

#[test]
fn a_step_dissolves_to_a_named_layer() {
    let mut session = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
    session.act(&Action::Advance);
    settle(&mut session);
    // The layer below stays opaque under the one above: that is what makes the
    // dissolve pass through no background at all.
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
}

#[test]
fn stepping_back_returns_to_the_mix_the_earlier_state_named() {
    // Each state carries the final value of everything it touches, so going
    // back is the same operation as going forward — including for a blend,
    // whose mix is several nodes rather than one.
    let mut session = session(vec![
        slide(field()).step(blend_to("field", "gravity")).step(blend_to("field", "topography")),
    ]);
    for _ in 0..2 {
        session.act(&Action::Advance);
        settle(&mut session);
    }
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
    session.act(&Action::Retreat);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
    session.act(&Action::Retreat);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
}

#[test]
fn a_step_can_hold_a_mix_part_way() {
    let mut session = session(vec![slide(field()).step(blend_to("field", 0.4))]);
    session.act(&Action::Advance);
    settle(&mut session);
    let showing = showing(&session, "field");
    assert_eq!(showing[0], 1.0);
    assert!((showing[1] - 0.4).abs() < 1e-6, "{showing:?}");
}

#[test]
fn a_dissolve_never_lets_the_page_show_through() {
    // The property the whole mix rule exists for, asserted on the frames a
    // presenter would actually see rather than on the endpoints.
    let mut session = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    session.act(&Action::Advance);
    for _ in 0..200 {
        let showing = showing(&session, "field");
        let through: f32 = showing.iter().map(|a| 1.0 - a).product();
        assert!(through <= 1e-6, "{through} of the page shows through: {showing:?}");
        if !session.tick(Duration::from_millis(16)) {
            break;
        }
    }
}

// --- what the hand does ------------------------------------------------------

/// A viewport point over the middle of `field()`, which spans 2..8 inches.
fn over_the_map() -> Point {
    Point::new(Abs::inches(5.0), Abs::inches(4.0))
}

#[test]
fn shift_wheel_scrubs_the_blend_under_the_pointer() {
    let mut session = session(vec![slide(field())]);
    session.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
    settle(&mut session);
    let showing = showing(&session, "field");
    // A fifth of a layer per notch.
    assert!((showing[1] - 0.2).abs() < 1e-6, "{showing:?}");
}

#[test]
fn notches_compound_and_stop_at_the_top() {
    let mut session = session(vec![slide(field())]);
    for _ in 0..9 {
        session.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
    }
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
    // And spinning further does nothing rather than running off into a mix no
    // layer answers to, which would leave the wheel apparently dead on the way
    // back.
    session.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
}

#[test]
fn a_run_of_notches_lands_where_the_same_number_arriving_slowly_does() {
    // Compounding from the *destination* rather than from wherever the ease has
    // reached. Without it a fast spin lands short of a slow one, which reads as
    // the wheel losing notches.
    let mut fast = session(vec![slide(field())]);
    for _ in 0..3 {
        fast.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
    }
    settle(&mut fast);

    let mut slow = session(vec![slide(field())]);
    for _ in 0..3 {
        slow.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
        settle(&mut slow);
    }

    let (a, b) = (showing(&fast, "field"), showing(&slow, "field"));
    assert!((a[1] - b[1]).abs() < 1e-5, "fast {a:?} vs slow {b:?}");
}

#[test]
fn a_gesture_away_from_the_only_blend_still_reaches_it() {
    // The pointer is wherever the hand left it, and a presenter dissolving the
    // one map in front of them should not have to aim first.
    let mut session = session(vec![slide(field())]);
    session.act(&Action::BlendBy {
        notches: 1.0,
        at: Point::new(Abs::inches(15.0), Abs::inches(8.5)),
    });
    settle(&mut session);
    assert!(showing(&session, "field")[1] > 0.0);
}

#[test]
fn with_two_blends_a_gesture_goes_to_the_one_it_points_at() {
    let body = content![
        place(Top + Left).at(inches(0.5), inches(1.0)).body(
            blend("west").layer("a", panel(5.0, Color::WHITE)).layer("b", panel(5.0, Color::BLACK)),
        ),
        place(Top + Left).at(inches(9.0), inches(1.0)).body(
            blend("east").layer("a", panel(5.0, Color::WHITE)).layer("b", panel(5.0, Color::BLACK)),
        ),
    ];
    let mut session = session(vec![slide(body)]);
    session.act(&Action::BlendBy {
        notches: 2.0,
        at: Point::new(Abs::inches(11.0), Abs::inches(3.0)),
    });
    settle(&mut session);
    assert_eq!(showing(&session, "west")[1], 0.0, "the west one must not move");
    assert!(showing(&session, "east")[1] > 0.0, "the east one must");
}

#[test]
fn escape_puts_a_scrubbed_blend_back() {
    // A stray shift-wheel in front of a room is otherwise a dissolve nobody can
    // undo without knowing which way to spin.
    let mut session = session(vec![slide(field())]);
    session.act(&Action::BlendBy { notches: 2.0, at: over_the_map() });
    settle(&mut session);
    assert!(showing(&session, "field")[1] > 0.0);

    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
}

#[test]
fn escape_returns_to_what_the_step_said_rather_than_to_what_the_slide_opened_on() {
    // The step is the truth once it has run: a presenter who scrubbed away from
    // the gravity and pressed Escape wants the gravity back, not the
    // topography the slide happened to start on.
    let mut session = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    session.act(&Action::Advance);
    settle(&mut session);
    session.act(&Action::BlendBy { notches: -3.0, at: over_the_map() });
    settle(&mut session);
    assert!(showing(&session, "field")[1] < 1.0, "the scrub should have moved it");

    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
}

#[test]
fn escape_returns_to_what_the_state_showing_says_and_not_the_one_it_was_scrubbed_on() {
    // Where a blend goes back to was remembered at the first notch, and the
    // state can change underneath a held mix: stepping back onto a step that
    // does not name the blend keeps the hand's. Escape then went to the
    // *remembered* map -- the gravity, on a state that had never asked for it
    // and whose own value was the topography.
    let body = content![
        field(),
        place(Bottom + Left)
            .at(inches(1.0), inches(-1.0))
            .body(tag("note", panel(1.0, Color::WHITE))),
    ];
    let mut session =
        session(vec![slide(body).step(show("note")).step(blend_to("field", "gravity"))]);
    session.act(&Action::Advance);
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0], "the second step dissolved to gravity");

    session.act(&Action::BlendBy { notches: -2.0, at: over_the_map() });
    settle(&mut session);
    session.act(&Action::Retreat);
    settle(&mut session);
    assert!((showing(&session, "field")[1] - 0.6).abs() < 1e-6, "the hand's mix is kept");

    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0], "this state says the topography");
}

#[test]
fn a_notch_during_a_dissolve_starts_from_where_the_dissolve_was_going() {
    // The scene part way through a fade is a mix nobody asked for. Read as
    // "where the blend is", it made a notch that landed during a step's own
    // dissolve compound from a third of the way there -- and recorded that
    // third as the place Escape returns to.
    let mut session = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    session.act(&Action::Advance);
    session.tick(Duration::from_millis(80));
    let part_way = showing(&session, "field")[1];
    assert!(part_way > 0.0 && part_way < 1.0, "the dissolve is in flight: {part_way}");

    session.act(&Action::BlendBy { notches: -1.0, at: over_the_map() });
    settle(&mut session);
    assert!(
        (showing(&session, "field")[1] - 0.8).abs() < 1e-6,
        "a notch back from the gravity, not from part of the way to it: {:?}",
        showing(&session, "field")
    );

    // And the same for a blend no step names, which has no state to ask: a
    // notch during Escape's own dissolve back must not make half way home.
    let mut session = session_of_one_blend();
    session.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut session);
    session.act(&Action::ResetCamera);
    session.tick(Duration::from_millis(80));
    session.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
    settle(&mut session);
    assert!((showing(&session, "field")[1] - 0.2).abs() < 1e-6, "one notch up from home");
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0], "and home is still the deck's");
}

/// One slide, one blend, no steps: a blend only a hand ever moves.
fn session_of_one_blend() -> Session {
    session(vec![slide(field())])
}

#[test]
fn stepping_past_a_blend_nobody_named_leaves_it_where_the_hand_put_it() {
    // A step that reveals a label must not snap the map back underneath it.
    let body = content![
        field(),
        place(Bottom + Left)
            .at(inches(1.0), inches(-1.0))
            .body(tag("note", panel(1.0, Color::WHITE))),
    ];
    let mut session = session(vec![slide(body).step(show("note"))]);
    session.act(&Action::BlendBy { notches: 2.0, at: over_the_map() });
    settle(&mut session);
    let before = showing(&session, "field");

    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), before);
}

#[test]
fn a_step_that_named_the_blend_earlier_does_not_make_every_later_step_about_it() {
    // §19c: "A step about something else leaves a scrubbed blend alone." It did
    // not, as soon as any step of the slide named the blend. A blend's layers
    // are seeded into state zero so that stepping back restores them, and each
    // state carries the final value of every node any step touches -- so the
    // layers are in *every* state, and asking `state.nodes` whether the step
    // said anything about the blend always answered yes. One `blend_to` at the
    // top of a slide therefore turned every later step into a snap back.
    let body = content![
        field(),
        place(Bottom + Left)
            .at(inches(1.0), inches(-1.0))
            .body(tag("note", panel(1.0, Color::WHITE))),
    ];
    let mut session =
        session(vec![slide(body).step(blend_to("field", "gravity")).step(show("note"))]);

    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0], "the step dissolved to the gravity");

    session.act(&Action::BlendBy { notches: -2.0, at: over_the_map() });
    settle(&mut session);
    let scrubbed = showing(&session, "field");
    assert!(scrubbed[1] < 1.0, "the hand should have moved it: {scrubbed:?}");

    // A step about the label, and nothing else.
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), scrubbed, "the map moved under a step about a label");

    // And Escape still returns to what the step said, which is the home the
    // snap-back was throwing away along with the mix.
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0]);
}

#[test]
fn leaving_a_slide_puts_its_blends_back() {
    // Coming back to a slide should show the map it opens on, not whatever the
    // presenter last scrubbed to — a blend is content, and the deck says what
    // the slide's content is.
    let mut session = session(vec![slide(field()), slide(panel(2.0, Color::WHITE))]);
    session.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut session);
    assert!(showing(&session, "field")[1] > 0.0);

    session.act(&Action::NextSlide);
    session.act(&Action::PreviousSlide);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 0.0]);
}

#[test]
fn scrubbing_does_not_move_the_camera() {
    // The two are independent by construction — the mix is opacity and the
    // camera is a transform above it — which is what makes a dissolve work the
    // same zoomed in as zoomed out.
    let mut session = session(vec![slide(field())]);
    let before = session.camera();
    session.act(&Action::BlendBy { notches: 2.0, at: over_the_map() });
    settle(&mut session);
    assert!(session.camera().close_to(&before, 1e-9));
}

// --- a hand-scrubbed mix survives a rebuild (§58) -----------------------------
//
// A blend driven by a *step* already came back, because entering the state
// reapplies it. One somebody had scrubbed with the wheel did not, so an author
// adjusting a figure lost the dissolve on every save while the slide camera and
// the panes came back — the last door §58's watch loop had left open.

/// Where a resume line would put a fresh session, driven end to end.
///
/// The whole loop rather than a field comparison: the mixes are read off one
/// session, printed as the arguments a deck prints, parsed back the way
/// `stage watch` feeds them in, and applied to a session built from a **fresh**
/// compilation — which is what a rebuild is.
fn through_a_resume_line(from: &Session, rebuilt: Vec<Slide>) -> Session {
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
    assert_eq!(resume.blends.len(), left.blends.len(), "a blend was spoken and not heard: {line}");

    let mut next = session(rebuilt);
    let (slide, step) = resume.at.expect("the line carries a position");
    next.open_at(slide - 1, step - 1);
    next.blend_mixes_at(&resume.blends);
    next
}

#[test]
fn a_hand_scrubbed_blend_comes_back_after_a_rebuild() {
    let mut before = session(vec![slide(field())]);
    before.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut before);
    let was = showing(&before, "field");
    assert!((was[1] - 0.6).abs() < 1e-6, "{was:?}");

    let after = through_a_resume_line(&before, vec![slide(field())]);
    let now = showing(&after, "field");
    // Three decimals out and back, which is finer than a frame of the dissolve.
    assert!((now[1] - was[1]).abs() < 1e-3, "{was:?} came back as {now:?}");
}

#[test]
fn a_blend_a_step_dissolved_is_not_on_the_line() {
    // It comes back because `--at` enters the state again, and saying it twice
    // is how the two come to disagree. Only what the *hand* did travels.
    let mut before = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    before.act(&Action::Advance);
    settle(&mut before);
    assert_eq!(showing(&before, "field"), [1.0, 1.0]);
    assert!(before.blend_looks().is_empty());

    let after =
        through_a_resume_line(&before, vec![slide(field()).step(blend_to("field", "gravity"))]);
    assert_eq!(showing(&after, "field"), [1.0, 1.0], "the state brought it back on its own");
}

#[test]
fn an_untouched_blend_adds_nothing_to_the_line() {
    // What keeps the ordinary resume line short: most decks, most of the time.
    let session = session(vec![slide(field())]);
    assert!(session.blend_looks().is_empty());
}

#[test]
fn a_blend_renamed_since_the_line_was_printed_is_skipped_in_silence() {
    // The line is applied to a *rebuilt* deck, and a blend the author renamed a
    // second ago is not a mistake to complain about on every save.
    let mut before = session(vec![slide(field())]);
    before.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut before);

    let renamed = place(Top + Left).at(inches(2.0), inches(1.0)).body(
        blend("ground")
            .layer("topography", panel(6.0, Color::WHITE))
            .layer("gravity", panel(6.0, hex("#F6906D"))),
    );
    let after = through_a_resume_line(&before, vec![slide(renamed)]);
    assert_eq!(
        showing(&after, "ground"),
        [1.0, 0.0],
        "the rebuilt blend opens where the deck says"
    );
}

#[test]
fn a_mix_past_the_end_of_a_shortened_stack_is_clamped() {
    // The author deleted a layer between builds. The line still names a mix
    // that was inside the old stack and is outside the new one.
    let mut before = session(vec![slide(
        place(Top + Left).at(inches(2.0), inches(1.0)).body(
            blend("field")
                .layer("a", panel(6.0, Color::WHITE))
                .layer("b", panel(6.0, Color::BLACK))
                .layer("c", panel(6.0, hex("#F6906D"))),
        ),
    )]);
    for _ in 0..10 {
        before.act(&Action::BlendBy { notches: 1.0, at: over_the_map() });
    }
    settle(&mut before);
    assert!(before.blend_looks()[0].mix > 1.5);

    let shorter = place(Top + Left).at(inches(2.0), inches(1.0)).body(
        blend("field").layer("a", panel(6.0, Color::WHITE)).layer("b", panel(6.0, Color::BLACK)),
    );
    let mut after = through_a_resume_line(&before, vec![slide(shorter)]);
    assert_eq!(showing(&after, "field"), [1.0, 1.0], "clamped to the top of the shorter stack");
    // And the *goal* is clamped too, not merely what was drawn: a notch back
    // must move something rather than winding down from a mix off the end.
    after.act(&Action::BlendBy { notches: -1.0, at: over_the_map() });
    settle(&mut after);
    let now = showing(&after, "field");
    assert!((now[1] - 0.8).abs() < 1e-6, "{now:?}");
}

#[test]
fn escape_after_a_rebuild_returns_to_the_deck_rather_than_to_the_restored_mix() {
    // The home is what the blend was showing *before* the line was applied, so
    // Escape undoes the fiddling the presenter is resuming rather than
    // resetting to it. Panes reach the same behaviour from the other side:
    // `Views::moved` compares against the identity view, so a restored pane is
    // still a moved one.
    let mut before = session(vec![slide(field())]);
    before.act(&Action::BlendBy { notches: 3.0, at: over_the_map() });
    settle(&mut before);

    let mut after = through_a_resume_line(&before, vec![slide(field())]);
    after.act(&Action::ResetCamera);
    settle(&mut after);
    assert_eq!(showing(&after, "field"), [1.0, 0.0]);
}

// --- what a deck can get wrong ----------------------------------------------

fn complaints(slides: Vec<Slide>) -> Vec<String> {
    compiled(slides).diagnostics.items().iter().map(|d| d.message.clone()).collect()
}

#[test]
fn a_step_naming_a_layer_that_is_not_there_says_which_ones_are() {
    let said = complaints(vec![slide(field()).step(blend_to("field", "magnetics"))]);
    assert!(
        said.iter()
            .any(|m| m.contains("magnetics") && m.contains("topography") && m.contains("gravity")),
        "{said:?}"
    );
}

#[test]
fn a_step_blending_something_that_is_not_a_blend_says_so() {
    // Distinct from "not on this slide", which would be a lie: the author is
    // looking at an object with exactly that name.
    let body = place(Top + Left).body(tag("field", panel(3.0, Color::WHITE)));
    let said = complaints(vec![slide(body).step(blend_to("field", 1))]);
    assert!(said.iter().any(|m| m.contains("is not a blend")), "{said:?}");
}

#[test]
fn a_mix_off_the_end_of_the_stack_is_reported_and_clamped() {
    let said = complaints(vec![slide(field()).step(blend_to("field", 4))]);
    assert!(said.iter().any(|m| m.contains("outside its 2 layer(s)")), "{said:?}");

    let mut session = session(vec![slide(field()).step(blend_to("field", 4))]);
    session.act(&Action::Advance);
    settle(&mut session);
    assert_eq!(showing(&session, "field"), [1.0, 1.0], "clamped to the top");
}

// --- what a handout contains -------------------------------------------------

#[test]
fn a_handout_of_a_hand_driven_blend_gets_both_maps() {
    // The case the whole of `missing_layers` exists for: a deck can put both
    // pictures in front of a room without writing a step, and a handout would
    // otherwise carry one of them.
    let session = session(vec![slide(field())]);
    let scene = session.deck.slide(0).expect("a slide").clone();
    let extra = stage_runtime::blends::missing_layers(std::slice::from_ref(&scene));
    assert_eq!(extra.len(), 1, "the gravity is missing and should be added");
    assert_eq!(layers(&extra[0], "field"), [1.0, 1.0]);
}

#[test]
fn a_handout_of_a_deck_that_steps_through_its_blend_gains_nothing() {
    // Expanding every state would double a handout that was already complete.
    let mut session = session(vec![slide(field()).step(blend_to("field", "gravity"))]);
    let mut states = Vec::new();
    for index in 0..2 {
        settle(&mut session);
        states.push(session.deck.slide(session.slide()).expect("a slide").clone());
        if index == 0 {
            session.act(&Action::Advance);
        }
    }
    assert!(stage_runtime::blends::missing_layers(&states).is_empty());
}

#[test]
fn a_slide_with_no_blend_needs_no_extra_pages() {
    let session = session(vec![slide(panel(3.0, Color::WHITE))]);
    let scene = session.deck.slide(0).expect("a slide").clone();
    assert!(stage_runtime::blends::missing_layers(std::slice::from_ref(&scene)).is_empty());
}
