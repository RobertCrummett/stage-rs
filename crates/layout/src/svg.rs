//! Lowering a parsed SVG figure into scene nodes.
//!
//! The same shape as `math`: the SVG crate produces pure geometry that can be
//! parsed and compared without a scene, and this turns it into one. §29 keeps
//! the parser from knowing what a scene is and the scene from knowing what SVG
//! is; this module is the only place that knows both.
//!
//! # Raster images inside a figure
//!
//! An `<image>` carries its bytes, and a [`Scene`] holds a [`ResourceId`] and
//! never pixels (§64). Registering the bytes needs somewhere to put them, which
//! the caller owns, so it passes a function. That keeps the resource registry
//! in one place (§31) rather than giving figures a second one of their own.

use stage_core::{Name, NodeId, Point, Rect, Size, Transform};
use stage_scene::{Image as SceneImage, Scene, Shape as SceneShape};
use stage_svg::tree::{Document, Group, Node};

/// What a lowering produced, for diagnostics.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct LowerStats {
    /// Shapes added.
    pub shapes: usize,
    /// Images added.
    pub images: usize,
    /// Images whose bytes the caller declined to register.
    pub images_skipped: usize,
    /// Groups confined to a clip region.
    pub clips: usize,
}

/// Places a figure into the scene, scaled to `size` and anchored at `origin`.
///
/// `register` turns an embedded image's bytes into a resource, and returns
/// `None` if it cannot; the figure is then drawn without that image rather than
/// not at all.
pub fn lower(
    scene: &mut Scene,
    parent: Option<NodeId>,
    document: &Document,
    origin: Point,
    size: Size,
    register: &mut dyn FnMut(&std::sync::Arc<[u8]>) -> Option<stage_core::ResourceId>,
) -> (NodeId, LowerStats) {
    let root = scene.add_group(parent);
    // Position, then fit. A figure is authored in its own units and drawn at
    // whatever size the document asked for.
    scene.set_transform(
        root,
        Transform::translate(origin.x, origin.y).pre_concat(document.fit(size)),
    );

    let mut stats = LowerStats::default();
    lower_group(scene, root, &document.root, &mut stats, register);
    (root, stats)
}

fn lower_group(
    scene: &mut Scene,
    parent: NodeId,
    group: &Group,
    stats: &mut LowerStats,
    register: &mut dyn FnMut(&std::sync::Arc<[u8]>) -> Option<stage_core::ResourceId>,
) {
    // Iterative rather than recursive: a figure nesting groups a thousand deep
    // is legal, the XML parser accepts it up to its own cap, and a stack
    // overflow here would undo that care (§34).
    let mut stack: Vec<(NodeId, &Group)> = vec![(parent, group)];
    while let Some((into, group)) = stack.pop() {
        if group.transform != Transform::IDENTITY {
            scene.set_transform(into, group.transform);
        }
        if group.opacity < 1.0 {
            scene.set_opacity(into, group.opacity);
        }
        if let Some(clip) = &group.clip {
            // In the group's own coordinates, which is what the scene wants and
            // what SVG means: `clip-path` on an element is resolved in that
            // element's user space, so a clipped group carries its clip through
            // any transform above it.
            scene.set_clip_with_rule(into, clip.clone(), group.clip_rule);
            stats.clips += 1;
        }

        for node in &group.children {
            match node {
                Node::Shape(shape) => {
                    let mut scene_shape = SceneShape {
                        path: shape.path.clone(),
                        fill: shape.fill,
                        stroke: None,
                        glyph: None,
                    };
                    if let Some((stroke, paint)) = shape.stroke {
                        scene_shape.stroke = Some(stage_scene::StrokeStyle { stroke, paint });
                    }
                    scene.add_shape(Some(into), scene_shape);
                    stats.shapes += 1;
                }
                Node::Image(image) => match register(&image.data) {
                    Some(resource) => {
                        let node = scene.add_image(
                            Some(into),
                            SceneImage {
                                resource,
                                size: Size::new(image.rect.width(), image.rect.height()),
                                crop: None,
                            },
                        );
                        scene.set_transform(
                            node,
                            Transform::translate(image.rect.min.x, image.rect.min.y),
                        );
                        stats.images += 1;
                    }
                    None => stats.images_skipped += 1,
                },
                Node::Group(child) => {
                    let node = scene.add_group(Some(into));
                    stack.push((node, child));
                }
            }
        }
    }
}

/// Gives a lowered figure a name, so the camera can frame it (§19).
pub fn name(scene: &mut Scene, node: NodeId, name: Name) {
    scene.set_name(node, name);
}

/// The bounds a figure occupies once placed.
pub fn bounds(scene: &Scene, node: NodeId) -> Rect {
    scene.world_bounds(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Abs;

    fn figure(source: &str) -> Document {
        stage_svg::parse(source).expect("parses").document
    }

    fn place(document: &Document, size: Size) -> (Scene, LowerStats) {
        let mut scene = Scene::new();
        let mut counter = 0u32;
        let mut register = |_: &std::sync::Arc<[u8]>| {
            counter += 1;
            std::num::NonZeroU32::new(counter).map(stage_core::ResourceId::from_raw)
        };
        let (_, stats) = lower(&mut scene, None, document, Point::ZERO, size, &mut register);
        (scene, stats)
    }

    #[test]
    fn shapes_reach_the_scene() {
        let document = figure(
            r##"<svg width="10" height="10"><rect width="10" height="10" fill="#FF0000"/></svg>"##,
        );
        let (_, stats) = place(&document, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert_eq!(stats.shapes, 1);
    }

    #[test]
    fn a_figure_is_scaled_to_the_size_asked_for() {
        // Authored at 100 units, drawn at 50 points: everything halves.
        let document = figure(
            r##"<svg width="100" height="100"><rect width="100" height="100" fill="#FF0000"/></svg>"##,
        );
        let (scene, _) = place(&document, Size::new(Abs::pt(50.0), Abs::pt(50.0)));
        let bounds = scene.bounds();
        assert!((bounds.width().to_pt() - 50.0).abs() < 0.01, "{bounds:?}");
    }

    #[test]
    fn a_clip_confines_what_it_contains() {
        // Carried onto the group as the scene's own clip, in the group's
        // coordinates, and counted. `tests/svg_clipping.rs` is where what it
        // *draws* is checked; this is only that it arrives.
        let document = figure(
            r##"<svg width="10" height="10"><defs><clipPath id="c"><rect width="5" height="5"/></clipPath></defs>
                <g clip-path="url(#c)"><rect width="10" height="10" fill="#FF0000"/></g></svg>"##,
        );
        let (_, stats) = place(&document, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert_eq!(stats.clips, 1);
    }

    #[test]
    fn an_image_the_caller_declines_is_counted_and_the_rest_still_draws() {
        let document = figure(
            r##"<svg width="10" height="10"><image width="10" height="10" xlink:href="data:image/png;base64,TWFu"/>
                <rect width="5" height="5" fill="#FF0000"/></svg>"##,
        );
        let mut scene = Scene::new();
        let mut register = |_: &std::sync::Arc<[u8]>| None;
        let (_, stats) = lower(
            &mut scene,
            None,
            &document,
            Point::ZERO,
            Size::new(Abs::pt(10.0), Abs::pt(10.0)),
            &mut register,
        );
        assert_eq!(stats.images_skipped, 1);
        assert_eq!(stats.shapes, 1, "the rest of the figure still draws");
    }

    /// A figure of `depth` nested groups around one rectangle.
    fn nested(depth: usize) -> String {
        let mut source = String::from(r#"<svg width="10" height="10">"#);
        for _ in 0..depth {
            source.push_str("<g>");
        }
        source.push_str(r##"<rect width="1" height="1" fill="#FF0000"/>"##);
        for _ in 0..depth {
            source.push_str("</g>");
        }
        source.push_str("</svg>");
        source
    }

    #[test]
    fn deep_nesting_does_not_overflow_the_stack() {
        // The parser accepts nesting up to its own cap; lowering must not undo
        // that care by recursing. Just under the cap, so that what this
        // measures is lowering rather than the parser's refusal -- it was 800,
        // which stopped measuring anything the moment the parser started
        // capping at 64 and drew nothing at all.
        let document = figure(&nested(60));
        let (_, stats) = place(&document, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert_eq!(stats.shapes, 1);
    }

    #[test]
    fn nesting_past_the_parsers_cap_is_reported_rather_than_dropped() {
        // The other half, and the one that matters to an author: a figure whose
        // branch was cut short must say so. A rectangle that is simply not
        // there looks exactly like a figure this version cannot draw (§34).
        let parsed = stage_svg::parse(&nested(800)).expect("parses");
        assert!(
            parsed.diagnostics.iter().any(|d| d.message.contains("nests more than")),
            "nothing said about the nesting: {:?}",
            parsed.diagnostics
        );
        let (_, stats) = place(&parsed.document, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        assert_eq!(stats.shapes, 0, "the branch below the cap is not drawn");
    }
}
