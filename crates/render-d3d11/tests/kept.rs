//! A frame kept, and later frames begun from it.
//!
//! The crosses on joined plots (§25) move with the pointer over a slide that
//! does not: the frame loop keeps the frame drawn under them
//! (`Device::keep`) and begins each frame in which only the pointer moved
//! from it (`Device::resume`), instead of drawing a slide of a hundred
//! thousand points again for every movement of the mouse.
//!
//! What has to be true for that to be the same picture: a frame begun from
//! the kept one with nothing drawn over it is the kept frame exactly; one with
//! a cross drawn over it is the full frame wherever the cross is not, exactly,
//! and within the multisample bound along the cross's own edges, where its
//! samples meet the kept pixel rather than the samples that made it; and the
//! place a cross *was* is the frame under it again.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, PathBuilder, Point, Rect, Size, Stroke, Transform};
use stage_render::{RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, RenderTarget, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 160;
const H: u32 = 120;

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

/// What the crosses are drawn over: an ellipse and a stroked diagonal, both
/// with antialiased edges, so a pixel's samples differ where a cross meets
/// them.
fn slide() -> Scene {
    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(80.3), Abs::pt(60.7)),
                Size::new(Abs::pt(52.2), Abs::pt(37.9)),
            ),
            Paint::solid(Color::rgb(230, 120, 40)),
        ),
    );
    let mut line = PathBuilder::new();
    line.move_to(Point::new(Abs::pt(5.0), Abs::pt(110.0)));
    line.line_to(Point::new(Abs::pt(155.0), Abs::pt(8.3)));
    let line = line.finish();
    scene.add_shape(
        None,
        Shape::stroked(line, Stroke::new(Abs::pt(2.4)), Paint::solid(Color::rgb(40, 200, 255))),
    );
    scene
}

/// A cross at `(x, y)`, cut off by a clip at a fractional edge, as the
/// crosses on joined plots are.
fn cross(x: f64, y: f64) -> Scene {
    let mut scene = Scene::new();
    let group = scene.add_group(None);
    scene.set_clip(group, Path::rect(rect(20.5, 14.25, 120.0, 90.0)));
    for (w, h, colour) in
        [(18.0, 2.0, Color::WHITE), (2.0, 18.0, Color::WHITE), (17.0, 1.0, Color::BLACK)]
    {
        scene.add_shape(
            Some(group),
            Shape::filled(Path::rect(rect(x - w / 2.0, y - h / 2.0, w, h)), Paint::solid(colour)),
        );
    }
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

const BACKGROUND: [f32; 4] = [0.05, 0.05, 0.1, 1.0];

/// The frame drawn whole: the slide, then whatever is over it.
fn whole(device: &mut Device, target: &RenderTarget, over: Option<&Scene>) -> Vec<u8> {
    device.clear(target, BACKGROUND);
    draw(device, target, &slide());
    if let Some(over) = over {
        draw(device, target, over);
    }
    device.read_back(target).expect("read back")
}

/// The largest difference in any channel, and where, outside `except`.
fn worst(a: &[u8], b: &[u8], except: Option<Rect>) -> (u8, (u32, u32)) {
    let mut found = (0, (0, 0));
    for (i, (x, y)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
        let at = ((i as u32) % W, (i as u32) / W);
        let inside = except.is_some_and(|r| {
            let (px, py) = (f64::from(at.0), f64::from(at.1));
            px + 1.0 > r.min.x.to_pt()
                && px < r.max.x.to_pt()
                && py + 1.0 > r.min.y.to_pt()
                && py < r.max.y.to_pt()
        });
        if inside {
            continue;
        }
        let d = x.iter().zip(y).map(|(p, q)| p.abs_diff(*q)).max().unwrap_or(0);
        if d > found.0 {
            found = (d, at);
        }
    }
    found
}

#[test]
fn a_frame_begun_from_the_kept_one_is_the_kept_one() {
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    let alone = whole(&mut device, &target, None);

    // Kept with the slide drawn, then a cross drawn over it and read back --
    // which writes the target's own resolve, and must not touch the kept frame.
    device.clear(&target, BACKGROUND);
    draw(&mut device, &target, &slide());
    let kept = device.kept_for(&target).expect("somewhere to keep it");
    device.keep(&target, &kept).expect("keep");
    draw(&mut device, &target, &cross(60.0, 40.0));
    let _ = device.read_back(&target).expect("read back");

    device.resume(&target, &kept).expect("resume");
    let resumed = device.read_back(&target).expect("read back");
    assert_eq!(
        worst(&alone, &resumed, None),
        (0, (0, 0)),
        "nothing over it: the kept frame exactly"
    );
}

#[test]
fn a_cross_over_the_kept_frame_is_the_cross_over_the_slide() {
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");

    device.clear(&target, BACKGROUND);
    draw(&mut device, &target, &slide());
    let kept = device.kept_for(&target).expect("somewhere to keep it");
    device.keep(&target, &kept).expect("keep");

    // The cross moving across the ellipse's edge and the line, and past the
    // clip's fractional edge: each place against the frame drawn whole.
    for (x, y) in [(60.0, 40.0), (31.3, 62.6), (101.5, 49.5), (139.0, 20.0)] {
        let over = cross(x, y);
        let expected = whole(&mut device, &target, Some(&over));
        device.resume(&target, &kept).expect("resume");
        draw(&mut device, &target, &over);
        let got = device.read_back(&target).expect("read back");

        // Away from the cross -- where the one before it was included -- the
        // frame is the frame drawn whole, exactly.
        let reach = rect(x - 10.0, y - 10.0, 20.0, 20.0);
        let (outside, at) = worst(&expected, &got, Some(reach));
        assert_eq!(outside, 0, "at {at:?}, away from the cross at ({x}, {y})");
        // Along its edges, its samples meet the kept pixel rather than the
        // samples that made it: inside the multisample bound for a pixel two
        // edges cross -- the cross's and the slide's -- which is twice 255/8.
        // Measured: 27 and 54 where the cross meets the ellipse and the line.
        let (anywhere, at) = worst(&expected, &got, None);
        assert!(anywhere <= 64, "{anywhere} at {at:?}, the cross at ({x}, {y})");
    }
}

#[test]
fn a_kept_frame_of_another_size_is_refused() {
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a target");
    let other = device.render_target(W / 2, H).expect("another");
    let kept = device.kept_for(&other).expect("somewhere to keep it");
    assert!(device.keep(&target, &kept).is_err(), "kept into a frame of another size");
    assert!(device.resume(&target, &kept).is_err(), "begun from a frame of another size");
}
