//! Several recordings drawn into one target, as a frame is.
//!
//! The frame loop draws the slide, then each overlay -- the crosses on joined
//! plots, the light, the words -- each recorded into a `RenderList` of its own
//! and executed into the same target. Nothing recorded in one list may carry
//! over into how the next is drawn.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Transform};
use stage_render::{RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, RenderTarget, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 120;
const H: u32 = 60;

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

fn rect(x0: f64, x1: f64) -> Rect {
    Rect::from_corners(Point::new(Abs::pt(x0), Abs::ZERO), Point::new(Abs::pt(x1), Abs::pt(60.0)))
}

/// The whole target in `colour`, seen through a clip from `x0` to `x1`.
fn through(x0: f64, x1: f64, colour: Color) -> Scene {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, Path::rect(rect(x0, x1)));
    scene.add_shape(Some(group), Shape::filled(Path::rect(rect(0.0, 120.0)), Paint::solid(colour)));
    scene
}

fn draw(device: &mut Device, target: &RenderTarget, scene: &Scene) {
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(scene, Transform::IDENTITY, &frame, &mut list);
    let drawn = execute(device, target, &list, &frame).expect("execute");
    assert!(drawn.complete(), "{drawn:?}");
}

#[test]
fn a_clip_is_its_own_recordings_and_not_the_one_before() {
    // Each list numbers its clips from nought, so the slide's last clip and an
    // overlay's first have the same number. The device remembers which clip
    // is in its depth buffer by that number, and used to keep remembering it
    // from one list to the next: an overlay whose first draw was clipped was
    // then cut by the slide's last clip instead of its own.
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    draw(&mut device, &target, &through(0.0, 40.0, Color::rgb(255, 0, 0)));
    draw(&mut device, &target, &through(60.0, 100.0, Color::rgb(0, 0, 255)));

    let pixels = device.read_back(&target).expect("read back");
    let at = |x: usize| {
        let i = (30 * W as usize + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    assert_eq!(at(20), [255, 0, 0], "the first list, through its own clip");
    assert_eq!(at(50), [0, 0, 0], "between the two clips, nothing");
    assert_eq!(at(80), [0, 0, 255], "the second list, through its own clip");
}
