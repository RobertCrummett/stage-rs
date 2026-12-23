//! What the backend seam has to guarantee (ADR-0015).
//!
//! These are the properties a *second* backend will be validated against, so
//! they are asserted on the one that exists before there is anything to compare
//! it with. Each says something a D3D11 implementation could break:
//!
//! - a recording can be executed more than once, and gives the same picture;
//! - a recording is independent of the canvas it will be drawn into, which is
//!   what lets every band of a threaded frame share one;
//! - a recording holds no pixels — the [`RenderCommand`] variants carry paths,
//!   transforms and ids, and the clip table carries outlines rather than masks;
//! - the glyph hint on a command is *advisory*, exactly as the scene's is.

use stage_core::{Abs, Color, Point, Rect, Size, Transform};
use stage_render::{Canvas, Paint, Path, RenderCommand, RenderList, TextureCache, scene_render};
use stage_scene::{Scene, Shape};

const W: u32 = 120;
const H: u32 = 90;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size(Point::new(Abs::pt(x), Abs::pt(y)), Size::new(Abs::pt(w), Abs::pt(h)))
}

fn filled(x: f64, y: f64, w: f64, h: f64, color: Color) -> Shape {
    Shape::filled(Path::rect(rect(x, y, w, h)), Paint::solid(color))
}

/// Overlapping shapes, a translucent group that needs a layer, and a clip —
/// the three things that make execution order and clip realization observable.
fn scene() -> Scene {
    let mut scene = Scene::new();
    scene.add_shape(None, filled(0.0, 0.0, 80.0, 60.0, Color::WHITE));

    let clipped = scene.add_group(None);
    scene.set_clip(clipped, Path::rect(rect(20.0, 20.0, 40.0, 40.0)));
    scene.add_shape(Some(clipped), filled(10.0, 10.0, 90.0, 70.0, Color::rgb(255, 0, 0)));

    let faded = scene.add_group(None);
    scene.set_opacity(faded, 0.5);
    scene.add_shape(Some(faded), filled(30.0, 10.0, 40.0, 40.0, Color::rgb(0, 255, 0)));
    scene.add_shape(Some(faded), filled(50.0, 30.0, 40.0, 40.0, Color::rgb(0, 0, 255)));
    scene
}

fn pixels(canvas: &Canvas) -> Vec<[u8; 4]> {
    canvas.pixels().iter().map(|c| c.to_rgba8()).collect()
}

#[test]
fn one_recording_executes_twice_to_the_same_picture() {
    // The property every second backend rests on: the list is the whole of what
    // to draw, and executing it does not consume or alter it.
    let scene = scene();
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    let mut first = Canvas::filled(W, H, Color::BLACK);
    let mut second = Canvas::filled(W, H, Color::BLACK);
    let stats = scene_render::execute(&list, &mut first, None, &frame);
    scene_render::execute(&list, &mut second, None, &frame);

    assert_eq!(pixels(&first), pixels(&second), "a recording is not reusable");
    // And it drew something, or the comparison above is between two blank pages
    // -- the failure mode this repository has caught before.
    assert!(stats.shapes_drawn > 0, "nothing was drawn, so nothing was compared");
    assert!(stats.layers_created > 0, "the translucent group did not take a layer");
    assert!(first.pixels().iter().any(|&c| c != Color::BLACK), "the canvas is still blank");
}

#[test]
fn a_recording_is_independent_of_the_canvas_it_is_drawn_into() {
    // A band is a canvas that starts at a row other than zero. If anything
    // canvas-shaped had leaked into the recording -- a mask sized to the whole
    // frame, a tolerance, a row offset -- the halves would not join up.
    let scene = scene();
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    let mut whole = Canvas::filled(W, H, Color::BLACK);
    scene_render::execute(&list, &mut whole, None, &frame);

    let split = H / 2;
    let mut top = Canvas::band(W, 0, split, whole.tolerance());
    let mut bottom = Canvas::band(W, split, H - split, whole.tolerance());
    for canvas in [&mut top, &mut bottom] {
        canvas.clear(Color::BLACK);
        scene_render::execute(&list, canvas, None, &frame);
    }

    let joined: Vec<[u8; 4]> = pixels(&top).into_iter().chain(pixels(&bottom)).collect();
    assert_eq!(joined, pixels(&whole), "the same recording drew different pixels per band");
}

#[test]
fn a_recording_carries_outlines_and_ids_rather_than_pixels() {
    // §63 for the seam itself. Stated as an assertion because it is the thing
    // that would quietly stop being true: a mask cached on a command would work
    // perfectly on one thread and be wrong on sixteen.
    let scene = scene();
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    assert_eq!(list.clips().len(), 1, "one clip in the scene, one entry in the table");
    assert!(list.clips()[0].parent.is_none(), "an unnested clip has no parent");
    // The clip is the path the author wrote, in scene coordinates, and the
    // executor is what turns it into coverage.
    let outline = list.clips()[0].path.tight_bounds(Transform::IDENTITY, 0.1);
    assert_eq!(outline, rect(20.0, 20.0, 40.0, 40.0));

    let shapes = list
        .commands()
        .iter()
        .filter(|command| matches!(command, RenderCommand::Shape { .. }))
        .count();
    assert_eq!(shapes, 4, "one command per drawable shape node");
    // A layer is a pair, never a nested list.
    let pushes = list.commands().iter().filter(|c| matches!(c, RenderCommand::PushLayer)).count();
    let pops =
        list.commands().iter().filter(|c| matches!(c, RenderCommand::PopLayer { .. })).count();
    assert_eq!((pushes, pops), (1, 1), "the translucent group needs exactly one pair");
}

#[test]
fn nested_clips_intern_a_chain_rather_than_repeating_it() {
    // The reason clips are interned at all: a group clipping many leaves must
    // put one entry in the table, not one per leaf, or an executor rebuilds the
    // same mask for each of them.
    let mut scene = Scene::new();
    let outer = scene.add_group(None);
    scene.set_clip(outer, Path::rect(rect(0.0, 0.0, 60.0, 60.0)));
    let inner = scene.add_group(Some(outer));
    scene.set_clip(inner, Path::rect(rect(30.0, 30.0, 60.0, 60.0)));
    for i in 0..5 {
        scene.add_shape(Some(inner), filled(f64::from(i) * 10.0, 0.0, 90.0, 90.0, Color::WHITE));
    }

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    assert_eq!(list.clips().len(), 2, "two clips in the scene, whatever is under them");
    let parent = list.clips()[1].parent.map(stage_render::ClipId::index);
    assert_eq!(parent, Some(0), "the inner clip narrows the outer");

    // And the intersection is what is drawn: only the overlap survives.
    let mut canvas = Canvas::filled(W, H, Color::BLACK);
    scene_render::execute(&list, &mut canvas, None, &frame);
    assert_eq!(canvas.pixel(40, 40).to_rgba8()[0], 255, "inside both clips");
    assert_eq!(canvas.pixel(10, 10).to_rgba8()[0], 0, "inside the outer clip only");
    assert_eq!(canvas.pixel(70, 70).to_rgba8()[0], 0, "inside the inner clip only");
}

#[test]
fn the_glyph_hint_changes_nothing_about_what_is_drawn() {
    // Advisory, exactly as `Shape::glyph` is. A backend that ignores it must
    // produce the identical picture, which is what makes a cache safe to add.
    let mut scene = Scene::new();
    let mut hinted = filled(10.0, 10.0, 40.0, 40.0, Color::WHITE);
    hinted.glyph = Some(stage_scene::GlyphSource { font: 1, glyph: 42 });
    scene.add_shape(None, hinted.clone());

    let mut plain_scene = Scene::new();
    let mut unhinted = hinted;
    unhinted.glyph = None;
    plain_scene.add_shape(None, unhinted);

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut with = Canvas::filled(W, H, Color::BLACK);
    let mut without = Canvas::filled(W, H, Color::BLACK);
    scene_render::render_with(&scene, &mut with, Transform::IDENTITY, None, &frame);
    scene_render::render_with(&plain_scene, &mut without, Transform::IDENTITY, None, &frame);
    assert_eq!(pixels(&with), pixels(&without), "the hint changed the picture");
}
