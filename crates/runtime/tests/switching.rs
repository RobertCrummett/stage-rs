//! Switching backends is one line, and both draw the same picture.
//!
//! This is the test for the claim the whole D3D11 effort was for: that choosing
//! between the software renderer and the GPU is a choice, not a rewrite. It
//! drives both through `dyn Renderer` — the same calls in the same order — and
//! compares what comes out.
//!
//! A window is opened, because presenting needs one. That makes these different
//! in kind from the rest of the runtime's tests: a machine with no interactive
//! desktop skips them, and a machine with no GPU runs the software half.

// A real window and Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
use stage_platform::{Window, WindowConfig};
use stage_render::{TextureCache, scene_render};
use stage_runtime::renderer::{Drawn, Renderer};
use stage_runtime::{GpuRenderer, SoftwareRenderer};
use stage_scene::{Scene, Shape};

const W: u32 = 240;
const H: u32 = 160;

/// Held for the length of every test in this file: each makes a device and a
/// swapchain, and a driver asked for several at once from as many threads has
/// been seen to refuse one.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes the lock, surviving a panic in a test that held it before.
fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn window(title: &str) -> Option<Window> {
    let config =
        WindowConfig { title: title.to_string(), width: W, height: H, ..WindowConfig::default() };
    Window::new(&config)
        // A machine with no interactive desktop is a legitimate stand-down
        // (§37): `IsWindowVisible` cannot answer there. Routed through the
        // helper so it prints one recognisable line and can be counted.
        .inspect_err(|error| {
            stage_testkit::skip(format_args!("no window on this machine ({error})"))
        })
        .ok()
}

/// Shapes on whole pixels, so the two backends must agree **exactly**.
///
/// Antialiased geometry agrees to within multisample quantisation, which is
/// measured in `stage-render-d3d11`'s own tests. What this file is for is the
/// *switch*, so the scene is chosen to take sampling out of the comparison
/// entirely and leave only the question of whether both were driven correctly.
fn scene() -> Scene {
    let mut scene = Scene::new();
    let rect = |x: f64, y: f64, w: f64, h: f64| {
        Path::rect(Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        ))
    };
    scene.add_shape(None, Shape::filled(rect(20.0, 20.0, 100.0, 60.0), Paint::solid(Color::WHITE)));
    scene.add_shape(
        None,
        Shape::filled(rect(80.0, 50.0, 120.0, 80.0), Paint::solid(Color::rgb(255, 100, 0))),
    );
    scene
}

/// Drives a renderer through one frame, exactly as a frame loop would.
///
/// One function for both, taking `&mut dyn Renderer`. If the trait were shaped
/// around either backend this would not compile for the other, which is the
/// property being tested as much as the pixels are.
fn one_frame(renderer: &mut dyn Renderer, scene: &Scene) -> Drawn {
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);

    renderer.resize(W, H).expect("resize");
    renderer.begin(Color::rgb(10, 10, 30));
    let drawn = renderer.draw(scene, Transform::IDENTITY, &frame).expect("draw");
    assert!(drawn.complete(), "{} declined {} commands", renderer.name(), drawn.declined);
    assert!(drawn.stats.shapes_drawn > 0, "{} drew nothing", renderer.name());
    stage_runtime::renderer::present(renderer, &drawn).expect("present");
    drawn
}

#[test]
fn both_backends_are_driven_by_the_same_code() {
    let _alone = exclusive();
    let Some(window) = window("stage: switching") else { return };
    let scene = scene();

    let mut software = SoftwareRenderer::new(&window, W, H, 4);
    assert_eq!(software.name(), "software");
    let software_drawn = one_frame(&mut software, &scene);
    let software_pixels: Vec<u8> = software.to_pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    let mut gpu = match GpuRenderer::new(&window, W, H, None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("{error}; the software half still ran");
            return;
        }
    };
    assert_eq!(gpu.name(), "d3d11");
    let gpu_drawn = one_frame(&mut gpu, &scene);

    // `nodes_visited` is the one count both produce the same way -- from the
    // recording, which each does once. The execution counts are each backend's
    // own accounting and deliberately are not comparable; `Drawn::stats` says
    // so, and this is the assertion that keeps that claim honest.
    assert_eq!(
        software_drawn.stats.nodes_visited, gpu_drawn.stats.nodes_visited,
        "both walked the same scene, so they must agree about its size"
    );
    assert!(software_drawn.stats.nodes_visited > 0);

    // And the pixels. `GpuRenderer` presents rather than reading back, so the
    // comparison goes through the presenter's own read-back -- which is the
    // same resolve `present` performs, one step earlier.
    let gpu_pixels = gpu.read_back().expect("read the GPU frame back");
    assert_eq!(gpu_pixels.len(), software_pixels.len());
    let worst =
        gpu_pixels.iter().zip(&software_pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(
        worst <= 1,
        "geometry on whole pixels must agree to within a rounding step; worst was {worst}"
    );
}

#[test]
fn an_incomplete_frame_is_not_presented() {
    let _alone = exclusive();
    // The rule that makes a GPU backend safe to switch to: it declines what it
    // cannot draw exactly, and a frame with anything declined is a wrong
    // picture. `present` refuses one rather than showing it.
    let Some(window) = window("stage: incomplete") else { return };
    let mut software = SoftwareRenderer::new(&window, W, H, 4);

    let partial = Drawn { declined: 1, ..Drawn::default() };
    assert!(!partial.complete());
    let presented =
        stage_runtime::renderer::present(&mut software, &partial).expect("present returns");
    assert!(!presented, "a frame with a declined command must not reach the screen");

    let whole = Drawn::default();
    assert!(whole.complete());
    assert!(
        stage_runtime::renderer::present(&mut software, &whole).expect("present returns"),
        "a complete frame is presented"
    );
}

#[test]
fn a_second_draw_composites_onto_the_first() {
    let _alone = exclusive();
    // The frame loop draws the slide and then up to nine overlays, and
    // `SoftwareRenderer::begin` no longer clears -- the first draw fills its
    // bands with the page colour instead, which is one pass over the canvas
    // rather than two.
    //
    // That makes "which draw is this?" load-bearing. If the *second* draw also
    // filled rather than seeding from the canvas, every overlay would wipe the
    // slide underneath it. Nothing else in this file draws twice.
    let Some(window) = window("stage: two draws") else { return };
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);

    let mut renderer = SoftwareRenderer::new(&window, W, H, 4);
    renderer.resize(W, H).expect("resize");
    renderer.begin(Color::rgb(10, 10, 30));

    let mut first = Scene::new();
    first.add_shape(
        None,
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(Abs::pt(20.0), Abs::pt(20.0)),
                Size::new(Abs::pt(80.0), Abs::pt(60.0)),
            )),
            Paint::solid(Color::WHITE),
        ),
    );
    let mut second = Scene::new();
    second.add_shape(
        None,
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(Abs::pt(140.0), Abs::pt(20.0)),
                Size::new(Abs::pt(60.0), Abs::pt(60.0)),
            )),
            Paint::solid(Color::rgb(255, 160, 0)),
        ),
    );

    renderer.draw(&first, Transform::IDENTITY, &frame).expect("the slide");
    renderer.draw(&second, Transform::IDENTITY, &frame).expect("the overlay");

    let at = |x: u32, y: u32| renderer.pixel(x, y).to_rgba8();
    assert_eq!(at(60, 50), [255, 255, 255, 255], "the first draw survived the second");
    assert_eq!(at(170, 50), [255, 160, 0, 255], "the second draw landed");
    assert_eq!(at(120, 50), [10, 10, 30, 255], "the page colour between them");
}

#[test]
fn a_frame_that_draws_nothing_is_still_the_page_colour() {
    let _alone = exclusive();
    // `begin` leaves the clearing to the first draw. When there is no draw,
    // something else has to do it, or the window shows the previous frame.
    let Some(window) = window("stage: empty frame") else { return };
    let mut renderer = SoftwareRenderer::new(&window, W, H, 4);
    renderer.resize(W, H).expect("resize");

    // Paint something, then begin a frame and present without drawing.
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    renderer.begin(Color::WHITE);
    renderer.draw(&scene(), Transform::IDENTITY, &frame).expect("draw");
    renderer.present().expect("present");

    renderer.begin(Color::rgb(0, 90, 40));
    renderer.present().expect("present an empty frame");
    assert_eq!(
        renderer.pixel(60, 50).to_rgba8(),
        [0, 90, 40, 255],
        "an empty frame shows the page colour, not the last one"
    );
}

#[test]
fn zooming_into_a_figure_does_not_stop_the_gpu_presenting() {
    let _alone = exclusive();
    // The user-facing shape of a declined frame. Zooming into a figure loads a
    // sharper patch over the part being looked at (ADR-0014), which is a detail
    // window on the texture. The GPU used to decline any image carrying one --
    // and a declined frame is not presented, so the screen stopped updating for
    // as long as the presenter stayed zoomed in.
    //
    // Nothing in the deck-level coverage measurement could see it: it renders
    // both reference decks without a camera, so no texture in it ever carries a
    // window. This drives the runtime instead, which is where the freeze was.
    let Some(window) = window("stage: zoomed") else { return };

    let mut textures = TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
    let pixels: Vec<u8> = (0..64 * 64).flat_map(|i: u32| [(i % 251) as u8, 90, 200, 255]).collect();
    textures.insert_rgba8(id, 64, 64, &pixels).expect("a texture");
    let sharper: Vec<u8> =
        (0..128 * 128).flat_map(|i: u32| [40, (i % 253) as u8, 20, 255]).collect();
    let window_rect = Rect::from_origin_size(
        Point::new(Abs::pt(16.0), Abs::pt(16.0)),
        Size::new(Abs::pt(32.0), Abs::pt(32.0)),
    );
    assert!(
        textures.get_mut(id).expect("just inserted").set_detail(window_rect, 128, 128, &sharper),
        "the window must be accepted, or this tests nothing"
    );

    let mut scene = Scene::new();
    scene.add_image(None, stage_scene::Image::new(id, Size::new(Abs::pt(64.0), Abs::pt(64.0))));

    let mut gpu = match GpuRenderer::new(&window, W, H, None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("no GPU on this machine ({error}); skipping");
            return;
        }
    };
    let frame = scene_render::Frame::new(&textures);
    gpu.resize(W, H).expect("resize");
    gpu.begin(Color::rgb(10, 10, 30));
    // Zoomed in, which is the state that creates the window in the first place.
    let camera = Transform::scale(2.5, 2.5);
    let drawn = gpu.draw(&scene, camera, &frame).expect("draw");

    assert_eq!(
        drawn.declined, 0,
        "the GPU declined {} commands, so this frame would not have been presented",
        drawn.declined
    );
    assert!(
        stage_runtime::renderer::present(&mut gpu, &drawn).expect("present returns"),
        "a frame showing a zoomed figure must reach the screen"
    );
}

/// The developer overlays reach the screen on the GPU too.
///
/// Reported from a real session: `B` outlined nothing under `--gpu` and
/// outlined everything in software. The frame loop accumulates *every* overlay
/// into one `Drawn` and refuses to present if any command was declined, so an
/// overlay the backend cannot draw does not go missing — the whole frame does,
/// and the screen simply stops changing. That failure looks exactly like "the
/// overlay is not implemented", which is why this drives the real scenes rather
/// than a synthetic stand-in.
///
/// The demonstration deck, because it names objects: a deck that names nothing
/// draws no outline scene at all, and the test would pass without testing
/// anything.
#[test]
fn the_developer_overlays_do_not_stop_the_gpu_presenting() {
    let _alone = exclusive();
    use stage_runtime::{Action, Session};

    let Some(window) = window("stage: overlays") else { return };
    // Not a skip: `tiger.svg` is committed to this repository, so its absence
    // is a rename rather than a machine without it. This probed
    // `examples/demo/Figures` for eleven commits after ADR-0017 moved the
    // assets, and stood down every time. See `stage_testkit::required_assets`.
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    assert!(root.join("tiger.svg").is_file(), "{}/tiger.svg is missing", root.display());
    let mut session = Session::new(deck_demo::deck().assets(root).compile());
    // A slide with named objects on it, which is what the outline overlay is
    // about. Slide 1 is a title card and names little.
    for _ in 0..3 {
        session.act(&Action::NextSlide);
    }
    session.act(&Action::ToggleBounds);
    session.act(&Action::ToggleGrid);
    session.act(&Action::ToggleDebug);
    // And the light on the pointer (§18b), which is the one of these a talk
    // has on: a frame it stopped would be a screen that froze in front of a
    // room at the moment a presenter pointed at something.
    session.act(&Action::Pointer(Point::new(Abs::inches(5.0), Abs::inches(4.0))));
    session.act(&Action::ToggleSpotlight);
    for _ in 0..60 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            break;
        }
    }
    assert!(session.outlining(), "the bounds overlay is on");
    assert!(session.gridded(), "the grid is on");
    let page = Rect::from_corners(
        Point::ZERO,
        Point::new(session.deck.page.width, session.deck.page.height),
    );

    // Every scene the frame loop would draw for this session, in its order.
    let lines = stage_runtime::debug::keys(&stage_runtime::Bindings::default());
    let scenes: Vec<(&str, Scene)> = [
        ("slide", session.deck.slide(session.slide()).cloned()),
        ("bounds outlines", session.outlines()),
        ("inch grid", session.grid_scene()),
        ("light on the pointer", session.light(page).map(|light| light.scene())),
        ("report overlay", session.overlay_of(&lines)),
    ]
    .into_iter()
    .filter_map(|(what, scene)| Some((what, scene?)))
    .collect();
    assert!(
        scenes.iter().any(|(what, _)| *what == "bounds outlines"),
        "the deck must name something, or this test proves nothing"
    );
    assert!(scenes.iter().any(|(what, _)| *what == "inch grid"));
    assert!(scenes.iter().any(|(what, _)| *what == "light on the pointer"));

    let mut gpu = match GpuRenderer::new(&window, W, H, None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("{error}; skipping");
            return;
        }
    };
    let scale = f64::from(W) / session.deck.page.width.to_pt();
    let camera = session.view(scale);

    // Drawn one at a time as well as together, so a failure names the overlay
    // rather than the frame. That distinction is the whole point: the frame
    // loop can only report a total.
    for (what, scene) in &scenes {
        let frame = scene_render::Frame::new(&session.deck.textures);
        gpu.begin(Color::BLACK);
        let drawn = gpu.draw(scene, camera, &frame).expect("draw");
        assert!(
            drawn.complete(),
            "the GPU declined {} command(s) of the {what} overlay, so no frame containing it \
             would ever be presented",
            drawn.declined
        );
    }

    // And as the loop actually builds a frame: one `begin`, every scene, one
    // `present`. An overlay that draws alone and not in company would be a
    // state leak between draws, which is a real thing this backend could have.
    let frame = scene_render::Frame::new(&session.deck.textures);
    gpu.begin(Color::BLACK);
    let mut drawn = Drawn::default();
    for (_, scene) in &scenes {
        drawn.add(&gpu.draw(scene, camera, &frame).expect("draw"));
    }
    assert!(drawn.complete(), "the whole frame declined {}", drawn.declined);
    assert!(
        stage_runtime::renderer::present(&mut gpu, &drawn).expect("present"),
        "a frame with every overlay on must reach the screen"
    );

    // The grid is faint but it is not invisible: something must have changed
    // from the page colour, or "presented" would be an empty claim.
    let pixels = gpu.read_back().expect("read back");
    assert!(
        pixels.as_chunks::<4>().0.iter().any(|p| p[..3] != [0, 0, 0]),
        "the frame presented but nothing was drawn into it"
    );
}

/// What each overlay actually *paints*, not merely what it accepts.
///
/// `the_developer_overlays_do_not_stop_the_gpu_presenting` proves nothing was
/// declined, and that turned out to be a much weaker claim than it reads. The
/// GPU accepted the entire inch grid and drew a tenth of it: `flatten` dropped
/// every contour with fewer than three points before the stroker saw it, and a
/// straight line is two points. Nothing counted the drop, so the frame reported
/// itself whole and a wrong picture went to the screen.
///
/// So this compares the pixels. The bound is the one the deck census uses —
/// coverage quantised to eighths can put one edge `255/8` from the true area,
/// twice that where two edges cross a pixel — and the count of painted pixels
/// is compared as well, because a difference bounded per channel says nothing
/// about a line that is simply absent.
#[test]
fn the_overlays_draw_the_same_picture_on_both_backends() {
    let _alone = exclusive();
    use stage_runtime::{Action, Session};

    const WIDE: u32 = 1280;
    const TALL: u32 = 720;

    let Some(window) = window("stage: overlay pixels") else { return };
    // Not a skip: `tiger.svg` is committed to this repository, so its absence
    // is a rename rather than a machine without it. This probed
    // `examples/demo/Figures` for eleven commits after ADR-0017 moved the
    // assets, and stood down every time. See `stage_testkit::required_assets`.
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    assert!(root.join("tiger.svg").is_file(), "{}/tiger.svg is missing", root.display());
    let mut session = Session::new(deck_demo::deck().assets(root).compile());
    for _ in 0..3 {
        session.act(&Action::NextSlide);
    }
    session.act(&Action::ToggleBounds);
    session.act(&Action::ToggleGrid);
    for _ in 0..30 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            break;
        }
    }

    let scenes: Vec<(&str, Scene)> =
        [("bounds outlines", session.outlines()), ("inch grid", session.grid_scene())]
            .into_iter()
            .filter_map(|(what, scene)| Some((what, scene?)))
            .collect();
    assert_eq!(scenes.len(), 2, "both overlays must have something to draw");

    let mut gpu = match GpuRenderer::new(&window, WIDE, TALL, None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("{error}; skipping");
            return;
        }
    };
    let mut software = SoftwareRenderer::new(&window, WIDE, TALL, 4);
    let scale = f64::from(WIDE) / session.deck.page.width.to_pt();
    let camera = session.view(scale);

    for (what, scene) in &scenes {
        let frame = scene_render::Frame::new(&session.deck.textures);

        software.resize(WIDE, TALL).expect("resize");
        software.begin(Color::BLACK);
        software.draw(scene, camera, &frame).expect("draw");
        let soft: Vec<u8> = software.to_pixels().iter().flat_map(|c| c.to_rgba8()).collect();

        gpu.resize(WIDE, TALL).expect("resize");
        gpu.begin(Color::BLACK);
        let drawn = gpu.draw(scene, camera, &frame).expect("draw");
        assert!(drawn.complete(), "the GPU declined {} of the {what}", drawn.declined);
        let hard = gpu.read_back().expect("read back");

        let painted = |pixels: &[u8]| {
            pixels.as_chunks::<4>().0.iter().filter(|p| p[..3] != [0, 0, 0]).count()
        };
        let (soft_px, gpu_px) = (painted(&soft), painted(&hard));
        let worst = hard.iter().zip(&soft).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        let mean = hard.iter().zip(&soft).map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>()
            as f64
            / hard.len() as f64;
        println!(
            "{what:18} software {soft_px:6} px | gpu {gpu_px:6} px | worst channel {worst}, mean \
             {mean:.4}"
        );

        assert!(soft_px > 1000, "{what} barely drew anything in software; the test is not set up");
        // The count of lit pixels is the assertion that would have caught the
        // dropped hairlines: the grid was accepted in full and painted 4941
        // pixels where software painted 46553. A per-channel bound cannot see
        // that, because a line that is absent differs from a line that is there
        // only where the line was.
        //
        // A tenth of a percent apart is what the fix produces. The margin is
        // for the faint fringe multisampling cannot represent: coverage comes
        // in eighths, so anything under 32/255 rounds to nothing on the GPU and
        // is a lit pixel in software.
        let ratio = gpu_px as f64 / soft_px as f64;
        assert!(
            (0.90..=1.10).contains(&ratio),
            "{what}: the GPU painted {gpu_px} pixels where software painted {soft_px} ({:.0}%). \
             A backend that accepts every command and draws a fraction of them is the failure \
             `Executed` exists to prevent.",
            ratio * 100.0
        );
        assert!(
            mean < 1.0,
            "{what}: mean channel difference {mean:.4} is past coverage quantisation"
        );
    }
}

/// The light on the pointer is the same picture on both backends (§18b).
///
/// Its own test rather than a row in the one above, because that one draws
/// each overlay alone on black and counts what it lit -- and a shadow on black
/// lights nothing. This draws it over white, which is the page it has most to
/// do on, and asks three things: that the middle of the circle was not touched
/// at all, that everything outside it lost three quarters, and that the two
/// renderers put the circle's edge in the same place.
///
/// It is one path with a hole in it, which is what a glyph with a counter is.
/// That is the argument for why it draws; this is the check.
#[test]
fn the_light_on_the_pointer_is_the_same_picture_on_both_backends() {
    let _alone = exclusive();
    use stage_runtime::spotlight::{SHADE, Spotlight};

    const WIDE: u32 = 1280;
    const TALL: u32 = 720;

    let Some(window) = window("stage: the light") else { return };
    let page = Size::new(Abs::inches(16.0), Abs::inches(9.0));
    // More than the page, as a window that is not its shape shows: an inch of
    // bar either side and a strip beneath, eighteen inches by ten and an
    // eighth, which is the shape of the surface below. All of it is part of
    // what goes dark.
    let seen = Rect::from_corners(
        Point::new(Abs::inches(-1.0), Abs::ZERO),
        Point::new(Abs::inches(17.0), Abs::inches(10.125)),
    );
    let mut spot = Spotlight::new(page);
    spot.open_at(Abs::inches(1.5));
    let at = Point::new(Abs::inches(5.0), Abs::inches(4.0));
    let scene = spot.light(at, seen).expect("lit").scene();

    let mut gpu = match GpuRenderer::new(&window, WIDE, TALL, None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("{error}; skipping");
            return;
        }
    };
    let mut software = SoftwareRenderer::new(&window, WIDE, TALL, 4);
    // Eighteen inches of viewport across the window, starting an inch before
    // the page.
    let scale = f64::from(WIDE) / Abs::inches(18.0).to_pt();
    let onto = Transform::uniform_scale(scale)
        .pre_concat(Transform::translate(Abs::inches(1.0), Abs::ZERO));
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);

    software.resize(WIDE, TALL).expect("resize");
    software.begin(Color::WHITE);
    software.draw(&scene, onto, &frame).expect("draw");
    let soft: Vec<u8> = software.to_pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    gpu.resize(WIDE, TALL).expect("resize");
    gpu.begin(Color::WHITE);
    let drawn = gpu.draw(&scene, onto, &frame).expect("draw");
    assert!(drawn.complete(), "the GPU declined {} of the light", drawn.declined);
    assert!(
        stage_runtime::renderer::present(&mut gpu, &drawn).expect("present"),
        "a frame with the light on must reach the screen"
    );
    let hard = gpu.read_back().expect("read back");

    // A pixel, by where it is in viewport inches.
    let pixel = |pixels: &[u8], x: f64, y: f64| -> u8 {
        let px = ((x + 1.0) * 72.0 * scale) as usize;
        let py = (y * 72.0 * scale) as usize;
        pixels[(py * WIDE as usize + px) * 4]
    };
    let shaded = (255.0 * (1.0 - SHADE)).round() as u8;
    for (name, pixels) in [("software", &soft), ("the GPU", &hard)] {
        // Inside the light nothing was drawn.
        for (x, y) in [(5.0, 4.0), (6.3, 4.0), (5.0, 2.7), (4.1, 4.9)] {
            assert_eq!(pixel(pixels, x, y), 255, "{name}: ({x}, {y}) is in the light");
        }
        // Outside it, the page and both bars lost three quarters.
        for (x, y) in
            [(-0.9, 0.1), (16.9, 8.9), (0.1, 8.9), (15.9, 0.1), (8.0, 10.0), (6.8, 4.0), (5.0, 5.8)]
        {
            let got = pixel(pixels, x, y);
            assert!(got.abs_diff(shaded) <= 1, "{name}: ({x}, {y}) is in shadow, and is {got}");
        }
    }

    // And the edge is in the same place. The lit pixels are the circle, so
    // their count is its area: a hole of the wrong size, or one the wrong way
    // round, cannot hide in it.
    let lit = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 250).count();
    let (soft_px, gpu_px) = (lit(&soft), lit(&hard));
    let expected = std::f64::consts::PI * (1.5 * 72.0 * scale).powi(2);
    let worst = hard.iter().zip(&soft).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    let mean = hard.iter().zip(&soft).map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>() as f64
        / hard.len() as f64;
    println!(
        "the light: software {soft_px} px lit | gpu {gpu_px} px lit | a circle is {expected:.0} | \
         worst channel {worst}, mean {mean:.4}"
    );
    for (name, count) in [("software", soft_px), ("the GPU", gpu_px)] {
        let ratio = count as f64 / expected;
        assert!(
            (0.98..=1.02).contains(&ratio),
            "{name} lit {count} px where a circle is {expected:.0}"
        );
    }
    // The two differ only along the circle's edge, where one computes the area
    // a pixel has inside it and the other counts which of eight samples are.
    // Eight samples can be two out for an edge at an angle, so the bound is a
    // quarter of what the shadow takes away -- the census's own, scaled by how
    // dark this is.
    let bound = 255.0 * f64::from(SHADE) / 4.0;
    assert!(f64::from(worst) <= bound, "worst channel {worst}, past {bound:.0}");
    assert!(mean < 0.1, "mean channel difference {mean:.4}");
}
