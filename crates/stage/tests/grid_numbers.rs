//! The inch grid's numbers, once they had to follow the camera.
//!
//! §4.2 makes absolute placement primary, and every offset in a deck is inches
//! from an anchor, so `shift-B` draws that coordinate system: "about a third of
//! the way across" becomes "six inches" without measuring anything.
//!
//! It answered that question only at rest. The numbers were laid out in world
//! space at the page's own top and left edges, so zooming into the middle of a
//! slide — which is exactly when a presenter has lost track of where they are —
//! left them off screen, and zooming *near* one made an 11pt number sixty
//! points tall.
//!
//! They are their own scene now, in viewport points, pinned to the visible
//! edge. These are the claims that makes:
//!
//! - at rest, they are where they always were;
//! - zoomed in, they are on the screen's edge instead of the page's;
//! - they are the same size however far in the camera is;
//! - they get finer as the camera goes in, and never finer than the lines;
//! - off the page there is nothing to measure, and nothing is drawn;
//! - laying them out costs little, and only on frames where the camera moved.
//!
//! The last one is the point that was once argued the other way. The numbers
//! were left at the page's edges deliberately, with a note saying that
//! following the camera would mean a layout pass per frame of a zoom. The cost
//! was real; it was simply much smaller than the thing it was being weighed
//! against, which is what the measurement at the bottom of this file says.

use stage_core::{Abs, Point, Rect, Size};
use stage_runtime::{Action, Camera, Grid, Session};

/// A session on a plain sixteen-by-nine page, with a text font and the grid
/// on.
///
/// `None` where the machine has no font discovery can find, which is the same
/// condition the rest of the suite skips on: a number cannot be laid out
/// without a face to set it in. On, because the numbers are drawn only while
/// the grid's lines are: before that was so this asked a session that had
/// never pressed `shift-B`, and would now skip every test in the file.
fn session() -> Option<Session> {
    let compiled = stage::Deck::new()
        .title("grid")
        .font("Arial")
        .slide(stage_deck::prelude::content![
            stage_deck::prelude::place(stage_deck::prelude::Top + stage_deck::prelude::Left)
                .at(Abs::inches(1.0), Abs::inches(1.0))
                .body(stage_deck::prelude::text("anything at all")),
        ])
        .compile();
    let mut session = Session::new(compiled);
    session.act(&Action::ToggleGrid);
    session.grid_numbers().is_some().then_some(session)
}

/// Every number in a scene, with where its ink starts.
///
/// In viewport points, which is the space the numbers are laid out in — so
/// these are screen positions, and comparing them against the viewport's edges
/// is the whole question.
fn numbers(scene: &stage_scene::Scene) -> Vec<(String, Point)> {
    let mut found: Vec<(String, Point)> = scene
        .nodes()
        .iter()
        .filter_map(|node| {
            let run = node.text.as_ref()?;
            let at = scene.world_transform(node.id).apply(Point::new(Abs::ZERO, Abs::ZERO));
            Some((run.text.clone(), at))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// What the numbers say, in order, for a session's current camera.
fn said(session: &Session) -> Vec<String> {
    let scene = session.grid_numbers().expect("a scene");
    numbers(&scene).into_iter().map(|(text, _)| text).collect()
}

/// The viewport, which for this page is sixteen by nine inches of points.
fn viewport() -> Size {
    Size::new(Abs::inches(16.0), Abs::inches(9.0))
}

/// At rest, the numbers are the whole inches along the page's own edges.
///
/// The behaviour that existed before any of this followed the camera, kept
/// exactly: a still rendered with `--grid` is compared against a committed
/// reference image, and moving these would move it.
#[test]
fn at_rest_the_numbers_are_where_they_always_were() {
    let Some(session) = session() else { return };
    let scene = session.grid_numbers().expect("numbers at rest");
    let found = numbers(&scene);

    // Fifteen across (1..15) and eight down (1..8), with 1..8 appearing twice.
    let mut expected: Vec<String> = (1..16).map(|n: i32| n.to_string()).collect();
    expected.extend((1..9).map(|n: i32| n.to_string()));
    expected.sort();
    let mut got: Vec<String> = found.iter().map(|(text, _)| text.clone()).collect();
    got.sort();
    assert_eq!(got, expected, "not the whole inches of a 16x9 page");

    // The top row sits just under the page's top edge, and the left column just
    // inside its left edge: a couple of points, as before.
    let top_row: Vec<&(String, Point)> =
        found.iter().filter(|(_, at)| at.y < Abs::inches(0.5)).collect();
    assert!(top_row.len() >= 15, "the top row is missing numbers: {top_row:?}");
    for (text, at) in &top_row {
        assert!(at.y >= Abs::ZERO, "{text} is above the page");
    }
}

/// Zoomed into the middle, the numbers move to the edge of the screen.
///
/// The bug this exists for. At four times zoom on the middle of the page, the
/// page's top edge is well above the window, so numbers pinned to it are not on
/// screen — and "where on the page am I?" is hardest to answer at exactly that
/// moment.
#[test]
fn zoomed_in_the_numbers_are_pinned_to_the_screens_edge() {
    let Some(mut session) = session() else { return };
    session.set_viewport(viewport());
    let middle = Point::new(Abs::inches(8.0), Abs::inches(4.5));
    session.look_at(Camera::new(middle, 4.0));

    // The page's top edge really is off screen, or this proves nothing.
    let view = session.camera().view(viewport());
    let page_top = view.apply(Point::new(Abs::ZERO, Abs::ZERO)).y;
    assert!(page_top < Abs::ZERO, "the page's top edge is still on screen: {page_top:?}");

    let scene = session.grid_numbers().expect("numbers while zoomed");
    let found = numbers(&scene);
    assert!(!found.is_empty(), "no numbers at all while zoomed in");

    // Every one of them is inside the window.
    for (text, at) in &found {
        assert!(
            at.x >= Abs::ZERO && at.x <= viewport().width,
            "{text} is off the side of the screen at {at:?}",
        );
        assert!(
            at.y >= Abs::ZERO && at.y <= viewport().height,
            "{text} is off the top or bottom of the screen at {at:?}",
        );
    }
    // And a row of them is near the top edge, rather than at the page's.
    let near_the_top = found.iter().filter(|(_, at)| at.y < Abs::inches(0.5)).count();
    assert!(near_the_top >= 2, "nothing is hanging from the top of the screen: {found:?}");

    // They say where they are on the *page*, which is the point of them: at
    // four times on the middle, the visible slice is inches 6 to 10.
    let texts: Vec<&String> = found.iter().map(|(text, _)| text).collect();
    assert!(
        texts.iter().any(|text| text.starts_with('7') || text.starts_with('8')),
        "the numbers do not say where on the page this is: {texts:?}",
    );
}

/// A number is the same size on screen however far in the camera is.
///
/// In world space an 11pt number becomes 44pt at four times, which is a label
/// as tall as the figure it is labelling. This is the other half of moving them
/// into viewport space, and it is measured off the glyphs rather than asserted
/// about the style that asked for them.
#[test]
fn the_numbers_do_not_grow_with_the_zoom() {
    let Some(mut session) = session() else { return };
    session.set_viewport(viewport());

    let height_of_a_number = |session: &Session| -> f64 {
        let scene = session.grid_numbers().expect("numbers");
        // The tallest thing in it, which for a row of digits is a digit.
        scene.bounds().height().to_pt()
    };

    session.look_at(Camera::framing(viewport()));
    let at_rest = height_of_a_number(&session);
    session.look_at(Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 6.0));
    let zoomed = height_of_a_number(&session);

    // Not the same number -- the *scene* is a row of numbers whose extent
    // depends on how many there are -- so compare a single glyph's height by
    // taking the smallest node bounds instead.
    assert!(at_rest > 0.0 && zoomed > 0.0, "{at_rest} {zoomed}");
    let one_glyph = |session: &Session| -> f64 {
        let scene = session.grid_numbers().expect("numbers");
        scene
            .nodes()
            .iter()
            .filter(|node| matches!(node.kind, stage_scene::NodeKind::Shape(_)))
            .map(|node| scene.local_bounds(node.id).height().to_pt())
            .fold(0.0_f64, f64::max)
    };
    session.look_at(Camera::framing(viewport()));
    let glyph_at_rest = one_glyph(&session);
    session.look_at(Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 6.0));
    let glyph_zoomed = one_glyph(&session);
    assert!(
        (glyph_at_rest - glyph_zoomed).abs() < 0.01,
        "a digit is {glyph_at_rest:.2}pt at rest and {glyph_zoomed:.2}pt at six times zoom",
    );
}

/// The numbers get finer as the camera goes in, and never finer than the lines.
///
/// Whole inches at rest, halves and then quarters once there is room for them —
/// the same ladder the lines use, so a number always sits on a line rather than
/// on a place where a line would be if the grid were finer.
#[test]
fn the_numbers_subdivide_as_the_camera_goes_in() {
    let Some(mut session) = session() else { return };
    session.set_viewport(viewport());
    let middle = Point::new(Abs::inches(8.0), Abs::inches(4.5));

    session.look_at(Camera::framing(viewport()));
    let at_rest = said(&session);
    assert!(at_rest.iter().all(|text| !text.contains('.')), "whole inches at rest: {at_rest:?}");

    let mut seen_halves = false;
    let mut seen_quarters = false;
    for zoom in [2.0, 4.0, 8.0, 16.0] {
        session.look_at(Camera::new(middle, zoom));
        let texts = said(&session);
        assert!(!texts.is_empty(), "nothing at {zoom} times");
        seen_halves |= texts.iter().any(|text| text.ends_with(".5"));
        seen_quarters |= texts.iter().any(|text| text.ends_with(".25"));
        // Never finer than the lines the grid is drawing.
        let lines = session.grid_step();
        for text in &texts {
            let value: f64 = text.parse().expect("a number");
            let steps = value / lines;
            assert!(
                (steps - steps.round()).abs() < 1e-6,
                "{text} is not on a grid line at {zoom} times, where lines are {lines} apart",
            );
        }
    }
    assert!(seen_halves, "half inches never appeared");
    assert!(seen_quarters, "quarter inches never appeared");
}

/// Panned off the slide entirely, there is nothing to measure and nothing drawn.
///
/// The grid is the *page's* coordinate system, and a camera looking at the
/// surround is not looking at a place the page has a number for.
#[test]
fn nothing_is_numbered_off_the_page() {
    let Some(mut session) = session() else { return };
    session.set_viewport(viewport());
    // Far off to the side, at a zoom that leaves the page out of the window.
    session.look_at(Camera::new(Point::new(Abs::inches(-200.0), Abs::inches(-200.0)), 4.0));
    assert!(session.grid_numbers().is_none(), "numbers appeared where the page is not");
}

/// It costs little, and nothing at all on a frame where the camera has not moved.
///
/// The measurement the original decision was made without. Leaving the numbers
/// at the page's edges was justified by "a layout pass per frame of a zoom", and
/// that is what this now does — so the question is whether that pass is
/// anywhere near a frame's budget. A frame of a real deck is about twelve
/// milliseconds (§30).
#[test]
fn laying_the_numbers_out_is_cheap_next_to_a_frame() {
    let Some(mut session) = session() else { return };
    session.set_viewport(viewport());
    session.look_at(Camera::new(Point::new(Abs::inches(8.0), Abs::inches(4.5)), 4.0));

    // Warm, so this measures the layout rather than the first font lookup.
    for _ in 0..10 {
        let _ = session.grid_numbers();
    }

    let runs = 200;
    let started = std::time::Instant::now();
    for _ in 0..runs {
        let _ = session.grid_numbers().expect("numbers");
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
    // Measured, not asserted. A wall-clock bound here is a test of the machine —
    // what else is running, whether the font cache is warm — and the thing this
    // guards against is a *layout pass per frame*, which is milliseconds against
    // microseconds and would be unmissable in the printed number. The property
    // that keeps a resting frame free of even that is below, and is asserted.
    println!("laying out the grid's numbers: {each:.3} ms");

    // And the key does not change while the camera is still, which is what
    // keeps a resting frame free of even that.
    let key = session.grid_numbers_key();
    assert_eq!(key, session.grid_numbers_key(), "the key moves on its own");
    session.look_at(Camera::new(Point::new(Abs::inches(8.1), Abs::inches(4.5)), 4.0));
    assert_ne!(key, session.grid_numbers_key(), "the key did not notice a pan");
}

/// In a window wider than the slide, the numbers hang on the window's edge.
///
/// Fitted by height (`zh`) in a wide window the slide is centred with a bar
/// either side, so the window shows more of the viewport's plane than the
/// viewport. Reported from exactly that: pan the slide off to the left, and
/// the column of numbers stopped where the slide's edge *would* have been --
/// an inch into the window -- because "the screen's edge" was the viewport's.
#[test]
fn in_a_window_wider_than_the_slide_the_numbers_keep_to_the_windows_edge() {
    let Some(session) = session() else { return };
    // Two inches of bar either side of a sixteen-inch slide.
    let bar = Abs::inches(2.0);
    let seen = Rect::from_corners(
        Point::new(-bar, Abs::ZERO),
        Point::new(viewport().width + bar, viewport().height),
    );
    // The slide pushed five inches to the left: its own left edge is off the
    // window altogether.
    let mut camera = session.home();
    camera.centre.x += Abs::inches(5.0);

    let scene = session.grid_numbers_within(&camera, seen).expect("numbers");
    // The scene is laid out from the window's own corner, so its left edge is
    // zero here whatever the bar is.
    let column: Vec<(String, Point)> =
        numbers(&scene).into_iter().filter(|(_, at)| at.x < Abs::inches(0.5)).collect();
    assert!(column.len() >= 8, "the column down the window's left edge: {column:?}");

    // And asked about the viewport alone, the same camera hangs them at the
    // viewport's edge -- two inches further in, which is what was drawn.
    let narrow = session.grid_numbers_through(&camera).expect("numbers");
    let narrow_column =
        numbers(&narrow).into_iter().filter(|(_, at)| at.x < Abs::inches(0.5)).count();
    assert!(narrow_column >= 8, "a still, which has no window, is unchanged");

    // The slide at rest in the same window: the column is on the *slide's*
    // edge, two inches in, because the page's edge is on screen and that is
    // where its scale belongs.
    let at_rest = session.grid_numbers_within(&session.home(), seen).expect("numbers");
    let on_the_slide = numbers(&at_rest)
        .into_iter()
        .filter(|(_, at)| (at.x - bar).abs() < Abs::inches(0.2) && at.y > Abs::inches(0.5))
        .count();
    assert!(on_the_slide >= 8, "at rest the column is on the slide's own edge");
}

/// Where every shape in a scene's path runs, in root space: the line itself,
/// without what the scene's bounds allow for the stroke's width.
fn shapes(scene: &stage_scene::Scene) -> Vec<Rect> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| match &node.kind {
            stage_scene::NodeKind::Shape(shape) => {
                Some(scene.world_transform(node.id).apply_rect(shape.path.control_bounds()))
            }
            _ => None,
        })
        .collect()
}

/// `shift-B` a second time is the page's edge alone, and a third is nothing.
///
/// Asked for in those words: the lines and their numbers are for measuring,
/// and over a figure they are in the way of what is being looked at; the edge
/// is what says where the slide stops. So the numbers go with the lines, the
/// edge stays, and nothing snaps to lines that are not there.
#[test]
fn the_second_press_leaves_the_pages_edge_and_the_third_nothing() {
    let Some(mut session) = session() else { return };
    let page = Rect::from_corners(Point::ZERO, Point::new(Abs::inches(16.0), Abs::inches(9.0)));
    assert_eq!(session.grid(), Grid::Ruled);
    let ruled = shapes(&session.grid_scene().expect("the grid"));
    assert!(ruled.len() > 1, "lines as well as the edge: {ruled:?}");
    assert!(session.grid_numbers().is_some(), "and numbers");

    session.act(&Action::ToggleGrid);
    assert_eq!(session.grid(), Grid::Edge);
    assert!(session.gridded(), "the edge is still something showing");
    let edge = shapes(&session.grid_scene().expect("the page's edge"));
    assert_eq!(edge, [page], "the page's edge and nothing else");
    assert!(session.grid_numbers().is_none(), "no numbers without the lines");

    session.act(&Action::ToggleGrid);
    assert_eq!(session.grid(), Grid::Off);
    assert!(!session.gridded());
    assert!(session.grid_scene().is_none());
    assert!(session.grid_numbers().is_none());
}
