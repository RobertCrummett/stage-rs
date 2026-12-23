//! Regression tests for two bugs found by review rather than by use.
//!
//! Both were silent or fatal rather than diagnosable, which is what §34 rules
//! out. Neither was caught by the ordinary tests, because ordinary tests build
//! well-formed shallow scenes with handles from the scene they belong to.

use stage_core::{
    Abs, Color, Link, Name, Origin, Paint, Path, PlaneMap, Point, Rect, Size, Transform, extent,
};
use stage_scene::{Pane, Scene, Shape, Sizing, inspect};

fn square() -> Shape {
    Shape::filled(
        Path::rect(Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)))),
        Paint::solid(Color::WHITE),
    )
}

#[test]
fn a_handle_from_another_scene_does_not_alias() {
    // Before scene tagging, handles were slot+1, so scene B's first node
    // resolved to scene A's first node -- a *different node of a different
    // kind*, returned as though it were correct. Wrong output, no error.
    let mut a = Scene::new();
    let a_group = a.add_group(None);

    let mut b = Scene::new();
    let b_shape = b.add_shape(None, square());

    assert!(a.get(b_shape).is_none(), "handle from another scene resolved");
    assert!(b.get(a_group).is_none(), "handle from another scene resolved");
    assert_eq!(a.local_index(b_shape), None);
    assert!(inspect::explain(&a, b_shape).contains("not a node"));
}

#[test]
fn mutations_through_a_foreign_handle_are_ignored() {
    let mut a = Scene::new();
    let a_node = a.add_shape(None, square());
    let mut b = Scene::new();
    let b_node = b.add_shape(None, square());

    a.set_opacity(b_node, 0.1);
    a.set_visible(b_node, false);
    a.set_transform(b_node, Transform::uniform_scale(9.0));

    let node = a.get(a_node).expect("own node");
    assert_eq!(node.opacity, 1.0, "foreign handle mutated a real node");
    assert!(node.visible);
    assert_eq!(node.transform, Transform::IDENTITY);
}

#[test]
fn a_foreign_parent_does_not_attach_to_an_unrelated_node() {
    let mut a = Scene::new();
    let a_group = a.add_group(None);
    let mut b = Scene::new();
    let b_group = b.add_group(None);

    let child = a.add_shape(Some(b_group), square());
    // The foreign parent cannot be honoured, so the node becomes a root rather
    // than being grafted onto whatever sat at that slot.
    assert!(a.roots().contains(&child));
    assert!(a.get(a_group).expect("group").children.is_empty());
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    // Recursive traversal overflowed here, which is a hard crash -- exactly
    // what §34 forbids. A presentation should never nest this deeply, but a
    // generated one might, and "should never" is not a safety argument.
    const DEPTH: usize = 200_000;

    let mut scene = Scene::new();
    let mut parent = scene.add_group(None);
    for _ in 0..DEPTH {
        parent = scene.add_group(Some(parent));
    }
    let leaf = scene.add_shape(Some(parent), square());
    scene.set_transform(leaf, Transform::translate(Abs::pt(5.0), Abs::pt(7.0)));

    // Every traversal must survive it.
    let bounds = scene.bounds();
    assert!(!bounds.is_empty(), "deep scene produced no bounds");

    let mut visited = 0usize;
    scene.visit_visible(|_, _, _| visited += 1);
    assert_eq!(visited, DEPTH + 2);

    assert_eq!(scene.local_bounds(leaf).width(), Abs::pt(10.0));
    assert_eq!(scene.ancestors(leaf).len(), DEPTH + 1);

    let dump = inspect::tree(&scene);
    assert_eq!(dump.lines().count(), DEPTH + 2);
}

// --- reclaiming slots (§24) --------------------------------------------------

#[test]
fn clearing_children_removes_them_from_the_tree() {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let child = scene.add_group(Some(group));
    let grandchild = scene.add_group(Some(child));

    scene.clear_children(group);
    assert!(scene.get(group).is_some_and(|n| n.children.is_empty()));
    assert!(scene.get(child).is_none(), "the child is gone");
    assert!(scene.get(grandchild).is_none(), "and so is everything under it");
}

#[test]
fn a_handle_to_a_removed_node_does_not_address_its_replacement() {
    // The reason the generation is in the handle. A live region is emptied and
    // refilled as often as a solver produces values, so a stale handle — held
    // by a slide state, say — must be refused rather than quietly point at
    // whatever moved into the slot.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let old = scene.add_group(Some(group));

    scene.clear_children(group);
    let new = scene.add_group(Some(group));

    assert!(scene.get(old).is_none(), "the old handle addresses nothing");
    assert!(scene.get(new).is_some());
    assert_ne!(old, new, "even though they share an arena slot");

    // And a write through the stale handle changes nothing.
    scene.set_opacity(old, 0.25);
    assert_eq!(scene.get(new).map(|n| n.opacity), Some(1.0));
}

#[test]
fn slots_are_reused_rather_than_accumulating() {
    // A talk that updates a readout ten times a second for an hour is
    // thirty-six thousand replacements. Without reuse each one leaks its
    // subtree, and the arena is what runs out.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    for _ in 0..100 {
        for _ in 0..5 {
            scene.add_group(Some(group));
        }
        scene.clear_children(group);
    }
    assert!(
        scene.nodes().len() <= 8,
        "the arena grew to {} nodes over a hundred replacements",
        scene.nodes().len()
    );
}

#[test]
fn a_removed_node_is_inert_to_every_scan() {
    // Several things walk the whole arena rather than the tree — names, links.
    // A removed node that kept either would haunt them.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let child = scene.add_group(Some(group));
    scene.set_name(child, Name::new("ghost").expect("a valid name"));
    scene.set_link(child, "https://example.org");

    scene.clear_children(group);
    assert!(scene.find(&Name::new("ghost").expect("valid")).is_none());
    assert_eq!(scene.named().count(), 0);
    assert!(scene.links().is_empty());
}

#[test]
fn a_name_freed_with_its_node_can_be_used_again() {
    // Which is exactly what happens when a live region is set again: the new
    // contents may carry the same names the old ones did.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let first = scene.add_group(Some(group));
    let name = Name::new("value").expect("a valid name");
    scene.set_name(first, name.clone());

    scene.clear_children(group);
    let second = scene.add_group(Some(group));
    scene.set_name(second, name.clone());
    assert_eq!(scene.find(&name), Some(second));
}

#[test]
fn a_removed_node_leaves_no_pane_or_plane_behind() {
    // `clear_children`'s own comment promises "no name, no link, not drawn, no
    // parent"; it reset four fields and left five. The pane router and the
    // plane index (§19b) both scan the whole arena, so a removed figure's
    // plane stayed matchable and a live figure could be zoomed against a map
    // that was no longer on the slide.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let child = scene.add_group(Some(group));
    let size = Size::new(Abs::pt(100.0), Abs::pt(50.0));
    scene.set_pane(child, Pane { size });
    scene.set_plane(
        child,
        PlaneMap::new(
            Name::new("survey").expect("a valid name"),
            extent(0.0, 0.0, 10.0, 10.0),
            size,
        )
        .expect("a usable map"),
    );
    scene.set_sizing(child, Sizing { width: Some(Abs::pt(100.0)), height: None });
    scene.set_origin(child, Origin { file: "deck.rs", line: 7, column: 3 });

    scene.clear_children(group);
    let ghosts = scene
        .nodes()
        .iter()
        .filter(|node| {
            node.pane.is_some()
                || node.plane.is_some()
                || node.sizing.is_some()
                || node.origin.is_some()
                || node.placement.is_some()
        })
        .count();
    assert_eq!(ghosts, 0, "a scan over the arena still sees a removed node's metadata");
}

#[test]
fn a_link_under_a_hidden_ancestor_is_not_clickable() {
    // §13 and §20 together: a step hides a figure by clearing the flag on the
    // group above it, and `links()` filtered on the node's own `visible` only.
    // The figure vanished and went on opening its URL when clicked.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let shape = scene.add_shape(Some(group), square());
    scene.set_link(shape, "https://example.org");
    let at = Point::new(Abs::pt(5.0), Abs::pt(5.0));
    assert_eq!(
        scene.link_at(at).and_then(Link::url),
        Some("https://example.org"),
        "the link should start clickable"
    );

    scene.set_visible(group, false);
    assert!(scene.links().is_empty(), "a link under a hidden group stayed clickable");
    assert_eq!(scene.link_at(at), None);
}

#[test]
fn a_link_in_a_reused_slot_is_ordered_by_the_draw_walk() {
    // `links()` used to iterate the arena, on the reasoning that nodes are
    // created in document order so arena order *is* draw order. That holds
    // until a slot is given back and reused, which §24's live updates do as
    // often as a solver produces values — after which a node created late sits
    // early in the arena and `link_at`'s "the last match is the topmost" names
    // whichever link happens to hold the later slot.
    let mut scene = Scene::new();
    // Two live regions, emptied in turn, so that the freed slots come back off
    // the stack in the opposite order to the one the links are created in.
    let first = scene.add_group(None);
    let second = scene.add_group(None);
    scene.add_group(Some(first));
    scene.add_group(Some(second));
    scene.clear_children(first);
    scene.clear_children(second);

    let under = scene.add_shape(None, square());
    scene.set_link(under, "https://under.example");
    let over = scene.add_shape(None, square());
    scene.set_link(over, "https://over.example");

    // The reused slot really is earlier in the arena than the node drawn after
    // it, or this test is asserting nothing.
    let position = |id| scene.nodes().iter().position(|node| node.id == id).expect("in the arena");
    assert!(position(under) > position(over), "the slots did not get reused as expected");

    let at = Point::new(Abs::pt(5.0), Abs::pt(5.0));
    assert_eq!(
        scene.link_at(at).and_then(Link::url),
        Some("https://over.example"),
        "the topmost link in draw order is the one a reader clicked"
    );
}

#[test]
fn a_link_clipped_out_of_its_window_is_not_clickable() {
    // §19b: a pane is a fixed window with a figure moving under it. The half of
    // the figure that has been panned out of the window is not on screen, so it
    // is not there to have been clicked — and `links()` reported the figure's
    // whole world rectangle, clip or no clip.
    let mut scene = Scene::new();
    let window = scene.add_group(None);
    scene.set_clip(
        window,
        Path::rect(Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)))),
    );
    let view = scene.add_group(Some(window));
    let shape = scene.add_shape(Some(view), square());
    scene.set_link(shape, "https://example.org");

    let at = Point::new(Abs::pt(5.0), Abs::pt(5.0));
    assert_eq!(
        scene.link_at(at).and_then(Link::url),
        Some("https://example.org"),
        "inside the window"
    );

    // Pan the figure right out of the window.
    scene.set_transform(view, Transform::translate(Abs::pt(40.0), Abs::ZERO));
    assert!(scene.links().is_empty(), "a link panned out of its window stayed clickable");
    assert_eq!(scene.link_at(Point::new(Abs::pt(45.0), Abs::pt(5.0))), None);
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(45.0), Abs::pt(5.0))), None);
}

#[test]
fn renaming_a_node_frees_the_name_it_had() {
    // `set_name` indexed the new name and never removed the old one, so
    // `find(<figure>)` went on answering with a node whose own `name` field
    // said `<map>` — and a camera target could outlive the word for it.
    let mut scene = Scene::new();
    let node = scene.add_shape(None, square());
    let first = Name::new("figure").expect("a valid name");
    let second = Name::new("map").expect("a valid name");

    scene.set_name(node, first.clone());
    assert_eq!(scene.set_name(node, second.clone()), None, "renaming itself is not a clash");
    assert_eq!(scene.find(&second), Some(node));
    assert_eq!(scene.find(&first), None, "the old name still resolved");
    assert_eq!(scene.named().count(), 1);
}

#[test]
fn a_node_with_an_unusable_parent_is_drawn_and_says_so() {
    // It falls back to being a root, and used to keep the unusable handle on
    // `parent`: every walk upward then reached a node that does not exist, so
    // `is_drawn` answered false about something the renderer was drawing and
    // its link was visible and dead.
    let mut other = Scene::new();
    let foreign = other.add_group(None);

    let mut scene = Scene::new();
    let child = scene.add_shape(Some(foreign), square());
    scene.set_link(child, "https://example.org");

    assert_eq!(scene.get(child).expect("the node").parent, None, "a root must say it is one");
    assert!(scene.is_drawn(child), "a node the renderer draws must report as drawn");
    assert!(scene.ancestors(child).is_empty());
    assert_eq!(
        scene.link_at(Point::new(Abs::pt(5.0), Abs::pt(5.0))).and_then(Link::url),
        Some("https://example.org")
    );
}

#[test]
fn a_link_faded_to_nothing_is_not_clickable() {
    // The other half of `is_hidden`: a `Faded` step at zero draws nothing, so
    // there is nothing on screen to have clicked.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let shape = scene.add_shape(Some(group), square());
    scene.set_link(shape, "https://example.org");

    scene.set_opacity(group, 0.0);
    assert!(scene.links().is_empty(), "a link inside a group faded to zero stayed clickable");

    // And it comes back when the step does, rather than being lost.
    scene.set_opacity(group, 1.0);
    assert_eq!(scene.links().len(), 1);
}

#[test]
fn named_nodes_come_back_in_the_order_the_deck_wrote_them() {
    // `named()` iterated the arena and said "node order *is* document order",
    // which is the same belief `links()` was corrected for above. A presenter
    // cycling through a slide's targets then met them in an order that
    // depended on which live region had last been emptied.
    let mut scene = Scene::new();
    let first = scene.add_group(None);
    let second = scene.add_group(None);
    scene.add_group(Some(first));
    scene.add_group(Some(second));
    scene.clear_children(first);
    scene.clear_children(second);

    let earlier = scene.add_shape(None, square());
    scene.set_name(earlier, Name::new("earlier").expect("a name"));
    let later = scene.add_shape(None, square());
    scene.set_name(later, Name::new("later").expect("a name"));
    // Hidden, and still a target: a step that has not shown it yet has not
    // un-named it.
    let hidden = scene.add_shape(Some(later), square());
    scene.set_name(hidden, Name::new("hidden").expect("a name"));
    scene.set_visible(hidden, false);

    let position = |id| scene.nodes().iter().position(|node| node.id == id).expect("in the arena");
    assert!(position(earlier) > position(later), "the slots did not get reused as expected");

    let order: Vec<&str> = scene.named().map(|(name, _)| name.as_str()).collect();
    assert_eq!(order, ["earlier", "later", "hidden"]);
}

#[test]
fn a_link_covers_what_is_showing_under_it_and_not_what_is_hidden() {
    // A linked group whose second figure a step has not revealed yet. The
    // link's region was the bounds of *everything* under it, so the empty
    // space where the figure would later appear opened the URL when clicked --
    // and an exported page carried the same rectangle.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_link(group, "https://example.org");
    scene.add_shape(Some(group), square());
    let later = scene.add_shape(Some(group), square());
    scene.set_transform(later, Transform::translate(Abs::pt(100.0), Abs::ZERO));
    scene.set_visible(later, false);

    let links = scene.links();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].1.max.x, Abs::pt(10.0), "only the square that is drawn");
    assert_eq!(scene.link_at(Point::new(Abs::pt(105.0), Abs::pt(5.0))), None);

    // A camera framing the group is a different question and keeps its answer:
    // the frame must not lurch when the step arrives.
    assert_eq!(scene.local_bounds(group).max.x, Abs::pt(110.0));

    scene.set_visible(later, true);
    assert_eq!(scene.links()[0].1.max.x, Abs::pt(110.0));
}
