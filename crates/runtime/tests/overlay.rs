//! The developer overlay draws, says true things, and changes nothing (§58).
//!
//! A window cannot be opened in a test, so what is checked here is the part
//! that is not the window: that the toggle works, that the overlay puts ink on
//! a canvas where it says it will, and that turning it on and off leaves the
//! slide underneath exactly as it was.

use stage_core::{Abs, Color, Transform};
use stage_doc::{Page, TextStyle};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Action, Compiled, FontRequest, Session, debug};

/// The backend the overlay names. These tests are about the overlay rather
/// than about which renderer drew, so it is fixed.
const SOFTWARE: stage_runtime::debug::Backend = stage_runtime::debug::Backend {
    name: "software",
    device: None,
    declined: 0,
    failed_bands: 0,
    uploaded: None,
};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            font: Some("Arial".into()),
            ..TextStyle::default()
        },
    }
}

fn session() -> Session {
    Session::new(Compiled::compile_content(
        &stage_doc::Content::from("A slide".to_string()),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ))
}

/// Renders the current slide, and the overlay if it is showing.
fn frame(session: &Session, width: u32) -> Canvas {
    let mut canvas = Canvas::filled(width, width * 9 / 16, Color::BLACK);
    let scale = f64::from(width) / Abs::inches(16.0).to_pt();
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    if session.debugging()
        && let Some(scene) =
            session.overlay_of(&debug::report(session, Some(60.0), Some(0.016), SOFTWARE))
    {
        scene_render::render(
            &scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    canvas
}

/// How much ink is in the top-left corner, where the overlay sits.
fn corner_ink(canvas: &Canvas) -> u64 {
    let width = canvas.width() as usize;
    let (w, h) = (width / 3, canvas.height() as usize / 3);
    let pixels = canvas.pixels();
    (0..h)
        .flat_map(|y| (0..w).map(move |x| y * width + x))
        .map(|i| u64::from(pixels[i].to_rgba8()[0]))
        .sum()
}

#[test]
fn the_key_toggles_the_overlay() {
    let mut session = session();
    assert!(!session.debugging(), "a talk does not open with diagnostics on it");
    session.act(&Action::ToggleDebug);
    assert!(session.debugging());
    session.act(&Action::ToggleDebug);
    assert!(!session.debugging());
}

#[test]
fn the_overlay_puts_ink_where_it_says_it_will() {
    let mut session = session();
    let before = corner_ink(&frame(&session, 960));
    session.act(&Action::ToggleDebug);
    let after = corner_ink(&frame(&session, 960));
    assert!(
        after > before + 10_000,
        "the overlay drew nothing in the corner it lives in: {before} then {after}"
    );
}

#[test]
fn turning_it_off_leaves_the_slide_as_it_was() {
    // A diagnostic that perturbs what it diagnoses is worse than none.
    let mut session = session();
    let plain: Vec<u8> = frame(&session, 480).pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    session.act(&Action::ToggleDebug);
    let _ = frame(&session, 480);
    session.act(&Action::ToggleDebug);
    let again: Vec<u8> = frame(&session, 480).pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    assert_eq!(plain, again, "the slide did not come back the way it went");
}

#[test]
fn what_it_says_follows_the_camera() {
    let mut session = session();
    let at_rest = debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
    assert!(at_rest.iter().any(|line| line.contains("1.00x")), "{at_rest:?}");

    session.act(&Action::ZoomBy {
        factor: 4.0,
        at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
    });
    for _ in 0..80 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            break;
        }
    }
    let zoomed = debug::report(&session, Some(60.0), Some(0.016), SOFTWARE);
    assert!(
        zoomed.iter().any(|line| line.contains("4.00x")),
        "the overlay must report where the camera actually is: {zoomed:?}"
    );
}

/// A slide naming two objects, one of which a step reveals.
fn tagged() -> Session {
    use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};
    let placed = |name: &str, y: f64| Item::Placed {
        align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
        dx: Relative::from(Abs::inches(1.0)),
        dy: Relative::from(Abs::inches(y)),
        body: Content::from(vec![Item::Tagged {
            name: name.to_string(),
            body: Content::from(vec![Item::Text {
                text: name.to_string(),
                style: TextStyle::default(),
            }]),
            origin: None,
        }]),
        origin: None,
    };
    let body = Content::from(vec![placed("here", 1.0), placed("later", 4.0)]);
    let slide = stage_doc::Slide {
        body,
        steps: vec![stage_doc::Step {
            label: None,
            changes: vec![stage_doc::Change::Show("later".to_string())],
            taking: None,
        }],
    };
    Session::new(Compiled::compile_slides(
        &[slide],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ))
}

#[test]
fn outlines_name_every_tagged_object() {
    let session = tagged();
    let Some(scene) = session.outlines() else {
        stage_testkit::skip("nothing compiled (fonts?)");
        return;
    };
    // Two boxes and two labels, so more shapes than either alone.
    let shapes =
        scene.nodes().iter().filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_))).count();
    assert!(shapes > 2, "only {shapes} shapes: the boxes or the labels are missing");
}

#[test]
fn an_object_a_step_has_not_revealed_is_still_outlined() {
    // The question this answers is "why does my step reveal nothing?", and the
    // answer is usually that the object is somewhere unexpected — which cannot
    // be seen at all if hidden objects are skipped.
    let session = tagged();
    let with_hidden = session.outlines().map(|s| s.nodes().len());
    let Some(with_hidden) = with_hidden else {
        stage_testkit::skip("nothing compiled (fonts?)");
        return;
    };
    let mut shown = tagged();
    shown.act(&Action::Advance);
    let revealed = shown.outlines().expect("still outlined").nodes().len();
    assert_eq!(
        with_hidden, revealed,
        "the same objects should be outlined whether or not a step has revealed them"
    );
}

#[test]
fn a_slide_that_names_nothing_is_not_outlined() {
    assert!(
        session().outlines().is_none(),
        "a slide with no tags on it should draw no outlines at all"
    );
}

#[test]
fn outlining_is_a_separate_switch_from_the_overlay() {
    let mut session = session();
    assert!(!session.outlining());
    session.act(&Action::ToggleBounds);
    assert!(session.outlining(), "B turns outlines on");
    assert!(!session.debugging(), "and does not turn the overlay on with them");
    session.act(&Action::ToggleBounds);
    assert!(!session.outlining());
}

/// F1 shows the keys, and shows them because the bindings say so.
#[test]
fn the_help_toggles_and_changes_nothing_else() {
    let mut session = session();
    assert!(!session.helping());
    session.act(&Action::ToggleHelp);
    assert!(session.helping(), "F1 should show the keys");

    let before = (session.slide(), session.state(), session.camera());
    session.act(&Action::ToggleHelp);
    assert!(!session.helping(), "and hide them again");
    assert_eq!(before.0, session.slide());
    assert_eq!(before.1, session.state());
    assert!(before.2.close_to(&session.camera(), 1e-12));
}

/// The overlay is a scene like any other, so it can be laid out and drawn.
#[test]
fn the_key_list_lays_out() {
    let session = session();
    let lines = stage_runtime::debug::keys(&stage_runtime::Bindings::default());
    let scene = session.overlay_of(&lines).expect("the keys should lay out");
    assert!(scene.len() > lines.len(), "every line should have reached the scene");
}

/// `i` reports on whatever is under the pointer, and says nothing about
/// nothing.
#[test]
fn the_inspector_reports_on_what_is_pointed_at() {
    use stage_core::{Point, Size};

    let mut session = tagged();
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    // Off by default, and off means silent even with the pointer over
    // something.
    session.act(&Action::Pointer(Point::new(Abs::inches(1.5), Abs::inches(1.4))));
    assert!(session.inspection().is_none());

    session.act(&Action::Inspect);
    let report = session.inspection().expect("a report").join(
        "
",
    );
    assert!(report.contains("name       <here>"), "{report}");
    assert!(report.contains("world bnds"), "{report}");
    // The same text `inspect` prints from a shell, from the same function...
    assert!(report.contains("ancestors"), "{report}");
    // ...plus the arithmetic that put it there, which lives on an ancestor: a
    // tag around text sits inside the placement, so a report about the named
    // thing would otherwise say everything except the number asked about.
    assert!(report.contains("placed by  place(Top + Left)"), "{report}");

    // Over the background it says nothing rather than reporting about nothing:
    // an inspector that says "no node" whenever the mouse drifts is one nobody
    // leaves on.
    session.act(&Action::Pointer(Point::new(Abs::inches(14.0), Abs::inches(8.0))));
    assert!(session.inspection().is_none());

    // And it toggles off.
    session.act(&Action::Pointer(Point::new(Abs::inches(1.5), Abs::inches(1.4))));
    assert!(session.inspection().is_some());
    session.act(&Action::Inspect);
    assert!(session.inspection().is_none());
}

/// `i` follows the pointer, the same way `B` does.
///
/// Reported as a usability complaint and it was a real defect: the inspector
/// recomputed itself from the live pointer on every frame, and no frame was
/// ever asked for. `Action::Pointer` marked the session dirty only while the
/// *bounds* overlay was up, so `i` showed whatever had been under the mouse
/// when it was switched on, and `B` tracked the mouse — two tools answering the
/// same question, behaving differently.
///
/// The assertion is about the **redraw**, not about `inspection()`, which was
/// right all along. That is why
/// `the_inspector_reports_on_what_is_pointed_at` passed throughout: it asks the
/// model, and the model was never the problem.
#[test]
fn the_inspector_asks_for_a_redraw_when_the_pointer_moves() {
    use stage_core::{Point, Size};

    let on_it = Point::new(Abs::inches(1.5), Abs::inches(1.4));
    let elsewhere = Point::new(Abs::inches(14.0), Abs::inches(8.0));

    for (what, turn_on) in [("i", Action::Inspect), ("B", Action::ToggleBounds)] {
        let mut session = tagged();
        session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
        session.act(&Action::Pointer(on_it));
        session.act(&turn_on);
        session.drawn();
        assert!(!session.is_dirty(), "{what}: the frame has just been drawn");
        assert!(session.follows_the_pointer(), "{what} draws from where the pointer is");

        session.act(&Action::Pointer(elsewhere));
        assert!(
            session.is_dirty(),
            "{what}: moving the pointer must ask for a redraw, or what is on screen is a report              about where the mouse used to be"
        );

        // And moving it nowhere does not: a redraw per mouse event during a
        // talk is a frame spent on nothing, which is why this is a list of
        // overlays rather than an unconditional `true`.
        session.drawn();
        session.act(&Action::Pointer(elsewhere));
        assert!(!session.is_dirty(), "{what}: the pointer did not actually move");
    }
}

/// And with both off, the mouse costs nothing.
#[test]
fn a_still_talk_does_not_redraw_because_the_mouse_moved() {
    use stage_core::{Point, Size};

    let mut session = tagged();
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.drawn();
    assert!(!session.follows_the_pointer(), "nothing on screen reads the pointer");

    session.act(&Action::Pointer(Point::new(Abs::inches(1.5), Abs::inches(1.4))));
    assert!(
        !session.is_dirty(),
        "a presentation is not an editor: with every overlay off, moving the mouse must not \
         cost a frame"
    );
    // The pointer is still recorded, so turning an overlay on later knows where
    // it is without waiting for the next movement.
    session.act(&Action::Inspect);
    assert!(session.inspection().is_some(), "the pointer was tracked even while nothing drew it");
}

/// It reads and never writes, like everything else in the overlay.
#[test]
fn inspecting_changes_nothing() {
    use stage_core::{Point, Size};

    let mut session = tagged();
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::Pointer(Point::new(Abs::inches(1.5), Abs::inches(1.4))));

    let before = (session.slide(), session.state(), session.camera());
    session.act(&Action::Inspect);
    let _ = session.inspection();
    assert_eq!(before.0, session.slide());
    assert_eq!(before.1, session.state());
    assert!(before.2.close_to(&session.camera(), 1e-12));
}

/// Tab cycles named objects in document order, the same way on every run.
///
/// A guard rather than a fix: `Scene::named` walks the node list, so this
/// already held. It is worth asserting because a key whose sequence is not
/// reproducible is one nobody can learn, and the thing that guarantees it — a
/// name index that is a `HashMap` being deliberately not iterated — is the kind
/// of detail a later change can lose without noticing.
#[test]
fn tab_cycles_in_document_order_every_time() {
    let order = |session: &mut Session| {
        let mut seen = Vec::new();
        for _ in 0..4 {
            session.act(&Action::FocusNext);
            seen.push(session.attention().map(str::to_string));
        }
        seen
    };
    let once = order(&mut tagged());
    // Two names on this slide, in the order the slide writes them.
    assert_eq!(
        once,
        vec![
            Some("here".to_string()),
            Some("later".to_string()),
            Some("here".to_string()),
            Some("later".to_string()),
        ]
    );
    for _ in 0..8 {
        assert_eq!(order(&mut tagged()), once);
    }
}

/// And what Tab framed is what the overlay treats as the subject.
///
/// The overlay's focus was the *pointer's*, so a presenter driving from the
/// keyboard got none of the detail.
#[test]
fn tab_makes_the_overlay_focus_what_it_framed() {
    let mut session = tagged();
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleBounds);

    // Nothing pointed at and nothing framed: no subject.
    assert!(session.outline_survey().iter().all(|object| !object.focused));

    session.act(&Action::FocusNext);
    let survey = session.outline_survey();
    let focused: Vec<&str> =
        survey.iter().filter(|object| object.focused).map(|object| object.name.as_str()).collect();
    assert_eq!(focused, vec!["here"], "Tab should make what it framed the subject");
}

/// Turning the bounds on says nothing, whether or not the slide names anything.
///
/// It used to announce "this slide names nothing" on a slide without tags, so
/// that a first press there would not look like a broken key. On a talk that
/// tags little that was nearly every press, and read as a complaint about the
/// slide; the presenter asked for it to go.
#[test]
fn turning_on_the_bounds_announces_nothing() {
    let mut plain = session();
    assert!(plain.outlines().is_none(), "the plain session names nothing");
    plain.act(&Action::ToggleBounds);
    assert_eq!(plain.announcement(), None, "a slide with no names");

    let mut named = tagged();
    named.act(&Action::ToggleBounds);
    assert_eq!(named.announcement(), None, "a slide with names");
}

/// Turning the inspector on with the pointer over nothing says so.
///
/// The same failure `B` had on a deck that names nothing: a key that draws
/// nothing and says nothing is indistinguishable from a broken one.
#[test]
fn inspecting_nothing_explains_itself() {
    use stage_core::{Point, Size};

    let mut session = tagged();
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    // Well clear of anything.
    session.act(&Action::Pointer(Point::new(Abs::inches(14.0), Abs::inches(8.0))));
    session.act(&Action::Inspect);
    let said = session.announcement().unwrap_or_default().to_string();
    assert!(said.contains("nothing under the pointer"), "{said}");

    // Over something, it just works and says nothing. The first announcement
    // stands for three seconds, so the clock has to move past it -- otherwise
    // this would be reading the previous answer.
    session.tick(std::time::Duration::from_secs(4));
    session.act(&Action::Inspect);
    session.act(&Action::Pointer(Point::new(Abs::inches(1.5), Abs::inches(1.4))));
    session.act(&Action::Inspect);
    assert!(session.inspection().is_some());
    assert!(!session.announcement().is_some_and(|a| a.contains("nothing under the pointer")));
}

/// An announcement costs one redraw when it appears and one when it goes.
///
/// It used to cost every frame for three seconds: `tick` reported movement for
/// the whole countdown, so a deck sitting still redrew its slide a hundred and
/// eighty times to show the same sentence. The words do not change while it is
/// up and the overlay that draws them is cached, so there is nothing new to
/// draw between the two ends (§68).
#[test]
fn an_announcement_redraws_when_it_arrives_and_when_it_goes_and_not_between() {
    use std::time::Duration;

    let mut session = session();
    session.tick(Duration::from_millis(16));

    session.announce("put 1 thing back where the deck put it".to_string());
    assert!(session.is_dirty(), "the frame it appears on is drawn");
    assert!(session.announcement().is_some());

    // A second of standing still, well inside the three it stays up.
    let mut awake = 0;
    for _ in 0..60 {
        if session.tick(Duration::from_millis(16)) {
            awake += 1;
        }
    }
    assert_eq!(awake, 0, "nothing changed, so nothing had to be redrawn");
    assert!(session.announcement().is_some(), "and it is still up");

    // Run it out. Exactly one frame reports movement: the one it goes on.
    let mut awake = 0;
    for _ in 0..200 {
        if session.tick(Duration::from_millis(16)) {
            awake += 1;
        }
    }
    assert!(session.announcement().is_none(), "it went");
    assert_eq!(awake, 1, "the frame it leaves on is drawn, and only that one");
}

#[test]
fn a_line_as_long_as_a_program_may_send_is_cut_to_fit() {
    // 64 KiB in one note, which is what the protocol allows. Set whole it took
    // longer than a frame and covered the slide it was reporting on.
    let session = session();
    let Some(short) = session.overlay_of(&["a note".to_string()]) else {
        stage_testkit::skip("no font to set it in");
        return;
    };
    let long = session.overlay_of(&["déjà vu ".repeat(64 * 1024 / 10)]).expect("a scene");
    let height = |scene: &stage_scene::Scene| {
        scene
            .nodes()
            .iter()
            .map(|node| scene.world_bounds(node.id).height().to_pt())
            .fold(0.0, f64::max)
    };
    assert!(height(&long) > height(&short));
    assert!(height(&long) < Abs::inches(3.0).to_pt(), "{} pt tall", height(&long));
}

#[test]
fn the_report_is_written_again_a_few_times_a_second_and_at_once_for_a_hand() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut refresh = debug::Refresh::default();
    assert!(!refresh.is_owed(at(0)), "nothing has been drawn");
    assert!(refresh.is_due("slide 1", at(0)));
    assert!(!refresh.is_owed(at(1000)), "a talk standing still is not drawn for this");

    // Sixty frames in a second are four reports.
    let written = (1..=60).filter(|n| refresh.is_due("slide 1", at(n * 1000 / 60))).count();
    assert!((3..=4).contains(&written), "written {written} times");

    // What a hand did is there on the frame it happened.
    assert!(refresh.is_due("slide 2", at(1001)));
    // And the last frame before everything stops does not leave it behind.
    assert!(!refresh.is_due("slide 2", at(1100)));
    assert!(!refresh.is_owed(at(1200)));
    assert!(refresh.is_owed(at(1251)));
    assert!(refresh.is_due("slide 2", at(1251)));
    assert!(!refresh.is_owed(at(5000)), "once is enough");
}
