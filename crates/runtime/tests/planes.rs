//! Figures that declare a coordinate plane (§19b).
//!
//! Stage one of matched zoom: a figure says what region of what named plane it
//! depicts, and layout turns that into a correspondence. Nothing here moves a
//! camera — that is stages two and three — but everything they will do goes
//! through the map these tests check.
//!
//! The property worth the most is the last one: two figures **of different
//! sizes covering different regions** still agree about where a place is. That
//! is what makes the declaration an extent rather than "make both images the
//! same pixel size", and it is the difference between a design that survives a
//! figure being re-exported with a different crop and one that silently
//! misaligns when it is.

use stage_core::{Abs, Color, PlanePoint, Point, extent};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::{Compiled, FontRequest};
use stage_scene::Scene;

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

fn compile(body: Content) -> Compiled {
    let mut compiled = Compiled::compile_content(&body, page(), &root(), &FontRequest::default());
    compiled.finish_loading();
    compiled
}

/// Every node in a slide that carries a plane, in draw order.
fn planed(scene: &Scene) -> Vec<&stage_scene::Node> {
    scene.nodes().iter().filter(|node| node.plane.is_some()).collect()
}

/// A survey grid: six kilometres east by three north, in metres.
fn survey() -> stage_core::Extent {
    extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0)
}

#[test]
fn a_figure_that_declares_a_plane_carries_the_map() {
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(image("mark.png").width(inches(6.0)).plane("survey", survey())),
    ]);
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);

    let scene = compiled.slide(0).expect("a slide");
    let nodes = planed(scene);
    assert_eq!(nodes.len(), 1, "one figure, one map");
    let map = nodes[0].plane.as_ref().expect("a map");

    assert_eq!(map.name.as_str(), "survey");
    assert_eq!(map.extent, survey());
    // `mark.png` is square, so six inches wide is six inches tall.
    assert!((map.size.width - Abs::inches(6.0)).to_pt().abs() < 1e-6, "{:?}", map.size);
    assert!((map.size.height - Abs::inches(6.0)).to_pt().abs() < 1e-6, "{:?}", map.size);
}

#[test]
fn a_figure_without_one_carries_nothing_and_says_nothing() {
    // The overwhelmingly common case: a figure is a picture. It must cost no
    // metadata and, more importantly, produce no diagnostic — a warning on
    // every undeclared figure would make the feature unusable by being noisy.
    let compiled = compile(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(image("mark.png").width(inches(6.0))),
    ]);
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
    assert!(planed(compiled.slide(0).expect("a slide")).is_empty());
}

#[test]
fn a_vector_figure_can_be_on_a_plane_too() {
    // Vector figures go down an entirely separate path in layout — they lower
    // to geometry rather than to a texture — and the first version of this
    // wired only the raster one.
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(image("tiger.svg").width(inches(6.0)).plane("survey", survey())),
    ]);
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);

    let scene = compiled.slide(0).expect("a slide");
    let nodes = planed(scene);
    assert_eq!(nodes.len(), 1, "one figure, one map");
    assert!(
        (nodes[0].plane.as_ref().expect("a map").size.width - Abs::inches(6.0)).to_pt().abs()
            < 1e-6
    );
}

#[test]
fn an_extent_that_defines_no_map_is_a_diagnostic_and_the_figure_still_draws() {
    // What a deck writes when it repeats a number by mistake. §34: a useful
    // diagnostic rather than a crash, and rather than a figure that silently
    // fails to join the plane its neighbour is on.
    let compiled = compile(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(
            image("mark.png")
                .width(inches(6.0))
                .plane("survey", extent(512_000.0, 4_310_000.0, 512_000.0, 4_313_000.0)),
        ),
    ]);
    let said: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("defines no map"), "{said:?}");
    // It names the line that wrote it (§66), which is what makes it actionable.
    assert!(said[0].contains("planes.rs"), "{said:?}");

    let scene = compiled.slide(0).expect("a slide");
    assert!(planed(scene).is_empty(), "no map, since there is none to be had");
    assert!(
        scene.nodes().iter().any(|n| matches!(n.kind, stage_scene::NodeKind::Image(_))),
        "the figure is still drawn",
    );
}

#[test]
fn a_name_that_is_not_a_name_is_a_diagnostic() {
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(image("mark.png").width(inches(6.0)).plane("2 grids", survey())),
    ]);
    let said: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("not a usable plane name"), "{said:?}");
    assert!(planed(compiled.slide(0).expect("a slide")).is_empty());
}

#[test]
fn sharing_a_plane_is_not_a_collision() {
    // The opposite of a tag, and worth asserting because the obvious
    // implementation — reuse the naming machinery — would warn on exactly the
    // case the whole feature exists for.
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(0.5), inches(1.0))
            .body(image("mark.png").width(inches(6.0)).plane("survey", survey())),
        place(Top + Left)
            .at(inches(9.0), inches(1.0))
            .body(image("mars.jpg").width(inches(6.0)).plane("survey", survey())),
    ]);
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
    assert_eq!(planed(compiled.slide(0).expect("a slide")).len(), 2);
}

#[test]
fn two_figures_of_different_sizes_and_extents_agree_about_a_place() {
    // The property the whole design rests on, and the reason an extent beats
    // "make both images the same pixel size".
    //
    // Left: the whole survey, six inches wide. Right: the eastern half of it,
    // blown up to seven — a different size on the page, a different region of
    // the plane, and a different figure entirely. A drill hole at a stated
    // easting and northing must land on the same rock in both.
    let east_half = extent(515_000.0, 4_310_000.0, 518_000.0, 4_313_000.0);
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(0.5), inches(1.0))
            .body(image("mark.png").width(inches(6.0)).plane("survey", survey())),
        place(Top + Left)
            .at(inches(8.0), inches(0.5))
            .body(image("mars.jpg").width(inches(7.0)).plane("survey", east_half)),
    ]);
    assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);

    let scene = compiled.slide(0).expect("a slide");
    let nodes = planed(scene);
    assert_eq!(nodes.len(), 2);

    // Somewhere inside both: the middle of the eastern half.
    let hole = PlanePoint::new(516_500.0, 4_311_500.0);
    let where_it_lands: Vec<Point> = nodes
        .iter()
        .map(|node| {
            let map = node.plane.as_ref().expect("a map");
            scene.world_transform(node.id).apply(map.local(hole))
        })
        .collect();

    // Not the same *world* point — the figures are side by side — but each
    // must land at the right fraction across its own figure. Three quarters
    // across the whole survey, and half across the eastern half.
    let fraction = |node: &stage_scene::Node, world: Point| {
        let map = node.plane.as_ref().expect("a map");
        let local = scene.world_transform(node.id).invert().expect("invertible").apply(world);
        (local.x / map.size.width, local.y / map.size.height)
    };
    let (lx, ly) = fraction(nodes[0], where_it_lands[0]);
    let (rx, ry) = fraction(nodes[1], where_it_lands[1]);
    assert!((lx - 0.75).abs() < 1e-9, "{lx}");
    assert!((rx - 0.50).abs() < 1e-9, "{rx}");
    // Half way down in both, since both cover the same northings.
    assert!((ly - 0.50).abs() < 1e-9, "{ly}");
    assert!((ry - 0.50).abs() < 1e-9, "{ry}");

    // And the round trip: reading each back gives the easting and northing we
    // started from, which is what a pointer readout will do.
    for (node, world) in nodes.iter().zip(&where_it_lands) {
        let map = node.plane.as_ref().expect("a map");
        let local = scene.world_transform(node.id).invert().expect("invertible").apply(*world);
        let back = map.plane(local);
        assert!((back.x - hole.x).abs() < 1e-3, "{back:?}");
        assert!((back.y - hole.y).abs() < 1e-3, "{back:?}");
    }
}

#[test]
fn a_place_outside_a_figure_still_has_a_position() {
    // An extent calibrates and does not bound. A point west of the left figure
    // is off its left edge, negative, and finite — which is what will let a
    // presenter zoom to the corner of one figure and keep going.
    let compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(image("mark.png").width(inches(6.0)).plane("survey", survey())),
    ]);
    let scene = compiled.slide(0).expect("a slide");
    let node = planed(scene)[0];
    let map = node.plane.as_ref().expect("a map");

    let out_west = map.local(PlanePoint::new(509_000.0, 4_313_000.0));
    assert!(out_west.x < Abs::ZERO, "{out_west:?}");
    assert!(out_west.x.to_pt().is_finite());
    assert!((out_west.x + Abs::inches(3.0)).to_pt().abs() < 1e-6, "{out_west:?}");
}
