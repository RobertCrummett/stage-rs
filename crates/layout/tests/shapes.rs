//! `shape`: the general geometry primitive (§10).
//!
//! §10 asks for a rectangle, a rounded rectangle, a line, a path, borders,
//! fills and clipping. `boxed` had all of those except a **line** and a
//! **path** — so a deck could draw a bordered box and could not draw a rule
//! under a heading, an arrow between two figures, or the columns of a bar
//! chart written for that one deck.
//!
//! No fonts here on purpose: a shape needs none, and a test that skipped
//! without Arial would be a test that mostly does not run.

use stage_core::{Abs, Color, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_scene::{NodeKind, Scene};
use stage_text::FontChain;

fn laid_out(content: Content) -> (Scene, Vec<String>) {
    let page = Page {
        width: Abs::inches(10.0),
        height: Abs::inches(6.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle::default(),
    };
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    let out = render(&content, &page, &fonts, &mut NoAssets);
    let said = out.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    (out.slides.into_iter().next().expect("a slide"), said)
}

/// How many shape nodes there are, filled and stroked.
fn shapes(scene: &Scene) -> (usize, usize) {
    let mut filled = 0;
    let mut stroked = 0;
    for node in scene.nodes() {
        if let NodeKind::Shape(shape) = &node.kind {
            if shape.fill.is_some() {
                filled += 1;
            }
            if shape.stroke.is_some() {
                stroked += 1;
            }
        }
    }
    (filled, stroked)
}

/// A stroked run of segments is a line, which §10 asks for and `boxed` cannot
/// draw.
#[test]
fn a_stroked_shape_is_a_line() {
    let (scene, said) = laid_out(content![
        place(Top + Left).at(Abs::inches(1.0), Abs::inches(1.0)).body(
            shape(Abs::ZERO, Abs::ZERO)
                .to(Abs::inches(4.0), Abs::ZERO)
                .stroke(Color::WHITE, Abs::pt(2.0)),
        ),
    ]);
    assert_eq!(shapes(&scene), (0, 1), "one stroked shape and nothing filled");
    assert!(said.is_empty(), "{said:?}");
}

/// A closed run with a fill is a solid shape.
#[test]
fn a_closed_shape_can_be_filled_and_bordered() {
    let (scene, _) = laid_out(content![
        place(Top + Left).at(Abs::inches(1.0), Abs::inches(1.0)).body(
            shape(Abs::ZERO, Abs::inches(1.0))
                .to(Abs::inches(1.0), Abs::inches(1.0))
                .to(Abs::inches(0.5), Abs::ZERO)
                .close()
                .fill(Color::WHITE)
                .stroke(Color::rgb(255, 0, 0), Abs::pt(1.0)),
        ),
    ]);
    // Two nodes, not one: the fill is drawn and the border goes over it, the
    // way `boxed` draws its own.
    assert_eq!(shapes(&scene), (1, 1));
}

/// Painted neither way is a shape nobody can see, and that is worth saying.
///
/// §34: never produce a wrong slide silently when a diagnostic is possible.
/// The overwhelmingly likely cause is a forgotten `.stroke(..)`.
#[test]
fn a_shape_with_no_paint_is_a_diagnostic_rather_than_an_absence() {
    let (scene, said) = laid_out(content![
        place(Top + Left)
            .at(Abs::inches(1.0), Abs::inches(1.0))
            .body(shape(Abs::ZERO, Abs::ZERO).to(Abs::inches(2.0), Abs::ZERO)),
    ]);
    assert_eq!(shapes(&scene), (0, 0));
    assert!(said.iter().any(|s| s.contains("neither a fill nor a stroke")), "{said:?}");
}

/// Negative coordinates do not move the geometry.
///
/// The frame starts at the smallest coordinate rather than at zero, so a shape
/// drawn from (-1, -1) to (1, 1) is two inches across and lands where it is
/// placed — rather than being silently shifted so that nothing is negative,
/// which would change the picture without saying so.
#[test]
fn negative_coordinates_are_kept() {
    let both = |from: f64, to: f64| {
        let (scene, _) = laid_out(content![
            place(Top + Left).at(Abs::inches(3.0), Abs::inches(3.0)).body(
                shape(Abs::inches(from), Abs::inches(from))
                    .to(Abs::inches(to), Abs::inches(to))
                    .stroke(Color::WHITE, Abs::pt(2.0)),
            ),
        ]);
        let node = scene
            .nodes()
            .iter()
            .find(|n| matches!(n.kind, NodeKind::Shape(_)))
            .expect("the shape")
            .id;
        let bounds = scene.world_bounds(node);
        (bounds.width().to_inches(), bounds.height().to_inches())
    };
    // The claim is that the two spellings are the same shape. Compared against
    // each other rather than against 2.0, because world bounds include the
    // stroke's own extent and a join allowance — real ink, and not what this
    // test is about.
    let (w, h) = both(-1.0, 1.0);
    let (w2, h2) = both(0.0, 2.0);
    assert!(
        (w - w2).abs() < 1e-6 && (h - h2).abs() < 1e-6,
        "negative coordinates changed the shape: {w}x{h} against {w2}x{h2}"
    );
    // And it really is about two inches, allowing for that ink.
    assert!((w - 2.0).abs() < 0.25 && (h - 2.0).abs() < 0.25, "{w} x {h}");
}

/// A curve is a curve, not a straight line between its ends.
#[test]
fn a_cubic_curve_bulges_away_from_its_chord() {
    let (scene, _) = laid_out(content![
        place(Top + Left).at(Abs::inches(1.0), Abs::inches(1.0)).body(
            shape(Abs::ZERO, Abs::ZERO)
                .curve(
                    (Abs::inches(0.0), Abs::inches(3.0)),
                    (Abs::inches(4.0), Abs::inches(3.0)),
                    (Abs::inches(4.0), Abs::ZERO),
                )
                .stroke(Color::WHITE, Abs::pt(2.0)),
        ),
    ]);
    let node =
        scene.nodes().iter().find(|n| matches!(n.kind, NodeKind::Shape(_))).expect("the shape").id;
    let bounds = scene.world_bounds(node);
    // A straight line between the ends would have no height at all.
    assert!(bounds.height() > Abs::inches(0.5), "{:?}", bounds.height());
}

/// It composes like anything else: placed, rotated, faded.
#[test]
fn a_shape_is_content_and_goes_where_content_goes() {
    let (scene, _) = laid_out(content![
        place(Top + Left).at(Abs::inches(1.0), Abs::inches(1.0)).body(opacity(
            0.5,
            rotate(
                30.0,
                shape(Abs::ZERO, Abs::ZERO)
                    .to(Abs::inches(2.0), Abs::ZERO)
                    .stroke(Color::WHITE, Abs::pt(2.0))
            )
        )),
    ]);
    assert_eq!(shapes(&scene).1, 1);
    let _ = Size::new(Abs::ZERO, Abs::ZERO);
}

/// The ink of every shape in the scene, in page coordinates.
fn ink(scene: &Scene) -> stage_core::Rect {
    let mut out: Option<stage_core::Rect> = None;
    for node in scene.nodes() {
        if matches!(node.kind, NodeKind::Shape(_)) {
            let bounds = scene.world_bounds(node.id);
            out = Some(out.map_or(bounds, |held| held.union(bounds)));
        }
    }
    out.expect("some ink")
}

/// A centred shape lands where a centred box of the same size lands.
///
/// Reported as a defect from reading the layout arm -- its computed size ended
/// in `let _ = size`, which looked like the size never reaching the aligner --
/// and it is not one: `place` measures its body's ink, and a shape's ink is
/// part of that. This is the test the report asked for, so the question is
/// settled by a scene rather than by reading.
#[test]
fn a_centred_shape_lands_where_a_centred_box_does() {
    let (with_shape, _) = laid_out(content![
        place(Horizon + Center).body(
            shape(Abs::ZERO, Abs::ZERO)
                .to(Abs::inches(2.0), Abs::ZERO)
                .to(Abs::inches(2.0), Abs::inches(1.0))
                .to(Abs::ZERO, Abs::inches(1.0))
                .close()
                .fill(Color::WHITE),
        )
    ]);
    let (with_box, _) = laid_out(content![
        place(Horizon + Center)
            .body(boxed().width(Abs::inches(2.0)).height(Abs::inches(1.0)).fill(Color::WHITE))
    ]);
    let (a, b) = (ink(&with_shape), ink(&with_box));
    let close = |x: Abs, y: Abs| (x - y).abs() < Abs::pt(0.01);
    assert!(
        close(a.min.x, b.min.x) && close(a.min.y, b.min.y),
        "shape at {:?}, box at {:?}",
        a.min,
        b.min
    );
    // And it really is centred, not merely agreeing with a box that is not.
    let page_middle = (Abs::inches(5.0), Abs::inches(3.0));
    assert!(close((a.min.x + a.max.x) / 2.0, page_middle.0));
    assert!(close((a.min.y + a.max.y) / 2.0, page_middle.1));
}

/// Two strokes with the pen lifted between them are one shape, placed as one
/// thing, with their positions relative to each other kept.
#[test]
fn a_lifted_pen_keeps_two_strokes_in_one_shape() {
    let (scene, said) = laid_out(content![
        place(Top + Left).at(Abs::inches(1.0), Abs::inches(1.0)).body(
            shape(Abs::ZERO, Abs::ZERO)
                .to(Abs::inches(1.0), Abs::ZERO)
                .move_to(Abs::inches(3.0), Abs::inches(2.0))
                .to(Abs::inches(4.0), Abs::inches(2.0))
                .stroke(Color::WHITE, Abs::pt(1.0)),
        ),
    ]);
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(shapes(&scene), (0, 1), "one shape, not one per stroke");
    let path = scene
        .nodes()
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Shape(shape) => Some(&shape.path),
            _ => None,
        })
        .expect("the shape");
    let lifts = path.verbs().iter().filter(|v| matches!(v, stage_core::path::Verb::MoveTo)).count();
    assert_eq!(lifts, 2, "the pen was put down twice");
    // The second stroke is three inches right and two down from the first,
    // and the whole thing starts where it was placed.
    let bounds = ink(&scene);
    let near = |x: Abs, y: Abs| (x - y).abs() < Abs::pt(3.0);
    assert!(
        near(bounds.min.x, Abs::inches(1.0)) && near(bounds.min.y, Abs::inches(1.0)),
        "{bounds:?}"
    );
    assert!(
        near(bounds.max.x, Abs::inches(5.0)) && near(bounds.max.y, Abs::inches(3.0)),
        "{bounds:?}"
    );
}

/// A `close()` before a `move_to` closes the stroke being left, and only that
/// one: the shape's own `closed` still means the last stroke.
#[test]
fn a_close_before_a_lift_closes_that_stroke_alone() {
    let built = shape(Abs::ZERO, Abs::ZERO)
        .to(Abs::inches(1.0), Abs::ZERO)
        .to(Abs::inches(1.0), Abs::inches(1.0))
        .close()
        .move_to(Abs::inches(2.0), Abs::ZERO)
        .to(Abs::inches(3.0), Abs::ZERO)
        .fill(Color::WHITE);
    let content: Content = built.into_content();
    let Some(stage_doc::Item::Path { segments, closed, .. }) = content.items.first() else {
        panic!("a path");
    };
    assert!(!closed, "the second stroke was never closed");
    assert!(
        matches!(segments[2], stage_doc::Segment::Close),
        "the close sits where it was said: {segments:?}"
    );
    assert!(matches!(segments[3], stage_doc::Segment::Move(_)));
}
