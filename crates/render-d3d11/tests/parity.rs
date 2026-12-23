//! What each backend can draw, side by side.
//!
//! The switch between software and GPU is one flag (§30, and the reason the
//! `RenderList` seam exists at all), which is only worth having if a reader can
//! say what changes when it is thrown. The agreement tests answer that for the
//! cases the GPU *does* draw; this file is the census, and it deliberately
//! includes the cases it does not.
//!
//! Every row is one capability, exercised on both backends, reported as one of:
//!
//! - **same** — both drew it, and the pixels agree to within multisample
//!   quantisation;
//! - **DIFFERS** — both drew it and they do not agree, which is the only
//!   genuinely bad outcome here: a silent disagreement is a wrong slide that
//!   nothing reports;
//! - **declined** — the GPU refused it and said so, and the frame would not be
//!   presented. A gap, but a safe one.
//!
//! `the_backends_have_no_silent_disagreements` is the assertion. The matrix is
//! printed beside it so the gaps are legible rather than merely absent.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, FillRule, Paint, Path, Point, Rect, Size, Transform};
use stage_render::{Canvas, RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 160;
const H: u32 = 120;

/// How far apart two renderings may be and still count as the same picture.
///
/// One multisample step is 255/8 = 32, and a pixel two edges cross takes two of
/// them. Anything past that is structure rather than quantisation, which is the
/// distinction the whole file rests on.
/// One multisample step (255/8 = 32) plus a rounding step.
///
/// Most rows come in under this. A pixel where *several* antialiased boundaries
/// meet takes one quantisation each and can exceed it — a clip path crossing a
/// clip rectangle crossing a shape edge is three — so `Verdict` allows a few
/// such pixels rather than widening the bound for every row. See [`STRAY`].
const QUANTISATION: u8 = 52;

/// How far a *handful* of pixels may stray, and how many may.
///
/// The deck comparisons make the same distinction and for the same reason: a
/// few channels past the bound is a corner several edges cross, and thousands
/// is a structural disagreement wearing the same clothes. Measured here, the
/// corners of a path clipped by a rectangle are **2 channels of 76,800**, and
/// every structural bug this file has caught was 99 to 255 across hundreds.
///
/// **This is the instrument's noise floor, and it is worth being plain about
/// what it cannot see.** `Paint::anti_alias` was being ignored — a real
/// disagreement — and it measured worst 64 across 3 channels, which this rule
/// would admit. It was caught because the bound was briefly tighter, and it is
/// *fixed* by declining the capability rather than by a tolerance. A difference
/// this small cannot be told from quantisation by counting pixels, so nothing
/// here pretends otherwise.
const STRAY: (u8, usize) = (96, 8);

fn device() -> Option<Device> {
    match Device::new() {
        Ok(device) => Some(device),
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("no device on this machine ({error})"));
            None
        }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

/// What happened to one capability on the GPU.
#[derive(PartialEq, Eq, Debug)]
enum Verdict {
    /// Both drew it and the pixels agree.
    Same(u8),
    /// Both drew it and they do not. The only bad one.
    Differs(u8),
    /// The GPU refused it, and the frame would not have been presented.
    Declined,
}

/// Draws one scene both ways and says which of the three happened.
fn compare(device: &mut Device, scene: &Scene, textures: &TextureCache) -> Verdict {
    let frame = scene_render::Frame::new(textures);
    let mut list = RenderList::new();
    scene_render::record(scene, Transform::IDENTITY, &frame, &mut list);

    let target = device.render_target(W, H).expect("a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    let drawn = execute(device, &target, &list, &frame).expect("execute");
    if !drawn.complete() {
        return Verdict::Declined;
    }
    let gpu = device.read_back(&target).expect("read back");

    let mut canvas = Canvas::filled(W, H, Color::BLACK);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    if std::env::var("PARITY_MAP").is_ok() {
        // A coarse map of each rendering: '#' lit, '.' not.
        for (label, px) in [("gpu", &gpu), ("software", &software)] {
            println!("      {label}:");
            for row in (0..H).step_by(6) {
                let line: String = (0..W)
                    .step_by(3)
                    .map(|x| {
                        let at = ((row * W + x) * 4) as usize;
                        if px[at] > 8 || px[at + 1] > 8 || px[at + 2] > 8 { '#' } else { '.' }
                    })
                    .collect();
                println!("      {line}");
            }
        }
    }
    if std::env::var("PARITY_DUMP").is_ok() {
        let lit = |px: &[u8]| px.chunks(4).filter(|c| c[0] > 8 || c[1] > 8 || c[2] > 8).count();
        println!(
            "      gpu {} of {} pixels lit, software {}",
            lit(&gpu),
            gpu.len() / 4,
            lit(&software)
        );
    }
    let worst = gpu.iter().zip(&software).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    let strays = gpu.iter().zip(&software).filter(|(a, b)| a.abs_diff(**b) > QUANTISATION).count();
    if std::env::var("PARITY_SPREAD").is_ok() {
        let over = |n: u8| gpu.iter().zip(&software).filter(|(a, b)| a.abs_diff(**b) > n).count();
        println!(
            "      past 32: {}, past 52: {}, past 64: {} of {}",
            over(32),
            over(52),
            over(64),
            gpu.len()
        );
    }
    let (stray_worst, stray_count) = STRAY;
    if worst <= QUANTISATION || (worst <= stray_worst && strays <= stray_count) {
        Verdict::Same(worst)
    } else {
        Verdict::Differs(worst)
    }
}

/// A texture with a recognisable pattern and varying alpha.
fn patterned(width: u32, height: u32) -> Vec<u8> {
    (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            let checker = u8::from((x / 3 + y / 3).is_multiple_of(2)) * 200;
            [
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                checker,
                if (x + y).is_multiple_of(5) { 90 } else { 255 },
            ]
        })
        .collect()
}

/// An ellipse, for the cases that want a path that is not a rectangle.
fn blob(cx: f64, cy: f64, w: f64, h: f64) -> Path {
    Path::ellipse(Point::new(Abs::pt(cx), Abs::pt(cy)), Size::new(Abs::pt(w), Abs::pt(h)))
}

/// Every capability, as a scene and the textures it needs.
fn capabilities() -> Vec<(&'static str, Scene, TextureCache)> {
    let none = TextureCache::new;
    let image_cache = |w: u32, h: u32| {
        let mut textures = TextureCache::new();
        let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        textures.insert_rgba8(id, w, h, &patterned(w, h)).expect("a texture");
        textures
    };
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    let mut out: Vec<(&'static str, Scene, TextureCache)> = Vec::new();

    let mut push = |name: &'static str, scene: Scene, textures: TextureCache| {
        out.push((name, scene, textures));
    };

    // --- fills ---------------------------------------------------------------
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 60.0, 40.0)),
            Paint::solid(Color::rgb(220, 80, 40)),
        ),
    );
    push("fill, axis-aligned", scene, none());

    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(blob(80.0, 60.0, 90.0, 60.0), Paint::solid(Color::rgb(60, 200, 120))),
    );
    push("fill, curved", scene, none());

    let mut scene = Scene::new();
    let holed = {
        let mut builder = Path::builder();
        builder.extend(&Path::rect(rect(20.0, 20.0, 100.0, 70.0)));
        builder.extend(&Path::rect(rect(50.0, 40.0, 40.0, 30.0)));
        builder.finish()
    };
    scene.add_shape(
        None,
        Shape::filled(
            holed.clone(),
            Paint::solid(Color::rgb(200, 200, 60)).with_fill_rule(FillRule::EvenOdd),
        ),
    );
    push("fill, even-odd", scene, none());

    let mut scene = Scene::new();
    scene.add_shape(None, Shape::filled(holed, Paint::solid(Color::rgb(200, 60, 200))));
    push("fill, nonzero overlap", scene, none());

    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 80.0, 60.0)),
            Paint::solid(Color::rgba(255, 120, 0, 128)),
        ),
    );
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(50.0, 40.0, 80.0, 60.0)),
            Paint::solid(Color::rgba(0, 160, 255, 128)),
        ),
    );
    push("fill, translucent stack", scene, none());

    let mut scene = Scene::new();
    let mut paint = Paint::solid(Color::rgb(255, 255, 255));
    paint.anti_alias = false;
    scene.add_shape(None, Shape::filled(blob(80.0, 60.0, 90.0, 60.0), paint));
    push("fill, anti_alias off", scene, none());

    // --- strokes -------------------------------------------------------------
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            Path::rect(rect(30.0, 25.0, 90.0, 60.0)),
            stage_core::Stroke::new(Abs::pt(4.0)),
            Paint::solid(Color::rgb(255, 200, 0)),
        ),
    );
    push("stroke, rectangle", scene, none());

    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            blob(80.0, 60.0, 100.0, 70.0),
            stage_core::Stroke::new(Abs::pt(3.0)),
            Paint::solid(Color::rgb(120, 220, 255)),
        ),
    );
    push("stroke, curved", scene, none());

    let mut scene = Scene::new();
    let mut shape = Shape::filled(
        Path::rect(rect(30.0, 25.0, 90.0, 60.0)),
        Paint::solid(Color::rgb(40, 60, 160)),
    );
    shape.stroke = Some(stage_scene::StrokeStyle {
        stroke: stage_core::Stroke::new(Abs::pt(5.0)),
        paint: Paint::solid(Color::rgb(255, 255, 255)),
    });
    scene.add_shape(None, shape);
    push("fill and stroke together", scene, none());

    // --- transforms ----------------------------------------------------------
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::rotate(stage_core::Angle::deg(23.0)));
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(30.0, 20.0, 70.0, 40.0)),
            Paint::solid(Color::rgb(240, 120, 200)),
        ),
    );
    push("transform, rotation", scene, none());

    // --- images --------------------------------------------------------------
    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(64.0), Abs::pt(48.0))));
    push("image, plain", scene, image_cache(64, 48));

    let mut scene = Scene::new();
    let mut image = stage_scene::Image::new(id, Size::new(Abs::pt(90.0), Abs::pt(70.0)));
    image.crop = Some(rect(8.0, 8.0, 24.0, 24.0));
    scene.add_image(None, image);
    push("image, cropped and scaled", scene, image_cache(48, 48));

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    scene.add_image(
        Some(group),
        stage_scene::Image::new(id, Size::new(Abs::pt(64.0), Abs::pt(48.0))),
    );
    push("image, group opacity", scene, image_cache(64, 48));

    let mut textures = image_cache(48, 48);
    let sharper: Vec<u8> = (0..96 * 96).flat_map(|i: u32| [40, (i % 253) as u8, 20, 255]).collect();
    assert!(
        textures.get_mut(id).expect("inserted").set_detail(
            rect(8.0, 8.0, 24.0, 24.0),
            96,
            96,
            &sharper
        ),
        "the detail window must be accepted"
    );
    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(96.0), Abs::pt(96.0))));
    push("image, detail window", scene, textures);

    // --- clips ---------------------------------------------------------------
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, Path::rect(rect(18.5, 14.25, 74.0, 50.5)));
    scene.add_shape(
        Some(group),
        Shape::filled(blob(80.0, 60.0, 110.0, 80.0), Paint::solid(Color::rgb(255, 190, 40))),
    );
    push("clip, rectangle", scene, none());

    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(12.0, 10.0, 100.0, 74.0)));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, Path::rect(rect(30.5, 6.25, 90.0, 70.0)));
    scene.add_shape(
        Some(inner),
        Shape::filled(blob(80.0, 60.0, 120.0, 90.0), Paint::solid(Color::rgb(120, 230, 255))),
    );
    push("clip, nested rectangles", scene, none());

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::rotate(stage_core::Angle::deg(17.0)));
    scene.set_clip(group, Path::rect(rect(18.5, 14.25, 74.0, 50.5)));
    scene.add_shape(
        Some(group),
        Shape::filled(blob(60.0, 45.0, 110.0, 80.0), Paint::solid(Color::rgb(255, 190, 40))),
    );
    push("clip, rotated rectangle", scene, none());

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, blob(80.0, 60.0, 90.0, 70.0));
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(10.0, 10.0, 140.0, 100.0)),
            Paint::solid(Color::rgb(255, 120, 60)),
        ),
    );
    push("clip, not a rectangle", scene, none());

    // --- opacity layers ------------------------------------------------------
    // Two drawable children under a group with opacity: the subtree must
    // composite as a unit, which is what emits PushLayer/PopLayer.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 70.0, 50.0)),
            Paint::solid(Color::rgb(255, 60, 60)),
        ),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(55.0, 45.0, 70.0, 50.0)),
            Paint::solid(Color::rgb(60, 60, 255)),
        ),
    );
    push("opacity layer, overlapping siblings", scene, none());

    // A layer over something already drawn, which is where a straight-alpha
    // blend into a transparent target goes visibly wrong: the layer's own
    // partial-coverage edges carry the wrong colour and pull toward black.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(200, 200, 200)),
        ),
    );
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.4);
    scene.add_shape(
        Some(group),
        Shape::filled(blob(60.0, 50.0, 80.0, 60.0), Paint::solid(Color::rgb(255, 0, 0))),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(blob(100.0, 70.0, 80.0, 60.0), Paint::solid(Color::rgb(0, 0, 255))),
    );
    push("opacity layer, over a backdrop", scene, none());

    // Translucent shapes *inside* a translucent layer: alpha composited twice,
    // once within the layer and once when it lands.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.6);
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 80.0, 60.0)),
            Paint::solid(Color::rgba(255, 120, 0, 140)),
        ),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(55.0, 45.0, 80.0, 60.0)),
            Paint::solid(Color::rgba(0, 160, 255, 160)),
        ),
    );
    push("opacity layer, translucent contents", scene, none());

    // Nested. The inner layer composites onto the outer one, which is itself
    // transparent -- so the premultiplied path has to be right twice over, and
    // the target stack has to unwind in the right order.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_opacity(outer, 0.7);
    scene.add_shape(
        Some(outer),
        Shape::filled(
            Path::rect(rect(10.0, 10.0, 90.0, 70.0)),
            Paint::solid(Color::rgb(255, 200, 0)),
        ),
    );
    let inner = scene.add_group(Some(outer));
    scene.set_opacity(inner, 0.5);
    scene.add_shape(
        Some(inner),
        Shape::filled(blob(80.0, 60.0, 70.0, 50.0), Paint::solid(Color::rgb(0, 120, 255))),
    );
    scene.add_shape(
        Some(inner),
        Shape::filled(blob(110.0, 80.0, 70.0, 50.0), Paint::solid(Color::rgb(0, 255, 120))),
    );
    push("opacity layer, nested", scene, none());

    // A clip inside a layer. The clip lives in the depth buffer, and the layer
    // has its own -- so a clip written for the parent must not survive into the
    // layer, and the parent's must be rewritten after the layer closes.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(30, 30, 60)),
        ),
    );
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    let clipped = scene.add_group(Some(group));
    scene.set_clip(clipped, Path::rect(rect(20.5, 18.25, 70.0, 50.5)));
    scene.add_shape(
        Some(clipped),
        Shape::filled(blob(60.0, 45.0, 110.0, 80.0), Paint::solid(Color::rgb(255, 190, 40))),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(90.0, 60.0, 60.0, 45.0)),
            Paint::solid(Color::rgb(120, 255, 190)),
        ),
    );
    push("opacity layer, containing a clip", scene, none());

    // And a clip that survives *past* a layer, which is the reverse mistake:
    // the parent's clip was in the depth buffer before the layer opened and is
    // not there afterwards.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(10.5, 10.25, 120.0, 90.5)));
    let group = scene.add_group(Some(outer));
    scene.set_opacity(group, 0.5);
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 60.0, 45.0)),
            Paint::solid(Color::rgb(255, 90, 90)),
        ),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(50.0, 40.0, 60.0, 45.0)),
            Paint::solid(Color::rgb(90, 90, 255)),
        ),
    );
    scene.add_shape(
        Some(outer),
        Shape::filled(
            blob(80.0, 60.0, 150.0, 110.0),
            Paint::solid(Color::rgba(255, 255, 255, 120)),
        ),
    );
    push("clip outside a layer, drawn after it", scene, none());

    // An image inside a layer, since images take a different path to the target
    // than fills do.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.55);
    scene.add_image(
        Some(group),
        stage_scene::Image::new(id, Size::new(Abs::pt(80.0), Abs::pt(60.0))),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(60.0, 45.0, 70.0, 55.0)),
            Paint::solid(Color::rgb(255, 220, 0)),
        ),
    );
    push("opacity layer, containing an image", scene, image_cache(64, 48));

    // The case that made this worth implementing. `rounded_rect` is a §10
    // primitive, so clipping a figure to one is an ordinary thing for an author
    // to write -- and it is not a rectangle, so it used to freeze the GPU.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(
        group,
        Path::rounded_rect(
            rect(18.5, 14.25, 110.0, 80.5),
            stage_core::Corners::splat(Abs::pt(16.0)),
        ),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(255, 160, 60)),
        ),
    );
    push("clip, rounded rectangle", scene, none());

    // A path clip with rectangles around it: the two kinds meet by restricting
    // the path's cover quad, which is the whole trick that avoids computing a
    // path intersection.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(10.5, 20.25, 100.0, 60.5)));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, blob(80.0, 60.0, 70.0, 55.0));
    scene.add_shape(
        Some(inner),
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(120, 255, 160)),
        ),
    );
    push("clip, a path inside a rectangle", scene, none());

    // The same under a camera the clip cannot be axis-aligned in.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::rotate(stage_core::Angle::deg(21.0)));
    scene.set_clip(group, blob(70.0, 45.0, 55.0, 40.0));
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(-20.0, -20.0, 200.0, 160.0)),
            Paint::solid(Color::rgb(200, 160, 255)),
        ),
    );
    push("clip, rotated path", scene, none());

    // Two disjoint contours in one clip path. A clip is always nonzero in the
    // scene model -- `set_clip` takes a path and nothing else -- so what this
    // exercises is the winding pass running over more than one loop, which is
    // where a fan built per contour rather than per path would go wrong.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    let mut pair = Path::builder();
    pair.extend(&blob(45.0, 45.0, 35.0, 30.0));
    pair.extend(&blob(115.0, 75.0, 35.0, 30.0));
    scene.set_clip(group, pair.finish());
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(255, 255, 120)),
        ),
    );
    push("clip, two separate contours", scene, none());

    // An image under a path clip, since images take a different route to the
    // target than fills do.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, blob(70.0, 50.0, 55.0, 42.0));
    scene.add_image(
        Some(group),
        stage_scene::Image::new(id, Size::new(Abs::pt(150.0), Abs::pt(110.0))),
    );
    push("clip, a path over an image", scene, image_cache(64, 48));

    // Two paths in one chain. Refused for a long time, on the grounds that it
    // needs their intersection -- which it does not: each clip's outside is
    // taken away in turn, and what is left is the intersection without anybody
    // having computed one.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, blob(60.0, 50.0, 55.0, 45.0));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, blob(95.0, 70.0, 55.0, 45.0));
    scene.add_shape(
        Some(inner),
        Shape::filled(
            Path::rect(rect(0.0, 0.0, 160.0, 120.0)),
            Paint::solid(Color::rgb(255, 120, 255)),
        ),
    );
    push("clip, two paths in one chain", scene, none());

    // A clipped box turned a few degrees inside a pane: two rectangles that
    // share no orientation. Each is trivially a rectangle and the pair is not
    // one, which used to be a refusal -- and a refused clip is a slide the GPU
    // does not show.
    let mut scene = Scene::new();
    let pane = scene.add_group(None);
    scene.set_clip(pane, Path::rect(rect(20.5, 14.25, 110.0, 80.5)));
    let turned = scene.add_group(Some(pane));
    scene.set_transform(turned, Transform::rotate(stage_core::Angle::deg(15.0)));
    scene.set_clip(turned, Path::rect(rect(40.0, 10.0, 90.0, 60.0)));
    scene.add_shape(
        Some(turned),
        Shape::filled(
            Path::rect(rect(-40.0, -40.0, 260.0, 220.0)),
            Paint::solid(Color::rgb(255, 210, 90)),
        ),
    );
    push("clip, two rectangles at different angles", scene, none());

    // A path inside a rectangle, with the whole thing turned. The rectangle
    // used to reach the path's clip as its *device bounding box*, which is the
    // rectangle only while nothing is rotated: here the box is a good deal
    // larger, and the ellipse showed through its corners. Drawn and presented,
    // so nothing said it was wrong.
    let mut scene = Scene::new();
    let turned = scene.add_group(None);
    scene.set_transform(
        turned,
        Transform::translate(Abs::pt(30.0), Abs::pt(-20.0))
            .pre_concat(Transform::rotate(stage_core::Angle::deg(28.0))),
    );
    scene.set_clip(turned, Path::rect(rect(30.0, 30.0, 70.0, 40.0)));
    let inner = scene.add_group(Some(turned));
    scene.set_clip(inner, blob(65.0, 50.0, 110.0, 90.0));
    scene.add_shape(
        Some(inner),
        Shape::filled(
            Path::rect(rect(-60.0, -60.0, 320.0, 280.0)),
            Paint::solid(Color::rgb(120, 220, 255)),
        ),
    );
    push("clip, a path inside a rotated rectangle", scene, none());

    // --- strokes that draw nothing -------------------------------------------
    // A border of no width, which is how an author switches one off without
    // deleting the line. The stroke has no geometry; the *fill* still has to
    // be drawn, and the frame still has to be whole.
    let mut scene = Scene::new();
    let mut shape = Shape::filled(
        Path::rect(rect(30.0, 25.0, 90.0, 60.0)),
        Paint::solid(Color::rgb(40, 160, 90)),
    );
    shape.stroke = Some(stage_scene::StrokeStyle {
        stroke: stage_core::Stroke::new(Abs::pt(0.0)),
        paint: Paint::solid(Color::rgb(255, 255, 255)),
    });
    scene.add_shape(None, shape);
    push("stroke, of no width, over a fill", scene, none());

    // A segment of no length under a butt cap, which is what an SVG writes for
    // a tick mark that came out zero long and what a live curve is when its two
    // samples coincide. Beside something visible, so "both drew nothing" is not
    // the whole of what the row checks.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(20.0, 20.0, 50.0, 40.0)),
            Paint::solid(Color::rgb(200, 90, 200)),
        ),
    );
    let mut dot = Path::builder();
    dot.move_to(Point::new(Abs::pt(100.0), Abs::pt(60.0)))
        .line_to(Point::new(Abs::pt(100.0), Abs::pt(60.0)));
    scene.add_shape(
        None,
        Shape::stroked(
            dot.finish(),
            stage_core::Stroke::new(Abs::pt(6.0)),
            Paint::solid(Color::rgb(255, 255, 255)),
        ),
    );
    push("stroke, a segment of no length", scene, none());

    // Exactly 256 stamps over the same pixels: a line drawn back and forth
    // along itself, which is what a dense series does to the pixels its flat
    // stretches cross. An eight-bit winding count that wraps reads 256 as zero
    // and zero as "outside", so the middle of this line was not there.
    let mut scene = Scene::new();
    let mut scribble = Path::builder();
    scribble.move_to(Point::new(Abs::pt(30.0), Abs::pt(60.0)));
    for pass in 0..256 {
        let x = if pass % 2 == 0 { 130.0 } else { 30.0 };
        scribble.line_to(Point::new(Abs::pt(x), Abs::pt(60.0)));
    }
    scene.add_shape(
        None,
        Shape::stroked(
            scribble.finish(),
            stage_core::Stroke::new(Abs::pt(8.0)),
            Paint::solid(Color::rgb(255, 230, 120)),
        ),
    );
    push("stroke, 256 stamps on one pixel", scene, none());

    out
}

#[test]
#[ignore = "a census, not an assertion: run with --ignored --nocapture"]
fn what_each_backend_can_draw() {
    let Some(mut device) = device() else { return };
    println!("\n  capability                            GPU");
    let mut counts = (0usize, 0usize, 0usize);
    for (name, scene, textures) in capabilities() {
        let verdict = compare(&mut device, &scene, &textures);
        let said = match verdict {
            Verdict::Same(worst) => {
                counts.0 += 1;
                format!("same (worst {worst})")
            }
            Verdict::Differs(worst) => {
                counts.1 += 1;
                format!("DIFFERS (worst {worst})")
            }
            Verdict::Declined => {
                counts.2 += 1;
                "declined -- frame not shown".to_string()
            }
        };
        println!("  {name:36}  {said}");
    }
    println!("\n  {} same, {} differing, {} declined", counts.0, counts.1, counts.2);
}

#[test]
fn the_backends_have_no_silent_disagreements() {
    // The property the switch rests on. A declined capability is a gap and is
    // safe -- `present` refuses the frame and the overlay says why. A
    // capability both backends draw *differently* is a wrong slide that nothing
    // reports, and there must be none.
    let Some(mut device) = device() else { return };
    let mut differing = Vec::new();
    for (name, scene, textures) in capabilities() {
        if let Verdict::Differs(worst) = compare(&mut device, &scene, &textures) {
            differing.push(format!("{name} (worst {worst})"));
        }
    }
    assert!(
        differing.is_empty(),
        "these are drawn by both backends and do not agree:\n  {}",
        differing.join("\n  ")
    );
}

#[test]
fn only_a_request_for_hard_edges_is_declined() {
    // A declined capability is safe -- the frame is not shown -- and is still a
    // slide a presenter cannot get to on the default renderer. So the list of
    // them is pinned: one, and it is one no deck can write (`Paint::anti_alias`
    // exists for tests). Every other row is something a deck *can* write, and
    // each of the rows this was added with used to be declined or wrong:
    // a zero-width border, a zero-length segment, two clips the old plan could
    // not combine.
    let Some(mut device) = device() else { return };
    let mut declined = Vec::new();
    for (name, scene, textures) in capabilities() {
        if compare(&mut device, &scene, &textures) == Verdict::Declined {
            declined.push(name);
        }
    }
    assert_eq!(declined, ["fill, anti_alias off"]);
}

#[test]
fn the_census_covers_something_of_everything() {
    // A census that quietly stopped exercising half of what it names would
    // still pass the assertion above. This is the guard: every capability must
    // put *something* in the command list, and the list must contain each kind
    // of command the seam defines.
    let mut seen = (false, false, false, false);
    for (name, scene, textures) in capabilities() {
        let frame = scene_render::Frame::new(&textures);
        let mut list = RenderList::new();
        scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
        assert!(!list.is_empty(), "{name} records no commands, so it tests nothing");
        for command in list.commands() {
            match command {
                stage_render::RenderCommand::Shape { .. } => seen.0 = true,
                stage_render::RenderCommand::Image { .. } => seen.1 = true,
                stage_render::RenderCommand::PushLayer => seen.2 = true,
                stage_render::RenderCommand::PopLayer { .. } => (),
            }
        }
        if !list.clips().is_empty() {
            seen.3 = true;
        }
    }
    assert!(seen.0, "no shape commands in the census");
    assert!(seen.1, "no image commands");
    assert!(seen.2, "no opacity layers -- the one case that needs two drawable siblings");
    assert!(seen.3, "no clips");
}
