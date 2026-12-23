//! Presenting to a real window.
//!
//! The one part of this backend that needs an `HWND`, and the reason it came
//! last. Everything under it was proved headlessly.
//!
//! These tests open a real window, which makes them different in kind from the
//! rest: a machine with no interactive desktop cannot run them, and they say so
//! and skip. What they do **not** do is skip on a D3D11 fault — that split is
//! the one `DeviceError` exists for, and it is the same split every other test
//! file here makes.
//!
//! Everything up to the flip is checked by reading pixels back. The flip itself
//! is checked only by its `HRESULT`, which is all that can be checked without
//! capturing the screen — and a flip that fails does return one rather than
//! quietly showing the wrong thing.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_platform::{Window, WindowConfig};
use stage_render_d3d11::{DetachedWindow, DeviceError, Presenter};

const W: u32 = 320;
const H: u32 = 180;

/// Runs `body` with a presenter on a fresh window, or skips.
///
/// A callback rather than a returned pair, because a `Presenter` borrows the
/// window it presents to: returning both would be returning a struct that
/// borrows its own neighbour, which Rust rightly does not allow. The borrow is
/// the point — it is what makes `Presenter::for_window` safe.
fn with_presenter(title: &str, body: impl FnOnce(&mut Presenter)) {
    let config =
        WindowConfig { title: title.to_string(), width: W, height: H, ..WindowConfig::default() };
    let window = match Window::new(&config) {
        Ok(window) => window,
        Err(error) => {
            stage_testkit::skip(format!("no window on this machine ({error})"));
            return;
        }
    };
    match Presenter::for_window(&window, W, H, None) {
        Ok(mut presenter) => body(&mut presenter),
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => stage_testkit::skip(format!("{error}")),
    }
}

#[test]
fn a_talk_presents_on_the_card_that_was_chosen() {
    // The path a talk actually takes, and the one where a wrong choice costs
    // something: a swapchain is created together with the device, so the card
    // it presents from is fixed at that moment. The window may well be on a
    // *different* adapter's display -- on this machine the integrated part
    // drives one -- and DXGI is expected to carry the frame across. That it
    // does is worth asserting rather than assuming, because the symptom of it
    // not working is a talk that will not open.
    use stage_render_d3d11::adapter;

    let Ok(found) = adapter::adapters() else {
        stage_testkit::skip("no DXGI here");
        return;
    };
    let Some(&best) = adapter::preference(&found).first() else {
        stage_testkit::skip("nothing but software adapters");
        return;
    };
    with_presenter("stage: adapter", |presenter| {
        let on = presenter.device().adapter().expect("a hardware device exposes DXGI");
        // The plan for a swapchain knows which display the window is on, and
        // the listing's `preference` does not; they agree wherever the card
        // driving that display is also the one `preference` puts first,
        // which is every machine this has run on. Where they differ, the
        // swapchain's choice is the right one, and it must at least be a
        // card that drives the window's display.
        let drives = presenter.device().drives_the_window();
        if on.luid != found[best].luid {
            assert_eq!(
                drives,
                Some(true),
                "presenting on {on} rather than {}, which is only right if it drives the                  window's display",
                found[best]
            );
        }
        assert_ne!(
            drives,
            Some(false),
            "presenting on {on}, which does not drive the display the window is on"
        );
        println!("  swapchain on {on}; drives the window's display: {drives:?}");
    });
}

/// Clears the offscreen target and checks the colour actually arrived.
fn clear_and_check(presenter: &mut Presenter, colour: [f32; 4]) {
    let expected: Vec<u8> = colour.iter().map(|c| (c * 255.0).round() as u8).collect();
    presenter.clear(colour);
    let pixels = presenter.read_back().expect("read the frame back");
    let (width, height) = presenter.size();
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    for (index, channel) in pixels.iter().take(4).enumerate() {
        assert!(
            channel.abs_diff(expected[index]) <= 1,
            "channel {index} is {channel}, expected about {}",
            expected[index]
        );
    }
}

#[test]
fn a_swapchain_can_be_made_on_a_window() {
    with_presenter("stage: swapchain", |presenter| {
        assert_eq!(presenter.size(), (W, H));
        assert_eq!(
            presenter.target().size(),
            (W, H),
            "the offscreen target matches the back buffer"
        );
        assert!(presenter.target().samples() >= 1);
    });
}

#[test]
fn a_frame_reaches_the_back_buffer_and_presents() {
    with_presenter("stage: present", |presenter| {
        // Four different channels, so a swizzle cannot pass.
        clear_and_check(presenter, [0.25, 0.5, 0.75, 1.0]);
        presenter.present(false).expect("present");

        // Again, because a swapchain that presents once and then faults is a
        // real failure mode: the flip model rotates buffers, so the second
        // present writes into a different one.
        clear_and_check(presenter, [1.0, 0.0, 0.0, 1.0]);
        presenter.present(false).expect("a second present");
    });
}

#[test]
fn a_swapchain_resizes() {
    with_presenter("stage: resize", |presenter| {
        presenter.resize(W, H).expect("a resize that is not one");
        assert_eq!(presenter.size(), (W, H), "resizing to the same size changes nothing");

        presenter.resize(200, 120).expect("resize");
        assert_eq!(presenter.size(), (200, 120));
        assert_eq!(presenter.target().size(), (200, 120), "the offscreen target followed");

        // And it still presents, which is what breaks if a reference to the old
        // back buffer had been held across `ResizeBuffers`.
        clear_and_check(presenter, [0.0, 1.0, 0.0, 1.0]);
        presenter.present(false).expect("present after a resize");
    });
}

#[test]
fn a_scene_can_be_drawn_and_presented() {
    // The whole path a presentation would take: record, execute into the
    // offscreen target, present. Nothing here is new — it is the same
    // `execute` every other test uses — and that is the point: presenting did
    // not need a second way to draw.
    use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
    use stage_render::{RenderList, TextureCache, scene_render};
    use stage_scene::{Scene, Shape};

    let mut scene = Scene::new();
    scene.add_shape(
        None,
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(Abs::pt(40.0), Abs::pt(30.0)),
                Size::new(Abs::pt(120.0), Abs::pt(80.0)),
            )),
            Paint::solid(Color::rgb(0, 200, 255)),
        ),
    );

    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

    with_presenter("stage: scene", |presenter| {
        presenter.clear([0.0, 0.0, 0.0, 1.0]);
        let drawn = presenter.execute(&list, &frame).expect("execute");
        assert!(drawn.complete(), "{drawn:?}");
        assert_eq!(drawn.shapes_drawn, 1);

        let pixels = presenter.read_back().expect("read back");
        let at = |x: u32, y: u32| {
            let i = (y as usize * W as usize + x as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        assert_eq!(at(100, 70), [0, 200, 255], "inside the rectangle");
        assert_eq!(at(10, 10), [0, 0, 0], "outside it");

        presenter.present(true).expect("present with vsync");
    });
}

#[test]
fn alt_enter_is_left_to_the_runtime() {
    // `D3D11CreateDeviceAndSwapChain` associates the window with DXGI's own
    // Alt+Enter handling on the way out, and on a hybrid laptop whose
    // discrete card has no outputs that is a mode switch onto a display the
    // swapchain does not drive. The presenter remakes the association with
    // `DXGI_MWA_NO_ALT_ENTER` the moment the swapchain exists, through the
    // factory reached by `GetParent` -- three vtable slots and an interface
    // identifier that are only right if this passes.
    with_presenter("stage: alt-enter", |presenter| {
        assert_eq!(
            presenter.association_error().map(ToString::to_string),
            None,
            "DXGI is still watching the window for Alt+Enter"
        );
        // And the swapchain is none the worse for it.
        clear_and_check(presenter, [1.0, 0.0, 1.0, 1.0]);
        presenter.present(false).expect("present after the association was remade");
    });
}

#[test]
fn one_frame_at_most_waits_for_the_display() {
    // DXGI lets three presented frames queue by default, and a frame loop
    // that redraws on every movement of the mouse fills that queue: the cross
    // a joined plot draws at the pointer's place then trails the pointer by
    // three frames more than it need. The presenter asks for one, through
    // `IDXGIDevice1` -- an interface identifier and two vtable slots that are
    // only right if the driver reads back what was set.
    with_presenter("stage: frame latency", |presenter| {
        assert_eq!(presenter.latency_error().map(ToString::to_string), None);
        assert_eq!(presenter.device().queued_at_most().expect("the latency"), 1);
        clear_and_check(presenter, [0.0, 1.0, 0.5, 1.0]);
        presenter.present(true).expect("present with vsync, one frame deep");
    });
}

#[test]
fn a_swapchain_and_its_target_stay_the_same_size_through_many_resizes() {
    // The offscreen target is resolved into the back buffer on every present,
    // and `ResolveSubresource` silently does nothing for a size mismatch --
    // so the two disagreeing is a window that stops changing, not an error.
    // A drag-resize is a new size a frame; this is a short one.
    with_presenter("stage: resizes", |presenter| {
        for (width, height) in [(200, 120), (330, 190), (128, 96), (W, H), (401, 223)] {
            presenter.resize(width, height).expect("resize");
            assert_eq!(presenter.size(), (width, height));
            assert_eq!(presenter.target().size(), (width, height), "the target followed");
            clear_and_check(presenter, [0.0, 0.5, 1.0, 1.0]);
            presenter.present(false).expect("present after a resize");
        }
    });
}

/// A minimised window reports 0x0, and a swapchain cannot be made at that size.
///
/// `stage_platform::event` no longer reports a minimise as a resize at all, so
/// this should not arrive any more — but `Presenter::resize` is documented as
/// cheap to call every frame with the window's current client size, and a
/// client size really can be zero. The clamp is what makes that promise true,
/// and the frame after it must still present.
#[test]
fn resizing_to_nothing_clamps_and_still_presents() {
    with_presenter("stage: minimised", |presenter| {
        presenter.resize(0, 0).expect("a resize to nothing");
        assert_eq!(presenter.size(), (1, 1), "a zero-size swapchain");
        assert_eq!(presenter.target().size(), (1, 1), "and a zero-size target");

        clear_and_check(presenter, [0.0, 1.0, 1.0, 1.0]);
        presenter.present(false).expect("present at one pixel");

        // And back, because a minimise is followed by a restore.
        presenter.resize(W, H).expect("resize back");
        assert_eq!(presenter.size(), (W, H));
        clear_and_check(presenter, [1.0, 1.0, 0.0, 1.0]);
        presenter.present(false).expect("present after the restore");
    });
}

/// A presenter whose window has gone fails rather than faults.
///
/// The whole contract of [`Presenter::for_detached`]: a window handle is an
/// index the system validates, not a pointer this code dereferences, so a
/// presenter that outlives its window can only *fail*. That is what lets the
/// frame loop's guard hold one on a thread that cannot hold a `&Window` — and
/// it is an argument rather than a type-system guarantee, which is exactly the
/// kind of claim that should be checked rather than believed.
#[test]
fn a_detached_presenter_whose_window_is_gone_returns_errors() {
    let config = WindowConfig {
        title: "stage: detached".into(),
        width: W,
        height: H,
        ..WindowConfig::default()
    };
    let mut window = match Window::new(&config) {
        Ok(window) => window,
        Err(error) => {
            stage_testkit::skip(format!("no window on this machine ({error})"));
            return;
        }
    };
    let handle = DetachedWindow::of(&window);
    let mut presenter = match Presenter::for_detached(handle, W, H, None) {
        Ok(presenter) => presenter,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            return;
        }
    };
    // It works while the window is there.
    presenter.clear([0.0, 0.0, 0.0, 1.0]);
    presenter.present(false).expect("present while the window is alive");

    window.close();
    drop(window);

    // Now neither call may fault, and both must say so. `resize` must be a
    // *different* size or it returns early having done nothing.
    let resized = presenter.resize(W / 2, H / 2);
    let presented = presenter.present(false);
    assert!(
        resized.is_err() || presented.is_err(),
        "a presenter whose window is gone reported success from both resize and present"
    );
    println!("  resize: {resized:?}");
    println!("  present: {presented:?}");
}

/// Presenting to a window costs a refresh, not a second.
///
/// The assertion this file was missing. On 8 September 2026 the adapter policy
/// chose a card that drove no display, every present crossed to the adapter
/// that did at **two seconds a frame**, and a talk froze -- while
/// `a_talk_presents_on_the_card_that_was_chosen` passed, because it asserts
/// where the swapchain landed and never how long a present took. Ten vsync'd
/// presents are a sixth of a second at 60 Hz; a second is the bound, generous
/// enough for a 24 Hz display and a slow first frame, and forty times too
/// small for the failure this catches.
#[test]
fn ten_presents_take_well_under_a_second() {
    with_presenter("present timing", |presenter| {
        // The first present pays for whatever the driver defers to first use.
        presenter.clear([0.0, 0.0, 0.0, 1.0]);
        presenter.present(true).expect("first present");
        let started = std::time::Instant::now();
        for i in 0..10 {
            presenter.clear([i as f32 / 10.0, 0.2, 0.5, 1.0]);
            presenter.present(true).expect("present");
        }
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_secs(1),
            "ten presents took {took:?}: the swapchain is presenting through another adapter, \
             or the display is not refreshing. See ADR-0020."
        );
    });
}

/// A frame can be held on the display for more than one refresh, and the
/// display says which present it last showed.
///
/// What a film's beat stands on (`stage_runtime::pace`): `present_after(2)`
/// is a sync interval of two, and the frame statistics are how a film's log
/// knows when its pictures went up. A window that nothing composes may have
/// no statistics to give, so their absence is not a failure here; their
/// numbers disagreeing with the count of presents is.
#[test]
fn a_frame_can_be_held_for_two_refreshes_and_the_display_says_when_it_went_up() {
    with_presenter("stage: refreshes", |presenter| {
        presenter.time_frames().expect("the card's clock");
        let mut shown = None;
        for i in 0..12 {
            presenter.clear([i as f32 / 12.0, 0.4, 0.6, 1.0]);
            presenter.present_after(2).expect("a present held for two refreshes");
            shown = presenter.shown().or(shown);
        }
        let presents = presenter.presents().expect("a count of presents");
        assert!(presents >= 12, "{presents} presents counted after twelve");
        if let Some(shown) = shown {
            assert!(shown.present <= presents, "{shown:?} is a present not yet made");
            assert!(shown.refresh <= shown.sampled, "{shown:?} went up after it was sampled");
        }
        if let Some(ms) = presenter.frame_time() {
            assert!(ms.is_finite() && ms >= 0.0, "the card took {ms} ms");
        }
    });
}

/// A scene of the page and one picture laid on whole pixels: a film filling
/// the window, the case the plain target exists for.
fn film_scene(at: (f64, f64)) -> (stage_scene::Scene, stage_render::TextureCache) {
    use stage_core::{Abs, Color, Paint, Path, Point, Rect, ResourceId, Size};
    use stage_render::TextureCache;
    use stage_scene::{Image, Scene, Shape};

    let film = ResourceId::from_raw(std::num::NonZeroU32::new(7).expect("nonzero"));
    // Every pixel different, so a picture drawn a pixel out of place, or
    // filtered where it should not be, cannot match.
    let pixels: Vec<u8> = (0..W * H)
        .flat_map(|i| {
            let (x, y) = (i % W, i / W);
            [(x * 7 % 256) as u8, (y * 13 % 256) as u8, ((x + y) * 5 % 256) as u8, 255]
        })
        .collect();
    let mut textures = TextureCache::new();
    textures.insert_rgba8(film, W, H, &pixels).expect("a picture");
    let mut scene = Scene::new();
    let page = Rect::from_origin_size(
        Point::new(Abs::pt(0.0), Abs::pt(0.0)),
        Size::new(Abs::pt(f64::from(W)), Abs::pt(f64::from(H))),
    );
    scene.add_shape(None, Shape::filled(Path::rect(page), Paint::solid(Color::rgb(10, 20, 30))));
    let image = scene
        .add_image(None, Image::new(film, Size::new(Abs::pt(f64::from(W)), Abs::pt(f64::from(H)))));
    scene.set_transform(image, stage_core::Transform::translate(Abs::pt(at.0), Abs::pt(at.1)));
    (scene, textures)
}

/// What a list comes to drawn the way every frame once was: into the
/// multisampled target, resolved.
fn multisampled(
    presenter: &mut Presenter,
    lists: &[&stage_render::RenderList<'_>],
    frame: &stage_render::scene_render::Frame<'_>,
) -> Vec<u8> {
    let device = presenter.device_mut();
    let target = device.render_target(W, H).expect("a target");
    assert!(target.samples() > 1, "this device multisamples");
    device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
    for list in lists {
        let drawn = stage_render_d3d11::execute(device, &target, list, frame).expect("execute");
        assert!(drawn.complete(), "{drawn:?}");
    }
    device.read_back(&target).expect("read back")
}

#[test]
fn a_picture_on_whole_pixels_is_drawn_without_multisampling_and_comes_out_the_same() {
    // A film filling the screen was drawn into eight samples a pixel, cleared
    // and resolved, for edges that fall between pixels and cut none. Drawn
    // plain it is one pass -- and must be the same bytes, because a pixel a
    // draw covers entirely is the same colour in every sample.
    use stage_render::{RenderList, scene_render};

    let (scene, textures) = film_scene((0.0, 0.0));
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, stage_core::Transform::IDENTITY, &frame, &mut list);

    with_presenter("stage: plain", |presenter| {
        presenter.clear([0.0, 0.0, 0.0, 1.0]);
        let drawn = presenter.execute(&list, &frame).expect("execute");
        assert!(drawn.complete(), "{drawn:?}");
        assert!(!presenter.multisampled(), "a picture on whole pixels needs no samples");
        let plain = presenter.read_back().expect("read back");
        presenter.present(true).expect("present the plain frame");
        assert_eq!(plain, multisampled(presenter, &[&list], &frame), "the same picture either way");
    });
}

#[test]
fn a_picture_part_way_across_a_pixel_or_anything_drawn_over_it_is_multisampled() {
    use stage_core::{Abs, Color, Paint, Path, Point, Size, Transform};
    use stage_render::{RenderList, scene_render};
    use stage_scene::{Scene, Shape};

    // Half a pixel in: its edges cross pixels, and only samples draw that.
    let (scene, textures) = film_scene((0.5, 0.0));
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
    assert!(stage_render_d3d11::needs_multisampling(&list, &frame, (W, H)));

    // On whole pixels, with a round shape drawn over it afterwards -- the
    // words `+` puts over a film for a few seconds. The frame begins plain and
    // moves to the samples when the shape comes, and comes out exactly as if
    // it had been multisampled throughout.
    let (scene, textures) = film_scene((0.0, 0.0));
    let frame = scene_render::Frame::new(&textures);
    let mut film = RenderList::new();
    scene_render::record(&scene, Transform::IDENTITY, &frame, &mut film);
    let mut over = Scene::new();
    over.add_shape(
        None,
        Shape::filled(
            Path::ellipse(
                Point::new(Abs::pt(100.3), Abs::pt(70.7)),
                Size::new(Abs::pt(40.0), Abs::pt(25.0)),
            ),
            Paint::solid(Color::rgb(250, 240, 0)),
        ),
    );
    let mut words = RenderList::new();
    scene_render::record(&over, Transform::IDENTITY, &frame, &mut words);

    with_presenter("stage: promoted", |presenter| {
        presenter.clear([0.0, 0.0, 0.0, 1.0]);
        presenter.execute(&film, &frame).expect("the film");
        assert!(!presenter.multisampled());
        presenter.execute(&words, &frame).expect("what is over it");
        assert!(presenter.multisampled(), "a curved edge needs samples");
        let promoted = presenter.read_back().expect("read back");
        presenter.present(true).expect("present");
        assert_eq!(promoted, multisampled(presenter, &[&film, &words], &frame));
    });
}
