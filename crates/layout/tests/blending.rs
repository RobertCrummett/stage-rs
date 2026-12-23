//! What a `blend` lowers to, and what it says when a deck gets one wrong.
//!
//! §19c. A blend is a named group with one group per layer under it, all laid
//! out from the same origin, and the mix is the layers' visibility and opacity.
//! Everything downstream depends on exactly that shape, so it is asserted here
//! rather than inferred from a picture.
//!
//! No fonts and no figures: the layers are boxes of stated size, which is what
//! makes registration a thing this file can assert exactly.

use stage_core::ids::Name;
use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, Rendered, render};
use stage_scene::Scene;
use stage_text::FontChain;

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

fn laid_out(content: Content) -> Rendered {
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    render(&content, &page(), &fonts, &mut NoAssets)
}

fn scene_of(content: Content) -> Scene {
    laid_out(content).slides.into_iter().next().expect("one slide")
}

fn complaints(content: Content) -> Vec<String> {
    laid_out(content).diagnostics.items().iter().map(|d| d.message.clone()).collect()
}

/// A square of a stated size, so a layer has a size this file chose.
fn panel(side: f64, fill: Color) -> Content {
    boxed().width(inches(side)).height(inches(side)).fill(fill).body(content![])
}

fn blend_node(scene: &Scene, name: &str) -> stage_core::NodeId {
    scene.find(&Name::new(name).expect("a usable name")).expect("the blend is named")
}

/// Each layer's `(drawn, opacity)`, bottom first.
fn layers(scene: &Scene, name: &str) -> Vec<(bool, f32)> {
    let node = scene.get(blend_node(scene, name)).expect("the blend node");
    node.children
        .iter()
        .map(|id| {
            let child = scene.get(*id).expect("a layer");
            (child.visible, child.opacity)
        })
        .collect()
}

#[test]
fn a_blend_is_a_named_group_with_one_child_per_layer() {
    // The shape everything downstream reads. A layer group with anything else
    // beside it would make `children[i]` the wrong layer.
    let scene = scene_of(content![
        blend("field")
            .layer("a", panel(3.0, Color::WHITE))
            .layer("b", panel(3.0, Color::BLACK))
            .layer("c", panel(3.0, Color::WHITE)),
    ]);
    let node = scene.get(blend_node(&scene, "field")).expect("the blend node");
    assert_eq!(node.children.len(), 3);
    let blend = node.blend.as_ref().expect("marked as a blend");
    assert_eq!(blend.layers, ["a", "b", "c"]);
    assert_eq!(blend.position("b"), Some(1));
    assert_eq!(blend.position("nothing"), None);
}

#[test]
fn the_layers_are_laid_out_from_one_origin() {
    // The whole of registration: two figures line up because they start in the
    // same place, and nothing here moves the second one down past the first the
    // way a flow would.
    let scene =
        scene_of(content![
            place(Top + Left).at(inches(2.0), inches(1.5)).body(
                blend("field")
                    .layer("a", panel(4.0, Color::WHITE))
                    .layer("b", panel(4.0, Color::BLACK)),
            ),
        ]);
    let node = scene.get(blend_node(&scene, "field")).expect("the blend node");
    let boxes: Vec<_> = node.children.iter().map(|id| scene.world_bounds(*id)).collect();
    assert_eq!(boxes.len(), 2);
    let (first, second) = (boxes[0], boxes[1]);
    assert!(
        (first.min.x - second.min.x).abs() < Abs::pt(0.01)
            && (first.min.y - second.min.y).abs() < Abs::pt(0.01),
        "layers start at different places: {first:?} and {second:?}"
    );
    assert!((first.min.x - Abs::inches(2.0)).abs() < Abs::pt(0.01), "{first:?}");
    assert!((first.min.y - Abs::inches(1.5)).abs() < Abs::pt(0.01), "{first:?}");
}

#[test]
fn a_blend_opens_on_its_first_layer() {
    // And the second is *hidden* rather than merely transparent, so that a
    // fade in has something to fade from and the renderer skips its subtree.
    let scene = scene_of(content![
        blend("field").layer("a", panel(3.0, Color::WHITE)).layer("b", panel(3.0, Color::BLACK)),
    ]);
    assert_eq!(layers(&scene, "field"), [(true, 1.0), (false, 1.0)]);
}

#[test]
fn a_blend_can_open_part_way() {
    let scene = scene_of(content![
        blend("field")
            .layer("a", panel(3.0, Color::WHITE))
            .layer("b", panel(3.0, Color::BLACK))
            .at(0.25),
    ]);
    assert_eq!(layers(&scene, "field"), [(true, 1.0), (true, 0.25)]);
}

#[test]
fn a_blend_can_open_on_a_named_layer() {
    let scene = scene_of(content![
        blend("field")
            .layer("a", panel(3.0, Color::WHITE))
            .layer("b", panel(3.0, Color::BLACK))
            .at("b"),
    ]);
    // The lower layer stays drawn under the upper one: see `stage_doc::blend`.
    assert_eq!(layers(&scene, "field"), [(true, 1.0), (true, 1.0)]);
}

#[test]
fn where_a_blend_opens_may_be_said_before_its_layers_are_given() {
    // The builder used to look the name up as `.at(..)` was called, among the
    // layers given so far. Said first, that is none of them, and the blend
    // opened on its first layer.
    let scene = scene_of(content![
        blend("field")
            .at("b")
            .layer("a", panel(3.0, Color::WHITE))
            .layer("b", panel(3.0, Color::BLACK)),
    ]);
    assert_eq!(layers(&scene, "field"), [(true, 1.0), (true, 1.0)]);
}

#[test]
fn a_blend_opened_on_a_layer_it_does_not_have_says_so() {
    // A misspelling. It still draws -- on the first layer, which is where a
    // blend starts -- but an author looking at the topography where they asked
    // for the gravity has to be told why.
    let deck = || {
        content![
            blend("field")
                .layer("topography", panel(3.0, Color::WHITE))
                .layer("gravity", panel(3.0, Color::BLACK))
                .at("gravty"),
        ]
    };
    assert_eq!(layers(&scene_of(deck()), "field"), [(true, 1.0), (false, 1.0)]);
    let said = complaints(deck());
    assert_eq!(said.len(), 1, "said once, not once per pass: {said:?}");
    assert!(
        said[0].contains("opens on `gravty`, which is not one of its layers"),
        "nothing said about the layer: {said:?}"
    );
}

#[test]
fn a_blend_opened_on_a_layer_it_has_is_not_complained_about() {
    let said = complaints(content![
        blend("field")
            .layer("topography", panel(3.0, Color::WHITE))
            .layer("gravity", panel(3.0, Color::BLACK))
            .at("gravity"),
    ]);
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn a_blend_claims_the_room_its_largest_layer_needs() {
    // Measured with everything visible, not with the opening mix applied: a
    // blend that opened on a small layer would otherwise claim a small box and
    // be placed as one, and the larger picture would hang out of it.
    let scene = scene_of(content![
        place(Top + Right).body(
            blend("field")
                .layer("small", panel(2.0, Color::WHITE))
                .layer("large", panel(6.0, Color::BLACK)),
        ),
    ]);
    let bounds = scene.world_bounds(blend_node(&scene, "field"));
    let right = Abs::inches(16.0);
    assert!(
        (bounds.max.x - right).abs() < Abs::pt(0.5),
        "a right-aligned blend should end at the page edge, not at {:?}",
        bounds.max.x
    );
}

#[test]
fn layers_of_different_sizes_are_reported() {
    // The only registration check the engine *can* make. Whether two figures of
    // the same size cover the same ground is a question about the world.
    let said = complaints(content![
        blend("field")
            .layer("terrain", panel(6.0, Color::WHITE))
            .layer("gravity", panel(4.0, Color::BLACK)),
    ]);
    assert!(
        said.iter().any(|m| m.contains("will not line up")
            && m.contains("terrain")
            && m.contains("gravity")),
        "{said:?}"
    );
}

#[test]
fn layers_that_match_closely_enough_are_not_reported() {
    // A hundredth of an inch apart is the same picture as far as a room is
    // concerned, and a warning about it would be noise on every real deck.
    let said = complaints(content![
        blend("field")
            .layer("terrain", panel(6.0, Color::WHITE))
            .layer("gravity", panel(6.01, Color::BLACK)),
    ]);
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn two_layers_with_one_name_are_reported() {
    // A step naming it would reach the first, and the second would be
    // unreachable in silence.
    let said = complaints(content![
        blend("field")
            .layer("gravity", panel(3.0, Color::WHITE))
            .layer("gravity", panel(3.0, Color::BLACK)),
    ]);
    assert!(said.iter().any(|m| m.contains("two layers called")), "{said:?}");
}

#[test]
fn a_blend_with_no_layers_is_reported_and_still_draws_nothing() {
    let said = complaints(content![blend("field")]);
    assert!(said.iter().any(|m| m.contains("has no layers")), "{said:?}");
}

#[test]
fn a_blend_name_that_cannot_be_used_is_reported() {
    let said = complaints(content![blend("not a name").layer("a", panel(3.0, Color::WHITE)),]);
    assert!(said.iter().any(|m| m.contains("not a usable name for a blend")), "{said:?}");
}
