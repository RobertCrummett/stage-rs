//! Input, actions and the camera, tested together.
//!
//! These cross three modules on purpose. The interesting claims are not
//! "a wheel event produces a zoom action" but "turning the wheel leaves the
//! thing under the cursor under the cursor", and that is only true if the
//! binding, the scale conversion, the sign convention and the camera's inverse
//! all agree. Testing them separately would let any two of them be wrong in
//! opposite directions.

use stage_core::{Abs, Name, Point, Rect, Size};
use stage_platform::event::{Key, Modifiers, MouseButton, PlatformEvent};
use stage_runtime::action::Action;
use stage_runtime::control::{Applied, apply};
use stage_runtime::{Bindings, Camera, Input};

const VIEWPORT: Size = Size { width: Abs::pt(1152.0), height: Abs::pt(648.0) };

fn viewport() -> Size {
    VIEWPORT
}

/// Drives the input machine and returns everything it produced.
fn feed(input: &mut Input, events: &[PlatformEvent]) -> Vec<Action> {
    let mut out = Vec::new();
    for event in events {
        input.handle(*event, &mut out);
    }
    out
}

fn press(key: Key) -> PlatformEvent {
    PlatformEvent::KeyDown { key, repeat: false, modifiers: Modifiers::NONE }
}

fn hold(key: Key) -> PlatformEvent {
    PlatformEvent::KeyDown { key, repeat: true, modifiers: Modifiers::NONE }
}

fn button(pressed: bool, x: i32, y: i32) -> PlatformEvent {
    PlatformEvent::MouseInput { button: MouseButton::Left, pressed, x, y }
}

fn close(a: Abs, b: Abs, tolerance: f64) -> bool {
    (a - b).abs().to_pt() <= tolerance
}

#[test]
fn the_four_ways_of_saying_forward_all_advance() {
    let mut input = Input::default();
    for key in [Key::Right, Key::Space, Key::PageDown, Key::Enter] {
        assert_eq!(feed(&mut input, &[press(key)]), vec![Action::Advance], "{key:?}");
    }
    for key in [Key::Left, Key::PageUp, Key::Backspace] {
        assert_eq!(feed(&mut input, &[press(key)]), vec![Action::Retreat], "{key:?}");
    }
}

#[test]
fn holding_a_navigation_key_repeats_but_holding_a_toggle_does_not() {
    let mut input = Input::default();
    // A presenter holding the arrow expects to keep moving.
    assert_eq!(feed(&mut input, &[hold(Key::Right)]), vec![Action::Advance]);
    // A held toggle would flicker sixty times a second.
    assert!(feed(&mut input, &[hold(Key::Letter('D'))]).is_empty());
    assert_eq!(
        feed(&mut input, &[press(Key::Letter('D'))]),
        vec![Action::ToggleDebug],
        "the first press must still register"
    );
}

#[test]
fn an_unbound_key_produces_nothing() {
    let mut input = Input::new(Bindings::empty());
    assert!(feed(&mut input, &[press(Key::Right)]).is_empty());
}

#[test]
fn rebinding_replaces_rather_than_shadows() {
    let mut input = Input::default();
    input.bindings_mut().bind(Key::Right, Modifiers::NONE, Action::NextSlide);
    assert_eq!(feed(&mut input, &[press(Key::Right)]), vec![Action::NextSlide]);
    input.bindings_mut().unbind(Key::Right, Modifiers::NONE);
    assert!(feed(&mut input, &[press(Key::Right)]).is_empty());
}

#[test]
fn control_o_goes_back_from_a_link_and_does_not_repeat() {
    // §13. Vim's way back through the places it has jumped. Held, it would run
    // back through every link followed in the talk, one per repeat.
    let mut input = Input::default();
    let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
    let pressed = PlatformEvent::KeyDown { key: Key::Letter('O'), repeat: false, modifiers: ctrl };
    assert_eq!(feed(&mut input, &[pressed]), vec![Action::JumpBack]);
    let held = PlatformEvent::KeyDown { key: Key::Letter('O'), repeat: true, modifiers: ctrl };
    assert!(feed(&mut input, &[held]).is_empty());
    assert!(!Action::JumpBack.is_authoring(), "going back is for giving a talk");
}

#[test]
fn a_modifier_makes_a_different_binding_not_a_missing_one() {
    let mut input = Input::default();
    let ctrl = Modifiers { ctrl: true, shift: false, alt: false };
    // Ctrl+Right is not in the table; it falls through to the pan handler.
    let actions = feed(
        &mut input,
        &[PlatformEvent::KeyDown { key: Key::Right, repeat: false, modifiers: ctrl }],
    );
    assert!(
        matches!(actions.as_slice(), [Action::PanBy { dx, .. }] if *dx > Abs::ZERO),
        "{actions:?}"
    );
}

#[test]
fn a_click_that_does_not_travel_activates() {
    let mut input = Input::default();
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            // Inside the slack: a steady hand is still not a still one.
            PlatformEvent::MouseMoved { x: 401, y: 301 },
            button(false, 401, 301),
        ],
    );
    assert_eq!(actions.len(), 1, "no pan should be emitted inside the slack: {actions:?}");
    assert!(matches!(actions[0], Action::Activate(_)), "{actions:?}");
}

#[test]
fn a_click_that_travels_pans_and_does_not_activate() {
    let mut input = Input::default();
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            PlatformEvent::MouseMoved { x: 500, y: 300 },
            button(false, 500, 300),
        ],
    );
    assert!(actions.iter().any(|a| matches!(a, Action::PanBy { .. })), "{actions:?}");
    assert!(
        !actions.iter().any(|a| matches!(a, Action::Activate(_))),
        "a drag must not fire the link it started over: {actions:?}"
    );
}

#[test]
fn a_drag_that_returns_to_its_origin_is_still_a_drag() {
    let mut input = Input::default();
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            PlatformEvent::MouseMoved { x: 500, y: 300 },
            PlatformEvent::MouseMoved { x: 400, y: 300 },
            button(false, 400, 300),
        ],
    );
    assert!(
        !actions.iter().any(|a| matches!(a, Action::Activate(_))),
        "releasing where it started does not make it a click: {actions:?}"
    );
}

#[test]
fn losing_focus_releases_a_held_drag() {
    let mut input = Input::default();
    feed(&mut input, &[button(true, 400, 300), PlatformEvent::MouseMoved { x: 500, y: 300 }]);
    assert!(input.is_dragging());
    feed(&mut input, &[PlatformEvent::FocusChanged { focused: false }]);
    assert!(!input.is_dragging(), "a button released over another window must not stay held");
    // The next movement must be a hover, not a pan with no button down.
    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 600, y: 300 }]);
    assert!(matches!(actions.as_slice(), [Action::Pointer(_)]), "{actions:?}");
}

#[test]
fn movement_without_a_button_reports_the_pointer() {
    let mut input = Input::default();
    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 10, y: 20 }]);
    assert_eq!(actions, vec![Action::Pointer(Point::new(Abs::pt(10.0), Abs::pt(20.0)))]);
    // The same position twice is not a movement.
    assert!(feed(&mut input, &[PlatformEvent::MouseMoved { x: 10, y: 20 }]).is_empty());
}

#[test]
fn the_device_scale_is_divided_out_once() {
    let mut input = Input::default();
    input.set_scale(2.0);
    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 100, y: 40 }]);
    assert_eq!(
        actions,
        vec![Action::Pointer(Point::new(Abs::pt(50.0), Abs::pt(20.0)))],
        "a hidpi pointer must land in the same place as a lodpi one"
    );
}

#[test]
fn a_nonsense_scale_is_refused_rather_than_propagated() {
    let mut input = Input::default();
    input.set_scale(2.0);
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        input.set_scale(bad);
    }
    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 100, y: 40 }]);
    assert_eq!(
        actions,
        vec![Action::Pointer(Point::new(Abs::pt(50.0), Abs::pt(20.0)))],
        "the last good scale must survive"
    );
}

#[test]
fn the_wheel_zooms_about_the_pointer_and_not_the_window() {
    let mut input = Input::default();
    let camera = Camera::new(Point::new(Abs::pt(600.0), Abs::pt(400.0)), 1.0);
    let cursor = Point::new(Abs::pt(200.0), Abs::pt(150.0));

    // What is under the cursor before the wheel turns.
    let before = camera.world_at(cursor, viewport());

    let actions = feed(
        &mut input,
        &[
            PlatformEvent::MouseMoved { x: 200, y: 150 },
            PlatformEvent::MouseWheel { delta: 3.0, modifiers: Modifiers::NONE },
        ],
    );
    let zoom = actions.iter().find(|a| matches!(a, Action::ZoomBy { .. })).expect("a zoom action");
    assert!(matches!(zoom, Action::ZoomBy { at, .. } if *at == cursor), "{zoom:?}");

    let (moved, applied) = apply(&camera, zoom, viewport(), &camera, |_| None);
    assert_eq!(applied, Applied::Moved);
    assert!(moved.zoom > camera.zoom, "three notches away should move closer");

    let after = moved.world_at(cursor, viewport());
    assert!(
        close(before.x, after.x, 1e-6) && close(before.y, after.y, 1e-6),
        "the world under the cursor moved: {before:?} -> {after:?}"
    );
}

#[test]
fn wheeling_the_other_way_pulls_back() {
    let mut input = Input::default();
    let actions =
        feed(&mut input, &[PlatformEvent::MouseWheel { delta: -2.0, modifiers: Modifiers::NONE }]);
    assert!(
        matches!(actions.as_slice(), [Action::ZoomBy { factor, .. }] if *factor < 1.0),
        "{actions:?}"
    );
}

#[test]
fn control_wheel_asks_for_the_slide_rather_than_what_is_under_the_pointer() {
    // §19b. With panes filling the screen the bare wheel always lands on one,
    // so this is the only way back to the slide — and it is a different
    // *action* rather than a flag, because "closer to this data" and "show me
    // the whole slide" are different intentions (§22).
    let mut input = Input::default();
    let held = Modifiers { ctrl: true, ..Modifiers::NONE };
    let actions = feed(&mut input, &[PlatformEvent::MouseWheel { delta: 1.0, modifiers: held }]);
    assert!(
        matches!(actions.as_slice(), [Action::ZoomSlideBy { factor, .. }] if *factor > 1.0),
        "{actions:?}"
    );

    // And without it, the pointer's business as before.
    let bare =
        feed(&mut input, &[PlatformEvent::MouseWheel { delta: 1.0, modifiers: Modifiers::NONE }]);
    assert!(matches!(bare.as_slice(), [Action::ZoomBy { .. }]), "{bare:?}");
}

#[test]
fn shift_wheel_dissolves_a_blend_rather_than_zooming() {
    // §19c. The other thing the wheel does, and the only gesture that reaches
    // it. Beside control rather than instead of it, so control-shift keeps
    // meaning what it meant before there were blends.
    let mut input = Input::default();
    let held = Modifiers { shift: true, ..Modifiers::NONE };
    let actions = feed(&mut input, &[PlatformEvent::MouseWheel { delta: 2.0, modifiers: held }]);
    assert!(
        matches!(actions.as_slice(), [Action::BlendBy { notches, .. }] if *notches == 2.0),
        "{actions:?}"
    );

    let both = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };
    let actions = feed(&mut input, &[PlatformEvent::MouseWheel { delta: 1.0, modifiers: both }]);
    assert!(matches!(actions.as_slice(), [Action::ZoomSlideBy { .. }]), "{actions:?}");
}

#[test]
fn dragging_carries_the_world_under_the_hand() {
    // The whole point of a pan: whatever was under the cursor when the button
    // went down is under it when the cursor stops. This is the test that would
    // fail if the sign convention, the scale or the inverse were wrong.
    let mut input = Input::default();
    let mut camera = Camera::new(Point::new(Abs::pt(600.0), Abs::pt(400.0)), 2.5);
    let from = Point::new(Abs::pt(300.0), Abs::pt(200.0));
    let to = Point::new(Abs::pt(520.0), Abs::pt(310.0));

    let grabbed = camera.world_at(from, viewport());

    let actions = feed(
        &mut input,
        &[
            button(true, 300, 200),
            PlatformEvent::MouseMoved { x: 400, y: 260 },
            PlatformEvent::MouseMoved { x: 520, y: 310 },
        ],
    );
    for action in &actions {
        let (next, applied) = apply(&camera, action, viewport(), &camera, |_| None);
        assert_eq!(applied, Applied::Moved, "{action:?}");
        camera = next;
    }

    let landed = camera.world_at(to, viewport());
    assert!(
        close(grabbed.x, landed.x, 1e-6) && close(grabbed.y, landed.y, 1e-6),
        "the world slipped under the cursor: {grabbed:?} -> {landed:?}"
    );
}

#[test]
fn dragging_a_rotated_camera_still_carries_the_world() {
    // The reason `control` converts through the camera's inverse rather than by
    // dividing by the zoom: dividing is right only while rotation is zero.
    let mut input = Input::default();
    let mut camera = Camera::new(Point::new(Abs::pt(600.0), Abs::pt(400.0)), 1.8);
    camera.rotation = stage_core::Angle::deg(30.0);
    let from = Point::new(Abs::pt(300.0), Abs::pt(200.0));
    let to = Point::new(Abs::pt(460.0), Abs::pt(120.0));

    let grabbed = camera.world_at(from, viewport());
    let actions =
        feed(&mut input, &[button(true, 300, 200), PlatformEvent::MouseMoved { x: 460, y: 120 }]);
    for action in &actions {
        camera = apply(&camera, action, viewport(), &camera, |_| None).0;
    }

    let landed = camera.world_at(to, viewport());
    assert!(
        close(grabbed.x, landed.x, 1e-6) && close(grabbed.y, landed.y, 1e-6),
        "rotation broke the pan: {grabbed:?} -> {landed:?}"
    );
}

#[test]
fn reset_returns_to_the_given_home_not_to_a_hardcoded_one() {
    // §20: a state may define its own resting view, so `home` is a parameter.
    let home = Camera::new(Point::new(Abs::pt(100.0), Abs::pt(100.0)), 4.0);
    let wandered = Camera::new(Point::new(Abs::pt(900.0), Abs::pt(50.0)), 1.0);
    let (reset, applied) = apply(&wandered, &Action::ResetCamera, viewport(), &home, |_| None);
    assert_eq!(applied, Applied::Moved);
    assert!(reset.close_to(&home, 1e-9), "{reset:?}");
}

#[test]
fn focusing_a_named_object_frames_it() {
    let target = Rect::from_corners(
        Point::new(Abs::pt(100.0), Abs::pt(100.0)),
        Point::new(Abs::pt(300.0), Abs::pt(200.0)),
    );
    let camera = Camera::framing(viewport());
    let name = Name::new("figure").expect("a valid name");
    let (focused, applied) =
        apply(&camera, &Action::FocusOn(name), viewport(), &camera, |_| Some(target));
    assert_eq!(applied, Applied::Moved);

    let visible = focused.visible(viewport());
    assert!(
        visible.min.x <= target.min.x
            && visible.max.x >= target.max.x
            && visible.min.y <= target.min.y
            && visible.max.y >= target.max.y,
        "the target must be wholly on screen: {visible:?}"
    );
    assert!(focused.zoom > camera.zoom, "framing a small object should move closer");
}

#[test]
fn focusing_something_that_does_not_exist_is_reported_not_ignored() {
    // §34: a mistake the author can fix must be distinguishable from a
    // message that simply was not addressed to this module.
    let camera = Camera::framing(viewport());
    let name = Name::new("nonesuch").expect("a valid name");
    let (unchanged, applied) =
        apply(&camera, &Action::FocusOn(name), viewport(), &camera, |_| None);
    assert_eq!(applied, Applied::Unresolved);
    assert!(unchanged.close_to(&camera, 1e-9));
}

#[test]
fn navigation_actions_leave_the_camera_alone() {
    let camera = Camera::new(Point::new(Abs::pt(700.0), Abs::pt(300.0)), 3.0);
    let home = Camera::framing(viewport());
    for action in [Action::Advance, Action::NextSlide, Action::Quit, Action::ToggleDebug] {
        let (after, applied) = apply(&camera, &action, viewport(), &home, |_| None);
        assert_eq!(applied, Applied::Ignored, "{action:?}");
        assert!(after.close_to(&camera, 1e-9), "{action:?} moved the camera");
    }
}

#[test]
fn every_camera_action_is_classified_as_one() {
    // The two halves of the dispatch must agree about what a camera action is.
    // If they drift, an action is either applied twice or never.
    let camera = Camera::framing(viewport());
    let candidates = [
        Action::ZoomBy { factor: 1.2, at: Point::ZERO },
        Action::PanBy { dx: Abs::pt(1.0), dy: Abs::ZERO, at: None },
        Action::ResetCamera,
        Action::FocusOn(Name::new("x").expect("a valid name")),
        Action::Advance,
        Action::Retreat,
        Action::NextSlide,
        Action::PreviousSlide,
        Action::FirstSlide,
        Action::LastSlide,
        Action::GoToSlide(3),
        Action::Pointer(Point::ZERO),
        Action::Activate(Point::ZERO),
        Action::ToggleDebug,
        Action::ToggleFullscreen,
        Action::Quit,
    ];
    for action in &candidates {
        let (_, applied) = apply(&camera, action, viewport(), &camera, |_| None);
        let handled = applied != Applied::Ignored;
        assert_eq!(handled, action.is_camera(), "{action:?} is classified inconsistently");
    }
}

#[test]
fn closing_the_window_is_an_action_like_any_other() {
    let mut input = Input::default();
    assert_eq!(feed(&mut input, &[PlatformEvent::CloseRequested]), vec![Action::Quit]);
}

#[test]
fn the_bindings_can_be_enumerated_for_a_help_overlay() {
    let bindings = Bindings::default();
    let listed: Vec<_> = bindings.iter().collect();
    assert!(listed.len() >= 15, "the default table looks truncated: {}", listed.len());
    assert!(listed.iter().any(|(k, _, a)| *k == Key::Right && **a == Action::Advance));
}

#[test]
fn a_drag_covers_the_same_screen_distance_at_any_zoom() {
    // This property used to live on `Camera::panned`, which divided by the
    // zoom itself. It belongs here, because it is about how a hand on a mouse
    // should feel, not about what a camera is. Without it, panning at 10x
    // moves ten times too fast and the presenter loses the slide.
    let near = Camera::new(Point::ZERO, 1.0);
    let far = Camera::new(Point::ZERO, 10.0);
    let drag = Action::PanBy { dx: Abs::pt(100.0), dy: Abs::ZERO, at: None };

    let moved_near = apply(&near, &drag, viewport(), &near, |_| None).0;
    let moved_far = apply(&far, &drag, viewport(), &far, |_| None).0;

    let world_near = moved_near.centre.x - near.centre.x;
    let world_far = moved_far.centre.x - far.centre.x;
    assert!(
        (world_near.to_pt() / world_far.to_pt() - 10.0).abs() < 1e-9,
        "a 10x camera should cross a tenth as much world: {world_near:?} vs {world_far:?}"
    );
    // Which is the same distance on screen, which is the point.
    assert!(((world_near * near.zoom) - (world_far * far.zoom)).to_pt().abs() < 1e-9);
}

#[test]
fn a_pan_does_not_disturb_zoom_or_rotation() {
    let mut camera = Camera::new(Point::new(Abs::pt(500.0), Abs::pt(300.0)), 2.0);
    camera.rotation = stage_core::Angle::deg(15.0);
    let drag = Action::PanBy { dx: Abs::pt(40.0), dy: Abs::pt(-25.0), at: None };
    let moved = apply(&camera, &drag, viewport(), &camera, |_| None).0;
    assert_eq!(moved.zoom, camera.zoom);
    assert_eq!(moved.rotation, camera.rotation);
}

// --- vim ---------------------------------------------------------------------
//
// The set a certain kind of author already has in their fingers. A binding
// somebody has to be *told* about has already lost the argument, which is how
// these came to exist: the reset key had been there all along and went unused
// because nothing suggested it.

/// Presses a letter with no modifiers.
fn letter(input: &mut Input, c: char) -> Vec<Action> {
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Letter(c), repeat: false, modifiers: Modifiers::NONE },
        &mut out,
    );
    out
}

#[test]
fn hjkl_moves_the_way_the_arrows_do() {
    let mut input = Input::new(Bindings::default());
    assert_eq!(letter(&mut input, 'L'), vec![Action::Advance]);
    assert_eq!(letter(&mut input, 'H'), vec![Action::Retreat]);
    assert_eq!(letter(&mut input, 'J'), vec![Action::NextSlide]);
    assert_eq!(letter(&mut input, 'K'), vec![Action::PreviousSlide]);
}

#[test]
fn capital_g_is_the_last_slide_and_gg_is_the_first() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown {
            key: Key::Letter('G'),
            repeat: false,
            modifiers: Modifiers { shift: true, ..Modifiers::NONE },
        },
        &mut out,
    );
    assert_eq!(out, vec![Action::LastSlide]);

    // The first `g` says nothing on its own; the second completes it.
    assert!(letter(&mut input, 'G').is_empty(), "a sequence must not fire half way");
    assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
}

#[test]
fn zz_resets_the_camera_and_zi_zo_zoom() {
    let mut input = Input::new(Bindings::default());
    assert!(letter(&mut input, 'Z').is_empty());
    assert_eq!(letter(&mut input, 'Z'), vec![Action::ResetCamera]);

    assert!(letter(&mut input, 'Z').is_empty());
    let zoomed = letter(&mut input, 'I');
    assert!(matches!(zoomed.as_slice(), [Action::ZoomView { factor }] if *factor > 1.0));

    assert!(letter(&mut input, 'Z').is_empty());
    let out = letter(&mut input, 'O');
    assert!(matches!(out.as_slice(), [Action::ZoomView { factor }] if *factor < 1.0));
}

#[test]
fn an_abandoned_sequence_does_not_haunt_the_next_key() {
    // `g` then something meaningless is a `g` that meant nothing. Leaving it
    // pending would make the *next* `g` fire `gg`.
    let mut input = Input::new(Bindings::default());
    assert!(letter(&mut input, 'G').is_empty());
    assert_eq!(letter(&mut input, 'L'), vec![Action::Advance], "the second key still means itself");
    assert!(letter(&mut input, 'G').is_empty(), "and the sequence started over");
    assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
}

#[test]
fn a_click_clears_a_half_typed_sequence() {
    // The prefix is "cleared by whatever comes next", and a mouse click is
    // something that comes next. Leaving it pending meant a `g`, a click, and
    // then a `g` walked to the first slide when the presenter had asked for
    // nothing of the sort.
    let mut input = Input::new(Bindings::default());
    assert!(letter(&mut input, 'G').is_empty(), "the first key says nothing on its own");
    feed(&mut input, &[button(true, 400, 300), button(false, 400, 300)]);
    assert!(letter(&mut input, 'G').is_empty(), "the sequence started over");
    assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
}

#[test]
fn half_a_sequence_does_not_wait_for_ever() {
    // A `z` brushed by accident stayed armed until the next key, however long
    // that was: minutes later `h` for "back" changed how the slide was fitted
    // instead of going back, and `k` switched keeping the view. A sequence is
    // two keys pressed together, so the first one expires.
    let mut input = Input::new(Bindings::default());
    assert!(letter(&mut input, 'Z').is_empty());
    input.elapse(std::time::Duration::from_millis(400));
    assert!(
        matches!(letter(&mut input, 'H').as_slice(), [Action::FitSlide(_)]),
        "two keys in under a second are a sequence"
    );

    assert!(letter(&mut input, 'Z').is_empty());
    // In frames, which is how the time actually arrives.
    for _ in 0..70 {
        input.elapse(std::time::Duration::from_millis(16));
    }
    assert_eq!(letter(&mut input, 'H'), vec![Action::Retreat], "a key long after means itself");

    // And the clock starts when the prefix is pressed, not when the last one
    // ran out.
    assert!(letter(&mut input, 'G').is_empty());
    input.elapse(std::time::Duration::from_millis(900));
    assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
}

#[test]
fn the_wheel_and_a_lost_focus_clear_a_half_typed_sequence() {
    // "Cleared by whatever comes next" -- and a turn of the wheel comes next,
    // as does the window going away. Neither is a key, so neither used to
    // count, and the `g` was still there for the next `g` to complete.
    let wheel = PlatformEvent::MouseWheel { delta: 1.0, modifiers: Modifiers::NONE };
    let away = PlatformEvent::FocusChanged { focused: false };
    for between in [wheel, PlatformEvent::MouseHWheel { delta: 1.0 }, away] {
        let mut input = Input::new(Bindings::default());
        assert!(letter(&mut input, 'G').is_empty());
        feed(&mut input, &[between]);
        assert!(letter(&mut input, 'G').is_empty(), "the sequence started over: {between:?}");
        assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
    }
}

#[test]
fn losing_focus_tells_the_session_what_was_let_go() {
    // The session holds the other half of each of these: the search box, the
    // lines a drag snapped to, the object in the hand. Clearing this half in
    // silence left a search box on the slide that Escape no longer closed --
    // the keys had stopped going to it -- and guides nobody could get rid of.
    let away = PlatformEvent::FocusChanged { focused: false };
    let ctrl_f = PlatformEvent::KeyDown {
        key: Key::Letter('F'),
        repeat: false,
        modifiers: Modifiers { ctrl: true, ..Modifiers::NONE },
    };
    let mut input = Input::default();
    assert_eq!(feed(&mut input, &[ctrl_f]), vec![Action::OpenFinder]);
    assert!(input.is_typing());
    assert_eq!(feed(&mut input, &[away]), vec![Action::FinderCancel]);
    assert!(!input.is_typing());

    let held = |button, pressed| PlatformEvent::MouseInput { button, pressed, x: 400, y: 300 };
    let mut input = Input::default();
    // Arranging, so that the left button has offered the session something to
    // hold (§58b).
    input.set_arranging(true, false);
    feed(&mut input, &[held(MouseButton::Left, true), held(MouseButton::Right, true)]);
    let actions = feed(&mut input, &[away]);
    assert!(actions.contains(&Action::Drop), "the object is let go: {actions:?}");
    assert!(actions.contains(&Action::ClearGuides), "and the guides with it: {actions:?}");
    // Whichever of the two arrives second has nothing left to say.
    assert!(feed(&mut input, &[PlatformEvent::PointerLost]).is_empty());

    // With nothing held there is nothing to tell.
    assert!(feed(&mut Input::default(), &[away]).is_empty());
}

#[test]
fn a_button_up_after_the_pointer_left_the_window_ends_the_drag() {
    // The platform now takes the mouse capture on a button press, so a release
    // over another window is still delivered here — with coordinates outside
    // the client area, which is what "outside" looks like from in here. Before
    // that, no button-up arrived at all and the camera panned with nothing held
    // until the next click.
    let mut input = Input::default();
    feed(&mut input, &[button(true, 400, 300), PlatformEvent::MouseMoved { x: 500, y: 300 }]);
    assert!(input.is_dragging());

    // Off the left edge and above the top: negative, and a release there.
    feed(&mut input, &[PlatformEvent::MouseMoved { x: -80, y: -40 }, button(false, -80, -40)]);
    assert!(!input.is_dragging(), "the release ended it wherever it happened");

    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 600, y: 300 }]);
    assert!(matches!(actions.as_slice(), [Action::Pointer(_)]), "a hover, not a pan: {actions:?}");
}

#[test]
fn losing_the_mouse_mid_gesture_lets_go_of_everything() {
    // Belt and braces for the capture: if something takes the mouse away, no
    // button-up is coming at all. Whatever was held has to be let go here, and
    // the session has to be told, since it is the session holding the object.
    let mut input = Input::default();
    input.set_arranging(true, false);
    feed(&mut input, &[button(true, 400, 300)]);
    feed(&mut input, &[PlatformEvent::MouseMoved { x: 500, y: 300 }]);
    assert!(input.is_dragging());

    let actions = feed(&mut input, &[PlatformEvent::PointerLost]);
    assert!(!input.is_dragging(), "the drag was let go");
    assert!(actions.contains(&Action::Drop), "and so was the object: {actions:?}");

    let actions = feed(&mut input, &[PlatformEvent::MouseMoved { x: 600, y: 300 }]);
    assert!(matches!(actions.as_slice(), [Action::Pointer(_)]), "{actions:?}");
}

#[test]
fn the_pointer_leaving_the_window_is_said_unless_a_drag_holds_it() {
    // What is drawn at the pointer -- the crosses on plots looked into together
    // (§25) -- goes when the pointer leaves. A drag that leaves the window is
    // still the drag: the window keeps the mouse for it, and nothing is said.
    let mut input = Input::default();
    feed(&mut input, &[PlatformEvent::MouseMoved { x: 400, y: 300 }]);
    let actions = feed(&mut input, &[PlatformEvent::PointerLeft]);
    assert!(matches!(actions.as_slice(), [Action::PointerLeft]), "{actions:?}");

    feed(&mut input, &[button(true, 400, 300), PlatformEvent::MouseMoved { x: 500, y: 300 }]);
    assert!(input.is_dragging());
    assert!(
        feed(&mut input, &[PlatformEvent::PointerLeft]).is_empty(),
        "the drag holds the pointer"
    );
}

#[test]
fn a_sideways_wheel_pans_and_carries_no_position() {
    // A tilt wheel is "look left", not "come closer", and it is a gesture about
    // the slide rather than about the window under the hand (§19b).
    let mut input = Input::default();
    let actions = feed(&mut input, &[PlatformEvent::MouseHWheel { delta: 1.0 }]);
    assert!(
        matches!(actions.as_slice(), [Action::PanBy { dx, dy, at: None }]
            if *dx > Abs::ZERO && *dy == Abs::ZERO),
        "{actions:?}",
    );
    let back = feed(&mut input, &[PlatformEvent::MouseHWheel { delta: -1.0 }]);
    assert!(
        matches!(back.as_slice(), [Action::PanBy { dx, .. }] if *dx < Abs::ZERO),
        "and the other way: {back:?}",
    );
    assert!(feed(&mut input, &[PlatformEvent::MouseHWheel { delta: 0.0 }]).is_empty());
}

#[test]
fn a_keyboard_pan_carries_no_position_and_a_drag_carries_one() {
    // What routes a pan to a pane, decided here rather than in the session:
    // the session cannot tell a hand from a key once the action has been built.
    let mut input = Input::default();
    let panned = feed(
        &mut input,
        &[PlatformEvent::KeyDown {
            key: Key::Right,
            repeat: false,
            modifiers: Modifiers { ctrl: true, ..Modifiers::NONE },
        }],
    );
    assert!(matches!(panned.as_slice(), [Action::PanBy { at: None, .. }]), "{panned:?}");

    let dragged =
        feed(&mut input, &[button(true, 400, 300), PlatformEvent::MouseMoved { x: 500, y: 300 }]);
    assert!(
        dragged.iter().any(|a| matches!(a, Action::PanBy { at: Some(_), .. })),
        "a drag says where the hand is: {dragged:?}",
    );
}

#[test]
fn holding_a_sequence_key_down_does_not_repeat_it() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    for repeat in [false, true, true] {
        input.handle(
            PlatformEvent::KeyDown { key: Key::Letter('G'), repeat, modifiers: Modifiers::NONE },
            &mut out,
        );
    }
    assert!(out.is_empty(), "holding `g` must not walk to the first slide over and over");
}

/// Alt with an arrow nudges; the bare arrow still advances the talk.
///
/// The second half is the one that matters. A presenter reaching for the next
/// slide must never move a figure instead, and the two gestures are one key
/// apart.
#[test]
fn alt_arrows_nudge_and_bare_arrows_do_not() {
    let mut input = Input::default();

    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown {
            key: Key::Right,
            repeat: false,
            modifiers: Modifiers { alt: true, ..Modifiers::NONE },
        },
        &mut out,
    );
    assert!(
        matches!(out.as_slice(), [Action::NudgeBy { dx, dy }] if *dx > Abs::ZERO && *dy == Abs::ZERO),
        "{out:?}"
    );

    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Right, repeat: false, modifiers: Modifiers::NONE },
        &mut out,
    );
    assert!(matches!(out.as_slice(), [Action::Advance]), "{out:?}");
}

/// Shift with alt nudges by less, and control still pans instead.
#[test]
fn a_nudge_has_a_fine_step_and_does_not_collide_with_panning() {
    let mut input = Input::default();
    let press = |input: &mut Input, modifiers| {
        let mut out = Vec::new();
        input.handle(PlatformEvent::KeyDown { key: Key::Down, repeat: false, modifiers }, &mut out);
        out
    };

    let coarse = press(&mut input, Modifiers { alt: true, ..Modifiers::NONE });
    let fine = press(&mut input, Modifiers { alt: true, shift: true, ..Modifiers::NONE });
    let (Some(Action::NudgeBy { dy: coarse, .. }), Some(Action::NudgeBy { dy: fine, .. })) =
        (coarse.first(), fine.first())
    else {
        panic!("expected two nudges, got {coarse:?} and {fine:?}");
    };
    assert!(fine < coarse, "shift should nudge by less: {fine:?} vs {coarse:?}");

    let panned = press(&mut input, Modifiers { ctrl: true, ..Modifiers::NONE });
    assert!(matches!(panned.as_slice(), [Action::PanBy { .. }]), "{panned:?}");
}

#[test]
fn a_video_is_driven_from_the_keys_a_video_player_uses() {
    let mut input = Input::new(Bindings::default());
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let shifted = |key| PlatformEvent::KeyDown { key, repeat: false, modifiers: shift };
    assert_eq!(feed(&mut input, &[press(Key::Period)]), [Action::StepVideo { frames: 1 }]);
    assert_eq!(feed(&mut input, &[press(Key::Comma)]), [Action::StepVideo { frames: -1 }]);
    assert_eq!(feed(&mut input, &[shifted(Key::Period)]), [Action::SkipVideo { seconds: 1.0 }]);
    assert_eq!(feed(&mut input, &[shifted(Key::Comma)]), [Action::SkipVideo { seconds: -1.0 }]);
    assert_eq!(feed(&mut input, &[press(Key::Minus)]), [Action::ScaleVideoSpeed { factor: 0.5 }]);
    // `+` is shift and `=` on the keyboards where it is; both are the key.
    assert_eq!(feed(&mut input, &[press(Key::Plus)]), [Action::ScaleVideoSpeed { factor: 2.0 }]);
    assert_eq!(feed(&mut input, &[shifted(Key::Plus)]), [Action::ScaleVideoSpeed { factor: 2.0 }]);
    assert_eq!(feed(&mut input, &[press(Key::Digit(7))]), [Action::SeekVideo { fraction: 0.7 }]);
    // 0 was taken first, and stays what it was.
    assert_eq!(feed(&mut input, &[press(Key::Digit(0))]), [Action::ResetCamera]);
}

#[test]
fn holding_a_step_walks_and_holding_a_speed_does_not_run_away() {
    let mut input = Input::new(Bindings::default());
    assert_eq!(feed(&mut input, &[hold(Key::Period)]), [Action::StepVideo { frames: 1 }]);
    assert!(feed(&mut input, &[hold(Key::Plus)]).is_empty());
    assert!(feed(&mut input, &[hold(Key::Digit(5))]).is_empty());
}

#[test]
fn the_video_keys_are_for_a_talk_and_survive_presenting() {
    // Stepping through a film is what a presenter does in front of a room, so
    // `--present` must not take it away with the authoring keys.
    let mut bindings = Bindings::default();
    bindings.keep_presenting_only();
    let mut input = Input::new(bindings);
    assert_eq!(feed(&mut input, &[press(Key::Period)]), [Action::StepVideo { frames: 1 }]);
    assert_eq!(feed(&mut input, &[press(Key::Digit(3))]), [Action::SeekVideo { fraction: 0.3 }]);
}

// --- arranging a slide by hand (§58b) ----------------------------------------

fn middle(pressed: bool, x: i32, y: i32) -> PlatformEvent {
    PlatformEvent::MouseInput { button: MouseButton::Middle, pressed, x, y }
}

fn with(key: Key, modifiers: Modifiers) -> PlatformEvent {
    PlatformEvent::KeyDown { key, repeat: false, modifiers }
}

#[test]
fn the_keys_that_arrange_take_a_modifier_to_reach() {
    let mut input = Input::default();
    let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    // The mode is behind control: a bare letter is what a hand lands on by
    // accident, and this is the one mode in which the left button moves things.
    assert_eq!(feed(&mut input, &[with(Key::Letter('E'), ctrl)]), vec![Action::ToggleArrange]);
    assert!(feed(&mut input, &[press(Key::Letter('E'))]).is_empty(), "a bare `e` is nothing");
    // `u` takes back one thing, as in vim, and so does the key everything else
    // on the machine uses; a capital is all of it.
    assert_eq!(feed(&mut input, &[press(Key::Letter('U'))]), vec![Action::Undo]);
    assert_eq!(feed(&mut input, &[with(Key::Letter('Z'), ctrl)]), vec![Action::Undo]);
    assert_eq!(feed(&mut input, &[with(Key::Letter('U'), shift)]), vec![Action::Release]);
    // And holding the mode's key down does not flicker it.
    let held = PlatformEvent::KeyDown { key: Key::Letter('E'), repeat: true, modifiers: ctrl };
    assert!(feed(&mut input, &[held]).is_empty());
}

#[test]
fn the_left_button_offers_nothing_to_hold_until_a_slide_is_being_arranged() {
    let mut input = Input::default();
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            PlatformEvent::MouseMoved { x: 500, y: 320 },
            button(false, 500, 320),
        ],
    );
    assert!(
        actions.iter().all(|action| matches!(action, Action::PanBy { .. })),
        "a drag is a pan and nothing else: {actions:?}"
    );
}

#[test]
fn arranging_a_drag_is_sent_both_as_a_pan_and_as_a_move() {
    // This layer has no scene, so it cannot know whether the press landed on
    // anything. It says both, in an order the session can use: where the hand
    // is, then bring what is held there.
    let mut input = Input::default();
    input.set_arranging(true, false);
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            PlatformEvent::MouseMoved { x: 500, y: 320 },
            button(false, 500, 320),
        ],
    );
    let names: Vec<&str> = actions
        .iter()
        .map(|action| match action {
            Action::Grab(_) => "grab",
            Action::PanBy { .. } => "pan",
            Action::DragTo(_) => "drag",
            Action::Drop => "drop",
            Action::Activate(_) => "click",
            _ => "other",
        })
        .collect();
    assert_eq!(names, ["grab", "pan", "drag", "drop"], "{actions:?}");
    assert!(
        matches!(actions[2], Action::DragTo(to) if to == Point::new(Abs::pt(500.0), Abs::pt(320.0)))
    );
}

#[test]
fn arranging_a_click_lets_go_before_it_is_a_click() {
    let mut input = Input::default();
    input.set_arranging(true, false);
    let actions = feed(&mut input, &[button(true, 400, 300), button(false, 400, 300)]);
    let here = Point::new(Abs::pt(400.0), Abs::pt(300.0));
    assert_eq!(actions, vec![Action::Grab(here), Action::Drop, Action::Activate(here)]);
    // And within the slack a press that barely shifted is still that click:
    // nothing is dragged by a pixel.
    let actions = feed(
        &mut input,
        &[
            button(true, 400, 300),
            PlatformEvent::MouseMoved { x: 401, y: 301 },
            button(false, 401, 301),
        ],
    );
    assert!(!actions.iter().any(|action| matches!(action, Action::DragTo(_))), "{actions:?}");
    assert!(matches!(actions.last(), Some(Action::Activate(_))), "{actions:?}");
}

#[test]
fn the_middle_button_pans_and_does_nothing_else() {
    // The way across a slide that is all things: a full-bleed figure leaves
    // the left button nowhere to land that is not something to move.
    for arranging in [false, true] {
        let mut input = Input::default();
        input.set_arranging(arranging, false);
        let actions = feed(
            &mut input,
            &[
                middle(true, 400, 300),
                PlatformEvent::MouseMoved { x: 500, y: 320 },
                middle(false, 500, 320),
            ],
        );
        assert!(
            !actions.is_empty()
                && actions.iter().all(|action| matches!(action, Action::PanBy { .. })),
            "arranging {arranging}: {actions:?}"
        );
        // And a press of it that never travels is not a click on anything.
        let actions = feed(&mut input, &[middle(true, 400, 300), middle(false, 400, 300)]);
        assert!(actions.is_empty(), "arranging {arranging}: {actions:?}");
    }
}

#[test]
fn one_button_coming_up_does_not_end_the_other_ones_drag() {
    let mut input = Input::default();
    feed(&mut input, &[button(true, 400, 300), PlatformEvent::MouseMoved { x: 450, y: 300 }]);
    assert!(input.is_dragging());
    // The other button, pressed and released while the first is held, is a
    // hand shifting its grip.
    let actions = feed(&mut input, &[middle(true, 450, 300), middle(false, 450, 300)]);
    assert!(actions.is_empty(), "{actions:?}");
    assert!(input.is_dragging(), "the left button is still down");
    feed(&mut input, &[button(false, 450, 300)]);
    assert!(!input.is_dragging());
}

#[test]
fn an_arrow_nudges_only_when_something_is_selected() {
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };

    // Arranging with nothing selected, an arrow is still the way through the
    // deck: nothing is lit up to be moved.
    let mut input = Input::default();
    input.set_arranging(true, false);
    assert_eq!(feed(&mut input, &[press(Key::Right)]), vec![Action::Advance]);

    // With something selected it moves that, by the step or the fine one...
    input.set_arranging(true, true);
    let coarse = feed(&mut input, &[press(Key::Right)]);
    let fine = feed(&mut input, &[with(Key::Up, shift)]);
    let (Some(Action::NudgeBy { dx, dy }), Some(Action::NudgeBy { dx: fx, dy: fy })) =
        (coarse.first(), fine.first())
    else {
        panic!("two nudges: {coarse:?} {fine:?}");
    };
    assert!(*dx > Abs::ZERO && *dy == Abs::ZERO, "right: {coarse:?}");
    assert!(*fx == Abs::ZERO && *fy < Abs::ZERO && fy.abs() < *dx, "up, and by less: {fine:?}");
    // ...held, it keeps moving...
    assert!(matches!(feed(&mut input, &[hold(Key::Right)]).as_slice(), [Action::NudgeBy { .. }]));
    // ...and control still pans, and every other way forward is still forward.
    assert!(matches!(
        feed(&mut input, &[with(Key::Right, ctrl)]).as_slice(),
        [Action::PanBy { .. }]
    ));
    assert_eq!(feed(&mut input, &[press(Key::Space)]), vec![Action::Advance]);
    assert_eq!(feed(&mut input, &[press(Key::Letter('L'))]), vec![Action::Advance]);

    // A selection said to exist while the slide is not being arranged is not
    // one: the arrows are the deck's.
    input.set_arranging(false, true);
    assert_eq!(feed(&mut input, &[press(Key::Right)]), vec![Action::Advance]);
}

/// What is held after a modifier went down or came up.
fn held(modifiers: Modifiers) -> PlatformEvent {
    PlatformEvent::ModifiersChanged { modifiers }
}

const ALT: Modifiers = Modifiers { shift: false, ctrl: false, alt: true };
const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false };
const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false };

#[test]
fn holding_alt_hides_the_twins_and_letting_go_gives_them_back() {
    // §25: the crosses on joined plots go while alt is held, and come back
    // when it is let go -- each said once, whatever else is held with it.
    let mut input = Input::default();
    assert_eq!(feed(&mut input, &[held(ALT)]), vec![Action::HideTwins(true)]);
    let both = Modifiers { ctrl: true, ..ALT };
    assert!(feed(&mut input, &[held(both)]).is_empty(), "still held, with control too");
    assert_eq!(feed(&mut input, &[held(CTRL)]), vec![Action::HideTwins(false)]);
    assert!(feed(&mut input, &[held(Modifiers::NONE)]).is_empty());

    // Shift and control alone hide nothing: they are the wheel's.
    assert!(feed(&mut input, &[held(SHIFT), held(Modifiers::NONE)]).is_empty());
    assert!(feed(&mut input, &[held(CTRL), held(Modifiers::NONE)]).is_empty());

    // Which key it is lives in the bindings, as everything else does.
    let mut bindings = Bindings::default();
    bindings.hide_twins_with = Modifiers::NONE;
    let mut input = Input::new(bindings.clone());
    assert!(feed(&mut input, &[held(ALT), held(Modifiers::NONE)]).is_empty(), "rebound to none");
    bindings.hide_twins_with = CTRL;
    let mut input = Input::new(bindings);
    assert_eq!(
        feed(&mut input, &[held(CTRL), held(Modifiers::NONE)]),
        vec![Action::HideTwins(true), Action::HideTwins(false)]
    );
}

#[test]
fn alt_held_leaves_every_pointer_gesture_as_it_was() {
    // A hand holding alt is also moving the mouse, and may turn the wheel or
    // drag: each of those has to be what it is without alt. The wheel carries
    // its modifiers, and alt among them changes nothing.
    let gestures = |alt: bool| {
        let mut input = Input::default();
        if alt {
            assert_eq!(feed(&mut input, &[held(ALT)]), vec![Action::HideTwins(true)]);
        }
        let wheel = PlatformEvent::MouseWheel {
            delta: 1.0,
            modifiers: if alt { ALT } else { Modifiers::NONE },
        };
        let middle = |pressed| PlatformEvent::MouseInput {
            button: MouseButton::Middle,
            pressed,
            x: 300,
            y: 300,
        };
        feed(
            &mut input,
            &[
                PlatformEvent::MouseMoved { x: 400, y: 300 },
                wheel,
                // A drag of the left button, and a click of it.
                button(true, 400, 300),
                PlatformEvent::MouseMoved { x: 460, y: 320 },
                button(false, 460, 320),
                button(true, 200, 200),
                button(false, 200, 200),
                // A pan with the middle one.
                middle(true),
                PlatformEvent::MouseMoved { x: 340, y: 300 },
                middle(false),
            ],
        )
    };
    let plain = gestures(false);
    assert!(plain.iter().any(|a| matches!(a, Action::ZoomBy { .. })), "{plain:?}");
    assert!(plain.iter().any(|a| matches!(a, Action::PanBy { .. })), "{plain:?}");
    assert!(plain.iter().any(|a| matches!(a, Action::Activate(_))), "{plain:?}");
    assert_eq!(gestures(true), plain);
}

#[test]
fn losing_the_keyboard_with_alt_held_gives_the_twins_back() {
    // Alt-tab is alt, held, and its release goes to the window it chose: as
    // far as this one will ever hear, alt is still down.
    let away = PlatformEvent::FocusChanged { focused: false };
    let mut input = Input::default();
    feed(&mut input, &[held(ALT)]);
    assert_eq!(feed(&mut input, &[away]), vec![Action::HideTwins(false)]);
    // And the release, should it come after all, says nothing more.
    assert!(feed(&mut input, &[held(Modifiers::NONE)]).is_empty());
    // With nothing held there is nothing to give back.
    assert!(feed(&mut input, &[away]).is_empty());
}

#[test]
fn the_twins_hide_in_front_of_a_room_too() {
    // A gesture for the room, like the light: `--present` keeps it.
    let mut input = Input::default();
    input.present_only();
    assert_eq!(
        feed(&mut input, &[held(ALT), held(Modifiers::NONE)]),
        vec![Action::HideTwins(true), Action::HideTwins(false)]
    );
    assert!(!Action::HideTwins(true).is_authoring());
}

#[test]
fn a_modifier_between_the_halves_of_a_sequence_is_not_what_came_next() {
    // `g`, then shift down and up again, then `g`: still `gg`. A modifier is
    // not a key, and the sequence is waiting for one.
    let mut input = Input::default();
    assert!(letter(&mut input, 'G').is_empty());
    assert!(feed(&mut input, &[held(SHIFT), held(Modifiers::NONE)]).is_empty());
    assert_eq!(letter(&mut input, 'G'), vec![Action::FirstSlide]);
}

#[test]
fn the_log_says_alt_when_it_hid_the_twins_and_nothing_for_shift_alone() {
    let mut input = Input::default();
    feed(&mut input, &[held(SHIFT), held(Modifiers::NONE)]);
    assert!(input.recent().is_empty(), "shift on its way somewhere: {:?}", input.recent());
    feed(&mut input, &[held(ALT), held(Modifiers::NONE)]);
    let said: Vec<&str> = input.recent().iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(said, ["alt held  HideTwins", "modifiers let go  HideTwins"]);
}

#[test]
fn g_then_a_number_and_enter_goes_to_that_slide_without_seeking_the_video() {
    let mut input = Input::new(Bindings::default());
    let typed = feed(
        &mut input,
        &[
            press(Key::Letter('G')),
            press(Key::Digit(1)),
            press(Key::Digit(2)),
            press(Key::Period),
            press(Key::Digit(3)),
            press(Key::Enter),
        ],
    );
    assert_eq!(
        typed,
        vec![
            Action::GoToType('1'),
            Action::GoToType('2'),
            Action::GoToType('.'),
            Action::GoToType('3'),
            Action::GoToAccept,
        ]
    );
    // Once it is over, a digit is the video's again.
    let after = feed(&mut input, &[press(Key::Digit(5))]);
    assert!(matches!(after.as_slice(), [Action::SeekVideo { .. }]), "{after:?}");
    // And `gg` is still the first slide.
    let first = feed(&mut input, &[press(Key::Letter('G')), press(Key::Letter('G'))]);
    assert_eq!(first, vec![Action::FirstSlide]);
}

#[test]
fn a_slide_number_is_given_up_by_escape_or_any_other_key_and_nothing_else_happens() {
    let mut input = Input::new(Bindings::default());
    let escaped =
        feed(&mut input, &[press(Key::Letter('G')), press(Key::Digit(4)), press(Key::Escape)]);
    assert_eq!(escaped, vec![Action::GoToType('4'), Action::GoToCancel]);
    // A stray key closes it and does not also do its own thing: one mistake,
    // one key.
    let stray =
        feed(&mut input, &[press(Key::Letter('G')), press(Key::Digit(4)), press(Key::Right)]);
    assert_eq!(stray, vec![Action::GoToType('4'), Action::GoToCancel]);
    // A held digit is not a number anybody meant.
    let held =
        feed(&mut input, &[press(Key::Letter('G')), press(Key::Digit(4)), hold(Key::Digit(4))]);
    assert_eq!(held, vec![Action::GoToType('4')]);
    let _ = feed(&mut input, &[press(Key::Escape)]);
}

#[test]
fn going_to_a_slide_by_number_is_for_giving_a_talk() {
    let mut input = Input::new(Bindings::default());
    input.present_only();
    let typed =
        feed(&mut input, &[press(Key::Letter('G')), press(Key::Digit(7)), press(Key::Enter)]);
    assert_eq!(typed, vec![Action::GoToType('7'), Action::GoToAccept]);
    for action in
        [Action::GoToType('7'), Action::GoToBackspace, Action::GoToAccept, Action::GoToCancel]
    {
        assert!(!action.is_authoring(), "{action:?} is navigation");
        assert!(!action.repeats_on_hold(), "{action:?} once a press");
    }
}
