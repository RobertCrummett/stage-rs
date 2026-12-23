//! Where a page number sits, however the deck arranges its slides.
//!
//! §50 claims a static deck and a live presentation are two representations of
//! one scene. Merging a run of near-identical slides into one slide with steps
//! must therefore change *nothing* a reader could see — and a page number that
//! moved would be a counter-example, however small the movement.
//!
//! This exists because it did move: 0.331 pt down, on 21 of the radiometric
//! deck's 45 states, when two sequences were converted.

use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::{Compiled, FontRequest};
use stage_scene::{NodeKind, Scene};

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

fn request() -> FontRequest {
    FontRequest::default()
}

/// The page number, as both reference decks write it.
fn page_number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.3), inches(-0.3))
        .body(styled().size(pt(32.0)).body(counter("page")))
}

/// A slide with a heading and a page number.
fn plain(title: &str) -> Content {
    content![place(Top + Center).dy(inches(0.5)).body(text(title).size(pt(76.0))), page_number(),]
}

/// The top-left corner of every drawn shape on a scene, in a stable order.
fn ink(scene: &Scene) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = scene
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Shape(_)))
        .map(|node| {
            let b = scene.world_bounds(node.id);
            (b.min.x.to_pt(), b.min.y.to_pt())
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    out
}

/// Where the page number's glyphs sit on one state of one slide.
///
/// Found by position rather than by name: the counter is the only thing in the
/// bottom-right corner of these slides, and asking the scene for it by name
/// would test the lookup rather than the layout.
fn number_at(compiled: &mut Compiled, slide: usize, state: usize) -> Vec<(f64, f64)> {
    compiled.number_pages(slide, state);
    let scene = compiled.slide(slide).expect("a slide");
    let (right, bottom) = (Abs::inches(16.0).to_pt(), Abs::inches(9.0).to_pt());
    ink(scene).into_iter().filter(|(x, y)| *x > right - 120.0 && *y > bottom - 80.0).collect()
}

#[test]
fn merging_slides_into_steps_does_not_move_the_page_number() {
    let root = std::path::Path::new(".");

    // Four ordinary slides.
    let mut apart = Compiled::compile_slides(
        &[slide(plain("One")), slide(plain("Two")), slide(plain("Three")), slide(plain("Four"))],
        page(),
        root,
        &request(),
    );
    if apart.textures.is_empty() && apart.slide(0).is_none() {
        stage_testkit::skip("nothing compiled");
        return;
    }

    // The same four pages, as one slide with three steps: what §50 asks a deck
    // to be able to write instead.
    let mut stepped = Compiled::compile_slides(
        &[slide(content![
            place(Top + Center).dy(inches(0.5)).body(tag("a", text("One").size(pt(76.0)))),
            place(Top + Center).dy(inches(0.5)).body(tag("b", text("Two").size(pt(76.0)))),
            place(Top + Center).dy(inches(0.5)).body(tag("c", text("Three").size(pt(76.0)))),
            place(Top + Center).dy(inches(0.5)).body(tag("d", text("Four").size(pt(76.0)))),
            page_number(),
        ])
        .step(show("b").hide("a"))
        .step(show("c").hide("b"))
        .step(show("d").hide("c"))],
        page(),
        root,
        &request(),
    );

    for state in 0..4 {
        let separate = number_at(&mut apart, state, 0);
        let merged = number_at(&mut stepped, 0, state);
        assert!(!separate.is_empty(), "page {} has a number on it", state + 1);
        assert_eq!(
            separate.len(),
            merged.len(),
            "page {} draws a different number of glyphs when merged",
            state + 1
        );
        for (a, b) in separate.iter().zip(&merged) {
            assert!(
                (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
                "page {}: the number sits at {a:?} as a slide and {b:?} as a step, \
                 a shift of ({:.4}, {:.4}) pt",
                state + 1,
                b.0 - a.0,
                b.1 - a.1
            );
        }
    }
}
