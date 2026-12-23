//! Integration tests across the whole stack.
//!
//! Every crate has unit tests that check it in isolation. These check that the
//! pieces *compose* — font to path to scene to pixels to PNG and back — which
//! is where the interesting failures live: coordinate-space mismatches, units
//! that agree individually but not together, and invariants each layer assumes
//! the other maintains.
//!
//! Assertions are on measurable properties (ink area, position, determinism)
//! rather than on exact pixels, so they fail for real reasons rather than
//! whenever antialiasing shifts.

use stage_core::{
    Abs, Angle, Color, Paint, Path, Point, Rect, ResourceKind, Size, Span, Transform,
};
use stage_render::{Canvas, Clip, TextureCache, scene_render};
use stage_scene::{Image, Resources, Scene, Shape};
use stage_text::{Cmap, Directory, GlyphId, HorizontalMetrics, Metrics, Outlines};

const W: u32 = 400;
const H: u32 = 200;

fn root() -> &'static std::path::Path {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let found = std::fs::read(format!("{windir}\\Fonts\\{name}")).ok();
    // Said here, once for every test that asks: each of them returns without
    // a word when this is `None`, and a suite that stood down in silence is
    // one the gate counted as having passed.
    if found.is_none() {
        stage_testkit::skip(format!("{name} is not installed"));
    }
    found
}

/// Total alpha across a canvas: a resolution-independent measure of how much
/// was drawn.
fn ink(canvas: &Canvas) -> f32 {
    canvas.pixels().iter().map(|c| c.a).sum()
}

/// The bounding box of everything drawn, in pixels.
fn ink_bounds(canvas: &Canvas) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    let mut any = false;
    for y in 0..canvas.height() {
        for x in 0..canvas.width() {
            if canvas.pixel(x, y).a > 0.01 {
                any = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    any.then_some((x0, y0, x1, y1))
}

/// A font, loaded through every parsing layer.
struct Font<'a> {
    metrics: Metrics,
    hmtx: HorizontalMetrics<'a>,
    cmap: Cmap<'a>,
    outlines: Outlines<'a>,
}

impl<'a> Font<'a> {
    fn load(data: &'a [u8]) -> Option<Self> {
        let directory = Directory::parse(data).ok()?;
        let metrics = Metrics::parse(&directory).ok()?;
        let hmtx = HorizontalMetrics::parse(&directory, &metrics).ok()?;
        let cmap = Cmap::parse(&directory).ok()?;
        let outlines = Outlines::parse(&directory, &metrics).ok()??;
        Some(Self { metrics, hmtx, cmap, outlines })
    }

    /// Adds text to a scene and returns the total advance in points.
    fn draw(
        &self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        text: &str,
        origin: Point,
        size_pt: f64,
        colour: Color,
    ) -> f64 {
        let scale = self.metrics.scale(size_pt);
        let mut pen = 0.0f64;
        for ch in text.chars() {
            let Some(glyph) = self.cmap.glyph(ch) else { continue };
            if let Some(path) = self.outlines.outline(glyph) {
                let placement = Transform::translate(origin.x + Abs::pt(pen * scale), origin.y)
                    .pre_concat(Transform::uniform_scale(scale));
                let node = scene.add_shape(parent, Shape::filled(path, Paint::solid(colour)));
                scene.set_transform(node, placement);
            }
            pen += f64::from(self.hmtx.advance(glyph).unwrap_or(0));
        }
        pen * scale
    }
}

fn render(scene: &Scene, clip: Option<&Clip>) -> Canvas {
    render_with(scene, clip, &TextureCache::new()).0
}

/// Renders with an explicit texture cache, returning the stats too.
fn render_with(
    scene: &Scene,
    clip: Option<&Clip>,
    textures: &TextureCache,
) -> (Canvas, stage_render::RenderStats) {
    let mut canvas = Canvas::new(W, H);
    let stats = scene_render::render(scene, &mut canvas, Transform::IDENTITY, clip, textures);
    (canvas, stats)
}

// ---------------------------------------------------------------------------
// Font pipeline
// ---------------------------------------------------------------------------

#[test]
fn text_scales_quadratically_with_size() {
    // Ink is an area, so doubling the point size should roughly quadruple it.
    // This catches a units_per_em or scale mistake that per-glyph tests miss,
    // because it depends on metrics, outlines and the rasterizer agreeing.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let area = |size: f64| {
        let mut scene = Scene::new();
        font.draw(
            &mut scene,
            None,
            "MMMM",
            Point::new(Abs::pt(10.0), Abs::pt(100.0)),
            size,
            Color::WHITE,
        );
        ink(&render(&scene, None))
    };

    let small = area(20.0);
    let large = area(40.0);
    assert!(small > 100.0, "nothing rendered at 20pt");
    let ratio = large / small;
    assert!((3.6..4.4).contains(&ratio), "doubling size changed ink by {ratio}x, expected ~4x");
}

#[test]
fn advances_accumulate_so_glyphs_do_not_overlap_or_gap() {
    // The pen position comes from hmtx, the outline from glyf, the placement
    // from the scene transform. If any disagree about units, letters pile up or
    // drift apart -- and each layer's own tests would still pass.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut one = Scene::new();
    let width_one = font.draw(
        &mut one,
        None,
        "H",
        Point::new(Abs::pt(10.0), Abs::pt(100.0)),
        40.0,
        Color::WHITE,
    );
    let mut four = Scene::new();
    let width_four = font.draw(
        &mut four,
        None,
        "HHHH",
        Point::new(Abs::pt(10.0), Abs::pt(100.0)),
        40.0,
        Color::WHITE,
    );

    // Four identical letters advance four times as far.
    assert!((width_four / width_one - 4.0).abs() < 1e-9, "advance did not accumulate");

    // And four times the ink, because they do not overlap.
    let ratio = ink(&render(&four, None)) / ink(&render(&one, None));
    assert!((3.8..4.2).contains(&ratio), "four letters drew {ratio}x one letter's ink");

    // The rendered extent matches the advance, within a letter's bearing.
    let (x0, _, x1, _) = ink_bounds(&render(&four, None)).expect("ink");
    let measured = f64::from(x1 - x0);
    assert!(
        (measured - width_four).abs() < width_one,
        "rendered width {measured} against advance {width_four}"
    );
}

#[test]
fn glyphs_sit_above_the_baseline() {
    // The y-flip in glyf is easy to get backwards, and an upside-down glyph
    // still has the right area -- so area checks cannot catch it. 'H' has no
    // descender, so all of its ink must be above the baseline.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let baseline = 150.0;
    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "HHH",
        Point::new(Abs::pt(20.0), Abs::pt(baseline)),
        60.0,
        Color::WHITE,
    );
    let (_, y0, _, y1) = ink_bounds(&render(&scene, None)).expect("ink");

    assert!(f64::from(y1) <= baseline + 1.0, "ink extends below the baseline to {y1}");
    assert!(f64::from(y0) < baseline - 10.0, "ink does not rise above the baseline");
}

#[test]
fn descenders_fall_below_the_baseline() {
    // The complement of the test above: 'g' and 'p' must cross it.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let baseline = 100.0;
    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "gpq",
        Point::new(Abs::pt(20.0), Abs::pt(baseline)),
        60.0,
        Color::WHITE,
    );
    let (_, _, _, y1) = ink_bounds(&render(&scene, None)).expect("ink");
    assert!(f64::from(y1) > baseline + 2.0, "descenders did not reach below the baseline");
}

#[test]
fn counters_are_holes_rather_than_filled() {
    // An 'o' has two contours wound oppositely. If winding or contour direction
    // were wrong, the counter would fill in -- and the glyph would still be
    // roughly letter-shaped, so only a measurement catches it.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let area = |text: &str| {
        let mut scene = Scene::new();
        font.draw(
            &mut scene,
            None,
            text,
            Point::new(Abs::pt(20.0), Abs::pt(120.0)),
            100.0,
            Color::WHITE,
        );
        ink(&render(&scene, None))
    };

    // A filled 'o' would cover far more than a 'c', which is the same stroke
    // without the closure.
    let o = area("o");
    let l = area("l");
    assert!(o > l, "'o' should cover more than 'l'");
    assert!(o < l * 6.0, "'o' covers {}x an 'l' -- the counter looks filled", o / l);
}

#[test]
fn composite_glyphs_draw_more_than_their_base_letter() {
    // Accented letters are composites referencing a base plus a mark. If the
    // composite path silently produced nothing, 'A' and 'Å' would look alike.
    let Some(data) = system_font("times.ttf") else { return };
    let font = Font::load(&data).expect("times");

    let area = |text: &str| {
        let mut scene = Scene::new();
        font.draw(
            &mut scene,
            None,
            text,
            Point::new(Abs::pt(20.0), Abs::pt(150.0)),
            80.0,
            Color::WHITE,
        );
        ink(&render(&scene, None))
    };

    let plain = area("A");
    let accented = area("À");
    assert!(plain > 100.0, "base letter did not render");
    assert!(
        accented > plain * 1.02,
        "accented letter drew no more than the base ({accented} vs {plain})"
    );
}

#[test]
fn a_missing_glyph_is_skipped_rather_than_drawn_as_notdef() {
    // cmap returns None for unmapped characters so fallback can run. If it
    // returned glyph 0, a box would appear instead.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "\u{E000}\u{E001}",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        60.0,
        Color::WHITE,
    );
    assert_eq!(scene.len(), 0, "unmapped characters produced geometry");
    assert_eq!(ink(&render(&scene, None)), 0.0);
}

// ---------------------------------------------------------------------------
// Scene composition
// ---------------------------------------------------------------------------

#[test]
fn rotation_preserves_ink() {
    // Area is rotation-invariant. A mismatch means the rasterizer is losing or
    // double-counting spans on diagonal edges.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let area = |degrees: f64| {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(
            group,
            Transform::translate(Abs::pt(200.0), Abs::pt(100.0))
                .pre_concat(Transform::rotate(Angle::deg(degrees))),
        );
        font.draw(&mut scene, Some(group), "text", Point::ZERO, 30.0, Color::WHITE);
        ink(&render(&scene, None))
    };

    let upright = area(0.0);
    for angle in [15.0, 45.0, 90.0, 180.0] {
        let turned = area(angle);
        let ratio = turned / upright;
        assert!((0.95..1.05).contains(&ratio), "rotating {angle} deg changed ink by {ratio}x");
    }
}

#[test]
fn scene_bounds_contain_everything_rendered() {
    // Camera zoom-to-object (§19) derives its transform from these bounds, so
    // bounds smaller than the ink would crop the object it was framing.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "Boundary",
        Point::new(Abs::pt(40.0), Abs::pt(120.0)),
        44.0,
        Color::WHITE,
    );

    let bounds = scene.bounds();
    let (x0, y0, x1, y1) = ink_bounds(&render(&scene, None)).expect("ink");

    // One pixel of slack for antialiasing bleeding outside the exact outline.
    assert!(bounds.min.x.to_pt() <= f64::from(x0) + 1.0, "ink starts left of bounds");
    assert!(bounds.min.y.to_pt() <= f64::from(y0) + 1.0, "ink starts above bounds");
    assert!(bounds.max.x.to_pt() >= f64::from(x1) - 1.0, "ink ends right of bounds");
    assert!(bounds.max.y.to_pt() >= f64::from(y1) - 1.0, "ink ends below bounds");
}

#[test]
fn clipping_removes_ink_and_nothing_else() {
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "clip me here",
        Point::new(Abs::pt(10.0), Abs::pt(100.0)),
        30.0,
        Color::WHITE,
    );

    let full = render(&scene, None);
    let clip = Clip::rect(Rect::from_origin_size(
        Point::ZERO,
        Size::new(Abs::pt(100.0), Abs::pt(f64::from(H))),
    ));
    let clipped = render(&scene, Some(&clip));

    assert!(ink(&clipped) < ink(&full) * 0.75, "clip removed too little");
    assert!(ink(&clipped) > 0.0, "clip removed everything");

    // Nothing survives to the right of the clip edge.
    for y in 0..H {
        for x in 101..W {
            assert_eq!(clipped.pixel(x, y).a, 0.0, "ink at ({x},{y}) escaped the clip");
        }
    }
    // And inside the clip, the two agree exactly.
    for y in 0..H {
        for x in 0..100 {
            assert_eq!(clipped.pixel(x, y), full.pixel(x, y), "clip altered ({x},{y})");
        }
    }
}

#[test]
fn group_opacity_applies_uniformly_to_text() {
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let build = |opacity: f32| {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, opacity);
        font.draw(
            &mut scene,
            Some(group),
            "faded",
            Point::new(Abs::pt(20.0), Abs::pt(100.0)),
            40.0,
            Color::WHITE,
        );
        ink(&render(&scene, None))
    };

    let solid = build(1.0);
    let half = build(0.5);
    assert!((half / solid - 0.5).abs() < 0.02, "half opacity gave {}x the ink", half / solid);
}

#[test]
fn hidden_groups_cost_nothing_and_draw_nothing() {
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    font.draw(
        &mut scene,
        Some(group),
        "invisible",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        40.0,
        Color::WHITE,
    );
    assert!(ink(&render(&scene, None)) > 0.0);

    scene.set_visible(group, false);
    assert_eq!(ink(&render(&scene, None)), 0.0, "hidden group still drew");
}

// ---------------------------------------------------------------------------
// Cross-layer composition
// ---------------------------------------------------------------------------

#[test]
fn text_and_images_compose_in_source_order() {
    // §12: z-order is source order, whatever the node kinds are. A renderer
    // that grouped by type would put every image behind every glyph.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut resources = Resources::new();
    let logo = resources.register("examples/assets/mark.png", ResourceKind::Image, Span::DETACHED);
    let mut textures = TextureCache::new();
    assert!(textures.load_all(&resources, root()).is_empty(), "asset failed to load");

    // Text first, image over it.
    let mut over = Scene::new();
    font.draw(
        &mut over,
        None,
        "UNDER",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        60.0,
        Color::WHITE,
    );
    let image = over.add_image(None, Image::new(logo, Size::new(Abs::pt(200.0), Abs::pt(180.0))));
    over.set_transform(image, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)));

    let mut canvas = Canvas::filled(W, H, Color::BLACK);
    scene_render::render(&over, &mut canvas, Transform::IDENTITY, None, &textures);

    // The logo is white-on-transparent, so where it covers text the result is
    // still white; the meaningful check is that both contributed.
    assert!(ink(&canvas) > 0.0);

    // Reversing the order must change the image, since they overlap.
    let mut under = Scene::new();
    let image = under.add_image(None, Image::new(logo, Size::new(Abs::pt(200.0), Abs::pt(180.0))));
    under.set_transform(image, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)));
    font.draw(
        &mut under,
        None,
        "UNDER",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        60.0,
        Color::BLACK,
    );

    let mut other = Canvas::filled(W, H, Color::BLACK);
    scene_render::render(&under, &mut other, Transform::IDENTITY, None, &textures);
    assert_ne!(canvas.pixels(), other.pixels(), "draw order made no difference");
}

#[test]
fn rendering_round_trips_through_png_unchanged() {
    // Composes the rasterizer with both halves of the PNG codec. A mismatch
    // means one of encode, decode or the colour quantisation disagrees.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    font.draw(
        &mut scene,
        None,
        "Round trip",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        36.0,
        Color::WHITE,
    );
    let canvas = render(&scene, None);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(W, H, &bytes).expect("encode");
    let decoded = stage_image::decode(&png).expect("decode");

    assert_eq!((decoded.width, decoded.height), (W, H));
    assert_eq!(decoded.pixels, bytes, "pixels changed through the PNG round trip");
}

#[test]
fn the_whole_pipeline_is_deterministic() {
    // The verification story depends on this: golden images compare exactly.
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let once = || {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(group, Transform::rotate(Angle::deg(11.0)));
        scene.set_opacity(group, 0.7);
        font.draw(
            &mut scene,
            Some(group),
            "determinism",
            Point::new(Abs::pt(60.0), Abs::pt(100.0)),
            28.0,
            Color::WHITE,
        );
        render(&scene, None)
    };
    assert_eq!(once(), once());
}

#[test]
fn a_resource_shared_between_scenes_decodes_once() {
    // §31. Two scenes, one asset, one decode -- and both must still render.
    let mut resources = Resources::new();
    let logo = resources.register("examples/assets/mark.png", ResourceKind::Image, Span::DETACHED);
    let mut textures = TextureCache::new();
    textures.load_all(&resources, root());
    assert_eq!(textures.len(), 1);

    let mut first = Scene::new();
    first.add_image(None, Image::new(logo, Size::new(Abs::pt(100.0), Abs::pt(90.0))));
    let mut second = Scene::new();
    second.add_image(None, Image::new(logo, Size::new(Abs::pt(100.0), Abs::pt(90.0))));

    // The handle is minted by the registry, not by a scene, so it works in both.
    let (a, stats_a) = render_with(&first, None, &textures);
    let (b, stats_b) = render_with(&second, None, &textures);
    assert!(ink(&a) > 0.0);
    assert!(ink(&b) > 0.0);
    assert_eq!(stats_a.images_drawn, 1);
    assert_eq!(stats_b.images_drawn, 1);
    assert_eq!(textures.len(), 1, "rendering caused a second decode");
}

#[test]
fn an_image_with_no_loaded_texture_is_reported_rather_than_silently_skipped() {
    // The failure this test file caught on its first run: an Image node whose
    // texture is not resident draws nothing, and before RenderStats existed
    // there was no way for a caller to tell that from an empty scene.
    let mut resources = Resources::new();
    let logo = resources.register("missing.png", ResourceKind::Image, Span::DETACHED);

    let mut scene = Scene::new();
    scene.add_image(None, Image::new(logo, Size::new(Abs::pt(50.0), Abs::pt(50.0))));

    let (canvas, stats) = render_with(&scene, None, &TextureCache::new());
    assert_eq!(ink(&canvas), 0.0);
    assert_eq!(stats.images_skipped, 1, "skipped image was not reported");
    assert_eq!(stats.images_drawn, 0);
}

#[test]
fn render_stats_report_what_happened() {
    let Some(data) = system_font("arial.ttf") else { return };
    let font = Font::load(&data).expect("arial");

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    font.draw(
        &mut scene,
        Some(group),
        "abc",
        Point::new(Abs::pt(20.0), Abs::pt(100.0)),
        30.0,
        Color::WHITE,
    );

    let (_, stats) = render_with(&scene, None, &TextureCache::new());
    assert_eq!(stats.shapes_drawn, 3, "expected one shape per glyph");
    assert_eq!(stats.nodes_visited, 4, "three glyphs plus the group");
    assert_eq!(stats.layers_created, 1, "a translucent multi-child group needs a layer");
    assert_eq!(stats.images_skipped, 0);
}

#[test]
fn a_single_child_translucent_group_needs_no_layer() {
    // The cheap path in scene_render. Confirming it via stats rather than by
    // timing makes the assertion stable.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::ZERO,
                Size::new(Abs::pt(20.0), Abs::pt(20.0)),
            )),
            Paint::solid(Color::WHITE),
        ),
    );
    let (_, stats) = render_with(&scene, None, &TextureCache::new());
    assert_eq!(stats.layers_created, 0, "single-child group allocated a layer needlessly");
}

#[test]
fn an_empty_scene_produces_an_empty_canvas() {
    let scene = Scene::new();
    let canvas = render(&scene, None);
    assert_eq!(ink(&canvas), 0.0);
    assert_eq!(ink_bounds(&canvas), None);
    assert_eq!(scene.bounds(), Rect::ZERO);
}

#[test]
fn geometry_far_outside_the_canvas_is_harmless() {
    // Nothing should panic, allocate wildly, or take noticeable time.
    let mut scene = Scene::new();
    let node = scene.add_shape(
        None,
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::ZERO,
                Size::new(Abs::pt(10.0), Abs::pt(10.0)),
            )),
            Paint::solid(Color::WHITE),
        ),
    );
    scene.set_transform(node, Transform::translate(Abs::pt(-1e6), Abs::pt(-1e6)));

    let start = std::time::Instant::now();
    let canvas = render(&scene, None);
    assert_eq!(ink(&canvas), 0.0);
    assert!(start.elapsed().as_millis() < 200, "off-screen geometry was slow");
}

#[test]
fn a_glyph_beyond_the_font_yields_no_outline() {
    let Some(data) = system_font("arial.ttf") else { return };
    let directory = Directory::parse(&data).expect("parses");
    let metrics = Metrics::parse(&directory).expect("metrics");
    let outlines = Outlines::parse(&directory, &metrics).expect("tables").expect("glyf");

    assert!(outlines.outline(GlyphId(u16::MAX)).is_none());
    assert!(outlines.outline(GlyphId(metrics.glyph_count)).is_none());
    // And a space is a real glyph with no outline, which is not an error.
    let cmap = Cmap::parse(&directory).expect("cmap");
    let space = cmap.glyph(' ').expect("space is mapped");
    assert!(outlines.outline(space).is_none(), "space should have no contours");
}

#[test]
fn a_translucent_group_composites_an_image_and_a_shape_as_one() {
    // The §12 stack: a figure with a black panel over it, the whole group
    // faded. `drawable_descendants` counted only shapes, so this looked like
    // one drawable, each child was faded on its own, and the backdrop showed
    // through the overlap at 1-(1-a)^2 instead of the group's a.
    //
    // The assertion needs no knowledge of the image's pixels: fading the group
    // must equal drawing it opaque into a layer and compositing that layer at
    // the same fraction, which is the definition of group opacity.
    let mut resources = Resources::new();
    let logo = resources.register("examples/assets/mark.png", ResourceKind::Image, Span::DETACHED);
    let mut textures = TextureCache::new();
    assert!(textures.load_all(&resources, root()).is_empty(), "asset failed to load");

    let build = |opacity: f32| {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, opacity);
        let image = scene
            .add_image(Some(group), Image::new(logo, Size::new(Abs::pt(200.0), Abs::pt(180.0))));
        scene.set_transform(image, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)));
        // A panel over the whole of the figure, so every pixel the image
        // inked is an overlap pixel.
        scene.add_shape(
            Some(group),
            Shape::filled(
                Path::rect(Rect::from_origin_size(
                    Point::new(Abs::pt(10.0), Abs::pt(10.0)),
                    Size::new(Abs::pt(200.0), Abs::pt(180.0)),
                )),
                Paint::solid(Color::BLACK),
            ),
        );
        scene
    };

    let faded = build(0.5);
    let mut actual = Canvas::filled(W, H, Color::WHITE);
    let stats = scene_render::render(&faded, &mut actual, Transform::IDENTITY, None, &textures);
    assert_eq!(stats.layers_created, 1, "an image plus a shape is two drawables");

    let opaque = build(1.0);
    let mut layer = Canvas::new(W, H);
    scene_render::render(&opaque, &mut layer, Transform::IDENTITY, None, &textures);
    let mut expected = Canvas::filled(W, H, Color::WHITE);
    expected.composite(&layer, 0.5);

    let mut worst = 0.0f32;
    for y in 0..H {
        for x in 0..W {
            let (a, e) = (actual.pixel(x, y), expected.pixel(x, y));
            for (a, e) in [(a.r, e.r), (a.g, e.g), (a.b, e.b), (a.a, e.a)] {
                worst = worst.max((a - e).abs());
            }
        }
    }
    assert!(worst < 1e-4, "group compositing differs from a layer by {worst}");

    // And the test has teeth: the per-child path really is a different picture,
    // so this would fail rather than pass vacuously if the layer went away.
    let mut per_child = Canvas::filled(W, H, Color::WHITE);
    let mut naive = Scene::new();
    let image = naive.add_image(None, Image::new(logo, Size::new(Abs::pt(200.0), Abs::pt(180.0))));
    naive.set_transform(image, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)));
    naive.set_opacity(image, 0.5);
    let panel = naive.add_shape(
        None,
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(Abs::pt(10.0), Abs::pt(10.0)),
                Size::new(Abs::pt(200.0), Abs::pt(180.0)),
            )),
            Paint::solid(Color::BLACK),
        ),
    );
    naive.set_opacity(panel, 0.5);
    scene_render::render(&naive, &mut per_child, Transform::IDENTITY, None, &textures);
    let differs = (0..H).any(|y| {
        (0..W).any(|x| {
            let (p, e) = (per_child.pixel(x, y), expected.pixel(x, y));
            (p.r - e.r).abs() > 0.01 || (p.g - e.g).abs() > 0.01 || (p.b - e.b).abs() > 0.01
        })
    });
    assert!(differs, "the two compositing paths agree, so this test proves nothing");
}
