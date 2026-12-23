//! Large shapes drawn from what an earlier frame made of them.
//!
//! A plotted survey is flattened, stroked and fanned into hundreds of
//! thousands of vertices, and a zoom of the plot beside it used to make all of
//! them again on every frame. `execute` now keeps a large shape's vertices once
//! it has been drawn the same in two frames running, and queues a shape that
//! comes back the same from them (`stage_render_d3d11::tessellations`).
//!
//! What has to be true: a frame drawn from what was kept is the frame drawn
//! from scratch, pixel for pixel -- under whatever clip the shape is under
//! *now*, which is not part of what was kept -- and a shape that moves is never
//! kept at all.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{
    Abs, Color, LineCap, LineJoin, Paint, Path, PathBuilder, Point, Rect, Size, Stroke, Transform,
};
use stage_render::{RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, RenderTarget, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 200;
const H: u32 = 150;

/// A device, or a reason there is none. The same split as every other test
/// file here: `Unavailable` skips, `Vtable` fails.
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

/// A wandering flight line of six hundred points, stroked with round joins
/// and caps as a plot strokes one, and a filled band under it: both large
/// enough to be kept.
fn survey(clip: Option<Rect>, moved: f64) -> Scene {
    let mut line = PathBuilder::new();
    let mut band = PathBuilder::new();
    for i in 0..600 {
        let x = 4.0 + f64::from(i) * 0.32 + moved;
        let y = 75.0 + 30.0 * (f64::from(i) * 0.05).sin() + 3.0 * (f64::from(i) * 0.9).cos();
        let at = Point::new(Abs::pt(x), Abs::pt(y));
        if i == 0 {
            line.move_to(at);
            band.move_to(at);
        } else {
            line.line_to(at);
            band.line_to(at);
        }
    }
    band.line_to(Point::new(Abs::pt(196.0 + moved), Abs::pt(140.0)));
    band.line_to(Point::new(Abs::pt(4.0 + moved), Abs::pt(140.0)));
    band.close();

    let mut scene = Scene::new();
    let group = scene.add_group(None);
    if let Some(clip) = clip {
        scene.set_clip(group, Path::rect(clip));
    }
    scene.add_shape(
        Some(group),
        Shape::filled(band.finish(), Paint::solid(Color::rgba(40, 90, 200, 160))),
    );
    scene.add_shape(
        Some(group),
        Shape::stroked(
            line.finish(),
            Stroke::new(Abs::pt(1.7)).with_join(LineJoin::Round).with_cap(LineCap::Round),
            Paint::solid(Color::rgb(255, 210, 60)),
        ),
    );
    scene
}

/// Draws a scene from a clear and reads it back.
fn draw(device: &mut Device, target: &RenderTarget, scene: &Scene) -> Vec<u8> {
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(scene, Transform::IDENTITY, &frame, &mut list);
    device.clear(target, [0.0, 0.0, 0.0, 1.0]);
    let drawn = execute(device, target, &list, &frame).expect("execute");
    assert!(drawn.complete(), "{drawn:?}");
    assert_eq!(drawn.shapes_drawn, 2);
    device.read_back(target).expect("read back")
}

#[test]
fn a_kept_shape_is_drawn_as_it_was_made() {
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    let scene = survey(None, 0.0);

    let first = draw(&mut device, &target, &scene);
    assert_eq!(device.tessellations().held().0, 0, "seen once, kept nothing");
    let second = draw(&mut device, &target, &scene);
    assert_eq!(device.tessellations().held().0, 2, "seen twice running, both kept");
    let third = draw(&mut device, &target, &scene);
    assert!(first == second && second == third, "the frame drawn from what was kept differs");

    // And the same as a device that has never seen it.
    let Some(mut fresh) = self::device() else { return };
    let fresh_target = fresh.render_target(W, H).expect("a target");
    assert!(draw(&mut fresh, &fresh_target, &scene) == third);
}

#[test]
fn a_kept_shape_is_cut_by_the_clip_it_is_under_now() {
    // The clip is laid into the depth buffer when a fill is queued, and is not
    // part of what is kept: the same line under another clip is the same
    // vertices, cut differently. Drawn from the cache, it must be cut by the
    // new clip and not the one it was kept under.
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    let wide = survey(Some(rect(10.5, 20.25, 170.0, 110.0)), 0.0);
    draw(&mut device, &target, &wide);
    draw(&mut device, &target, &wide);
    assert_eq!(device.tessellations().held().0, 2);

    let narrow = survey(Some(rect(60.5, 40.25, 50.0, 60.0)), 0.0);
    let kept = draw(&mut device, &target, &narrow);
    let Some(mut fresh) = self::device() else { return };
    let fresh_target = fresh.render_target(W, H).expect("a target");
    let made = draw(&mut fresh, &fresh_target, &narrow);
    assert!(kept == made, "drawn from what was kept under another clip");
    assert!(kept != draw(&mut fresh, &fresh_target, &wide), "and the clip did cut");
}

#[test]
fn a_shape_that_moves_every_frame_is_never_kept() {
    // A plot being zoomed: every line is new on every frame, and copying each
    // into the cache would be paying for a frame that never asks for it.
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    for step in 0..6 {
        draw(&mut device, &target, &survey(None, f64::from(step) * 0.5));
    }
    assert_eq!(device.tessellations().held(), (0, 0));
}
