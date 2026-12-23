use super::*;
use stage_core::{Angle, Color, Size, SourceId};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

fn square(size: f64) -> Path {
    Path::rect(rect(0.0, 0.0, size, size))
}

fn filled(size: f64) -> Shape {
    Shape::filled(square(size), Paint::solid(Color::WHITE))
}

#[test]
fn an_empty_scene_has_nothing() {
    let scene = Scene::new();
    assert!(scene.is_empty());
    assert_eq!(scene.len(), 0);
    assert!(scene.roots().is_empty());
    assert_eq!(scene.bounds(), Rect::ZERO);
}

#[test]
fn nodes_link_to_parents_and_children() {
    let mut scene = Scene::new();
    let root = scene.add_group(None);
    let child = scene.add_shape(Some(root), filled(10.0));

    assert_eq!(scene.roots(), &[root]);
    assert_eq!(scene.get(root).unwrap().children, vec![child]);
    assert_eq!(scene.get(child).unwrap().parent, Some(root));
    assert_eq!(scene.get(child).unwrap().children, Vec::new());
}

#[test]
fn handles_are_distinct_and_resolve() {
    let mut scene = Scene::new();
    let ids: Vec<NodeId> = (0..50).map(|_| scene.add_group(None)).collect();
    let unique: std::collections::HashSet<_> = ids.iter().copied().collect();
    assert_eq!(unique.len(), 50);
    for id in ids {
        assert_eq!(scene.get(id).unwrap().id, id);
    }
}

#[test]
fn children_keep_source_order_because_that_is_z_order() {
    // §12: ordering must not be inferred from node type. Nothing sorts.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let a = scene.add_shape(Some(group), filled(10.0));
    let b = scene.add_group(Some(group));
    let c = scene.add_shape(Some(group), filled(10.0));
    assert_eq!(scene.get(group).unwrap().children, vec![a, b, c]);
}

#[test]
fn visiting_yields_draw_order() {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let first = scene.add_shape(Some(group), filled(10.0));
    let second = scene.add_shape(Some(group), filled(10.0));
    let third = scene.add_shape(Some(group), filled(10.0));

    let mut order = Vec::new();
    scene.visit_visible(|node, _, _| order.push(node.id));
    assert_eq!(order, vec![group, first, second, third]);
}

#[test]
fn transforms_accumulate_down_the_tree() {
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_transform(outer, Transform::translate(Abs::pt(100.0), Abs::pt(0.0)));
    let inner = scene.add_group(Some(outer));
    scene.set_transform(inner, Transform::translate(Abs::pt(10.0), Abs::pt(5.0)));
    let leaf = scene.add_shape(Some(inner), filled(10.0));

    let world = scene.world_transform(leaf);
    let origin = world.apply(Point::ZERO);
    assert!(origin.approx_eq(Point::new(Abs::pt(110.0), Abs::pt(5.0)), Abs::pt(1e-9)));
}

#[test]
fn a_parent_scale_scales_the_childs_translation() {
    // The order matters: a child offset inside a scaled parent must be scaled
    // too. Composing the other way would leave nested content misplaced.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_transform(outer, Transform::uniform_scale(2.0));
    let inner = scene.add_shape(Some(outer), filled(10.0));
    scene.set_transform(inner, Transform::translate(Abs::pt(50.0), Abs::ZERO));

    let origin = scene.world_transform(inner).apply(Point::ZERO);
    assert!(origin.approx_eq(Point::new(Abs::pt(100.0), Abs::ZERO), Abs::pt(1e-9)));
}

#[test]
fn group_bounds_are_the_union_of_children() {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let a = scene.add_shape(Some(group), filled(10.0));
    scene.set_transform(a, Transform::translate(Abs::ZERO, Abs::ZERO));
    let b = scene.add_shape(Some(group), filled(10.0));
    scene.set_transform(b, Transform::translate(Abs::pt(40.0), Abs::pt(20.0)));

    let bounds = scene.local_bounds(group);
    assert_eq!(bounds.min, Point::ZERO);
    assert_eq!(bounds.max, Point::new(Abs::pt(50.0), Abs::pt(30.0)));
}

#[test]
fn an_empty_group_has_empty_bounds() {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    assert_eq!(scene.local_bounds(group), Rect::ZERO);
    assert_eq!(scene.world_bounds(group), Rect::ZERO);
}

#[test]
fn world_bounds_grow_under_rotation() {
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    scene.set_transform(node, Transform::rotate(Angle::deg(45.0)));
    let bounds = scene.world_bounds(node);
    let expected = Abs::pt(10.0 * std::f64::consts::SQRT_2);
    assert!(bounds.width().approx_eq(expected, Abs::pt(1e-9)), "{bounds:?}");
}

#[test]
fn stroke_overhang_is_included_in_bounds() {
    // A stroke straddles the path, so half its width lies outside the fill.
    // Bounds ignoring it would clip the outer edge of every stroked object.
    let mut scene = Scene::new();
    let plain = scene.add_shape(None, filled(10.0));
    let plain_bounds = scene.local_bounds(plain);

    let stroked = scene.add_shape(
        None,
        Shape::filled(square(10.0), Paint::solid(Color::WHITE))
            .with_stroke(Stroke::new(Abs::pt(4.0)).with_miter_limit(1.0), Paint::solid(Color::RED)),
    );
    let stroked_bounds = scene.local_bounds(stroked);

    assert!(stroked_bounds.width() > plain_bounds.width());
    // Half the 4pt width on each side, with a miter limit of 1.
    assert!(stroked_bounds.width().approx_eq(Abs::pt(14.0), Abs::pt(1e-9)), "{stroked_bounds:?}");
}

#[test]
fn hidden_subtrees_are_skipped_entirely() {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let child = scene.add_shape(Some(group), filled(10.0));
    let grandchild = scene.add_shape(Some(child), filled(10.0));
    scene.set_visible(child, false);

    let mut seen = Vec::new();
    scene.visit_visible(|node, _, _| seen.push(node.id));
    assert_eq!(seen, vec![group], "hiding a node must hide its descendants");
    assert!(!seen.contains(&grandchild));
}

#[test]
fn zero_opacity_counts_as_hidden() {
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    scene.set_opacity(node, 0.0);
    let mut seen = 0;
    scene.visit_visible(|_, _, _| seen += 1);
    assert_eq!(seen, 0, "a fully transparent node need not be drawn");
}

#[test]
fn opacity_multiplies_down_the_tree() {
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_opacity(outer, 0.5);
    let inner = scene.add_shape(Some(outer), filled(10.0));
    scene.set_opacity(inner, 0.5);

    let mut leaf_opacity = 0.0;
    scene.visit_visible(|node, _, opacity| {
        if node.id == inner {
            leaf_opacity = opacity;
        }
    });
    assert!((leaf_opacity - 0.25).abs() < 1e-6);
}

#[test]
fn opacity_is_clamped() {
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    scene.set_opacity(node, 5.0);
    assert_eq!(scene.get(node).unwrap().opacity, 1.0);
    scene.set_opacity(node, -1.0);
    assert_eq!(scene.get(node).unwrap().opacity, 0.0);
}

#[test]
fn nodes_can_be_found_by_name() {
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    let name = Name::new("residual").unwrap();
    assert_eq!(scene.set_name(node, name.clone()), None);
    assert_eq!(scene.find(&name), Some(node));
    assert_eq!(scene.get(node).unwrap().name, Some(name));
    assert_eq!(scene.find(&Name::new("absent").unwrap()), None);
}

#[test]
fn renaming_reports_the_clash_rather_than_hiding_it() {
    // Two objects answering to <figure> would make camera.zoom_to ambiguous.
    let mut scene = Scene::new();
    let first = scene.add_shape(None, filled(10.0));
    let second = scene.add_shape(None, filled(10.0));
    let name = Name::new("figure").unwrap();

    assert_eq!(scene.set_name(first, name.clone()), None);
    assert_eq!(scene.set_name(second, name.clone()), Some(first), "clash must be reported");
    assert_eq!(scene.find(&name), Some(second));
    assert_eq!(scene.get(first).unwrap().name, None, "the old holder loses the name");
}

#[test]
fn source_spans_survive_into_the_scene() {
    // §66: the mapping from source to scene must not be thrown away.
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    assert!(scene.get(node).unwrap().span.is_detached());
    let span = Span::new(SourceId(3), 100, 140);
    scene.set_span(node, span);
    assert_eq!(scene.get(node).unwrap().span, span);
}

#[test]
fn ancestors_run_from_nearest_to_root() {
    let mut scene = Scene::new();
    let root = scene.add_group(None);
    let mid = scene.add_group(Some(root));
    let leaf = scene.add_shape(Some(mid), filled(10.0));
    assert_eq!(scene.ancestors(leaf), vec![mid, root]);
    assert_eq!(scene.ancestors(root), Vec::new());
}

#[test]
fn hit_testing_returns_the_topmost_match() {
    let mut scene = Scene::new();
    let under = scene.add_shape(None, filled(50.0));
    let over = scene.add_shape(None, filled(50.0));
    // Both cover the point; the later one is drawn on top.
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(25.0), Abs::pt(25.0))), Some(over));
    assert_ne!(scene.hit_test_bounds(Point::new(Abs::pt(25.0), Abs::pt(25.0))), Some(under));
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(500.0), Abs::pt(500.0))), None);
}

#[test]
fn hit_testing_ignores_hidden_nodes() {
    let mut scene = Scene::new();
    let under = scene.add_shape(None, filled(50.0));
    let over = scene.add_shape(None, filled(50.0));
    scene.set_visible(over, false);
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(25.0), Abs::pt(25.0))), Some(under));
}

#[test]
fn hit_testing_respects_transforms() {
    let mut scene = Scene::new();
    let node = scene.add_shape(None, filled(10.0));
    scene.set_transform(node, Transform::translate(Abs::pt(100.0), Abs::pt(100.0)));
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(5.0), Abs::pt(5.0))), None);
    assert_eq!(scene.hit_test_bounds(Point::new(Abs::pt(105.0), Abs::pt(105.0))), Some(node));
}

#[test]
fn scene_bounds_cover_every_root() {
    let mut scene = Scene::new();
    let a = scene.add_shape(None, filled(10.0));
    scene.set_transform(a, Transform::translate(Abs::pt(-20.0), Abs::ZERO));
    let b = scene.add_shape(None, filled(10.0));
    scene.set_transform(b, Transform::translate(Abs::pt(40.0), Abs::pt(30.0)));

    let bounds = scene.bounds();
    assert_eq!(bounds.min, Point::new(Abs::pt(-20.0), Abs::ZERO));
    assert_eq!(bounds.max, Point::new(Abs::pt(50.0), Abs::pt(40.0)));
}

#[test]
fn a_stale_handle_reads_as_absent_rather_than_panicking() {
    let scene = Scene::new();
    let bogus = NodeId::from_raw(std::num::NonZeroU64::new(999).unwrap());
    assert!(scene.get(bogus).is_none());
    assert_eq!(scene.local_bounds(bogus), Rect::ZERO);
    assert_eq!(scene.world_transform(bogus), Transform::IDENTITY);
    assert!(scene.ancestors(bogus).is_empty());
}

#[test]
fn the_inspector_answers_why_this_object_is_here() {
    // §41's question, in the form §41 asks it.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::translate(Abs::pt(20.0), Abs::pt(10.0)));
    let shape = scene.add_shape(Some(group), filled(30.0));
    scene.set_name(shape, Name::new("residual").unwrap());
    scene.set_span(shape, Span::new(SourceId(1), 42, 58));
    scene.set_opacity(shape, 0.75);

    let text = inspect::explain(&scene, shape);
    assert!(text.contains("shape"), "{text}");
    assert!(text.contains("<residual>"), "{text}");
    assert!(text.contains("file 1 bytes 42..58"), "{text}");
    assert!(text.contains("opacity    0.75"), "{text}");
    assert!(text.contains("world bnds"), "{text}");
    let group_label = format!("#{}", scene.local_index(group).unwrap());
    assert!(text.contains(&group_label), "should name its parent: {text}");
}

#[test]
fn the_inspector_reports_a_stale_handle_clearly() {
    let scene = Scene::new();
    let bogus = NodeId::from_raw(std::num::NonZeroU64::new(7).unwrap());
    assert!(inspect::explain(&scene, bogus).contains("not a node"));
}

#[test]
fn the_tree_dump_shows_structure_and_flags() {
    let mut scene = Scene::new();
    let root = scene.add_group(None);
    let child = scene.add_shape(Some(root), filled(10.0));
    scene.set_name(child, Name::new("map").unwrap());
    scene.set_opacity(child, 0.5);
    let hidden = scene.add_shape(Some(root), filled(10.0));
    scene.set_visible(hidden, false);

    let text = inspect::tree(&scene);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("#1 group"), "{text}");
    assert!(lines[1].starts_with("  #2 shape <map>"), "{text}");
    assert!(lines[1].contains("opacity 0.5"), "{text}");
    assert!(lines[2].contains("hidden"), "{text}");
}
