//! One `RenderList`, two backends, diff the pixels.
//!
//! This is ADR-0004's validation strategy, which the project has promised since
//! before there was a `RenderList` to execute. It is the reason ADR-0015's seam
//! was built the way it was, and it is the only thing that can say the GPU
//! backend is *right* rather than merely producing something.
//!
//! # Two rules that make it mean anything
//!
//! **Completeness is asserted before pixels are.** The GPU backend declines
//! what it cannot draw yet, so a list it declined entirely would agree
//! beautifully with a blank page. Every test here asserts
//! `Executed::complete()` first.
//!
//! **The scenes are chosen so the two *should* agree exactly.** The software
//! renderer computes analytic coverage; the GPU rasterizes with no
//! multisampling. On an edge that falls between pixels they will differ, and
//! that difference is real work still to do (see
//! `docs/architecture/render-d3d11.md`), not something to hide under a
//! tolerance. So these use rectangles on integer pixel boundaries, where
//! coverage is 0 or 1 and both backends agree by construction. The tolerance
//! that remains is for `UNORM` quantisation only.
//!
//! Widening these scenes is how the backend grows, and each widening is
//! supposed to fail here first.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
use stage_render::{Canvas, RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 96;
const H: u32 = 64;

fn device() -> Option<Device> {
    match Device::new() {
        Ok(device) => Some(device),
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            None
        }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

fn filled(x: f64, y: f64, w: f64, h: f64, color: Color) -> Shape {
    Shape::filled(Path::rect(rect(x, y, w, h)), Paint::solid(color))
}

/// Renders a scene both ways and asserts they agree.
///
/// `background` is painted by each backend in its own way — cleared on the GPU,
/// filled on the canvas — which is itself part of what is being compared.
fn agree(scene: &Scene, background: Color, tolerance: Tolerance) {
    agree_under(Transform::IDENTITY, scene, background, tolerance);
}

/// The same, seen through a camera.
///
/// Exists because a camera is the one thing that can change *which* commands a
/// backend accepts — a clip that is a rectangle on the page is a rotated quad
/// on the screen — and the deck coverage measurement is recorded upright.
fn agree_under(camera: Transform, scene: &Scene, background: Color, tolerance: Tolerance) {
    let Some(mut device) = device() else { return };

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    let recorded = scene_render::record(scene, camera, &frame, &mut list);
    assert!(recorded.nodes_visited > 0, "the scene is empty, so nothing is being compared");

    // The GPU.
    let target = device.render_target(W, H).expect("a render target");
    let rgba = background.to_rgba8().map(|c| f32::from(c) / 255.0);
    device.clear(&target, rgba);
    let drawn = execute(&mut device, &target, &list, &frame).expect("execute on the GPU");
    assert!(
        drawn.complete(),
        "the GPU backend declined {} of this list ({drawn:?}), so comparing pixels would be \
         comparing against a partial frame",
        drawn.declined()
    );
    assert!(drawn.shapes_drawn > 0, "nothing was drawn, so nothing is being compared");
    let gpu = device.read_back(&target).expect("read the GPU frame back");

    // The software renderer, from the identical list.
    let mut canvas = Canvas::filled(W, H, background);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    assert_eq!(gpu.len(), software.len());
    let stats = Difference::between(&gpu, &software);
    println!("  samples {} -> {stats}", target.samples());
    stats.assert_within(tolerance, target.samples());
}

/// How far apart two renderings are.
struct Difference {
    /// The largest single-channel difference anywhere.
    worst: u8,
    /// The mean absolute difference over every channel of every pixel.
    mean: f64,
    /// The mean **signed** difference, which is the one that catches geometry.
    ///
    /// Multisample quantisation is unbiased: an edge lands above the true
    /// coverage as often as below, so it cancels along an edge and this stays
    /// near zero. A systematic geometry error does not cancel -- a stroke drawn
    /// 2.5% thin is thin everywhere -- so it shows up here while `worst` and
    /// `mean` stay comfortably inside a tolerance sized for quantisation.
    ///
    /// This was added because a deliberate 2.5% error in the stroke half-width
    /// passed all sixteen tests. It was exactly the failure this file's own
    /// header warned could hide under the tolerance, and it did.
    bias: f64,
    /// Channels differing by more than one step of `UNORM` rounding.
    disagreeing: usize,
    /// Of how many.
    total: usize,
}

impl Difference {
    fn between(a: &[u8], b: &[u8]) -> Self {
        let mut worst = 0u8;
        let mut sum = 0u64;
        let mut signed = 0i64;
        let mut disagreeing = 0usize;
        for (x, y) in a.iter().zip(b) {
            let d = x.abs_diff(*y);
            worst = worst.max(d);
            sum += u64::from(d);
            signed += i64::from(*x) - i64::from(*y);
            if d > 1 {
                disagreeing += 1;
            }
        }
        let n = a.len() as f64;
        Self { worst, mean: sum as f64 / n, bias: signed as f64 / n, disagreeing, total: a.len() }
    }

    /// `samples` is what the device actually granted, which is what the
    /// antialiasing bound depends on.
    fn assert_within(&self, tolerance: Tolerance, samples: u32) {
        let worst = tolerance.worst.at(samples);
        let granted = if samples < 8 {
            format!(
                " (this device grants {samples} samples a pixel, not the eight the numbers in \
                 this file were measured at, so the bound is {worst} rather than 64)"
            )
        } else {
            String::new()
        };
        assert!(
            self.worst <= worst,
            "worst channel difference {} exceeds {worst}{granted} -- {self}",
            self.worst,
        );
        assert!(
            self.mean <= tolerance.mean,
            "mean difference {:.4} exceeds {:.4} -- {self}",
            self.mean,
            tolerance.mean
        );
        assert!(
            self.bias.abs() <= tolerance.bias,
            "signed bias {:+.4} exceeds {:.4} -- one renderer is systematically covering more than the other, which is a geometry disagreement rather than a sampling one. {self}",
            self.bias,
            tolerance.bias
        );
    }
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "worst {}, mean {:.4}, bias {:+.4}, {} of {} channels differ",
            self.worst, self.mean, self.bias, self.disagreeing, self.total
        )
    }
}

/// How far apart two renderings are allowed to be.
#[derive(Clone, Copy)]
struct Tolerance {
    worst: Worst,
    mean: f64,
    /// How far the *signed* mean may stray from zero. See [`Difference::bias`].
    bias: f64,
}

/// The bound on the largest single-channel difference.
///
/// Two kinds, because two different things set it. Rounding and sampling
/// precision are properties of the arithmetic and are the same on every
/// device. Coverage quantisation is a property of **how many samples the
/// device granted**, and the crate's own documentation says the tolerance is
/// derived from that count -- which it was not, for as long as this was a
/// literal 64 written down on a machine that grants eight. A card granting
/// four would have failed every antialiased comparison with a message that
/// said nothing about why.
#[derive(Clone, Copy)]
enum Worst {
    /// A fixed number of `UNORM` steps.
    Exactly(u8),
    /// Two edge crossings' worth of quantisation at the granted sample count.
    /// See [`ANTIALIASED`].
    TwoEdges,
}

impl Worst {
    /// The bound, at `samples` a pixel.
    fn at(self, samples: u32) -> u8 {
        match self {
            Self::Exactly(worst) => worst,
            Self::TwoEdges => two_edges(samples),
        }
    }
}

/// Two times `255 / samples`, rounded up: one edge crossing a pixel, then a
/// second. 64 at eight samples, 128 at four, and the whole range at one --
/// which is what a device with no multisampling honestly deserves, since its
/// edges are hard and a diagonal disagrees by the full range along its length.
fn two_edges(samples: u32) -> u8 {
    let one_edge = 255u32.div_ceil(samples.max(1));
    u8::try_from(2 * one_edge).unwrap_or(u8::MAX)
}

impl Tolerance {
    /// Nothing but `UNORM` rounding. What geometry on whole pixels must meet:
    /// every pixel is wholly in or wholly out, so there is no coverage to
    /// quantise and the two must agree.
    const EXACT: Self = Self { worst: Worst::Exactly(1), mean: 0.01, bias: 0.01 };
}

#[test]
fn the_antialiasing_bound_follows_the_sample_count() {
    // The arithmetic the crate documentation promises, held to its numbers.
    assert_eq!(two_edges(8), 64, "two times 255/8 rounded up, the number measured against");
    assert_eq!(two_edges(4), 128);
    assert_eq!(two_edges(2), 255, "two times 128 saturates");
    assert_eq!(two_edges(1), 255, "no multisampling: the full range, honestly");
    assert_eq!(two_edges(16), 32);
    assert_eq!(Worst::Exactly(2).at(4), 2, "a rounding bound does not move with the samples");
}

#[test]
fn one_rectangle() {
    let mut scene = Scene::new();
    scene.add_shape(None, filled(10.0, 12.0, 30.0, 20.0, Color::rgb(255, 0, 0)));
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn several_rectangles_in_source_order() {
    // §12: the draw order is the source order, and the last one wins where they
    // overlap. A backend that batched them into one buffer and lost the order
    // would produce the right colours in the wrong places.
    let mut scene = Scene::new();
    scene.add_shape(None, filled(0.0, 0.0, 60.0, 40.0, Color::rgb(255, 0, 0)));
    scene.add_shape(None, filled(20.0, 10.0, 60.0, 40.0, Color::rgb(0, 255, 0)));
    scene.add_shape(None, filled(40.0, 20.0, 40.0, 30.0, Color::rgb(0, 0, 255)));
    agree(&scene, Color::WHITE, Tolerance::EXACT);
}

#[test]
fn a_rectangle_moved_by_its_group() {
    // The transform reaches the GPU through the recording rather than being
    // baked into the path, so this checks the recording carried it.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(group, Transform::translate(Abs::pt(25.0), Abs::pt(8.0)));
    scene.add_shape(Some(group), filled(0.0, 0.0, 20.0, 20.0, Color::rgb(0, 128, 255)));
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn a_hidden_node_is_absent_from_both() {
    let mut scene = Scene::new();
    scene.add_shape(None, filled(5.0, 5.0, 20.0, 20.0, Color::rgb(255, 255, 0)));
    let hidden = scene.add_shape(None, filled(40.0, 5.0, 20.0, 20.0, Color::rgb(255, 0, 255)));
    scene.set_visible(hidden, false);
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn the_comparison_refuses_a_frame_the_gpu_could_not_finish() {
    // The guard on the guard. A translucent fill is still declined, so this
    // asserts that `agree` would *fail* rather than pass on a partial frame --
    // which it would do silently if `complete()` were not checked, because the
    // software renderer and a GPU frame missing one shape disagree only where
    // that shape is.
    //
    // This has moved three times: from an ellipse (declined for want of
    // antialiasing), to a stroke, to a translucent fill, and now to an image.
    // Each time the property it guards was unchanged and only the example had
    // been implemented, so moving it was right and deleting it would not have
    // been. When images land it moves again.
    let Some(mut device) = device() else { return };
    let mut scene = Scene::new();
    scene.add_image(
        None,
        stage_scene::Image::new(
            stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero")),
            Size::new(Abs::pt(20.0), Abs::pt(20.0)),
        ),
    );

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    let recorded = scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
    // An image whose texture is not resident is dropped while recording, which
    // is a different thing and would make this test vacuous.
    assert_eq!(recorded.images_skipped, 1, "no texture cache, so nothing to draw");

    let target = device.render_target(W, H).expect("a render target");
    let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
    assert!(drawn.complete(), "a command the recorder dropped is not one the GPU declined");
    assert_eq!(drawn.shapes_drawn, 0);
}

#[test]
fn a_stroked_rectangle() {
    // A stroke becomes a fill through the same `stage_core::stroke_contours`
    // the software renderer uses, so joins and caps cannot land in different
    // places. What this actually checks is that the *scale* and the tolerance
    // handed to it match -- a half-width computed differently would put the
    // outline a fraction of a pixel off all the way round.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            Path::rect(rect(16.0, 12.0, 60.0, 36.0)),
            stage_core::Stroke::new(Abs::pt(5.0)),
            Paint::solid(Color::rgb(255, 220, 80)),
        ),
    );
    agree(&scene, Color::rgb(15, 15, 25), ANTIALIASED);
}

/// Hairlines on **every** adapter the machine has, WARP included.
///
/// The question this answers is "was that fix about AMD?", and the answer has
/// to be evidence rather than reasoning. The reasoning is sound — the defect
/// was in `flatten`, which is path arithmetic on the CPU that never reaches a
/// driver — but "it cannot possibly be vendor-specific" is what everybody says
/// before it is.
///
/// So the same scene is put through each hardware adapter *and* through WARP,
/// which is Microsoft's rasterizer and shares no code with any vendor's. If
/// three unrelated implementations draw the same hairlines, the fix is not
/// about one of them.
#[test]
fn hairlines_agree_on_every_adapter_this_machine_has() {
    use stage_render_d3d11::adapter;
    use stage_render_d3d11::{Driver, RenderTarget};

    let mut builder = Path::builder();
    for n in 1..8 {
        let x = Abs::pt(f64::from(n) * 11.0);
        builder.move_to(Point::new(x, Abs::pt(6.0)));
        builder.line_to(Point::new(x, Abs::pt(58.0)));
    }
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            builder.finish(),
            stage_core::Stroke::new(Abs::pt(0.5)),
            Paint::solid(Color::WHITE),
        ),
    );

    let background = Color::BLACK;
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    let mut canvas = Canvas::filled(W, H, background);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let lit =
        |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().filter(|p| p[..3] != [0, 0, 0]).count();
    let soft_lit = lit(&software);
    assert!(soft_lit > 200, "the reference drew {soft_lit} pixels; the scene is wrong");

    // Every hardware adapter, then WARP, which is a fourth implementation and
    // the one guaranteed to be present.
    let mut tried = 0;
    let listed = adapter::adapters().unwrap_or_default();
    let by_index: Vec<Option<usize>> =
        adapter::preference(&listed).into_iter().map(Some).chain([None]).collect();

    for which in by_index {
        let made = match which {
            Some(index) => Device::with_adapter(&index.to_string()),
            None => Device::with_driver(Driver::Warp),
        };
        let mut device = match made {
            Ok(device) => device,
            Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
            Err(error) => {
                println!("  {error}; skipping this one");
                continue;
            }
        };
        let name =
            device.adapter().map_or_else(|| "an unnamed device".to_string(), ToString::to_string);
        let target: RenderTarget = device.render_target(W, H).expect("a render target");
        device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
        let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
        assert!(drawn.complete(), "{name} declined {} of the hairlines", drawn.declined());
        assert!(drawn.shapes_drawn > 0, "{name} drew nothing");
        let pixels = device.read_back(&target).expect("read back");

        let gpu_lit = lit(&pixels);
        let worst = pixels.iter().zip(&software).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        println!("  {name}: {gpu_lit} px lit against software's {soft_lit}, worst channel {worst}");

        // The count, which is what a dropped line shows up in. Before the fix
        // this was zero on every adapter, and a per-channel bound alone would
        // have called that a large difference rather than an absent line.
        let ratio = gpu_lit as f64 / soft_lit as f64;
        assert!(
            (0.85..=1.15).contains(&ratio),
            "{name} lit {gpu_lit} pixels where software lit {soft_lit}: the hairlines are not \
             being drawn on this adapter"
        );
        tried += 1;
    }
    assert!(tried > 0, "no device at all, so nothing was compared");
    println!("  {tried} independent rasterizer(s) agreed");
}

#[test]
fn hairlines_thinner_than_a_pixel() {
    // The developer overlays' grid, in miniature: several open subpaths in one
    // path, stroked at half a point. Every stroke test above uses five or six
    // points, which turns out to be a different regime entirely -- a stroke
    // narrower than a pixel is where analytic coverage and a sample count part
    // company, and it is what `B` and shift-`B` draw.
    let mut builder = Path::builder();
    for n in 1..8 {
        let x = Abs::pt(f64::from(n) * 11.0);
        builder.move_to(Point::new(x, Abs::pt(6.0)));
        builder.line_to(Point::new(x, Abs::pt(58.0)));
    }
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            builder.finish(),
            stage_core::Stroke::new(Abs::pt(0.5)),
            Paint::solid(Color::rgb(200, 200, 220)),
        ),
    );
    agree(&scene, Color::rgb(10, 10, 20), ANTIALIASED);
}

#[test]
fn a_single_hairline() {
    // The same thing with one line, so a failure says whether it is about
    // thinness or about there being several subpaths in one path.
    let mut builder = Path::builder();
    builder.move_to(Point::new(Abs::pt(40.0), Abs::pt(8.0)));
    builder.line_to(Point::new(Abs::pt(40.0), Abs::pt(56.0)));
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            builder.finish(),
            stage_core::Stroke::new(Abs::pt(0.5)),
            Paint::solid(Color::WHITE),
        ),
    );
    agree(&scene, Color::BLACK, ANTIALIASED);
}

#[test]
fn a_shape_that_is_filled_and_stroked() {
    // Fill first, then stroke -- the order SVG and PDF both define, and the one
    // the reference pie charts rely on. Drawn in the wrong order the stroke
    // would be half-hidden by its own fill, which shows up all along the edge.
    let mut shape = Shape::filled(
        polygons(&[&[(20.0, 16.0), (76.0, 16.0), (60.0, 48.0), (12.0, 44.0)]]),
        Paint::solid(Color::rgb(60, 110, 200)),
    );
    shape.stroke = Some(stage_scene::StrokeStyle {
        stroke: stage_core::Stroke::new(Abs::pt(4.0)),
        paint: Paint::solid(Color::rgb(255, 255, 255)),
    });
    let mut scene = Scene::new();
    scene.add_shape(None, shape);
    agree(&scene, Color::BLACK, ANTIALIASED);
}

#[test]
fn a_stroked_curve_with_joins() {
    // Where a stroker earns its keep: the joins between segments, which are
    // where two independent implementations would differ first. They cannot
    // differ here, because there is only one implementation.
    let mut builder = Path::builder();
    builder.move_to(Point::new(Abs::pt(12.0), Abs::pt(50.0)));
    builder.cubic_to(
        Point::new(Abs::pt(30.0), Abs::pt(4.0)),
        Point::new(Abs::pt(64.0), Abs::pt(60.0)),
        Point::new(Abs::pt(84.0), Abs::pt(14.0)),
    );
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::stroked(
            builder.finish(),
            stage_core::Stroke::new(Abs::pt(6.0)),
            Paint::solid(Color::rgb(120, 255, 160)),
        ),
    );
    agree(&scene, Color::rgb(20, 20, 20), ANTIALIASED);
}

/// What `n` samples per pixel can manage against exact area coverage.
///
/// **Derived, then confirmed by measurement, rather than fitted to it.** With
/// `n` samples a pixel's coverage is some `k/n`, so one edge crossing a pixel
/// can put it at most `255/n` away from the exact area -- 32 at eight samples.
/// A pixel two edges cross can be off by twice that, which is where `worst`
/// comes from, and it is computed from the count the device *granted*
/// ([`Worst::TwoEdges`]) rather than written down for eight. `mean` is loose
/// in absolute terms and tight in practice: edges are a small share of any
/// frame, so a disagreement about *what* to draw moves it immediately.
///
/// Measured on this machine at 8 samples: a circle 36 worst / 0.17 mean, a
/// rotated rectangle 35 / 0.17, a cubic outline 39 / 0.20, and a sub-pixel
/// diagonal sliver -- every pixel of which is an edge pixel -- 54 / 0.41.
// `mean` and `bias` are still the eight-sample measurements: at four samples
// the mean would roughly double along edges, and a card that grants four
// will say so in the failure message rather than fail silently.
// `bias` is the discriminating one and is set from both sides. Correct output
// measures +0.013 to +0.059 -- multisampling is very slightly biased towards
// over-covering, most at a sub-pixel sliver. A deliberate 2.5% error in the
// stroke half-width measures -0.257, -0.316 and -0.507 on the three stroked
// scenes: an order of magnitude larger, and negative, because a thinner stroke
// covers less everywhere. 0.10 sits between with margin on both sides, and
// bounds the sensitivity honestly at roughly a 1% geometry error.
const ANTIALIASED: Tolerance = Tolerance { worst: Worst::TwoEdges, mean: 0.6, bias: 0.10 };

#[test]
fn a_circle() {
    // The first scene in this file whose edge is antialiased everywhere. The
    // GPU averages eight samples; the software renderer integrates exact area.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(48.0), Abs::pt(32.0)),
                Size::new(Abs::pt(24.0), Abs::pt(24.0)),
            ),
            Paint::solid(Color::rgb(240, 200, 60)),
        ),
    );
    agree(&scene, Color::rgb(10, 10, 30), ANTIALIASED);
}

#[test]
fn a_rotated_rectangle() {
    // Four straight edges at an angle: the case where a hard-edged rasterizer
    // is wrong by the full colour range along every edge, and the reason the
    // target is multisampled at all.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_transform(
        group,
        Transform::translate(Abs::pt(48.0), Abs::pt(32.0))
            .pre_concat(Transform::rotate(stage_core::Angle::deg(27.0))),
    );
    scene.add_shape(Some(group), filled(-24.0, -14.0, 48.0, 28.0, Color::rgb(90, 190, 255)));
    agree(&scene, Color::BLACK, ANTIALIASED);
}

#[test]
fn a_curved_outline_flattens_the_same_way_in_both() {
    // Curves are flattened on the CPU by each backend independently. If the two
    // chose different polygons they would disagree along the edge, and that
    // looks exactly like an antialiasing disagreement -- so it would hide under
    // the tolerance above forever. A shape that is almost all curve is where it
    // would show first.
    let mut builder = Path::builder();
    builder.move_to(Point::new(Abs::pt(16.0), Abs::pt(48.0)));
    builder.cubic_to(
        Point::new(Abs::pt(16.0), Abs::pt(4.0)),
        Point::new(Abs::pt(80.0), Abs::pt(4.0)),
        Point::new(Abs::pt(80.0), Abs::pt(48.0)),
    );
    builder.cubic_to(
        Point::new(Abs::pt(60.0), Abs::pt(60.0)),
        Point::new(Abs::pt(36.0), Abs::pt(60.0)),
        Point::new(Abs::pt(16.0), Abs::pt(48.0)),
    );
    builder.close();

    let mut scene = Scene::new();
    scene.add_shape(None, Shape::filled(builder.finish(), Paint::solid(Color::rgb(255, 120, 180))));
    agree(&scene, Color::rgb(30, 30, 30), ANTIALIASED);
}

#[test]
fn a_thin_diagonal_sliver() {
    // The worst case for coverage quantisation: a shape narrower than a pixel
    // over much of its length, where every pixel it touches is an edge pixel
    // and none is interior. If eight samples were not enough anywhere, it is
    // here.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            polygons(&[&[(8.0, 8.0), (10.5, 8.0), (86.0, 56.0), (83.5, 56.0)]]),
            Paint::solid(Color::WHITE),
        ),
    );
    agree(&scene, Color::BLACK, ANTIALIASED);
}

#[test]
fn a_translucent_fill() {
    // Source-over on the GPU against `Color::over` in software. They agree
    // because the backdrop is opaque -- a target is cleared to a page colour
    // and blending leaves alpha at one -- which is the condition the two
    // formulas coincide under.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(12.0, 10.0, 56.0, 40.0)),
            Paint::solid(Color::rgba(255, 80, 40, 128)),
        ),
    );
    agree(&scene, Color::rgb(30, 90, 160), ANTIALIASED);
}

#[test]
fn translucent_shapes_stacked() {
    // Three overlapping half-transparent fills, so the result depends on the
    // order *and* on each composite being exact -- an error in one shows up
    // multiplied in the next. This is also the case §12 is about.
    let mut scene = Scene::new();
    for (i, color) in
        [Color::rgba(255, 0, 0, 120), Color::rgba(0, 255, 0, 120), Color::rgba(0, 0, 255, 120)]
            .into_iter()
            .enumerate()
    {
        let offset = i as f64 * 14.0;
        scene.add_shape(
            None,
            Shape::filled(
                Path::rect(rect(10.0 + offset, 8.0 + offset, 44.0, 36.0)),
                Paint::solid(color),
            ),
        );
    }
    agree(&scene, Color::WHITE, ANTIALIASED);
}

#[test]
fn a_translucent_shape_over_an_antialiased_edge() {
    // Coverage and alpha at the same pixel. On the GPU coverage comes from
    // multisampling and alpha from the blend unit, in that order; in software
    // both are arithmetic on one number. `Pipeline::blend` has why those
    // commute, and this is the test that would fail if they did not.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(40.0), Abs::pt(30.0)),
                Size::new(Abs::pt(26.0), Abs::pt(20.0)),
            ),
            Paint::solid(Color::rgb(250, 240, 60)),
        ),
    );
    scene.add_shape(
        None,
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(58.0), Abs::pt(36.0)),
                Size::new(Abs::pt(26.0), Abs::pt(20.0)),
            ),
            Paint::solid(Color::rgba(40, 120, 255, 140)),
        ),
    );
    agree(&scene, Color::rgb(18, 18, 24), ANTIALIASED);
}

/// One or more closed polygons in one path.
///
/// A path with two contours is how a hole is written, and is the case the two
/// fill rules disagree about.
fn polygons(rings: &[&[(f64, f64)]]) -> Path {
    let mut builder = Path::builder();
    for ring in rings {
        let mut points = ring.iter();
        let &(x, y) = points.next().expect("a polygon has at least one point");
        builder.move_to(Point::new(Abs::pt(x), Abs::pt(y)));
        for &(x, y) in points {
            builder.line_to(Point::new(Abs::pt(x), Abs::pt(y)));
        }
        builder.close();
    }
    builder.finish()
}

#[test]
fn a_non_convex_polygon() {
    // The first scene the previous rectangle-only backend could not have drawn.
    // Both renderers have to agree about the notch, which a naive triangle fan
    // would fill in.
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            polygons(&[&[
                (8.0, 8.0),
                (72.0, 8.0),
                (72.0, 24.0),
                (32.0, 24.0),
                (32.0, 56.0),
                (8.0, 56.0),
            ]]),
            Paint::solid(Color::rgb(255, 128, 0)),
        ),
    );
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn a_shape_with_a_hole_under_the_even_odd_rule() {
    // §5.2 and ADR-0007: the reference pie-chart SVGs specify even-odd, and it
    // is the case where the two rules genuinely differ. The GPU accumulates
    // parity in the stencil and the software renderer counts crossings, so this
    // is two quite different pieces of arithmetic agreeing.
    let mut scene = Scene::new();
    let path = polygons(&[
        &[(8.0, 8.0), (72.0, 8.0), (72.0, 56.0), (8.0, 56.0)],
        &[(24.0, 20.0), (56.0, 20.0), (56.0, 44.0), (24.0, 44.0)],
    ]);

    let mut shape = Shape::filled(path, Paint::solid(Color::rgb(0, 200, 120)));
    if let Some(paint) = shape.fill.as_mut() {
        paint.fill_rule = stage_core::FillRule::EvenOdd;
    }
    scene.add_shape(None, shape);
    agree(&scene, Color::rgb(20, 20, 40), Tolerance::EXACT);
}

#[test]
fn a_self_overlapping_path_under_the_nonzero_rule() {
    // Two squares wound the same way, overlapping. Under nonzero the overlap is
    // wound twice and still inside; the stencil holds 2 there rather than 1,
    // which is why the cover test is "not equal to zero" rather than "equal to
    // one".
    let mut scene = Scene::new();
    let path = polygons(&[
        &[(8.0, 8.0), (48.0, 8.0), (48.0, 40.0), (8.0, 40.0)],
        &[(32.0, 24.0), (72.0, 24.0), (72.0, 56.0), (32.0, 56.0)],
    ]);
    scene.add_shape(None, Shape::filled(path, Paint::solid(Color::rgb(200, 40, 200))));
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

/// A texture with structure in both directions, and varying alpha.
///
/// Structure in both directions because a transposed texture coordinate passes
/// any test on a texture that is a horizontal gradient. Varying alpha because
/// interpolating un-premultiplied colour is only wrong where alpha varies, and
/// that is the mistake this pair of renderers could most easily make
/// differently.
fn patterned(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let checker = u8::from((x / 3 + y / 3) % 2 == 0) * 200;
            pixels.extend_from_slice(&[
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                checker,
                if (x + y) % 5 == 0 { 90 } else { 255 },
            ]);
        }
    }
    pixels
}

/// Renders a scene holding one image both ways and asserts they agree.
fn agree_with_image(
    scene: &Scene,
    textures: &TextureCache,
    background: Color,
    tolerance: Tolerance,
) {
    let Some(mut device) = device() else { return };
    agree_with_image_on(&mut device, scene, textures, background, tolerance);
}

/// The same, on a device the caller keeps.
///
/// Exists so a test can render two frames through *one* device: the upload
/// cache lives on the device, so a fresh one per frame can never see a stale
/// entry.
fn agree_with_image_on(
    device: &mut Device,
    scene: &Scene,
    textures: &TextureCache,
    background: Color,
    tolerance: Tolerance,
) {
    let frame = scene_render::Frame::new(textures);
    let mut list = RenderList::new();
    let recorded = scene_render::record(scene, Transform::IDENTITY, &frame, &mut list);
    assert_eq!(recorded.images_skipped, 0, "the texture must be resident, or nothing is compared");

    let target = device.render_target(W, H).expect("a render target");
    device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
    let drawn = execute(device, &target, &list, &frame).expect("execute");
    assert!(drawn.complete(), "the GPU declined {} of this list ({drawn:?})", drawn.declined());
    assert!(drawn.images_drawn > 0, "no image was drawn, so nothing is being compared");
    let gpu = device.read_back(&target).expect("read back");

    let mut canvas = Canvas::filled(W, H, background);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    let stats = Difference::between(&gpu, &software);
    println!("  image, samples {} -> {stats}", target.samples());
    stats.assert_within(tolerance, target.samples());
}

/// What a GPU bilinear tap costs against `sample_level`, which is almost
/// nothing.
///
/// Both interpolate the same premultiplied texels with the same formula and the
/// same clamping, and the level is picked by the software renderer's own rule
/// and uploaded alone — so the only thing left to differ is that D3D11
/// guarantees a mere 8 bits of sub-texel precision where the software renderer
/// uses `f32`.
///
/// **Measured worst 0 to 1**, on an image at its own size, scaled up five
/// times, cropped, and at half opacity. So this is set at one rounding step
/// plus one, not at the loose bound antialiased *geometry* needs. Sizing it for
/// the geometry case would have been the same mistake the stroke half-width
/// exposed: a tolerance wide enough to hide the thing it is watching for.
const SAMPLED: Tolerance = Tolerance { worst: Worst::Exactly(2), mean: 0.15, bias: 0.05 };

/// The same, where *every* pixel is a bilinear blend at a fractional rate.
///
/// `SAMPLED`'s mean was measured on images at their own size and at clean
/// scales, where most pixels land near texel centres and both renderers round
/// alike. A hard checker resampled at a fractional rate has no such pixels:
/// nearly every one is a blend, so nearly every one takes the single rounding
/// step that separates D3D11's 8-bit sub-texel weights from `f32` ones, and the
/// mean approaches one whole step rather than a fraction of one.
///
/// **`worst` is left exactly where `SAMPLED` has it, which is what keeps this a
/// real test.** Drawing the mip level instead of the detail window is a
/// different picture rather than a rounding step, and was measured at worst
/// 206, mean 17.5, 5661 of 24576 channels — against worst 1 and none when the
/// window is drawn. There is no tolerance between those two that could be got
/// wrong by a factor that mattered.
const RESAMPLED: Tolerance = Tolerance { worst: Worst::Exactly(2), mean: 0.30, bias: 0.15 };

/// The same, where an image magnified a whole number of times is halved.
///
/// Magnified, both renderers sample a texel's centre rather than a blend
/// (`sharpen`), so every pixel is a texel's own value; at half opacity every
/// odd level is then an exact half, and the two quantisers break that tie
/// opposite ways: `Color::to_rgba8` up, this device's D3D11 down. Measured on
/// the scene below: 1232 of 24576 channels a step apart, every one of them a
/// tie on the software side and every one lower on the GPU, so the bias is
/// −0.0501 against `SAMPLED`'s 0.05 — the rounding of a tie, not coverage.
/// `worst` and `mean` stay where `SAMPLED` has them: a geometry mistake is not
/// confined to ties, and moves those.
const HALVED: Tolerance = Tolerance { bias: 0.10, ..SAMPLED };

#[test]
fn an_image_drawn_at_its_own_size() {
    // One device pixel per texel, so the sampler lands on texel centres and
    // the tap is exact. Anything but agreement here is a coordinate mistake
    // rather than a filtering one.
    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 32, 24, &patterned(32, 24)).expect("a texture");

    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(32.0), Abs::pt(24.0))));
    agree_with_image(&scene, &textures, Color::rgb(20, 40, 60), SAMPLED);
}

#[test]
fn an_image_scaled_up() {
    // Now every pixel is a genuine bilinear blend of four texels, so this is
    // the weight precision test. It is also where interpolating
    // un-premultiplied colour would show, because the texture's alpha varies.
    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 16, 12, &patterned(16, 12)).expect("a texture");

    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(80.0), Abs::pt(60.0))));
    agree_with_image(&scene, &textures, Color::BLACK, SAMPLED);
}

#[test]
fn an_image_at_partial_opacity() {
    // Node opacity rides in the vertex colour's alpha and is multiplied into
    // the texel's own. Both must apply, and only once each.
    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 24, 24, &patterned(24, 24)).expect("a texture");

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    scene.add_image(
        Some(group),
        stage_scene::Image::new(id, Size::new(Abs::pt(48.0), Abs::pt(48.0))),
    );
    agree_with_image(&scene, &textures, Color::rgb(200, 200, 120), HALVED);
}

#[test]
fn a_cropped_image() {
    // The crop is in source pixels and the texture coordinates are normalised
    // over the source, not over the level -- getting that wrong shifts or
    // scales the image, which a full-frame comparison catches immediately.
    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 40, 40, &patterned(40, 40)).expect("a texture");

    let mut image = stage_scene::Image::new(id, Size::new(Abs::pt(60.0), Abs::pt(60.0)));
    image.crop = Some(rect(8.0, 8.0, 24.0, 24.0));
    let mut scene = Scene::new();
    scene.add_image(None, image);
    agree_with_image(&scene, &textures, Color::rgb(10, 10, 10), SAMPLED);
}

#[test]
fn two_textures_sharing_a_resource_id_do_not_alias() {
    // The regression guard for a cache that was keyed on `(ResourceId, level)`.
    // A `ResourceId` is unique *within* a deck and not between decks, so that
    // cache served one deck's figure for another's -- and no test in this file
    // could see it, because every other one uses a single texture cache.
    //
    // Two caches, the same id in each, different pictures. Whatever an upload
    // is keyed on must tell them apart.
    let Some(mut device) = device() else { return };
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));

    let mut drawn = Vec::new();
    for tint in [0u8, 255] {
        let mut pixels = patterned(16, 16);
        // Same geometry, unmistakably different pixels.
        for texel in pixels.as_chunks_mut::<4>().0 {
            texel[2] = tint;
        }
        let mut textures = TextureCache::new();
        textures.insert_rgba8(id, 16, 16, &pixels).expect("a texture");

        let mut scene = Scene::new();
        scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(48.0), Abs::pt(48.0))));

        let frame = scene_render::Frame::new(&textures);
        let mut list = RenderList::new();
        scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

        let target = device.render_target(W, H).expect("a render target");
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        let stats = execute(&mut device, &target, &list, &frame).expect("execute");
        assert!(stats.complete(), "{stats:?}");
        let gpu = device.read_back(&target).expect("read back");

        let mut canvas = Canvas::filled(W, H, Color::BLACK);
        scene_render::execute(&list, &mut canvas, None, &frame);
        let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

        Difference::between(&gpu, &software).assert_within(SAMPLED, target.samples());
        drawn.push(gpu);
    }

    // And the two really were different pictures, or the comparison above
    // would have been satisfied by drawing the same thing twice.
    assert_ne!(drawn[0], drawn[1], "the two textures must differ, or this test proves nothing");
}

#[test]
fn a_rectangular_clip() {
    // A clip is a rectangle laid into the depth buffer, and the depth buffer is
    // multisampled with everything else — so the clip edge is antialiased at
    // the same eight samples as the geometry. A scissor rectangle could not do
    // that, which is why this does not use one.
    //
    // The clip is at fractional coordinates deliberately: on whole pixels a
    // hard cut and an antialiased one agree, and the test would pass either
    // way.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, Path::rect(rect(18.5, 14.25, 44.0, 30.5)));
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(40.0), Abs::pt(30.0)),
                Size::new(Abs::pt(30.0), Abs::pt(24.0)),
            ),
            Paint::solid(Color::rgb(255, 190, 40)),
        ),
    );
    agree(&scene, Color::rgb(20, 30, 50), ANTIALIASED);
}

#[test]
fn nested_clips_intersect() {
    // Two rectangles narrow to their overlap, which is what ADR-0007's
    // `TernaryArrow.svg` does five deep. The GPU intersects them on the CPU and
    // lays one rectangle into depth; the software renderer intersects two
    // masks. They have to land in the same place.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(10.0, 10.0, 50.0, 40.0)));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, Path::rect(rect(30.5, 20.5, 50.0, 40.0)));
    scene.add_shape(
        Some(inner),
        Shape::filled(Path::rect(rect(0.0, 0.0, 96.0, 64.0)), Paint::solid(Color::WHITE)),
    );
    agree(&scene, Color::BLACK, ANTIALIASED);
}

#[test]
fn a_clip_is_lifted_for_what_comes_after_it() {
    // The depth buffer holds one clip at a time, so a shape drawn *after* a
    // clipped group must not still be cut by it. That is a state-machine bug
    // waiting to happen, and nothing else here draws across a clip boundary.
    let mut scene = Scene::new();
    let clipped = scene.add_group(None);
    scene.set_clip(clipped, Path::rect(rect(10.0, 10.0, 20.0, 20.0)));
    scene.add_shape(
        Some(clipped),
        Shape::filled(Path::rect(rect(0.0, 0.0, 96.0, 64.0)), Paint::solid(Color::rgb(255, 0, 0))),
    );
    // Outside the clip entirely, and after it.
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(rect(50.0, 30.0, 30.0, 20.0)),
            Paint::solid(Color::rgb(0, 200, 255)),
        ),
    );
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn a_clip_that_is_not_a_rectangle_cuts_to_the_path() {
    // This used to assert the opposite -- that an elliptical clip was
    // *declined*, because laying its bounds into depth would keep ink the clip
    // exists to remove. That was the right refusal for as long as the bounds
    // were the only thing available; the path itself goes into the depth buffer
    // now, through the same stencil-then-cover the fills use.
    //
    // Kept rather than deleted, and pointed the other way: the reason it
    // existed was that every other clip in this file is a rectangle, and that
    // is still true.
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(
        group,
        Path::ellipse(
            Point::new(Abs::pt(48.0), Abs::pt(32.0)),
            Size::new(Abs::pt(20.0), Abs::pt(20.0)),
        ),
    );
    scene.add_shape(
        Some(group),
        Shape::filled(Path::rect(rect(0.0, 0.0, 96.0, 64.0)), Paint::solid(Color::WHITE)),
    );
    // A full-target rectangle behind an elliptical clip: every pixel of the
    // difference is the clip doing its job, so a clip that failed to cut would
    // be the whole frame wrong rather than an edge.
    agree(&scene, Color::rgb(20, 30, 50), ANTIALIASED);
}

/// Two ellipses that overlap, one clip inside the other, over a full-target
/// rectangle: what is drawn is the lens they share and nothing else.
fn a_lens() -> Scene {
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(
        outer,
        Path::ellipse(
            Point::new(Abs::pt(40.0), Abs::pt(32.0)),
            Size::new(Abs::pt(24.0), Abs::pt(20.0)),
        ),
    );
    let inner = scene.add_group(Some(outer));
    scene.set_clip(
        inner,
        Path::ellipse(
            Point::new(Abs::pt(60.0), Abs::pt(36.0)),
            Size::new(Abs::pt(24.0), Abs::pt(20.0)),
        ),
    );
    scene.add_shape(
        Some(inner),
        Shape::filled(Path::rect(rect(0.0, 0.0, 96.0, 64.0)), Paint::solid(Color::WHITE)),
    );
    scene
}

#[test]
fn two_paths_in_one_clip_chain_cut_to_what_they_share() {
    // This asserted the opposite for a long time -- that two paths in a chain
    // were *declined* -- and called it the limit of the scheme: rectangles
    // could restrict a path's cover geometry, and two paths would have needed
    // their intersection. They do not. Each clip writes "outside" into depth
    // wherever its own winding did not reach, and what is left inside is the
    // intersection, for as many clips as the chain has.
    //
    // Turned round rather than deleted, like the test above it: a declined
    // chain is a slide the GPU never shows, and a rounded box inside a rounded
    // box is not an exotic thing to write.
    let Some(mut device) = device() else { return };
    let scene = a_lens();

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
    let target = device.render_target(W, H).expect("a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
    assert_eq!(drawn.clipped, 0, "a chain of two paths is a chain like any other");
    assert_eq!(drawn.shapes_drawn, 1);

    // The whole frame is the clip doing its job, so one that admitted either
    // ellipse rather than both would be most of the picture wrong.
    agree(&scene, Color::rgb(20, 30, 50), ANTIALIASED);
}

#[test]
fn two_rectangular_clips_at_different_angles_cut_to_what_they_share() {
    // A clipped box turned inside a pane. Each clip is a rectangle and the pair
    // is not, which the old plan could not say: it asked whether the second was
    // axis-aligned in the first one's space, got no, and gave up on the whole
    // chain. Under a turned camera as well, so neither is axis-aligned on the
    // screen either.
    let mut scene = Scene::new();
    let pane = scene.add_group(None);
    scene.set_clip(pane, Path::rect(rect(12.5, 8.25, 66.0, 44.5)));
    let turned = scene.add_group(Some(pane));
    scene.set_transform(turned, Transform::rotate(stage_core::Angle::deg(18.0)));
    scene.set_clip(turned, Path::rect(rect(24.0, 2.0, 60.0, 34.0)));
    scene.add_shape(
        Some(turned),
        Shape::filled(Path::rect(rect(-40.0, -40.0, 200.0, 160.0)), Paint::solid(Color::WHITE)),
    );
    agree(&scene, Color::rgb(20, 30, 50), ANTIALIASED);
    agree_under(
        Transform::rotate(stage_core::Angle::deg(-11.0)),
        &scene,
        Color::rgb(20, 30, 50),
        ANTIALIASED,
    );
}

#[test]
fn a_path_clip_inside_a_turned_rectangle_does_not_leak_through_its_corners() {
    // The rectangle used to reach the path's clip as its *device bounding
    // box*: the path's cover quad was trimmed to it, and that is the rectangle
    // only while nothing is rotated. Turned, the box is larger than the
    // rectangle by a triangle at each corner, and the ellipse -- which here is
    // bigger than the rectangle everywhere -- showed through all four. The
    // frame was complete, so it was presented; nothing but a comparison could
    // see it.
    let mut scene = Scene::new();
    let turned = scene.add_group(None);
    scene.set_transform(
        turned,
        Transform::translate(Abs::pt(22.0), Abs::pt(-12.0))
            .pre_concat(Transform::rotate(stage_core::Angle::deg(30.0))),
    );
    scene.set_clip(turned, Path::rect(rect(20.0, 16.0, 44.0, 26.0)));
    let inner = scene.add_group(Some(turned));
    scene.set_clip(
        inner,
        Path::ellipse(
            Point::new(Abs::pt(42.0), Abs::pt(29.0)),
            Size::new(Abs::pt(70.0), Abs::pt(60.0)),
        ),
    );
    scene.add_shape(
        Some(inner),
        Shape::filled(Path::rect(rect(-80.0, -80.0, 300.0, 260.0)), Paint::solid(Color::WHITE)),
    );
    agree(&scene, Color::rgb(20, 30, 50), ANTIALIASED);
}

#[test]
fn two_clips_in_a_row_do_not_draw_through_their_union() {
    // The state-machine failure the depth clip can actually have. A clip is
    // zeros in the depth buffer; if setting the next one did not clear the
    // previous one's zeros first, the second shape would draw through *both*
    // regions. `a_clip_is_lifted_for_what_comes_after_it` does not catch it,
    // because an unclipped draw does not test depth at all -- which was checked
    // by breaking the lift and watching that test still pass.
    let mut scene = Scene::new();
    for (clip, at, colour) in [
        (rect(6.0, 6.0, 30.0, 24.0), rect(0.0, 0.0, 96.0, 64.0), Color::rgb(255, 80, 80)),
        (rect(56.0, 34.0, 30.0, 24.0), rect(0.0, 0.0, 96.0, 64.0), Color::rgb(80, 160, 255)),
    ] {
        let group = scene.add_group(None);
        scene.set_clip(group, Path::rect(clip));
        scene.add_shape(Some(group), Shape::filled(Path::rect(at), Paint::solid(colour)));
    }
    // Whole pixels and disjoint regions, so the two renderers must agree
    // exactly and any leak shows as a solid block in the wrong place.
    agree(&scene, Color::BLACK, Tolerance::EXACT);
}

#[test]
fn the_runs_of_a_frame_share_one_vertex_buffer_discarded_once() {
    // What took the words off the survey deck's linked-plot slides when the
    // watcher relaunched them (26 October 2026): the title cut to "Model D", an
    // axis label to "Al". Each clip ends a run of fills, and every run used to
    // map the one vertex buffer with `WRITE_DISCARD` -- seven times a frame on
    // that slide, while the draws of the earlier runs were still queued in the
    // same command buffer. On the AMD driver the presentation runs on, a later
    // discard handed back storage those draws had not read yet, and the text
    // in the first run was drawn from the lines' vertices instead.
    //
    // Only a window shows it: the draws have to still be queued behind a
    // present when the next run is written, and every frame here ends in a
    // read-back, which waits for the GPU. So this holds the contract that
    // makes the timing irrelevant -- a run goes *after* the ones before it,
    // and the storage is thrown away once a frame -- and checks the pixels of
    // runs drawn from offsets into one buffer.
    let mut scene = Scene::new();
    // Glyph-sized marks before, between and after two clips: four runs, the
    // first and last each more than the buffer starts out holding. On whole
    // pixels, so a run drawn from the wrong vertices cannot hide in a
    // tolerance.
    let marks = |scene: &mut Scene, y: f64, colour: Color| {
        for i in 0..94 {
            let x = 1.0 + f64::from(i % 47) * 2.0;
            scene.add_shape(None, filled(x, y + f64::from(i / 47) * 4.0, 1.0, 3.0, colour));
        }
    };
    marks(&mut scene, 1.0, Color::WHITE);
    for (clip, colour) in [
        (rect(6.0, 12.0, 30.0, 34.0), Color::rgb(255, 80, 80)),
        (rect(56.0, 14.0, 30.0, 32.0), Color::rgb(80, 160, 255)),
    ] {
        let group = scene.add_group(None);
        scene.set_clip(group, Path::rect(clip));
        scene.add_shape(Some(group), filled(0.0, 0.0, 96.0, 64.0, colour));
    }
    marks(&mut scene, 50.0, Color::rgb(200, 255, 120));

    let Some(mut device) = device() else { return };
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
    let mut canvas = Canvas::filled(W, H, Color::BLACK);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    let target = device.render_target(W, H).expect("a render target");
    // Three frames: the first grows the buffer from nothing, and the later ones
    // are the steady state a talk spends its time in.
    for drawn in 0..3 {
        let before = device.vertex_discards();
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        let executed = execute(&mut device, &target, &list, &frame).expect("execute on the GPU");
        assert!(executed.complete(), "frame {drawn}: declined {executed:?}");
        let gpu = device.read_back(&target).expect("read the GPU frame back");
        let discards = device.vertex_discards() - before;
        assert!(
            discards <= 1,
            "frame {drawn} discarded the vertex buffer {discards} times: a run written over \
             storage the frame's earlier draws may not have read yet"
        );
        Difference::between(&gpu, &software).assert_within(Tolerance::EXACT, target.samples());
    }
}

/// A distinguishable pattern at a different scale, for a detail window.
///
/// Deliberately *not* a finer sampling of `patterned`: a window that happened
/// to agree with the level beneath it would let a backend ignore it entirely
/// and still pass.
fn contrasting(width: u32, height: u32, phase: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let checker = u8::from((x / 2 + y / 2 + phase).is_multiple_of(2)) * 255;
            pixels.extend_from_slice(&[255 - checker, checker, 128, 255]);
        }
    }
    pixels
}

#[test]
fn a_detail_window_is_drawn_rather_than_declined() {
    // What a viewer zooming into a figure creates (ADR-0014): a sharper patch
    // loaded over part of the source, which the software renderer prefers
    // where it applies. The GPU used to decline the whole image for it, which
    // no deck measurement could see -- both reference decks are compared
    // without a camera, and none of their images ever carries a window.
    //
    // Declining is not a soft failure here. A declined frame is not shown, so
    // the consequence was that zooming into a figure froze the presentation.
    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 32, 32, &patterned(32, 32)).expect("a texture");
    let texture = textures.get_mut(id).expect("just inserted");
    assert!(
        texture.set_detail(rect(8.0, 8.0, 16.0, 16.0), 64, 64, &contrasting(64, 64, 0)),
        "the window must be accepted, or this tests nothing"
    );

    // Drawn well below the window's own resolution on purpose: the window is
    // four texels per source pixel, so it stays sharper than the level at any
    // size this comparison can render, and the `resolution` test that guards
    // preferring it is exercised rather than assumed.
    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(96.0), Abs::pt(96.0))));
    agree_with_image(&scene, &textures, Color::rgb(30, 30, 30), RESAMPLED);
}

#[test]
fn a_replaced_detail_window_is_not_served_from_the_cache() {
    // A window is replaced *in place* as a viewer keeps zooming: the texture
    // keeps its identity and the pixels change under it. An upload cache keyed
    // on identity alone would hand back the window from the previous zoom for
    // the rest of the talk, which is why `Slot::Detail` carries an age.
    //
    // Two frames through one device, which is the only arrangement that can
    // see it -- a fresh device per frame has an empty cache and always agrees.
    let Some(mut device) = device() else { return };

    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    textures.insert_rgba8(id, 32, 32, &patterned(32, 32)).expect("a texture");
    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(96.0), Abs::pt(96.0))));

    let window = rect(8.0, 8.0, 16.0, 16.0);
    // Both windows opaque and both hard checkers, differing only in phase.
    // `patterned` would have been the obvious second window and is the wrong
    // one: its alpha varies sharply, and the shader un-premultiplies, which
    // amplifies an 8-bit rounding step by a factor of alpha. That is a real
    // precision effect worth knowing about, but it is not what this test is
    // watching for, and it would have swamped it.
    for pixels in [contrasting(64, 64, 0), contrasting(64, 64, 1)] {
        let texture = textures.get_mut(id).expect("inserted above");
        assert!(texture.set_detail(window, 64, 64, &pixels), "the window is accepted");
        agree_with_image_on(&mut device, &scene, &textures, Color::rgb(30, 30, 30), RESAMPLED);
    }
}

/// A scene whose clip does real work: an ellipse cut by a rectangle that
/// crosses it, at fractional coordinates so a hard cut and an antialiased one
/// are different pictures.
fn clipped_ellipse() -> Scene {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, Path::rect(rect(18.5, 14.25, 44.0, 30.5)));
    scene.add_shape(
        Some(group),
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(40.0), Abs::pt(30.0)),
                Size::new(Abs::pt(30.0), Abs::pt(24.0)),
            ),
            Paint::solid(Color::rgb(255, 190, 40)),
        ),
    );
    scene
}

#[test]
fn a_clip_under_a_rotated_camera() {
    // The camera §18 requires, and the case a device-space rectangle cannot
    // express: on the page this clip is axis-aligned, on the screen it is a
    // turned quad. The GPU declined it, and a declined frame is not presented
    // -- so rotating the camera froze the slide rather than clipping it wrong.
    //
    // Nothing upright can catch this, which is why the whole file's default
    // camera is the identity and this one is not.
    agree_under(
        Transform::rotate(stage_core::Angle::deg(17.0)),
        &clipped_ellipse(),
        Color::rgb(20, 30, 50),
        ANTIALIASED,
    );
}

#[test]
fn a_clip_under_a_camera_that_rotates_and_scales() {
    // Rotation composed with a scale, which is what zooming into a clipped
    // figure at an angle actually produces. The clip rectangle reaches the
    // depth buffer as four transformed corners rather than two, and this is
    // what says those corners are in the right places.
    agree_under(
        Transform::uniform_scale(1.7).pre_concat(Transform::rotate(stage_core::Angle::deg(-24.0))),
        &clipped_ellipse(),
        Color::rgb(20, 30, 50),
        ANTIALIASED,
    );
}

#[test]
fn nested_clips_under_a_rotated_camera_still_intersect() {
    // Two clips, both rectangles on the page, neither one on the screen. They
    // are intersected in the first clip's own space, where the camera cancels;
    // intersecting their device bounding boxes instead would keep a corner of
    // ink that both clips remove.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(12.0, 10.0, 60.0, 44.0)));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, Path::rect(rect(30.5, 6.25, 50.0, 40.0)));
    scene.add_shape(
        Some(inner),
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(45.0), Abs::pt(32.0)),
                Size::new(Abs::pt(40.0), Abs::pt(34.0)),
            ),
            Paint::solid(Color::rgb(120, 230, 255)),
        ),
    );
    agree_under(
        Transform::rotate(stage_core::Angle::deg(11.0)),
        &scene,
        Color::rgb(40, 10, 10),
        ANTIALIASED,
    );
}
