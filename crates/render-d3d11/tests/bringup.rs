//! Does the COM transcription actually work against a driver?
//!
//! ADR-0004 flagged vtable ordering as this crate's central risk: a
//! mis-transcribed slot is not a compile error and usually not a crash, but a
//! call to whatever function sits at the index you meant, with the arguments of
//! the one you intended. These tests are the mitigation.
//!
//! They run headless — no window, no swapchain, no message pump — because that
//! is what makes them ordinary assertions. `docs/architecture/render-d3d11.md`
//! has why that is the right shape for the long run too: ADR-0004's plan for
//! validating this backend is to execute one `RenderList` on both backends and
//! diff the pixels, and reading a GPU frame back into memory is that
//! comparison's other half.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Contour, FillRule};
use stage_render_d3d11::{Device, DeviceError, Driver};

/// A device, or a reason there is none.
///
/// **The split here is the whole point, and getting it wrong once made every
/// test in this file pass against a deliberately broken vtable.** The first
/// version skipped on any error. A mis-transcribed slot was caught by the
/// self-test exactly as designed, the harness read that as "no GPU here", and
/// five tests reported ok.
///
/// So: [`DeviceError::Unavailable`] is a fact about the machine and is the only
/// thing that may skip. [`DeviceError::Vtable`] is a defect in this crate and
/// **panics**, because a test that skips prints nothing an eye catches. Same
/// split as `stage_testkit::figure`.
fn device() -> Option<Device> {
    match Device::new() {
        Ok(device) => Some(device),
        Err(error @ DeviceError::Vtable { .. }) => {
            panic!("{error}");
        }
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            None
        }
    }
}

#[test]
fn a_broken_vtable_is_a_failure_rather_than_a_skip() {
    // The guard on the guard. Every other test in this file calls `device()`,
    // and if that helper ever goes back to skipping on a `Vtable` error, all of
    // them go green against a broken transcription -- which is what happened.
    // Asserting the *shape* of the two errors is the cheapest way to keep the
    // distinction from being flattened back into one.
    let unavailable = DeviceError::Unavailable(stage_render_d3d11::Error::new("x", -1));
    let vtable = DeviceError::Vtable { expected: 0xb100, reported: 0x20 };
    assert!(matches!(unavailable, DeviceError::Unavailable(_)), "a skippable error exists");
    assert!(matches!(vtable, DeviceError::Vtable { .. }), "an unskippable one exists too");
    // And the unskippable one has to say what to do about it, because whoever
    // reads it will be looking at a table of 115 function pointers.
    let message = vtable.to_string();
    assert!(message.contains("ID3D11DeviceVtbl"), "names the table: {message}");
    assert!(message.contains("out of order"), "names the cause: {message}");
}

#[test]
fn a_device_reports_a_feature_level_that_was_asked_for() {
    let Some(device) = device() else { return };
    // `Device::new` already ran this as a self-test and would have refused to
    // return; asserting it here is what makes the check visible as a test
    // rather than only as a failure mode.
    let level = device.feature_level();
    assert!(
        level == 0xb000 || level == 0xb100,
        "GetFeatureLevel returned {level:#06x}, which is not a level this project asked for. \
         The likely cause is not the driver: it is a slot missing or misordered above slot 38 \
         of ID3D11DeviceVtbl, which would hand back a different function entirely."
    );
    println!("{:?} device at feature level {level:#06x}", device.driver());
}

#[test]
fn clearing_a_target_puts_that_colour_in_memory() {
    // The real vtable test. Seven slots across three interfaces have to be
    // right for this to pass -- CreateTexture2D, CreateRenderTargetView,
    // OMSetRenderTargets, ClearRenderTargetView, CopyResource, Map, Unmap --
    // and a mis-transcribed one cannot produce the right colour by accident.
    let Some(mut device) = device() else { return };
    let target = device.render_target(64, 48).expect("create a render target");
    assert_eq!(target.size(), (64, 48));

    // Not grey, not a power of two, and four different channels: a colour that
    // could be produced by a mistake is no evidence.
    let wanted = [0.25_f32, 0.5, 0.75, 1.0];
    device.clear(&target, wanted);

    let pixels = device.read_back(&target).expect("read the target back");
    assert_eq!(pixels.len(), 64 * 48 * 4, "tightly packed RGBA, whatever the driver's row pitch");

    // UNORM quantisation is the only difference allowed: 0.25 * 255 = 63.75,
    // and a driver may round or truncate.
    let expected: Vec<u8> = wanted.iter().map(|c| (c * 255.0).round() as u8).collect();
    for (index, chunk) in pixels.as_chunks::<4>().0.iter().enumerate() {
        for channel in 0..4 {
            let difference = i32::from(chunk[channel]).abs_diff(i32::from(expected[channel]));
            assert!(
                difference <= 1,
                "pixel {index} channel {channel} is {}, expected about {} (whole pixel {chunk:?})",
                chunk[channel],
                expected[channel],
            );
        }
    }
}

#[test]
fn the_last_row_is_read_as_well_as_the_first() {
    // A driver's row pitch is not width times four, and copying the mapped
    // block as one slice gives a sheared image that still passes a test which
    // only looks at pixel zero. This asserts the corners specifically.
    let Some(mut device) = device() else { return };
    // Deliberately not a multiple of the 256-byte alignment a driver is likely
    // to pick, so that pitch and width genuinely differ.
    let (width, height) = (37_u32, 19_u32);
    let target = device.render_target(width, height).expect("create a render target");
    device.clear(&target, [1.0, 0.0, 0.0, 1.0]);

    let pixels = device.read_back(&target).expect("read the target back");
    let last = (height as usize - 1) * width as usize * 4;
    assert_eq!(&pixels[0..4], &[255, 0, 0, 255], "first pixel");
    assert_eq!(&pixels[last..last + 4], &[255, 0, 0, 255], "first pixel of the last row");
    let end = pixels.len() - 4;
    assert_eq!(&pixels[end..], &[255, 0, 0, 255], "last pixel");
}

#[test]
fn a_second_device_can_be_created_after_the_first_is_dropped() {
    // Nothing exotic: this is the test that a `ComPtr` releases rather than
    // leaks, and that releasing does not release something twice. A
    // double-release usually shows up as a crash right here.
    let Some(first) = device() else { return };
    let level = first.feature_level();
    drop(first);
    let second = Device::new().expect("a second device after the first was dropped");
    assert_eq!(second.feature_level(), level);
}

#[test]
fn warp_is_available_as_a_fallback() {
    // `Device::new` falls back to WARP, so this asserts the thing that fallback
    // depends on rather than trusting it. It also means the tests above have a
    // known-good path on a machine with no GPU.
    match Device::with_driver(Driver::Warp) {
        Ok(device) => assert_eq!(device.driver(), Driver::Warp),
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => stage_testkit::skip(format!("{error}")),
    }
}

/// A rectangle as a closed contour in device pixels.
///
/// Contours rather than triangles, because filling is stencil-then-cover now:
/// the caller hands over an outline and the backend works out the triangles.
fn quad((x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> Vec<Contour> {
    vec![Contour { points: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]], closed: true }]
}

#[test]
fn the_gpu_draws_a_rectangle_where_it_was_asked_to() {
    // The pipeline test. Twelve more slots across two interfaces have to be
    // right for this -- D3DCompile, CreateVertexShader, CreatePixelShader,
    // CreateInputLayout, CreateRasterizerState, CreateBuffer, IASetInputLayout,
    // IASetPrimitiveTopology, IASetVertexBuffers, VSSetShader, PSSetShader,
    // RSSetState, Draw -- and so do the HLSL semantics, the input layout
    // offsets and the clip-space conversion.
    let Some(mut device) = device() else { return };
    let size = (64_u32, 64_u32);
    let target = device.render_target(size.0, size.1).expect("create a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);

    // Deliberately off-centre and not square, so that a transposed or flipped
    // coordinate conversion cannot pass. It covers x in 8..24 and y in 40..56:
    // left of centre and *below* it.
    let green = [0.0, 1.0, 0.0, 1.0];
    device
        .fill(&target, &quad((8.0, 40.0), (24.0, 56.0)), FillRule::NonZero, green, None)
        .expect("fill");

    let pixels = device.read_back(&target).expect("read back");
    let at = |x: u32, y: u32| {
        let i = (y as usize * size.0 as usize + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };

    assert_eq!(at(16, 48), [0, 255, 0, 255], "the middle of the rectangle");
    assert_eq!(at(9, 41), [0, 255, 0, 255], "just inside its top-left corner");
    assert_eq!(at(23, 55), [0, 255, 0, 255], "just inside its bottom-right corner");

    assert_eq!(at(16, 16), [0, 0, 0, 255], "mirrored vertically: y is not flipped");
    assert_eq!(at(48, 48), [0, 0, 0, 255], "mirrored horizontally");
    assert_eq!(at(48, 16), [0, 0, 0, 255], "the opposite corner of the target");
    assert_eq!(at(16, 39), [0, 0, 0, 255], "one row above the rectangle");
    assert_eq!(at(7, 48), [0, 0, 0, 255], "one column left of it");
}

#[test]
fn a_draw_leaves_the_rest_of_the_target_alone() {
    // A rectangle covering a known fraction of the target, counted rather than
    // sampled: a shader that writes every pixel, or a viewport that scales
    // wrongly, passes the corner checks above and fails this.
    let Some(mut device) = device() else { return };
    let size = (40_u32, 20_u32);
    let target = device.render_target(size.0, size.1).expect("create a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    device
        .fill(&target, &quad((10.0, 5.0), (30.0, 15.0)), FillRule::NonZero, [1.0; 4], None)
        .expect("fill");

    let pixels = device.read_back(&target).expect("read back");
    let white = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
    // 20 by 10 pixels, on integer boundaries, so the count is exact rather than
    // approximate -- there is no partial coverage to argue about.
    assert_eq!(white, 200, "a 20x10 rectangle in a 40x20 target");
}

#[test]
fn an_empty_path_draws_nothing_rather_than_failing() {
    // A caller building geometry in a loop should not be panicked at for an
    // empty slide, nor for a degenerate contour that encloses no area.
    let Some(mut device) = device() else { return };
    let target = device.render_target(8, 8).expect("create a render target");
    device.clear(&target, [0.0, 0.0, 1.0, 1.0]);
    device
        .fill(&target, &[], FillRule::NonZero, [1.0; 4], None)
        .expect("an empty fill is not an error");
    let sliver = vec![Contour { points: vec![[1.0, 1.0], [5.0, 1.0]], closed: true }];
    device.fill(&target, &sliver, FillRule::NonZero, [1.0; 4], None).expect("a two-point contour");

    let pixels = device.read_back(&target).expect("read back");
    assert!(
        pixels.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 255, 255]),
        "the clear survived intact"
    );
}

#[test]
fn a_non_convex_path_is_filled_correctly() {
    // What the stencil passes buy over handing triangles to the rasterizer. An
    // L-shape drawn as a fan folds back on itself, and the fold has to cancel
    // in the winding count rather than paint the notch.
    let Some(mut device) = device() else { return };
    let size = (32_u32, 32_u32);
    let target = device.render_target(size.0, size.1).expect("create a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);

    let l_shape = vec![Contour {
        points: vec![
            [4.0, 4.0],
            [28.0, 4.0],
            [28.0, 12.0],
            [12.0, 12.0],
            [12.0, 28.0],
            [4.0, 28.0],
        ],
        closed: true,
    }];
    device.fill(&target, &l_shape, FillRule::NonZero, [1.0, 1.0, 1.0, 1.0], None).expect("fill");

    let pixels = device.read_back(&target).expect("read back");
    let at = |x: u32, y: u32| pixels[(y as usize * size.0 as usize + x as usize) * 4];
    assert_eq!(at(20, 8), 255, "the arm of the L");
    assert_eq!(at(8, 20), 255, "the leg of the L");
    assert_eq!(at(8, 8), 255, "the corner where they meet");
    assert_eq!(at(20, 20), 0, "the notch, which a naive triangle fan would fill");
    assert_eq!(at(2, 2), 0, "outside it entirely");

    // 24x8 arm plus 8x16 leg, sharing an 8x8 corner already counted in the arm.
    let filled = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
    assert_eq!(filled, 24 * 8 + 8 * 16, "the exact area of the L");
}

#[test]
fn the_even_odd_rule_leaves_a_hole_where_nonzero_does_not() {
    // The two fill rules differ only where contours overlap, and the reference
    // pie-chart SVGs depend on even-odd. Two nested squares wound the same way:
    // nonzero fills both, even-odd leaves the inner one empty.
    let Some(mut device) = device() else { return };
    let size = (32_u32, 32_u32);
    let target = device.render_target(size.0, size.1).expect("create a render target");
    let rings = vec![
        Contour { points: vec![[4.0, 4.0], [28.0, 4.0], [28.0, 28.0], [4.0, 28.0]], closed: true },
        Contour {
            points: vec![[12.0, 12.0], [20.0, 12.0], [20.0, 20.0], [12.0, 20.0]],
            closed: true,
        },
    ];
    let white = [1.0, 1.0, 1.0, 1.0];

    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    device.fill(&target, &rings, FillRule::NonZero, white, None).expect("fill");
    let solid = device.read_back(&target).expect("read back");

    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    device.fill(&target, &rings, FillRule::EvenOdd, white, None).expect("fill");
    let holed = device.read_back(&target).expect("read back");

    let centre = (16 * size.0 as usize + 16) * 4;
    assert_eq!(solid[centre], 255, "nonzero fills the inner square");
    assert_eq!(holed[centre], 0, "even-odd leaves it as a hole");

    let solid_area = solid.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
    let holed_area = holed.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
    assert_eq!(solid_area, 24 * 24, "the whole outer square");
    assert_eq!(holed_area, 24 * 24 - 8 * 8, "the outer square less the inner one");
}

#[test]
fn one_fill_does_not_leave_stencil_behind_for_the_next() {
    // The cover pass zeroes the stencil as it passes, which is what makes a
    // clear-once-per-target scheme correct. If it did not, the second fill here
    // would paint the first one's area too.
    let Some(mut device) = device() else { return };
    let size = (32_u32, 16_u32);
    let target = device.render_target(size.0, size.1).expect("create a render target");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    device
        .fill(&target, &quad((0.0, 0.0), (8.0, 8.0)), FillRule::NonZero, [1.0; 4], None)
        .expect("one");
    device
        .fill(&target, &quad((16.0, 0.0), (24.0, 8.0)), FillRule::NonZero, [1.0; 4], None)
        .expect("two");

    let pixels = device.read_back(&target).expect("read back");
    let filled = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
    assert_eq!(filled, 2 * 8 * 8, "two squares and nothing between them");
}

#[test]
fn uploaded_images_are_held_and_then_evicted() {
    // Three properties an untested cache gets wrong quietly: it holds what it
    // uploaded, it stays inside its budget, and what it keeps is what was used
    // most recently.
    use stage_core::{Abs, Size};
    use stage_render::TextureCache;

    let Some(mut device) = device() else { return };
    // Drawn at their native size, so `level_for_transform` picks level 0 and
    // `each` is the size this test thinks it is. Drawing a 128-pixel texture
    // into 64 device pixels correctly selects level 1, which is a quarter the
    // bytes -- and made the first version of this test wrong about the cache
    // rather than the cache wrong about anything.
    let side = 128u32;
    let target = device.render_target(side, side).expect("a render target");
    let each = (side * side * 4) as usize;
    device.set_upload_budget(each * 2 + 1);

    let mut ids = Vec::new();
    let mut textures = TextureCache::new();
    for i in 1..=4u32 {
        let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(i).expect("nonzero"));
        let pixels = vec![u8::try_from(i * 40).unwrap_or(255); (side * side * 4) as usize];
        textures.insert_rgba8(id, side, side, &pixels).expect("a texture");
        ids.push(id);
    }

    let draw = |device: &mut stage_render_d3d11::Device, id| {
        let mut scene = stage_scene::Scene::new();
        scene.add_image(
            None,
            stage_scene::Image::new(id, Size::new(Abs::pt(128.0), Abs::pt(128.0))),
        );
        let frame = stage_render::scene_render::Frame::new(&textures);
        let mut list = stage_render::RenderList::new();
        stage_render::scene_render::record(
            &scene,
            stage_core::Transform::IDENTITY,
            &frame,
            &mut list,
        );
        let stats = stage_render_d3d11::execute(device, &target, &list, &frame).expect("execute");
        assert_eq!(stats.images_drawn, 1, "the image must actually draw, or nothing is cached");
    };

    draw(&mut device, ids[0]);
    let one = device.uploaded_bytes();
    assert!(one >= each, "an upload is held: {one} bytes");

    draw(&mut device, ids[0]);
    assert_eq!(device.uploaded_bytes(), one, "drawing the same image twice uploads once");

    for id in &ids[1..] {
        draw(&mut device, *id);
    }
    assert!(
        device.uploaded_bytes() <= each * 2 + 1,
        "the budget was exceeded: {} bytes",
        device.uploaded_bytes()
    );
    assert!(device.uploaded_bytes() >= each, "everything was evicted, which is thrashing");

    // The most recent survives; the first, used longest ago, does not.
    let before = device.uploaded_bytes();
    draw(&mut device, ids[3]);
    assert_eq!(
        device.uploaded_bytes(),
        before,
        "the most recent image was evicted and re-uploaded"
    );
}

#[test]
fn a_film_does_not_fill_the_card_with_frames_it_has_finished_with() {
    // A film puts a new texture under one resource every frame, and each has
    // an identity of its own -- it must, or last frame's upload would be served
    // for this one. But the cache knew *only* identities, so it could not tell
    // that the last frame was dead and kept it until the byte budget pushed it
    // out. A second of 1080p filled the default budget; after that every
    // upload was an eviction, which is the signature the overlay reports as
    // "the figures do not fit" -- of a deck with one video in it.
    use stage_core::{Abs, Size};
    use stage_render::TextureCache;

    let Some(mut device) = device() else { return };
    let side = 64u32;
    let each = (side * side * 4) as usize;
    let target = device.render_target(side, side).expect("a render target");
    // Room for four frames, so that forty of them would have to evict.
    device.set_upload_budget(each * 4);

    let film = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    let still = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(2).expect("nonzero"));
    let mut textures = TextureCache::new();
    textures.insert_rgba8(still, side, side, &vec![90; each]).expect("a figure");

    let mut scene = stage_scene::Scene::new();
    for id in [still, film] {
        scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(64.0), Abs::pt(64.0))));
    }

    for shade in 0..40u8 {
        // Opaque, so the pixel read back at the end is this frame and nothing
        // of the figure under it.
        let pixels: Vec<u8> = std::iter::repeat_n([shade * 6, shade * 6, shade * 6, 255], each / 4)
            .flatten()
            .collect();
        textures.insert_rgba8(film, side, side, &pixels).expect("a frame");
        let frame = stage_render::scene_render::Frame::new(&textures);
        let mut list = stage_render::RenderList::new();
        stage_render::scene_render::record(
            &scene,
            stage_core::Transform::IDENTITY,
            &frame,
            &mut list,
        );
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        let stats = stage_render_d3d11::execute(&mut device, &target, &list, &frame).expect("draw");
        assert_eq!(stats.images_drawn, 2);
    }

    // The figure, the frame that is showing, and the texture the next frame
    // will be written into.
    assert_eq!(device.uploaded_bytes(), each * 3, "the figure and the film's two textures");
    assert_eq!(device.evictions(), 0, "nothing was pushed out: the film fits, and always did");
    assert_eq!(device.retirements(), 39, "each frame took the last one's place");
    // And took the storage of the frame before the one it replaced, from the
    // fourth frame on: the first is made unchangeable, as a figure is, and the
    // second and third writable, to be written into in turn by every frame
    // after them rather than a texture being made for each.
    assert_eq!(device.refills(), 37, "every frame after the third went round two textures");

    // And the frame on the card is the one the cache holds, not a survivor.
    let pixels = device.read_back(&target).expect("read back");
    assert_eq!(pixels[0], 39 * 6);
}

#[test]
fn a_film_written_into_the_last_frames_texture_shows_each_frame_whole() {
    // A refill discards what the texture held: every row of the new frame must
    // land, at whatever pitch the driver maps it with, including a width whose
    // rows are not a multiple of anything a driver likes.
    use stage_core::{Abs, Size};
    use stage_render::TextureCache;

    let Some(mut device) = device() else { return };
    let (width, height) = (37u32, 23u32);
    let target = device.render_target(width, height).expect("a render target");
    let film = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    let mut textures = TextureCache::new();
    let mut scene = stage_scene::Scene::new();
    scene.add_image(
        None,
        stage_scene::Image::new(
            film,
            Size::new(Abs::pt(f64::from(width)), Abs::pt(f64::from(height))),
        ),
    );
    for frame in 0..4u8 {
        // Each pixel says where it is and which frame it belongs to.
        let pixels: std::sync::Arc<Vec<u8>> = std::sync::Arc::new(
            (0..height)
                .flat_map(|y| (0..width).map(move |x| [x as u8 * 6, y as u8 * 10, frame * 60, 255]))
                .flatten()
                .collect(),
        );
        textures.insert_shared_rgba8(film, width, height, &pixels, true).expect("a frame");
        let drawn = stage_render::scene_render::Frame::new(&textures);
        let mut list = stage_render::RenderList::new();
        stage_render::scene_render::record(
            &scene,
            stage_core::Transform::IDENTITY,
            &drawn,
            &mut list,
        );
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        stage_render_d3d11::execute(&mut device, &target, &list, &drawn).expect("draw");
        let back = device.read_back(&target).expect("read back");
        assert_eq!(back, *pixels, "frame {frame} is on the card exactly as it was decoded");
    }
    assert_eq!(device.refills(), 1, "the fourth frame was written into the second's texture");
}
