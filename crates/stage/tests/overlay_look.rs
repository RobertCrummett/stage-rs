//! What the developer overlay actually looks like (§36).
//!
//! Everything else about the overlay is tested by asking it questions: does the
//! survey find this, does the expression read that, does the key toggle it.
//! None of that catches a label drifting behind a figure, an arrow pointing the
//! wrong way, or two things printing on top of each other — which are the
//! failures a developer tool actually has, and which have each happened here
//! during its writing.
//!
//! So this renders the whole thing and compares it against a committed image.
//!
//! # Updating
//!
//! ```sh
//! UPDATE_GOLDEN=1 cargo test -p stage --test overlay_look
//! ```
//!
//! Then **look at the image** before committing it. A golden test accepted
//! without looking is a test that agrees with whatever the code does.
//!
//! # Why a deck built here rather than a reference deck
//!
//! The reference decks name one or two things each, which is the right way to
//! write a talk and the wrong way to exercise a tool. This one is built to put
//! every part of the overlay on screen at once: several anchors, positive and
//! negative offsets, a stated size and a fitted one, a hidden object, a name
//! long enough to collide with its neighbour, and one thing with no name at all.

use stage::prelude::*;
use stage_core::{Abs, Color as CoreColour, Point, Rect, Size, Transform};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Action, Compiled, FontRequest, Session};
use stage_testkit::{Rgba, Tolerance, check_golden};

/// Wide enough that sixteen-point labels are legible in the reference, narrow
/// enough that the file stays small.
const WIDTH: u32 = 1600;

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: Some(CoreColour::BLACK),
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            size: Some(pt(30.0)),
            font: Some("Arial".into()),
            fill: Some(CoreColour::rgb(120, 120, 120)),
            ..stage_doc::TextStyle::default()
        },
    }
}

fn slab(width: f64, height: f64) -> Content {
    boxed()
        .width(inches(width))
        .height(inches(height))
        .fill(CoreColour::rgb(38, 42, 50))
        .into_content()
}

/// A slide built to put every part of the overlay on screen at once.
fn exercised() -> Content {
    content![
        // Top left, both offsets positive, a stated size.
        place(Top + Left).at(inches(0.9), inches(1.8)).body(tag("ratio", slab(5.4, 3.2))),
        // Top right, a negative horizontal offset measured inward.
        place(Top + Right).at(inches(-0.9), inches(1.8)).body(tag("ternary", slab(5.4, 3.2))),
        // Bottom centre, a negative vertical offset, and a size that fits.
        place(Bottom + Center)
            .dy(inches(-1.2))
            .body(tag("caption", text("a caption that fits its own words"))),
        // No offset at all: no arrows, just a box.
        place(Horizon + Left).body(tag("edge", slab(0.4, 1.2))),
        // Never named, so it appears only because the pointer is on it.
        place(Top + Left).at(inches(6.7), inches(6.0)).body(slab(2.4, 1.4)),
    ]
}

/// Renders the slide with the overlay over it, the way the frame loop does.
///
/// With the outlines, whether or not `B` asked for them: every picture in this
/// file but two is *about* the authoring overlay, and most of them show what
/// the pointer is on without having switched anything on.
fn frame(session: &Session) -> Rgba {
    picture(session, true)
}

/// The same, and with outlines only if they were asked for.
///
/// What the frame loop does, and what a picture of a *talk* needs: the light
/// on the pointer is for a room, and a room is not shown the source line of
/// whatever the pointer happens to be over.
fn picture(session: &Session, outlined: bool) -> Rgba {
    let scale = f64::from(WIDTH) / Abs::inches(16.0).to_pt();
    let height = WIDTH * 9 / 16;
    let mut canvas = Canvas::filled(WIDTH, height, CoreColour::BLACK);

    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    // World space, like the frame loop -- and through the same survey the loop
    // uses, so the colours settled across the whole slide rather than per call.
    let outlines = outlined.then(|| session.outline_scene(&session.outline_survey())).flatten();
    // The grid over the slide, faint: see `Session::grid_scene` for why over.
    if session.gridded()
        && let Some(scene) = session.grid_scene()
    {
        scene_render::render(
            &scene,
            &mut canvas,
            session.view(scale),
            None,
            &session.deck.textures,
        );
    }
    // And its numbers, in *screen* space rather than world space, as the frame
    // loop draws them: they hang from the visible edge and stay the same size
    // however far in the camera has gone.
    if session.gridded()
        && let Some(scene) = session.grid_numbers()
    {
        scene_render::render(
            &scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    // Guides next, under everything they are helping with.
    for scene in [session.guide_scene(), outlines, session.measurement(), session.proposal_scene()]
        .into_iter()
        .flatten()
    {
        scene_render::render(
            &scene,
            &mut canvas,
            session.view(scale),
            None,
            &session.deck.textures,
        );
    }
    // The light on the pointer (§18b): in screen space, over the whole window,
    // after everything that belongs to the slide and before the panels of
    // words -- where the frame loop draws it.
    let window = Rect::from_corners(Point::ZERO, Point::new(Abs::inches(16.0), Abs::inches(9.0)));
    if let Some(light) = session.light(window) {
        scene_render::render(
            &light.scene(),
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    // The frame that says a slide is being arranged (§58b), over the light and
    // with the words, where the frame loop draws it.
    if session.arranging() {
        scene_render::render(
            &stage_runtime::arrange::frame(window),
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    // Screen space, like the frame loop: the list of changes, and the scene
    // report under it.
    if let Some(lines) = session.beside()
        && let Some(scene) = match session.list_on_left() {
            true => session.overlay_of(&lines),
            false => session.overlay_right(&lines),
        }
    {
        scene_render::render(
            &scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    Rgba::new(canvas.width(), canvas.height(), bytes).expect("a canvas")
}

fn session() -> Session {
    let mut session = Session::new(Compiled::compile_content(
        &exercised(),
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

/// Every named object with its box, colour, anchor, arrows and source line.
#[test]
fn the_bounds_overlay_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleBounds);
    if let Err(message) = check_golden("overlay_bounds", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The same, with the pointer on a named object: it gains its expression and
/// its size.
#[test]
fn pointing_at_something_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleBounds);
    session.act(&Action::Pointer(at(3.0, 3.0)));
    if let Err(message) = check_golden("overlay_pointed", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The pointer on something the deck never named: it is outlined anyway, with
/// the line that wrote it standing in for the name.
#[test]
fn pointing_at_something_unnamed_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleBounds);
    session.act(&Action::Pointer(at(7.5, 6.5)));
    if let Err(message) = check_golden("overlay_unnamed", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// A measurement across the slide, snapped at both ends.
#[test]
fn a_measurement_looks_right() {
    let mut session = session();
    session.act(&Action::MeasureFrom(at(6.32, 5.02)));
    session.act(&Action::MeasureTo(at(9.72, 1.82)));
    if let Err(message) = check_golden("overlay_ruler", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The scene report, over on the right.
///
/// Pointed at the caption rather than at a box, so the report has typography in
/// it: a box holds no text, and `set in` is the line most worth looking at.
#[test]
fn the_inspector_looks_right() {
    let mut session = session();
    // Computed rather than guessed: a hand-picked point that lands a hair
    // outside makes the report vanish and the test pass on an empty picture.
    let scene = session.deck.slide(0).expect("a slide");
    let caption = stage_runtime::outline::survey(scene)
        .into_iter()
        .find(|object| object.name == "caption")
        .expect("the caption");
    session.act(&Action::Pointer(Point::new(
        (caption.bounds.min.x + caption.bounds.max.x) / 2.0,
        (caption.bounds.min.y + caption.bounds.max.y) / 2.0,
    )));
    session.act(&Action::Inspect);
    // The picture must actually contain a report, or this asserts nothing.
    assert!(session.inspection().is_some(), "the pointer should be over the caption");
    if let Err(message) = check_golden("overlay_inspect", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// An object a step has hidden is still outlined, dimmer, and marked.
///
/// "Why does my step reveal nothing?" is one of the questions the overlay
/// exists to answer, and the answer is usually that the object is somewhere
/// unexpected — which cannot be seen at all if it is only drawn when visible.
#[test]
fn a_hidden_object_looks_right() {
    #[rustfmt::skip] let slide = stage_doc::Slide { // kept as it is: see `taking` below
        body: exercised(),
        steps: vec![stage_doc::Step {
            label: None, taking: None, // on one line: the overlay's goldens print this file's line numbers
            changes: vec![stage_doc::Change::Hide("ternary".to_string())],
        }],
    };
    let mut session = Session::new(Compiled::compile_slides(
        std::slice::from_ref(&slide),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleBounds);
    session.act(&Action::Advance);
    // A step's change is *faded*, so it is not done when the key is pressed.
    // The golden harness runs the animation out for the same reason.
    for _ in 0..120 {
        if !session.tick(std::time::Duration::from_millis(16)) {
            break;
        }
    }

    // The point of the test: it is still surveyed, and marked.
    let survey = session.outline_survey();
    let ternary = survey.iter().find(|o| o.name == "ternary").expect("still outlined");
    assert!(ternary.hidden, "a hidden object must be marked as one");

    if let Err(message) = check_golden("overlay_hidden", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// A size being chosen by eye: a dashed ghost and the call to type.
///
/// Dashed on purpose. A solid outline would look like the object at its new
/// size, and the object is *not* at its new size — a width is a layout input
/// and re-laying a slide out is a compile step this runtime does not have.
#[test]
fn a_size_being_chosen_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleBounds);
    // Arranging, and with `ratio` chosen: the handles are on what is selected.
    session.act(&Action::ToggleArrange);
    session.act(&Action::Activate(at(3.0, 3.0)));
    // `ratio` runs from 0.9 to 6.3 across; take its right edge out to 7.4.
    session.act(&Action::Grab(at(6.3, 3.4)));
    session.act(&Action::DragTo(at(7.4, 3.4)));
    assert!(session.proposal().is_some(), "the edge should have been grabbed");

    if let Err(message) = check_golden("overlay_resize", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// A drag that snapped, showing the line it lined up with.
#[test]
fn a_snapping_drag_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleBounds);
    session.act(&Action::ToggleArrange);
    // `edge` is a small slab at the left; drag it until its top lines up with
    // the two figures' top at 1.8 in.
    session.act(&Action::Grab(at(0.2, 4.5)));
    session.act(&Action::DragTo(at(3.6, 2.35)));
    assert!(!session.snapped_guides().is_empty(), "it should have snapped to something");

    if let Err(message) = check_golden("overlay_guides", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The inch grid: the coordinate system every offset in a deck is written in.
#[test]
fn the_grid_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleGrid);
    session.act(&Action::ToggleBounds);
    assert!(session.gridded());
    if let Err(message) = check_golden("overlay_grid", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The grid gets finer as the camera moves in, and the step is principled.
///
/// A fixed inch is right at rest and wrong once the camera moves in: at six
/// times, an inch is most of the screen and the grid stops answering "where is
/// this edge" at the precision the zoom was for.
#[test]
fn the_grid_gets_finer_when_zoomed_in() {
    let mut session = session();
    assert_eq!(session.grid_step(), 1.0, "an inch at rest");

    // A half-inch is 36 pt on the page, so it earns its place a little past
    // 1.3x; a quarter-inch is 18 pt and needs about 2.6x.
    session
        .look_at(stage_runtime::Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 2.0));
    assert_eq!(session.grid_step(), 0.5);

    session
        .look_at(stage_runtime::Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 6.0));
    assert_eq!(session.grid_step(), 0.25);

    // And no finer, however far in: an eighth of an inch is not a unit anybody
    // writes, and the lines would be closer than the things being measured.
    session
        .look_at(stage_runtime::Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 40.0));
    assert_eq!(session.grid_step(), 0.25);
}

/// Zoomed in, with a finer grid: whole inches still stand out from the
/// subdivisions.
#[test]
fn a_zoomed_grid_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleGrid);
    // Two times: a half-inch is 72 pt on screen and earns its place; a quarter
    // is 36 and does not. Three times would already be quarters.
    session
        .look_at(stage_runtime::Camera::new(Point::new(Abs::inches(4.0), Abs::inches(3.5)), 2.0));
    assert_eq!(session.grid_step(), 0.5, "half-inch lines at twice");
    if let Err(message) = check_golden("overlay_grid_zoomed", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// Labels that would land on each other are nudged apart.
///
/// Two objects close together put two labels in the same place, and a name
/// printed over another name is worse than either alone.
///
/// **This image contains its own source line numbers.** The bounds overlay
/// prints where each placement was written (§66), so `overlay_crowded.png` has
/// `overlay_look.rs:NNN` in it four times, and adding or removing a line
/// anywhere above these `place` calls moves them. That is the overlay working,
/// not the test breaking — regenerate the reference with `UPDATE_GOLDEN=1` and
/// check that the line numbers are the only thing that moved.
#[test]
fn crowded_labels_look_right() {
    // Four blocks stacked close enough that their labels collide.
    let crowded = content![
        place(Top + Left).at(inches(1.0), inches(1.2)).body(tag("first", slab(3.0, 0.5))),
        place(Top + Left).at(inches(1.0), inches(1.9)).body(tag("second", slab(3.0, 0.5))),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(tag("third", slab(3.0, 0.5))),
        place(Top + Left).at(inches(1.0), inches(3.3)).body(tag("fourth", slab(3.0, 0.5))),
    ];
    let mut session = Session::new(Compiled::compile_content(
        &crowded,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::ToggleBounds);

    // No two labels share any area.
    let scene = session.outline_scene(&session.outline_survey()).expect("an outline");
    let labels: Vec<stage_core::Rect> = scene
        .nodes()
        .iter()
        .filter(|node| node.placement.is_some())
        .map(|node| scene.world_bounds(node.id))
        .filter(|bounds| bounds.width() > Abs::ZERO)
        .collect();
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            let over =
                a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y;
            assert!(!over, "two labels overlap: {a:?} and {b:?}");
        }
    }

    if let Err(message) = check_golden("overlay_crowded", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// A slide to point at: light, like most of what a talk shows, with a figure
/// of several parts and words beside it.
///
/// Not the slide the rest of this file uses. That one is black with dark
/// slabs, which is right for reading outlines against and would make a shadow
/// a picture of nothing.
fn pointed_at() -> Session {
    let paper = CoreColour::rgb(246, 244, 238);
    let ink = CoreColour::rgb(40, 44, 52);
    let panel = |fill: CoreColour, label: &str| {
        boxed()
            .width(inches(2.9))
            .height(inches(2.2))
            .fill(fill)
            .inset(inches(0.15))
            .body(text(label).size(pt(20.0)).fill(CoreColour::WHITE))
    };
    let slide = content![
        place(Top + Left).at(inches(0.9), inches(0.6)).body(text("Four panels, one of them meant")),
        place(Top + Left)
            .at(inches(0.9), inches(1.9))
            .body(panel(CoreColour::rgb(52, 101, 164), "a  magnetics")),
        place(Top + Left)
            .at(inches(4.1), inches(1.9))
            .body(panel(CoreColour::rgb(196, 80, 60), "b  gravity")),
        place(Top + Left)
            .at(inches(0.9), inches(4.4))
            .body(panel(CoreColour::rgb(78, 154, 86), "c  topography")),
        place(Top + Left)
            .at(inches(4.1), inches(4.4))
            .body(panel(CoreColour::rgb(140, 96, 168), "d  residual")),
        place(Top + Left).at(inches(8.0), inches(2.2)).body(boxed().width(inches(7.0)).body(
            text("The anomaly is in panel b, north of the fault. ")
                + text("Everything else on this slide is context for it.")
        )),
        place(Bottom + Right).at(inches(-0.6), inches(-0.4)).body(text("7").size(pt(22.0))),
    ];
    let page = stage_doc::Page {
        fill: Some(paper),
        text: stage_doc::TextStyle {
            size: Some(pt(30.0)),
            font: Some("Arial".into()),
            fill: Some(ink),
            ..stage_doc::TextStyle::default()
        },
        ..page()
    };
    let mut session = Session::new(Compiled::compile_content(
        &slide,
        page,
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

/// Lets the light finish coming on.
fn lit(session: &mut Session) {
    for _ in 0..60 {
        if !session.tick(std::time::Duration::from_millis(16)) {
            break;
        }
    }
}

/// The light on the pointer: the screen in shadow, and the part that is meant
/// left as it was.
#[test]
fn the_light_on_the_pointer_looks_right() {
    let mut session = pointed_at();
    session.act(&Action::Pointer(at(5.55, 3.0)));
    session.act(&Action::ToggleSpotlight);
    lit(&mut session);
    assert!(session.light(Rect::from_corners(at(0.0, 0.0), at(16.0, 9.0))).is_some());
    let seen = picture(&session, session.outlining());
    if let Err(message) = check_golden("overlay_spotlight", &seen, Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// The same hand, with the view taken in: the light is as wide on the screen
/// as it was, and what is in it is bigger.
///
/// This is the picture the feature is for -- a figure zoomed into, the zoom
/// held, and one part of it pointed at.
#[test]
fn the_light_is_as_wide_however_far_in_the_view_is() {
    let mut session = pointed_at();
    session.act(&Action::ZoomSlideBy { factor: 2.2, at: at(5.55, 3.0) });
    session.act(&Action::Pointer(at(4.6, 2.5)));
    session.act(&Action::ToggleSpotlight);
    // A notch of the wheel, which with the light on is the light's.
    session.act(&Action::ZoomBy { factor: 1.21, at: at(4.6, 2.5) });
    lit(&mut session);
    assert!((session.camera().zoom - 2.2).abs() < 1e-9, "the wheel did not move the view");
    let seen = picture(&session, session.outlining());
    if let Err(message) = check_golden("overlay_spotlight_zoomed", &seen, Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// A slide with things on top of each other, which is what a slide is (§12):
/// a figure, a panel drawn over the lower part of it, and words on the panel.
/// And one figure off to the side with nothing over it.
fn overlapping() -> Session {
    let slide = content![
        place(Top + Left).at(inches(0.9), inches(1.2)).body(tag(
            "figure",
            boxed().width(inches(6.6)).height(inches(5.2)).fill(CoreColour::rgb(52, 80, 120))
        )),
        place(Top + Left).at(inches(1.4), inches(4.3)).body(
            boxed()
                .width(inches(5.6))
                .height(inches(1.7))
                .fill(CoreColour::new(0.0, 0.0, 0.0, 0.7))
        ),
        place(Top + Left)
            .at(inches(1.7), inches(4.8))
            .body(text("annotated in place").fill(CoreColour::rgb(240, 240, 240))),
        place(Bottom + Left).at(inches(0.9), inches(-0.7)).body(tag("detail", slab(4.2, 1.4))),
    ];
    let mut session = Session::new(Compiled::compile_content(
        &slide,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

/// A slide being arranged: the frame, the thing chosen from under another, a
/// thing a press would take, and the list of what the deck would have to say.
///
/// The picture is of the whole of §58b at once. The words are on top, so the
/// first click took the words; the second, in the same place, took the panel
/// under them -- `2 of 3` -- and the drag that followed began *on the words*
/// and moved the panel, because a drag that begins inside what is selected is
/// a drag of it. The pointer then went to the figure at the bottom, which is
/// outlined more quietly: that is what a press there would take.
#[test]
fn a_slide_being_arranged_looks_right() {
    let mut session = overlapping();
    session.act(&Action::ToggleArrange);

    // On the words, which are over the panel, which is over the figure.
    let on_the_words = at(2.4, 5.0);
    session.act(&Action::Grab(on_the_words));
    session.act(&Action::Drop);
    session.act(&Action::Activate(on_the_words));
    session.act(&Action::Grab(on_the_words));
    session.act(&Action::Drop);
    session.act(&Action::Activate(on_the_words));
    let lines = session.arrangement().expect("it is being arranged").join("\n");
    assert!(lines.contains("2 of 3 here"), "the second click went down one: {lines}");

    // Held by the words and moved: what moves is what was chosen.
    session.act(&Action::Grab(on_the_words));
    session.act(&Action::DragTo(at(2.9, 4.6)));
    session.act(&Action::Drop);
    let changes = session.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].was_call(), ".at(inches(1.40), inches(4.30))");
    assert_eq!(changes[0].line(), "place(Top + Left).at(inches(1.90), inches(3.90))");

    // And the pointer on to something else.
    session.act(&Action::Pointer(at(2.0, 7.6)));

    if let Err(message) = check_golden("overlay_arranging", &frame(&session), Tolerance::EXACT) {
        panic!("{message}");
    }
}

/// `shift-B` a second time: the page's edge alone, without the lines or their
/// numbers. Seen from a little way out, which is where the edge is the
/// question -- at rest it is the edge of the picture as well.
#[test]
fn the_pages_edge_alone_looks_right() {
    let mut session = session();
    session.act(&Action::ToggleGrid);
    session.act(&Action::ToggleGrid);
    assert_eq!(session.grid(), stage_runtime::Grid::Edge);
    session
        .look_at(stage_runtime::Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 0.85));
    // Without the outlines `frame` always adds: this is a picture of the edge.
    if let Err(message) =
        check_golden("overlay_page_edge", &picture(&session, false), Tolerance::EXACT)
    {
        panic!("{message}");
    }
}
