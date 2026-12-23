//! The layer pool must stay bounded whatever a window does.
//!
//! A group with opacity draws into a full-window multisampled target and is
//! composited back as one quad; `Device::take_layer` keeps a few such targets
//! between frames so that a deck with a translucent group does not allocate
//! one per frame. What it must **not** do is keep one per *size*: a
//! drag-resize hands the window a new size every frame, and a pool that
//! remembered the first four sizes it saw and never looked again allocated a
//! fresh target on every frame after that, with a shader view pinning each
//! one's resolved texture forever. Measured with the scene below: 208 MB of
//! graphics memory becoming 1801 MB across three hundred resizes, with no
//! plateau.
//!
//! So this cycles a window through more sizes than the pool holds, several
//! times, and asserts the pool is never more than `LAYER_POOL` targets and all
//! of them the current size. The view now lives on the target
//! (`RenderTarget::layer_view`) and cannot outlive it, which is asserted by
//! there being nothing left to count.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
use stage_render::{RenderCommand, RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, LAYER_POOL, execute};
use stage_scene::{Scene, Shape};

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

fn filled(x: f64, y: f64, w: f64, h: f64, colour: Color) -> Shape {
    Shape::filled(
        Path::rect(Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )),
        Paint::solid(colour),
    )
}

/// The scene the leak was measured with: an opacity group of two overlapping
/// boxes. Two rather than one because a group with a single drawable is
/// composited without a layer, and a group whose only drawable is an image
/// never opened one either -- which is why the figures example did not
/// reproduce it.
fn two_overlapping_boxes_at_half_opacity() -> Scene {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_opacity(group, 0.5);
    scene.add_shape(Some(group), filled(10.0, 10.0, 120.0, 80.0, Color::rgb(255, 60, 40)));
    scene.add_shape(Some(group), filled(70.0, 50.0, 120.0, 80.0, Color::rgb(40, 90, 255)));
    scene
}

#[test]
fn a_window_that_changes_size_every_frame_does_not_grow_the_pool() {
    let Some(mut device) = device() else { return };

    let scene = two_overlapping_boxes_at_half_opacity();
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
    assert!(
        list.commands().iter().any(|command| matches!(command, RenderCommand::PushLayer)),
        "the recording opens no layer, so this would test nothing: {list:?}"
    );

    // More sizes than the pool holds, and each round starts over, which is
    // what a window being dragged back and forth does.
    let sizes = [(320, 180), (400, 225), (480, 270), (560, 315), (640, 360), (720, 405)];
    assert!(sizes.len() > LAYER_POOL, "fewer sizes than the pool would not have leaked");
    let mut frames = 0;
    for _round in 0..3 {
        for (width, height) in sizes {
            let target = device.render_target(width, height).expect("a render target");
            device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
            let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
            assert!(drawn.complete(), "the layer was declined: {drawn:?}");
            frames += 1;

            // Bounded, and all of the current size: the pool's bytes are a
            // whole number of this target's.
            let held = device.pooled_layers();
            assert!(held <= LAYER_POOL, "{held} pooled layers after {frames} frames");
            assert_eq!(
                device.pooled_layer_bytes(),
                held * target.bytes(),
                "a pooled layer is not {width}x{height} after {frames} frames"
            );
        }
    }
    // One layer deep, so exactly one target is spare between frames.
    assert_eq!(device.pooled_layers(), 1, "one nested layer leaves one spare target");
    println!(
        "  {frames} frames across {} sizes: pool holds {} target(s), {} KB",
        sizes.len(),
        device.pooled_layers(),
        device.pooled_layer_bytes() / 1024
    );

    // What a resize does, so a deck that never opens another layer is not
    // carrying the old size's targets for the rest of the talk.
    device.release_layers();
    assert_eq!(device.pooled_layers(), 0);
    assert_eq!(device.pooled_layer_bytes(), 0);
}

#[test]
fn a_returned_layer_of_a_new_size_replaces_the_stale_ones() {
    // The pool's own contract, without `execute` between: a layer given back
    // at a size the pool does not hold evicts what it does hold, rather than
    // being the one dropped because the pool was full of stale sizes.
    let Some(mut device) = device() else { return };
    let current = device.render_target(64, 64).expect("a target");
    let mut small = Vec::new();
    for _ in 0..LAYER_POOL {
        small.push(device.take_layer(&current, 64, 64).expect("a layer"));
    }
    for layer in small {
        device.return_layer(layer);
    }
    assert_eq!(device.pooled_layers(), LAYER_POOL, "the pool is full of 64x64");

    let larger = device.render_target(128, 96).expect("a target");
    let layer = device.take_layer(&larger, 128, 96).expect("a layer");
    assert_eq!(device.pooled_layers(), 0, "asking for another size empties the pool");
    device.return_layer(layer);
    assert_eq!(device.pooled_layers(), 1);
    assert_eq!(device.pooled_layer_bytes(), larger.bytes(), "and what it holds is the new size");
}
