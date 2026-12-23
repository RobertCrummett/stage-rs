//! `--present`: nothing mistyped in front of an audience can change the slide.
//!
//! The runtime is mostly an authoring tool — outline the named objects, drag one
//! and read its offset back, measure, inspect, search the deck. Every one of
//! those earns its key while a deck is being written, and every one is a hazard
//! while it is being shown, in the same way: **a presenter who triggers one by
//! accident cannot undo it while a room watches.**
//!
//! These tests are about that guarantee rather than about the flag. What is
//! asserted is that the authoring actions cannot be reached, by *either* route
//! they arrive from — a key binding, or the mouse.

use stage_platform::{Key, Modifiers, MouseButton, PlatformEvent};
use stage_runtime::action::Action;
use stage_runtime::{Bindings, Input};

/// Where a gesture's button goes down and comes up, in device pixels.
const DOWN: (i32, i32) = (100, 80);
const UP: (i32, i32) = (160, 130);

/// Every key the default bindings define, pressed, with what it produced.
fn what_every_key_does(input: &mut Input) -> Vec<Action> {
    let pressed: Vec<(Key, Modifiers)> =
        input.bindings().iter().map(|(key, modifiers, _)| (key, modifiers)).collect();
    let mut out = Vec::new();
    for (key, modifiers) in pressed {
        input.handle(PlatformEvent::KeyDown { key, repeat: false, modifiers }, &mut out);
    }
    out
}

#[test]
fn presenting_removes_every_authoring_key() {
    let mut input = Input::default();
    input.present_only();

    let produced = what_every_key_does(&mut input);
    let offenders: Vec<&Action> = produced.iter().filter(|action| action.is_authoring()).collect();
    assert!(
        offenders.is_empty(),
        "these authoring actions are still reachable from a key: {offenders:?}"
    );
    assert!(!produced.is_empty(), "every key was removed, which is not the intent");
}

#[test]
fn presenting_keeps_the_keys_a_talk_is_given_with() {
    // The other half, and the one that stops this becoming "disable
    // everything". A talk that cannot advance, reset the view or leave
    // fullscreen is not safer, it is broken.
    let mut input = Input::default();
    input.present_only();

    let produced = what_every_key_does(&mut input);
    for wanted in [
        Action::Advance,
        Action::Retreat,
        Action::NextSlide,
        Action::PreviousSlide,
        Action::ResetCamera,
        Action::ToggleFullscreen,
        Action::ToggleHelp,
        Action::Quit,
    ] {
        assert!(
            produced.contains(&wanted),
            "{wanted:?} must still be reachable while presenting; got {produced:?}"
        );
    }
}

/// Presses a button at `DOWN`, drags to `UP`, and releases.
///
/// The button comes from the bindings rather than being named here: grabbing,
/// measuring and panning are three different buttons, and a test that hard-coded
/// one would quietly stop exercising the gesture the day it was rebound.
fn drag_with(input: &mut Input, button: MouseButton) -> Vec<Action> {
    let mut out = Vec::new();
    input.handle(PlatformEvent::MouseMoved { x: DOWN.0, y: DOWN.1 }, &mut out);
    input.handle(
        PlatformEvent::MouseInput { button, pressed: true, x: DOWN.0, y: DOWN.1 },
        &mut out,
    );
    input.handle(PlatformEvent::MouseMoved { x: UP.0, y: UP.1 }, &mut out);
    input.handle(PlatformEvent::MouseInput { button, pressed: false, x: UP.0, y: UP.1 }, &mut out);
    out
}

#[test]
fn no_mouse_gesture_can_change_the_slide_while_presenting() {
    // The case the bindings cannot cover, and the worst one. `Grab` arrives
    // from the mouse without passing a binding, and a figure dragged out of
    // place during a talk *stays* out of place -- there is no key to put it
    // back that has not also been removed. Measuring is the same shape.
    let mut input = Input::default();
    input.present_only();
    // And told that the slide is being arranged with something selected,
    // which is the one state in which the drag button takes hold of things
    // (§58b). Nothing in front of an audience can put a session in that state;
    // this is what happens if something tells this layer otherwise.
    input.set_arranging(true, true);

    let (drag, pan, measure) = (
        input.bindings().drag_button,
        input.bindings().pan_button,
        input.bindings().measure_button,
    );
    for button in [drag, pan, measure] {
        let out = drag_with(&mut input, button);
        let offenders: Vec<&Action> = out.iter().filter(|action| action.is_authoring()).collect();
        assert!(offenders.is_empty(), "{button:?} produced authoring actions: {offenders:?}");
    }
}

#[test]
fn an_arrow_cannot_nudge_while_presenting() {
    // The other half of arranging: with something selected a bare arrow moves
    // it. In front of a room an arrow is the next slide and nothing else.
    use stage_platform::event::{Key, Modifiers};
    let mut input = Input::default();
    input.present_only();
    input.set_arranging(true, true);
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Right, repeat: false, modifiers: Modifiers::NONE },
        &mut out,
    );
    assert_eq!(out, vec![Action::Advance]);
}

#[test]
fn those_same_gestures_still_work_while_authoring() {
    // The control. Without it the test above passes just as well if the
    // gestures never worked at all -- which is the failure mode that makes a
    // safety test worthless. It has already earned its place: a first version
    // of that test dragged with the *left* button, which pans the camera, and
    // so proved nothing until this one failed and said so.
    let mut input = Input::default();
    input.set_arranging(true, false);
    let (grab, measure) = (input.bindings().drag_button, input.bindings().measure_button);

    let grabbed = drag_with(&mut input, grab);
    assert!(
        grabbed.iter().any(|action| matches!(action, Action::Grab(_))),
        "the drag button must grab while arranging and not presenting; got {grabbed:?}"
    );
    let measured = drag_with(&mut input, measure);
    assert!(
        measured.iter().any(|action| matches!(action, Action::MeasureFrom(_))),
        "the measure button must measure when not presenting; got {measured:?}"
    );
}

#[test]
fn panning_the_camera_by_hand_still_works_while_presenting() {
    // The left button is not authoring: it drags the camera, which is §18's
    // whole point and something a presenter does deliberately. A filter written
    // as "no mouse while presenting" would have taken this with it.
    let mut input = Input::default();
    input.present_only();

    let button = input.bindings().drag_button;
    let out = drag_with(&mut input, button);
    assert!(
        out.iter().any(|action| matches!(action, Action::PanBy { .. })),
        "dragging must still pan the camera while presenting; got {out:?}"
    );
}

#[test]
fn a_link_can_still_be_clicked_while_presenting() {
    // `Activate` is not authoring: §13 makes hyperlinks a Version 1 feature,
    // and a talk that cannot follow one has lost something it was meant to
    // have. Filtering the pointer wholesale would have taken this with it.
    let mut input = Input::default();
    input.present_only();

    let mut out = Vec::new();
    input.handle(PlatformEvent::MouseMoved { x: DOWN.0, y: DOWN.1 }, &mut out);
    input.handle(
        PlatformEvent::MouseInput {
            button: MouseButton::Left,
            pressed: true,
            x: DOWN.0,
            y: DOWN.1,
        },
        &mut out,
    );
    input.handle(
        PlatformEvent::MouseInput { button: MouseButton::Left, pressed: false, x: UP.0, y: UP.1 },
        &mut out,
    );

    assert!(
        out.iter().any(|action| matches!(action, Action::Activate(_))),
        "a click must still activate a link while presenting; got {out:?}"
    );
}

#[test]
fn the_help_overlay_stops_offering_what_no_longer_works() {
    // The help list is built by walking the bindings, so removing a binding
    // removes its line for free -- and that is the point. A presenter reading
    // "b  outline named objects" and pressing it, to nothing, would be worse
    // than either behaviour on its own.
    let mut bindings = Bindings::default();
    let before = stage_runtime::debug::keys(&bindings).join("\n");
    bindings.keep_presenting_only();
    let after = stage_runtime::debug::keys(&bindings).join("\n");

    for gone in ["outline named objects", "the inch grid", "what the presentation is doing"] {
        assert!(before.contains(gone), "{gone:?} should be listed while authoring");
        assert!(!after.contains(gone), "{gone:?} is still listed but its key was removed");
    }
    for kept in ["forward / back", "reset the view", "these keys", "quit"] {
        assert!(after.contains(kept), "{kept:?} must still be listed while presenting");
    }
}

#[test]
fn every_action_has_been_classified_deliberately() {
    // `is_authoring` matches on every variant with no wildcard, so adding an
    // action without deciding which side it is on fails to compile. This is the
    // reminder of *why* that is written the long way, and it fails loudly if
    // somebody 'tidies' the match into `_ => false` -- which would silently put
    // every future action in front of an audience.
    let source = include_str!("../src/action.rs");
    let body = source
        .split_once("pub fn is_authoring(&self) -> bool {")
        .expect("is_authoring must exist")
        .1
        .split_once("\n    }")
        .expect("its body must end")
        .0;
    assert!(
        !body.contains("_ =>"),
        "is_authoring must list every action explicitly, so that a new one is a \
         decision rather than a default"
    );
}
