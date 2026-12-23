//! What a `tag` names, and that two of them are two things.
//!
//! A step addresses an object by name (§17), so a name that resolves to the
//! wrong node is a slide that changes in the wrong way — and does it silently,
//! since nothing about the layout looks wrong until a step runs.

use stage_core::ids::Name;
use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, Role};

fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// Lays one slide out, or `None` without a font.
fn scene_of(content: Content) -> Option<Scene> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: None };
    render(&content, &page, &fonts, &mut NoAssets).slides.into_iter().next()
}

fn find(scene: &Scene, name: &str) -> Option<stage_core::NodeId> {
    scene.find(&Name::new(name)?)
}

#[test]
fn two_tags_around_two_placed_items_are_two_nodes() {
    let Some(scene) = scene_of(content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Horizon + Center).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let a = find(&scene, "a").expect("`a` is on the slide");
    let b = find(&scene, "b").expect("`b` is on the slide");
    assert_ne!(a, b, "two tags named two different things and must not collide");
}

#[test]
fn a_tag_around_a_placed_item_contains_it() {
    let Some(scene) = scene_of(content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Top + Left).at(inches(1.0), inches(1.0)).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    for name in ["a", "b"] {
        let id = find(&scene, name).expect("on the slide");
        // Hiding the node has to hide the text, so the glyphs must be under it.
        assert!(
            !scene.world_bounds(id).is_empty(),
            "`{name}` names an empty node, so a step could not hide what it stands for"
        );
    }
}

/// Whether `id` is `ancestor` or sits underneath it.
fn under(scene: &Scene, id: stage_core::NodeId, ancestor: stage_core::NodeId) -> bool {
    let mut at = Some(id);
    while let Some(node) = at.and_then(|n| scene.get(n)) {
        if node.id == ancestor {
            return true;
        }
        at = node.parent;
    }
    false
}

#[test]
fn two_tags_are_siblings_rather_than_one_inside_the_other() {
    let Some(scene) = scene_of(content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Horizon + Center).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let a = find(&scene, "a").expect("`a` is on the slide");
    let b = find(&scene, "b").expect("`b` is on the slide");
    // If `b` were under `a`, hiding `a` would hide `b` as well, and a step that
    // swapped one figure for another would leave the slide blank.
    assert!(!under(&scene, b, a), "`b` must not be inside `a`");
    assert!(!under(&scene, a, b), "`a` must not be inside `b`");
}

#[test]
fn a_name_is_on_exactly_one_node() {
    let Some(scene) = scene_of(content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Horizon + Center).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    for want in ["a", "b"] {
        let name = Name::new(want).expect("a usable name");
        let count = scene.nodes().iter().filter(|n| n.name.as_ref() == Some(&name)).count();
        // `find` returns one of them. If layout left two, a step addresses
        // whichever it happens to return and the other is untouched -- which
        // looks exactly like the step doing nothing.
        assert_eq!(count, 1, "`{want}` is on {count} nodes");
    }
}

/// The claim a tag makes: it says what something *is*, and changes nothing
/// about where it is (§16, §17).
///
/// Broken before this test existed. A tag was laid out as an inline block, so
/// it advanced the pen by its contents -- which for a placed body meant the
/// placement happened at the pen rather than at its anchor, and a *second*
/// tagged placement landed off the bottom of the page. A step that swapped one
/// figure for another then showed nothing at all, with no diagnostic, because
/// nothing about it was invalid.
#[test]
fn a_tag_does_not_move_what_it_names() {
    let bare = content![
        place(Horizon + Center).body(text("AAAA")),
        place(Horizon + Center).body(text("BBBB")),
    ];
    let tagged = content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Horizon + Center).body(text("BBBB"))),
    ];
    let (Some(bare), Some(tagged)) = (scene_of(bare), scene_of(tagged)) else {
        stage_testkit::skip("no Arial here");
        return;
    };

    // Every mark on the page, wherever it sits in the tree.
    let ink = |scene: &Scene| {
        let mut out: Vec<(i64, i64)> = scene
            .nodes()
            .iter()
            .filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_)))
            .map(|n| {
                let b = scene.world_bounds(n.id);
                (b.min.x.to_pt().round() as i64, b.min.y.to_pt().round() as i64)
            })
            .collect();
        out.sort_unstable();
        out
    };
    assert_eq!(ink(&bare), ink(&tagged), "naming the placements moved them");
}

#[test]
fn a_second_tagged_placement_is_on_the_page() {
    let Some(scene) = scene_of(content![
        tag("a", place(Horizon + Center).body(text("AAAA"))),
        tag("b", place(Horizon + Center).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let b = find(&scene, "b").expect("`b` is on the slide");
    let bounds = scene.world_bounds(b);
    assert!(
        bounds.max.y <= Abs::inches(9.0),
        "`b` sits at {:?}, past the bottom of a nine-inch page",
        bounds.max.y
    );
}
