//! Visual regression tests for the software rasterizer.
//!
//! Each scene renders deterministically and is compared byte-for-byte against a
//! committed reference. `Tolerance::EXACT` is correct here precisely *because*
//! the software rasterizer is deterministic — a loose threshold would swallow
//! the one-pixel changes these tests exist to catch. The cross-renderer
//! tolerance is for comparing the D3D11 backend against this one, later.
//!
//! To accept a deliberate change:
//!
//! ```text
//! UPDATE_GOLDEN=1 cargo test -p stage-render --test golden
//! ```
//!
//! Then **look at** `tests/golden/reference/` before committing. A regenerated
//! reference nobody inspected records the bug instead of catching it.

use stage_core::{Abs, Angle, Color, Corners, Point, Rect, Size, Transform};
use stage_render::{Canvas, Clip, FillRule, Grid, LineCap, LineJoin, Paint, Path, Stroke};
use stage_testkit::{Rgba, Tolerance, check_golden};

/// Scenes are small so uncompressed references stay cheap; the encoder does not
/// compress yet (see `stage-image`'s PNG notes).
const W: u32 = 240;
const H: u32 = 180;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

fn pt(x: f64, y: f64) -> Point {
    Point::new(Abs::pt(x), Abs::pt(y))
}

fn canvas() -> Canvas {
    Canvas::filled(W, H, Color::BLACK)
}

fn to_rgba(canvas: &Canvas) -> Rgba {
    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    Rgba::new(canvas.width(), canvas.height(), bytes).expect("dimensions match")
}

fn check(name: &str, canvas: &Canvas) {
    if let Err(message) = check_golden(name, &to_rgba(canvas), Tolerance::EXACT) {
        panic!("{message}");
    }
}

fn cgem() -> Color {
    Color::from_hex("#90C5FB").unwrap()
}

#[test]
fn shapes() {
    let mut c = canvas();
    c.fill_rect(rect(10.0, 10.0, 60.0, 40.0), Transform::IDENTITY, &Paint::solid(cgem()));
    c.fill_path(
        &Path::rounded_rect(rect(85.0, 10.0, 60.0, 40.0), Corners::splat(Abs::pt(12.0))),
        Transform::IDENTITY,
        &Paint::solid(Color::WHITE),
        None,
    );
    c.fill_path(
        &Path::ellipse(pt(195.0, 30.0), Size::new(Abs::pt(35.0), Abs::pt(20.0))),
        Transform::IDENTITY,
        &Paint::solid(Color::RED),
        None,
    );
    // Corner radii larger than the box must clamp to a pill, not self-intersect.
    c.fill_path(
        &Path::rounded_rect(rect(10.0, 70.0, 90.0, 30.0), Corners::splat(Abs::pt(200.0))),
        Transform::IDENTITY,
        &Paint::solid(Color::from_hex("#F6906D").unwrap()),
        None,
    );
    // Independently rounded corners.
    c.fill_path(
        &Path::rounded_rect(
            rect(120.0, 70.0, 90.0, 30.0),
            Corners {
                top_left: Abs::pt(15.0),
                top_right: Abs::ZERO,
                bottom_right: Abs::pt(15.0),
                bottom_left: Abs::ZERO,
            },
        ),
        Transform::IDENTITY,
        &Paint::solid(Color::GREEN),
        None,
    );
    // Sub-pixel widths must not vanish.
    for i in 0..12 {
        let w = 0.1 + f64::from(i) * 0.14;
        c.fill_rect(
            rect(12.0 + f64::from(i) * 18.0, 115.0, w, 55.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
    }
    check("shapes", &c);
}

#[test]
fn fill_rules() {
    let mut c = canvas();
    // Two nested squares wound the same way: non-zero fills solid, even-odd
    // leaves a hole. The pie-chart SVGs depend on the distinction.
    let mut nested = Path::builder();
    for (o, s) in [(0.0, 80.0), (22.0, 36.0)] {
        nested.move_to(pt(o, o));
        nested.line_to(pt(o + s, o));
        nested.line_to(pt(o + s, o + s));
        nested.line_to(pt(o, o + s));
        nested.close();
    }
    let nested = nested.finish();

    c.fill_path(
        &nested,
        Transform::translate(Abs::pt(15.0), Abs::pt(20.0)),
        &Paint::solid(cgem()),
        None,
    );
    c.fill_path(
        &nested,
        Transform::translate(Abs::pt(135.0), Abs::pt(20.0)),
        &Paint::solid(cgem()).with_fill_rule(FillRule::EvenOdd),
        None,
    );

    // Opposite winding: a hole under either rule.
    let mut opposed = Path::builder();
    opposed.move_to(pt(0.0, 0.0));
    opposed.line_to(pt(50.0, 0.0));
    opposed.line_to(pt(50.0, 50.0));
    opposed.line_to(pt(0.0, 50.0));
    opposed.close();
    opposed.move_to(pt(15.0, 15.0));
    opposed.line_to(pt(15.0, 35.0));
    opposed.line_to(pt(35.0, 35.0));
    opposed.line_to(pt(35.0, 15.0));
    opposed.close();
    c.fill_path(
        &opposed.finish(),
        Transform::translate(Abs::pt(95.0), Abs::pt(120.0)),
        &Paint::solid(Color::WHITE),
        None,
    );
    check("fill_rules", &c);
}

#[test]
fn strokes() {
    let mut c = canvas();
    let mut corner = Path::builder();
    corner.move_to(pt(0.0, 45.0));
    corner.line_to(pt(0.0, 0.0));
    corner.line_to(pt(40.0, 0.0));
    let corner = corner.finish();

    for (i, join) in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel].into_iter().enumerate() {
        c.stroke_path(
            &corner,
            Transform::translate(Abs::pt(20.0 + f64::from(i as u32) * 70.0), Abs::pt(20.0)),
            &Stroke::new(Abs::pt(11.0)).with_join(join),
            &Paint::solid(cgem()),
            None,
        );
    }

    // Caps over a hairline, so the extension past the endpoint is visible.
    let seg = Path::line(pt(0.0, 0.0), pt(60.0, 0.0));
    for (i, cap) in [LineCap::Butt, LineCap::Square, LineCap::Round].into_iter().enumerate() {
        let at = Transform::translate(Abs::pt(20.0), Abs::pt(95.0 + f64::from(i as u32) * 26.0));
        c.stroke_path(
            &seg,
            at,
            &Stroke::new(Abs::pt(14.0)).with_cap(cap),
            &Paint::solid(Color::from_hex("#797979").unwrap()),
            None,
        );
        c.stroke_path(&seg, at, &Stroke::new(Abs::pt(1.0)), &Paint::solid(Color::RED), None);
    }

    // Miter limit: the first spikes, the second degrades to a bevel.
    let mut spike = Path::builder();
    spike.move_to(pt(0.0, 0.0));
    spike.line_to(pt(50.0, 8.0));
    spike.line_to(pt(0.0, 16.0));
    let spike = spike.finish();
    for (i, limit) in [20.0, 2.0].into_iter().enumerate() {
        c.stroke_path(
            &spike,
            Transform::translate(Abs::pt(120.0), Abs::pt(100.0 + f64::from(i as u32) * 40.0)),
            &Stroke::new(Abs::pt(7.0)).with_miter_limit(limit),
            &Paint::solid(Color::WHITE),
            None,
        );
    }

    // A stroked curve must show no facets.
    c.stroke_path(
        &Path::ellipse(pt(200.0, 125.0), Size::new(Abs::pt(30.0), Abs::pt(22.0))),
        Transform::IDENTITY,
        &Stroke::new(Abs::pt(5.0)).with_join(LineJoin::Round),
        &Paint::solid(Color::from_hex("#F6906D").unwrap()),
        None,
    );
    check("strokes", &c);
}

#[test]
fn transforms() {
    let mut c = canvas();
    // Rotation about a centre, accumulating transparency.
    let square = rect(-30.0, -30.0, 60.0, 60.0);
    for i in 0..6 {
        let t = Transform::translate(Abs::pt(60.0), Abs::pt(60.0))
            .pre_concat(Transform::rotate(Angle::deg(f64::from(i) * 15.0)));
        c.fill_path(&Path::rect(square), t, &Paint::solid(Color::GREEN).with_opacity(0.3), None);
    }
    // Non-uniform scale plus rotation.
    let t = Transform::translate(Abs::pt(170.0), Abs::pt(55.0))
        .pre_concat(Transform::rotate(Angle::deg(30.0)))
        .pre_concat(Transform::scale(2.2, 0.7));
    c.fill_path(
        &Path::ellipse(Point::ZERO, Size::new(Abs::pt(25.0), Abs::pt(25.0))),
        t,
        &Paint::solid(cgem()),
        None,
    );
    // A fan of thin rotated bars: where scanline rasterizers show seams.
    for i in 0..28 {
        let t = Transform::translate(Abs::pt(120.0), Abs::pt(150.0))
            .pre_concat(Transform::rotate(Angle::deg(180.0 + f64::from(i) * 6.5)));
        c.fill_path(&Path::rect(rect(0.0, -0.7, 80.0, 1.4)), t, &Paint::solid(Color::WHITE), None);
    }
    check("transforms", &c);
}

#[test]
fn alpha_and_layering() {
    let mut c = Canvas::filled(W, H, Color::WHITE);
    // An alpha ramp over white.
    for i in 0..8 {
        let a = (i + 1) as f32 / 8.0;
        c.fill_rect(
            rect(8.0 + f64::from(i) * 28.0, 12.0, 24.0, 50.0),
            Transform::IDENTITY,
            &Paint::solid(Color::BLACK.with_alpha(a)),
        );
    }
    // Overlapping transparent primaries: order-dependent, per §12.
    let colours = [Color::RED, Color::GREEN, Color::BLUE];
    for (i, colour) in colours.into_iter().enumerate() {
        c.fill_path(
            &Path::ellipse(
                pt(70.0 + f64::from(i as u32) * 26.0, 120.0),
                Size::new(Abs::pt(30.0), Abs::pt(30.0)),
            ),
            Transform::IDENTITY,
            &Paint::solid(colour.with_alpha(0.5)),
            None,
        );
    }
    // The reference decks' title-panel idiom: black at 30% transparency.
    c.fill_path(
        &Path::rounded_rect(rect(160.0, 95.0, 70.0, 55.0), Corners::splat(Abs::pt(10.0))),
        Transform::IDENTITY,
        &Paint::solid(Color::BLACK.transparentize(stage_core::Ratio::percent(30.0))),
        None,
    );
    check("alpha_and_layering", &c);
}

#[test]
fn clipping() {
    let mut c = canvas();
    // Rectangular clip.
    let rect_clip = Clip::rect(rect(10.0, 10.0, 100.0, 60.0));
    c.fill_path(
        &Path::ellipse(pt(60.0, 40.0), Size::new(Abs::pt(55.0), Abs::pt(45.0))),
        Transform::IDENTITY,
        &Paint::solid(cgem()),
        Some(&rect_clip),
    );

    // Path clip: bars seen through an elliptical mask, with the unclipped bars
    // underneath so the boundary is unmistakable.
    // Deliberately smaller than the bars it clips: a lens the same size as
    // its contents would crop almost nothing and prove almost nothing.
    let lens = Path::ellipse(pt(175.0, 40.0), Size::new(Abs::pt(32.0), Abs::pt(24.0)));
    let path_clip = Clip::rect(c.bounds()).intersect_path(
        &lens,
        Transform::IDENTITY,
        FillRule::NonZero,
        Grid::whole(W, H),
        c.tolerance(),
    );
    for i in 0..14 {
        let bar = rect(126.0 + f64::from(i) * 7.0, 8.0, 3.0, 64.0);
        c.fill_rect(bar, Transform::IDENTITY, &Paint::solid(Color::from_hex("#797979").unwrap()));
        c.fill_path(
            &Path::rect(bar),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&path_clip),
        );
    }

    // Nested path clips must intersect, not replace.
    let left = Path::rect(rect(20.0, 90.0, 110.0, 80.0));
    let disc = Path::ellipse(pt(120.0, 130.0), Size::new(Abs::pt(60.0), Abs::pt(38.0)));
    let nested = Clip::rect(c.bounds())
        .intersect_path(
            &left,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid::whole(W, H),
            c.tolerance(),
        )
        .intersect_path(
            &disc,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid::whole(W, H),
            c.tolerance(),
        );
    c.fill_rect(
        rect(0.0, 85.0, 240.0, 95.0),
        Transform::IDENTITY,
        &Paint::solid(Color::from_hex("#F6906D").unwrap()),
    );
    c.fill_path(
        &Path::rect(rect(0.0, 85.0, 240.0, 95.0)),
        Transform::IDENTITY,
        &Paint::solid(Color::WHITE),
        Some(&nested),
    );

    // A stroke through a clip.
    c.stroke_path(
        &Path::line(pt(150.0, 130.0), pt(235.0, 130.0)),
        Transform::IDENTITY,
        &Stroke::new(Abs::pt(8.0)).with_cap(LineCap::Round),
        &Paint::solid(cgem()),
        Some(&Clip::rect(rect(150.0, 100.0, 55.0, 60.0))),
    );
    check("clipping", &c);
}

/// Loads a real asset from the reference decks.
fn asset_texture(relative: &str) -> stage_render::Texture {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let bytes = std::fs::read(format!("{root}/{relative}")).expect("read asset");
    let image = stage_image::png::decode(&bytes).expect("decode");
    stage_render::Texture::from_rgba8(image.width, image.height, &image.pixels).expect("texture")
}

#[test]
fn images() {
    // End to end on a real deck asset: PNG decode, premultiply, mip build,
    // sample, composite. The logo has a transparent background whose invisible
    // pixels are black, so a premultiplication mistake shows as a dark fringe.
    let logo = asset_texture("examples/assets/mark.png");
    let mut c = Canvas::filled(W, H, Color::from_hex("#404040").unwrap());

    let fit = |target_width: f64| {
        let (sw, _) = logo.source_size();
        Transform::uniform_scale(target_width / f64::from(sw))
    };

    // Three sizes, so mip selection is exercised across levels.
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(8.0), Abs::pt(8.0)).pre_concat(fit(100.0)),
        1.0,
        None,
    );
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(118.0), Abs::pt(8.0)).pre_concat(fit(50.0)),
        1.0,
        None,
    );
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(178.0), Abs::pt(8.0)).pre_concat(fit(24.0)),
        1.0,
        None,
    );

    // Rotated, to check the edges are antialiased by the shared scanline path.
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(50.0), Abs::pt(130.0))
            .pre_concat(Transform::rotate(Angle::deg(-20.0)))
            .pre_concat(fit(70.0)),
        1.0,
        None,
    );

    // Faded, and clipped by a path.
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(120.0), Abs::pt(95.0)).pre_concat(fit(60.0)),
        0.4,
        None,
    );
    let lens = Path::ellipse(pt(200.0, 130.0), Size::new(Abs::pt(30.0), Abs::pt(30.0)));
    let clip = Clip::rect(c.bounds()).intersect_path(
        &lens,
        Transform::IDENTITY,
        FillRule::NonZero,
        Grid::whole(W, H),
        c.tolerance(),
    );
    c.draw_image(
        &logo,
        Transform::translate(Abs::pt(170.0), Abs::pt(100.0)).pre_concat(fit(60.0)),
        1.0,
        Some(&clip),
    );

    check("images", &c);
}

#[test]
fn scene_images() {
    // The full path: register a resource, build a scene of Image nodes that
    // hold only handles, load textures into the cache, render. Nothing in the
    // scene ever touches a pixel (§64).
    use stage_core::{ResourceKind, Span};
    use stage_render::TextureCache;
    use stage_scene::{Image, Resources, Scene};

    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut resources = Resources::new();
    let logo = resources.register("examples/assets/mark.png", ResourceKind::Image, Span::DETACHED);
    // A second reference to the same file must not produce a second decode.
    let logo_again =
        resources.register("examples/assets/mark.png", ResourceKind::Image, Span::DETACHED);
    assert_eq!(logo, logo_again, "the same asset must register once");

    let mut textures = TextureCache::new();
    let diagnostics = textures.load_all(&resources, root);
    assert!(diagnostics.is_empty(), "unexpected load failures: {diagnostics:?}");
    assert_eq!(textures.len(), 1, "one file, one texture");

    let mut scene = Scene::new();

    // Whole image, placed by a group transform.
    let whole = scene.add_image(None, Image::new(logo, Size::new(Abs::pt(90.0), Abs::pt(79.0))));
    scene.set_transform(whole, Transform::translate(Abs::pt(8.0), Abs::pt(8.0)));

    // Cropped to the upper-left quadrant of the source, drawn at the same
    // destination size -- so it must appear magnified, not shrunk.
    let cropped = scene.add_image(
        None,
        Image::new(logo, Size::new(Abs::pt(90.0), Abs::pt(79.0)))
            .with_crop(rect(0.0, 0.0, 626.0, 552.0)),
    );
    scene.set_transform(cropped, Transform::translate(Abs::pt(110.0), Abs::pt(8.0)));

    // Inside a half-opacity group with a sibling shape, so the group composites
    // as a unit rather than fading each child separately.
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::translate(Abs::pt(10.0), Abs::pt(100.0)));
    scene.set_opacity(group, 0.55);
    let backing = scene.add_shape(
        Some(group),
        stage_scene::Shape::filled(Path::rect(rect(0.0, 0.0, 100.0, 70.0)), Paint::solid(cgem())),
    );
    let _ = backing;
    let overlaid =
        scene.add_image(Some(group), Image::new(logo, Size::new(Abs::pt(70.0), Abs::pt(62.0))));
    scene.set_transform(overlaid, Transform::translate(Abs::pt(45.0), Abs::pt(20.0)));

    // Rotated, to confirm the image path honours node transforms like any other.
    let turned = scene.add_image(None, Image::new(logo, Size::new(Abs::pt(70.0), Abs::pt(62.0))));
    scene.set_transform(
        turned,
        Transform::translate(Abs::pt(175.0), Abs::pt(130.0))
            .pre_concat(Transform::rotate(Angle::deg(-18.0)))
            .pre_concat(Transform::translate(Abs::pt(-35.0), Abs::pt(-31.0))),
    );

    // An image node's bounds are its destination rectangle, crop or not.
    assert_eq!(scene.local_bounds(whole).width(), Abs::pt(90.0));
    assert_eq!(scene.local_bounds(cropped).width(), Abs::pt(90.0));

    let mut c = Canvas::filled(W, H, Color::from_hex("#303030").unwrap());
    stage_render::scene_render::render(&scene, &mut c, Transform::IDENTITY, None, &textures);
    check("scene_images", &c);
}
