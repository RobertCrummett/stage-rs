//! How much of a real slide can this backend draw yet?
//!
//! `Executed` counts what a pass declined and why, which turns "the GPU backend
//! is incomplete" into a number per reason. Run against the two reference decks
//! it says which capability to build next, in the only order that matters —
//! what the decks actually contain.
//!
//! ```text
//! cargo test -p stage-render-d3d11 --test coverage -- --ignored --nocapture
//! ```
//!
//! A measurement rather than an assertion, for the reason every other
//! measurement in this repository is: the number will change every time
//! something lands, and a test that has to be edited whenever the code improves
//! is a test nobody believes.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_render::{RenderList, scene_render};
use stage_render_d3d11::{Device, DeviceError, Executed, execute};
use stage_runtime::Session;

/// A deck, with the assets this repository commits beside it.
///
/// **A missing figure is a failure, not a skip.** This probed
/// `examples/<deck>/Figures` after ADR-0017 moved the assets to
/// `examples/assets`, so the whole of this census stood down for eleven
/// commits while reporting green. The files it names are committed here, which
/// makes their absence a rename rather than a machine without them.
/// `stage_testkit::required_assets` is the inventory and its guard.
///
/// The genuine stand-down in this file is the *device*: a machine without a
/// GPU cannot run any of this, and that skip stays — routed through
/// [`stage_testkit::skip`] so it is visible and countable.
fn deck(which: &str) -> stage::Deck {
    let root =
        std::path::PathBuf::from(format!("{}/../../examples/assets", env!("CARGO_MANIFEST_DIR")));
    let probe = if which == "demo" { "tiger.svg" } else { "earth.jpg" };
    assert!(
        root.join(probe).is_file(),
        "{} is missing; has the asset directory moved again?",
        root.join(probe).display()
    );
    match which {
        "demo" => deck_demo::deck().assets(root),
        _ => deck_stress::deck().assets(root),
    }
}

fn add(total: &mut Executed, one: &Executed) {
    total.shapes_drawn += one.shapes_drawn;
    total.needs_antialiasing += one.needs_antialiasing;
    total.clipped += one.clipped;
    total.stroked += one.stroked;
    total.layers += one.layers;
}

/// A deck opened for the census and walked one **state** at a time.
///
/// Every loop in this file used to be `for slide in 0..compiled.len()`, calling
/// the result "states". `Compiled::len` is the number of *slides*: each one's
/// base scene was drawn once and every step was skipped, so a revealed
/// paragraph, a dimmed figure and a state-local camera were never once handed
/// to the GPU by any of these measurements. On a deck built out of steps that
/// is most of what there is to draw.
///
/// The walk goes through a [`Session`], the same way `stage::regression::check`
/// does, which is what makes it the real thing rather than a second
/// implementation of the state machinery: the scene the GPU is given is the one
/// a presenter would be looking at, camera included.
struct Walk {
    session: Session,
    /// Every press of the forward key from the first slide to the last.
    total: usize,
    /// Page units to device pixels at the census's frame size.
    scale: f64,
    /// The page's own background, which every comparison clears to.
    background: stage_core::Color,
}

impl Walk {
    fn open(which: &str, width: u32) -> Self {
        let deck = deck(which);
        let total = deck.state_count();
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let scale = f64::from(width) / compiled.page.width.to_pt();
        let background = compiled.page.fill.unwrap_or(stage_core::Color::BLACK);
        Self { session: Session::new(compiled), total, scale, background }
    }

    /// Runs any camera move out, so what is drawn is where the state ends up.
    ///
    /// Bounded for the reason `regression::check_slides` bounds it: "until
    /// nothing is moving" is not a condition a looping video ever meets.
    fn settle(&mut self) {
        for _ in 0..120 {
            if !self.session.tick(std::time::Duration::from_millis(16)) {
                break;
            }
        }
    }

    /// The scene showing now, and the camera it is seen through.
    fn scene(&self) -> Option<(&stage_scene::Scene, stage_core::Transform)> {
        let view = self.session.view(self.scale);
        self.session.deck.slide(self.session.slide()).map(|scene| (scene, view))
    }

    /// The next press of the forward key.
    fn advance(&mut self) {
        self.session.act(&stage_runtime::Action::Advance);
    }

    /// Every state's scene and camera, settled and collected.
    ///
    /// For the measurements that build one `RenderList` per state *up front*.
    /// A `Frame` borrows the deck's textures and advancing the session needs
    /// them mutably, so the two cannot be interleaved: the states are walked
    /// and cloned here, and the borrow taken afterwards, once nothing is going
    /// to move again.
    fn states(&mut self) -> Vec<(stage_scene::Scene, stage_core::Transform)> {
        let mut out = Vec::with_capacity(self.total);
        for _ in 0..self.total {
            self.settle();
            if let Some((scene, camera)) = self.scene() {
                out.push((scene.clone(), camera));
            }
            self.advance();
        }
        out
    }
}

#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn how_much_of_the_reference_decks_the_gpu_can_draw() {
    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };

    // A projector-sized frame, so the numbers describe what a presenter would
    // be looking at rather than a thumbnail.
    let (width, height) = (1920, 1080);
    let target = device.render_target(width, height).expect("a render target");

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let states = walk.total;

        let mut total = Executed::default();
        // Recorded separately from the counts above, because a zero in the
        // `clipped` column has two possible meanings -- the decks contain no
        // clips, or this backend is losing them -- and only one of those is
        // acceptable.
        let mut clip_entries = 0usize;
        for _ in 0..states {
            walk.settle();
            if let Some((scene, camera)) = walk.scene() {
                let frame = scene_render::Frame::new(&walk.session.deck.textures);
                let mut list = RenderList::new();
                scene_render::record(scene, camera, &frame, &mut list);
                clip_entries += list.clips().len();
                let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
                add(&mut total, &drawn);
            }
            walk.advance();
        }

        let commands = total.shapes_drawn + total.declined();
        let share = |n: usize| {
            if commands == 0 { 0.0 } else { n as f64 * 100.0 / commands as f64 }
        };
        println!("\n{which}: {states} states, {commands} drawable commands at {width}x{height}");
        println!(
            "  drawn              {:7}  {:5.1}%",
            total.shapes_drawn,
            share(total.shapes_drawn)
        );
        println!(
            "  needs antialiasing {:7}  {:5.1}%",
            total.needs_antialiasing,
            share(total.needs_antialiasing)
        );
        println!("  clipped            {:7}  {:5.1}%", total.clipped, share(total.clipped));
        println!("  stroked            {:7}  {:5.1}%", total.stroked, share(total.stroked));
        println!("  layers             {:7}  {:5.1}%", total.layers, share(total.layers));
        println!("  (clips in the recordings: {clip_entries})");
    }
}

/// What the GPU path costs today, against software drawing the same thing.
///
/// The honest comparison is narrow, because the two backends can only both draw
/// solid axis-aligned fills. It is still worth having: it says whether the naive
/// submission path -- an immutable vertex buffer per fill, two draws and a full
/// state change -- is anywhere near the software renderer, and the answer
/// directs whether batching matters before or after antialiasing.
///
/// Read-back is deliberately excluded from the GPU timing. Presenting never
/// reads a frame back; including it would measure the test harness.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_a_gpu_fill_costs_against_a_software_one() {
    use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
    use stage_render::{Canvas, TextureCache};
    use stage_scene::{Scene, Shape};

    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920u32, 1080u32);
    let target = device.render_target(width, height).expect("a render target");

    for count in [100usize, 1000, 4000] {
        // Whole-pixel rectangles, so both backends accept them and draw the
        // identical picture. Spread out, so this is fill rate and submission
        // rather than one hot pixel.
        let mut scene = Scene::new();
        for i in 0..count {
            let x = ((i * 37) % 1800) as f64;
            let y = ((i * 53) % 1000) as f64;
            scene.add_shape(
                None,
                Shape::filled(
                    Path::rect(Rect::from_origin_size(
                        Point::new(Abs::pt(x), Abs::pt(y)),
                        Size::new(Abs::pt(60.0), Abs::pt(40.0)),
                    )),
                    Paint::solid(Color::rgb(200, 80, 40)),
                ),
            );
        }
        let textures = TextureCache::new();
        let frame = scene_render::Frame::new(&textures);
        let mut list = RenderList::new();
        scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

        // Once each first, so neither is paying for a cold shader compile or a
        // cold canvas allocation in the number below.
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        let warm = execute(&mut device, &target, &list, &frame).expect("execute");
        assert!(warm.complete(), "{warm:?} -- the GPU must draw all of this for the comparison");
        let mut canvas = Canvas::filled(width, height, Color::BLACK);
        scene_render::execute(&list, &mut canvas, None, &frame);

        let runs = 20;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
            execute(&mut device, &target, &list, &frame).expect("execute");
        }
        // The GPU is asked to finish before the clock is read: a `Draw` returns
        // as soon as the command is queued, so timing without this measures how
        // fast the driver accepts work rather than how fast it does it.
        device.read_back(&target).expect("flush");
        let gpu = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);

        let started = std::time::Instant::now();
        for _ in 0..runs {
            canvas.clear(Color::BLACK);
            scene_render::execute(&list, &mut canvas, None, &frame);
        }
        let one_core = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);

        // And against what actually runs. Comparing a GPU against one core of a
        // renderer that ships across sixteen would be flattering it by most of
        // an order of magnitude.
        let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let started = std::time::Instant::now();
        for _ in 0..runs {
            canvas.clear(Color::BLACK);
            scene_render::render_across_with(
                &scene,
                &mut canvas,
                Transform::IDENTITY,
                None,
                &frame,
                threads,
            );
        }
        let threaded = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);

        println!(
            "{count:5} rects: gpu {gpu:6.2} ms | software {one_core:7.2} ms x1 ({:.1}x), \
             {threaded:6.2} ms x{threads} ({:.1}x)",
            one_core / gpu,
            threaded / gpu,
        );
    }
}

/// Real slides, both backends, compared — which is the only honest test.
///
/// Everything in `agreement.rs` is a scene written to exercise one thing. This
/// is the two reference decks: real text, real figures, real geometry, at a
/// real projector size. It became possible only when the backend stopped
/// declining 94-98% of them, and it is the reason that mattered.
///
/// A state is compared **only if the GPU drew all of it**. Anything still
/// declined — strokes, images, translucency, clips — makes that state's frame a
/// partial one, and comparing against a partial frame measures nothing. How
/// many were comparable is printed, and is the number that says how far this
/// has actually got.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn the_reference_decks_agree_between_backends() {
    use stage_core::Transform;
    use stage_render::Canvas;

    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920u32, 1080u32);
    let target = device.render_target(width, height).expect("a render target");

    for which in ["stress", "demo"] {
        // Compared through several cameras, not just the one the state carries.
        // Whether a command is *accepted* under a camera is what
        // `what_a_rotated_camera_costs_the_gpu` answers; this is the other half,
        // and the one that matters more -- accepting a command and drawing it
        // wrongly is worse than declining it, because nothing says so. The
        // mirror is here specifically because it reverses the winding the
        // stencil pass accumulates.
        //
        // Each is composed *onto* the state's own view rather than replacing
        // it, so a step that zooms is still zoomed under the rotation. Both
        // backends are handed the same list either way, which is what keeps
        // the comparison a comparison.
        let turn = |deg: f64| Transform::rotate(stage_core::Angle::deg(deg));
        for (view, twist) in [
            ("as the state has it", Transform::IDENTITY),
            ("rotated 45 degrees", turn(45.0)),
            ("mirrored and turned", Transform::scale(-1.0, 1.0).pre_concat(turn(31.0))),
        ] {
            let mut walk = Walk::open(which, width);
            let states = walk.total;
            let background = walk.background;
            let (mut compared, mut worst_overall, mut worst_mean) = (0usize, 0u8, 0.0f64);
            let mut worst_state = 0usize;
            let mut beyond_two_edges = 0usize;
            let mut channels = 0usize;
            for index in 0..states {
                walk.settle();
                let Some((scene, camera)) = walk.scene() else {
                    walk.advance();
                    continue;
                };
                let camera = camera.pre_concat(twist);
                let frame = scene_render::Frame::new(&walk.session.deck.textures);
                let mut list = RenderList::new();
                scene_render::record(scene, camera, &frame, &mut list);

                device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
                let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
                if !drawn.complete() {
                    walk.advance();
                    continue;
                }
                let gpu = device.read_back(&target).expect("read back");

                let mut canvas = Canvas::filled(width, height, background);
                scene_render::execute(&list, &mut canvas, None, &frame);
                let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

                let mut worst = 0u8;
                let mut sum = 0u64;
                for (a, b) in gpu.iter().zip(&software) {
                    let d = a.abs_diff(*b);
                    worst = worst.max(d);
                    sum += u64::from(d);
                    // Past the two-edge bound of 255/8 doubled. A handful of these
                    // is a pixel several edges cross -- a miter tip, a glyph stem
                    // meeting a serif -- and is coverage quantisation. Thousands
                    // would be a structural disagreement wearing the same clothes,
                    // which is the distinction this counter exists to make.
                    if d > 64 {
                        beyond_two_edges += 1;
                    }
                }
                channels += gpu.len();
                let mean = sum as f64 / gpu.len() as f64;
                if mean > worst_mean {
                    worst_mean = mean;
                    worst_state = index + 1;
                }
                worst_overall = worst_overall.max(worst);
                compared += 1;
                walk.advance();
            }

            println!(
                "\n{which} ({view}): {compared} of {states} states drawn in full and compared at \
             {width}x{height} ({} samples)",
                target.samples()
            );
            println!(
                "  worst channel difference {worst_overall}, worst per-state mean {worst_mean:.4} \
             (state {worst_state})"
            );
            println!(
                "  {beyond_two_edges} of {channels} channels past the two-edge bound ({:.6}%)",
                if channels == 0 { 0.0 } else { beyond_two_edges as f64 * 100.0 / channels as f64 }
            );
        }
    }
}

/// Dumps one state from both backends, for looking at when they disagree.
///
/// `STAGE_DUMP=deck:state cargo test -p stage-render-d3d11 --test coverage
/// dump_one_state -- --ignored --nocapture`
#[test]
#[ignore = "a diagnostic, not an assertion"]
fn dump_one_state() {
    use stage_core::{Color, Transform};
    use stage_render::Canvas;

    let Ok(spec) = std::env::var("STAGE_DUMP") else {
        eprintln!("set STAGE_DUMP=deck:state");
        return;
    };
    let (which, index) = spec.split_once(':').expect("deck:state");
    let index: usize = index.parse().expect("a state number");
    let deck = deck(which);
    let mut device = Device::new().expect("a device");

    let mut compiled = deck.compile_lazily();
    compiled.finish_loading();
    let (width, height) = std::env::var("STAGE_DUMP_W")
        .ok()
        .and_then(|w| w.parse::<u32>().ok())
        .map_or((1920u32, 1080u32), |w| (w, w * 9 / 16));
    let scale = f64::from(width) / compiled.page.width.to_pt();
    let background = compiled.page.fill.unwrap_or(Color::BLACK);
    let session = Session::new(compiled);
    let scene = session.deck.slide(index - 1).expect("that state");

    let frame = scene_render::Frame::new(&session.deck.textures);
    let mut list = RenderList::new();
    scene_render::record(scene, Transform::uniform_scale(scale), &frame, &mut list);

    let target = device.render_target(width, height).expect("a render target");
    device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
    let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
    println!("{drawn:?}");
    let gpu = device.read_back(&target).expect("read back");

    let mut canvas = Canvas::filled(width, height, background);
    scene_render::execute(&list, &mut canvas, None, &frame);
    let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

    // The difference, amplified, because a disagreement that matters can still
    // be invisible beside the picture it is in.
    let diff: Vec<u8> = gpu
        .as_chunks::<4>()
        .0
        .iter()
        .zip(software.as_chunks::<4>().0.iter())
        .flat_map(|(a, b)| {
            let d = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0);
            let amplified = u8::try_from(u32::from(d) * 8).unwrap_or(255);
            [amplified, amplified, amplified, 255]
        })
        .collect();

    for (name, bytes) in [("gpu", &gpu), ("software", &software), ("diff", &diff)] {
        let png = stage_image::png::encode_rgba8(width, height, bytes).expect("encode");
        let path = format!("{}/../../{which}-{index}-{name}.png", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, png).expect("write");
        println!("wrote {path}");
    }
}

/// GPU against software on real slides, which is the question that matters.
///
/// The earlier version of this could only compare solid rectangles, because
/// that was all the backend drew. Both now draw whole reference-deck states, so
/// this is the comparison a presenter would actually feel.
///
/// The GPU is flushed before the clock is read. A `Draw` returns as soon as the
/// driver accepts it, so timing without a flush measures how fast work is
/// queued rather than how fast it is done. The flush is a read-back, which
/// costs more than presenting would — noted in the output rather than hidden,
/// since it bounds the GPU figure from above.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_a_real_frame_costs_on_each_backend() {
    use stage_render::Canvas;

    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920u32, 1080u32);
    let target = device.render_target(width, height).expect("a render target");
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let states = walk.total;
        let background = walk.background;

        let (mut gpu_total, mut soft_total, mut timed) = (0.0f64, 0.0f64, 0usize);
        let (mut gpu_worst, mut soft_worst) = (0.0f64, 0.0f64);
        for _ in 0..states {
            walk.settle();
            let Some((scene, camera)) = walk.scene() else {
                walk.advance();
                continue;
            };
            let frame = scene_render::Frame::new(&walk.session.deck.textures);
            let mut list = RenderList::new();
            scene_render::record(scene, camera, &frame, &mut list);

            // Once each first, so neither pays for a cold shader compile or a
            // cold allocation in the numbers below.
            device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
            let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
            if !drawn.complete() {
                walk.advance();
                continue;
            }
            device.read_back(&target).expect("flush");
            let mut canvas = Canvas::filled(width, height, background);
            scene_render::render_across_with(scene, &mut canvas, camera, None, &frame, cores);

            // Several frames, then one flush. A read-back is not something a
            // presenter pays -- presenting hands the surface to the swapchain
            // and never reads it -- so timing one per frame would measure the
            // harness. Amortised over `runs` it is a twentieth of a frame.
            let runs = 20;
            let started = std::time::Instant::now();
            for _ in 0..runs {
                device.clear(&target, background.to_rgba8().map(|c| f32::from(c) / 255.0));
                execute(&mut device, &target, &list, &frame).expect("execute");
            }
            device.read_back(&target).expect("flush");
            let gpu = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);

            let started = std::time::Instant::now();
            for _ in 0..runs {
                canvas.clear(background);
                scene_render::render_across_with(scene, &mut canvas, camera, None, &frame, cores);
            }
            let software = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);

            gpu_total += gpu;
            soft_total += software;
            gpu_worst = gpu_worst.max(gpu);
            soft_worst = soft_worst.max(software);
            timed += 1;
            walk.advance();
        }

        if timed == 0 {
            continue;
        }
        let n = timed as f64;
        println!("\n{which}: {timed} states at {width}x{height}, software across {cores} cores");
        println!("  gpu       mean {:6.2} ms, worst {gpu_worst:6.2} ms", gpu_total / n);
        println!("  software  mean {:6.2} ms, worst {soft_worst:6.2} ms", soft_total / n);
        println!("  ratio     {:.2}x", soft_total / gpu_total);
    }
}

/// Does banding ever cost more than it saves on a real slide?
///
/// A synthetic scene of a hundred small rectangles measured **slower** across
/// twenty cores than on one — spawning a thread per band and copying its rows
/// in and out costs more than the drawing saves when there is little drawing.
/// Whether that describes any actual slide is a different question, and this is
/// it: acting on the synthetic case without checking would be optimising
/// something nobody has.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn whether_banding_ever_costs_more_than_it_saves() {
    use stage_render::Canvas;

    let (width, height) = (1920u32, 1080u32);
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let background = walk.background;
        let scenes = walk.states();
        let frame = scene_render::Frame::new(&walk.session.deck.textures);

        let (mut slower, mut counted) = (0usize, 0usize);
        let (mut worst_ratio, mut worst_state) = (0.0f64, 0usize);
        for (index, (scene, camera)) in scenes.iter().enumerate() {
            let (scene, camera) = (scene, *camera);
            let mut canvas = Canvas::filled(width, height, background);

            let time = |canvas: &mut Canvas, threads: usize| {
                // Warm, then five runs: a state is cheap enough that one
                // reading is noise.
                scene_render::render_across_with(scene, canvas, camera, None, &frame, threads);
                let started = std::time::Instant::now();
                for _ in 0..5 {
                    canvas.clear(background);
                    scene_render::render_across_with(scene, canvas, camera, None, &frame, threads);
                }
                started.elapsed().as_secs_f64() * 1000.0 / 5.0
            };
            let one = time(&mut canvas, 1);
            let many = time(&mut canvas, cores);

            counted += 1;
            if many > one {
                slower += 1;
                let ratio = many / one;
                if ratio > worst_ratio {
                    worst_ratio = ratio;
                    worst_state = index + 1;
                }
            }
        }
        println!(
            "\n{which}: {slower} of {counted} states are slower across {cores} cores than on one"
        );
        if slower > 0 {
            println!("  worst is state {worst_state}, {worst_ratio:.2}x slower when banded");
        }
    }
}

/// What separates the states banding helps from the ones it hurts?
///
/// Printed per state so a threshold can be chosen from the data rather than
/// guessed: the command count, an estimate of the device area those commands
/// cover, and the two timings.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn what_predicts_whether_banding_helps() {
    use stage_core::Rect;
    use stage_render::{Canvas, RenderCommand};

    let (width, height) = (1920u32, 1080u32);
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    println!("deck        state  commands  covered%   one_ms  many_ms  ratio");

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let background = walk.background;
        let scenes = walk.states();
        let frame = scene_render::Frame::new(&walk.session.deck.textures);

        for (index, (scene, camera)) in scenes.iter().enumerate() {
            let (scene, camera) = (scene, *camera);
            let mut list = RenderList::new();
            scene_render::record(scene, camera, &frame, &mut list);

            // A cheap estimate of how much of the frame the commands cover:
            // control-point bounds through the transform, clamped to the
            // canvas. Overlaps are counted twice, which is the point -- work is
            // per command, not per pixel of the union.
            let canvas_area = f64::from(width) * f64::from(height);
            let whole = Rect::from_corners(
                stage_core::Point::ZERO,
                stage_core::Point::new(
                    stage_core::Abs::pt(f64::from(width)),
                    stage_core::Abs::pt(f64::from(height)),
                ),
            );
            let mut covered = 0.0f64;
            for command in list.commands() {
                let (bounds, transform) = match command {
                    RenderCommand::Shape { shape, transform, .. } => {
                        (shape.path.control_bounds(), *transform)
                    }
                    RenderCommand::Image { image, transform, .. } => {
                        (Rect::from_origin_size(stage_core::Point::ZERO, image.size), *transform)
                    }
                    _ => continue,
                };
                let mapped = transform.apply_rect(bounds).intersect(whole);
                covered += mapped.width().to_pt().max(0.0) * mapped.height().to_pt().max(0.0);
            }

            let mut canvas = Canvas::filled(width, height, background);
            // The **minimum** of several runs, not the mean. A frame time has a
            // floor and a long tail: the floor is what the machine can do and
            // the tail is what else it was doing. Averaging measures the other
            // programs. Taking the mean here is what made the first version of
            // this report noise.
            let time = |canvas: &mut Canvas, threads: usize| {
                scene_render::render_across_with(scene, canvas, camera, None, &frame, threads);
                (0..7)
                    .map(|_| {
                        canvas.clear(background);
                        let started = std::time::Instant::now();
                        scene_render::render_across_with(
                            scene, canvas, camera, None, &frame, threads,
                        );
                        started.elapsed().as_secs_f64() * 1000.0
                    })
                    .fold(f64::INFINITY, f64::min)
            };
            let one = time(&mut canvas, 1);
            let many = time(&mut canvas, cores);
            println!(
                "{which:<11} {:>5} {:>9} {:>9.1} {one:>8.2} {many:>8.2} {:>6.2}",
                index + 1,
                list.len(),
                covered / canvas_area * 100.0,
                many / one,
            );
        }
    }
}

/// What the clips in the reference decks actually are.
///
/// `clipped` is one command in one deck, and it is the only thing keeping the
/// GPU from drawing every state of both. Whether that is worth a stencil-based
/// clip, a scissor rectangle, or nothing at all depends on the shape, so this
/// looks rather than guesses.
#[test]
#[ignore = "a diagnostic, not an assertion"]
fn what_shape_are_the_clips() {
    for which in ["stress", "demo"] {
        let width = 1920u32;
        let mut walk = Walk::open(which, width);
        let scenes = walk.states();
        let frame = scene_render::Frame::new(&walk.session.deck.textures);

        for (state, (scene, camera)) in scenes.iter().enumerate() {
            let mut list = RenderList::new();
            scene_render::record(scene, *camera, &frame, &mut list);
            for (index, clip) in list.clips().iter().enumerate() {
                let flat = clip.path.flatten(clip.transform, 0.1);
                let points: usize = flat.iter().map(|c| c.points.len()).sum();
                let bounds = clip.path.control_bounds();
                let device = clip.transform.apply_rect(bounds);
                let whole = [device.min.x, device.min.y, device.max.x, device.max.y]
                    .iter()
                    .all(|v| v.to_pt().fract().abs() < 1e-6);
                println!(
                    "{which} state {:>2} clip {index}: {} contour(s), {points} point(s), \
                     parent {:?}, device {:.2},{:.2} to {:.2},{:.2}{}",
                    state + 1,
                    flat.len(),
                    clip.parent.map(stage_render::ClipId::index),
                    device.min.x.to_pt(),
                    device.min.y.to_pt(),
                    device.max.x.to_pt(),
                    device.max.y.to_pt(),
                    if whole { "  (whole pixels)" } else { "" },
                );
            }
        }
    }
}

/// What a camera that is not axis-aligned does to the coverage above.
///
/// The table in `how_much_of_the_reference_decks_the_gpu_can_draw` is recorded
/// under a uniform scale, which is what a presenter sees before touching the
/// camera. §18 requires the camera to rotate, and a rotation is exactly the
/// thing that can turn a command the GPU draws into one it declines — a clip
/// that was an axis-aligned rectangle in device space is not one any more.
///
/// Detail windows were this same shape of gap and cost a frozen screen, so this
/// asks the question rather than assuming the answer.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_a_rotated_camera_costs_the_gpu() {
    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920, 1080);
    let target = device.render_target(width, height).expect("a render target");

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let scale = walk.scale;
        let scenes = walk.states();
        let frame = scene_render::Frame::new(&walk.session.deck.textures);

        // A sweep rather than one rotation. Each of these is something a
        // presenter can actually do -- §18 requires zoom, pan and rotation --
        // and each stresses a different decline path: orientation for the
        // clips, magnification for stroke half-widths and flattening, and a
        // mirror for the winding the stencil pass accumulates.
        let turn = |deg: f64| stage_core::Transform::rotate(stage_core::Angle::deg(deg));
        let at = |s: f64| stage_core::Transform::uniform_scale(scale * s);
        let mirror = stage_core::Transform::scale(-1.0, 1.0);
        for (name, camera) in [
            ("upright", at(1.0)),
            ("rotated 7 degrees", at(1.0).pre_concat(turn(7.0))),
            ("rotated 45 degrees", at(1.0).pre_concat(turn(45.0))),
            ("rotated -90 degrees", at(1.0).pre_concat(turn(-90.0))),
            ("zoomed in 12x", at(12.0)),
            ("zoomed in 12x, turned", at(12.0).pre_concat(turn(23.0))),
            ("zoomed out to 0.15x", at(0.15)),
            ("zoomed out, turned", at(0.15).pre_concat(turn(-13.0))),
            ("mirrored horizontally", at(1.0).pre_concat(mirror)),
            ("mirrored and turned", at(1.0).pre_concat(mirror).pre_concat(turn(31.0))),
        ] {
            let mut total = Executed::default();
            let mut clip_entries = 0usize;
            for (scene, _) in &scenes {
                let mut list = RenderList::new();
                scene_render::record(scene, camera, &frame, &mut list);
                clip_entries += list.clips().len();
                let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
                add(&mut total, &drawn);
            }
            let commands = total.shapes_drawn + total.declined();
            println!(
                "{which:12} {name:22}  drawn {:5} of {commands:5}  declined {:4} \
                 (clipped {}, aa {}, stroked {}, layers {})  clips recorded {clip_entries}",
                total.shapes_drawn,
                total.declined(),
                total.clipped,
                total.needs_antialiasing,
                total.stroked,
                total.layers,
            );
            // The answer is now "nothing", so say so rather than leaving a
            // future reader to compare two rows by eye. Ignored by default like
            // every measurement here, but it fails loudly when it is run.
            assert_eq!(
                total.declined(),
                0,
                "{which} {name}: a declined frame is not presented, so this is a frozen slide"
            );
        }
    }
}

/// Whether submitting a draw is what a GPU frame is actually spent on.
///
/// The open list has had "merge the draw calls" on it since a fill became a
/// stencil pass and a cover pass — two draws and two state changes per shape.
/// Merging them needs to know which paths overlap, which is its own problem, so
/// the question worth answering first is whether it would buy anything.
///
/// The measurement is the *same* shape count at two sizes. A 60x40 rectangle
/// covers 2400 pixels and a 3x3 covers nine, so what they share is submission
/// and what separates them is fill. The slope against the count is the
/// per-shape cost of asking the GPU to draw at all.
///
/// # Everything is warmed first, and that is not a formality
///
/// A first version warmed each scene once and timed it immediately. It reported
/// that a 3x3 rectangle costs **three times** what a 60x40 one does, stably
/// across repeated runs -- which is impossible, since the small one does
/// strictly less work with identical geometry. Reversing the order moved the
/// effect with it: whichever size ran *first* cost 2.36 microseconds a shape,
/// and whichever ran second cost 0.6.
///
/// It was the vertex buffer growing to fit four thousand shapes, paid once by
/// whichever configuration got there first. Both sizes are now warmed at every
/// count before anything is timed. The lesson is the ordinary one and it still
/// caught me: a per-run warm-up warms the run, not the process.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_submitting_a_draw_costs() {
    use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
    use stage_render::TextureCache;
    use stage_scene::{Scene, Shape};

    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920u32, 1080u32);
    let target = device.render_target(width, height).expect("a render target");

    let sizes = [("60x40 (with fill)", 60.0, 40.0), ("3x3 (submission)", 3.0, 3.0)];
    let counts = [0usize, 100, 1000, 4000];
    let build = |w: f64, h: f64, count: usize| {
        let mut scene = Scene::new();
        for i in 0..count {
            let x = ((i * 37) % 1800) as f64;
            let y = ((i * 53) % 1000) as f64;
            scene.add_shape(
                None,
                Shape::filled(
                    Path::rect(Rect::from_origin_size(
                        Point::new(Abs::pt(x), Abs::pt(y)),
                        Size::new(Abs::pt(w), Abs::pt(h)),
                    )),
                    Paint::solid(Color::rgb(200, 80, 40)),
                ),
            );
        }
        scene
    };

    let textures = TextureCache::new();
    // Every size at every count, before anything is timed. See above.
    for (_, w, h) in sizes {
        for count in counts {
            let scene = build(w, h, count);
            let frame = scene_render::Frame::new(&textures);
            let mut list = RenderList::new();
            scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);
            device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
            let warm = execute(&mut device, &target, &list, &frame).expect("execute");
            assert!(warm.complete(), "{warm:?}");
        }
    }
    device.flush(&target).expect("flush");

    println!("\n           per-frame cost by shape count, at two sizes");
    let mut slopes = Vec::new();
    let mut empty = 0.0f64;
    for (label, w, h) in sizes {
        let mut points = Vec::new();
        for count in counts {
            let scene = build(w, h, count);
            let frame = scene_render::Frame::new(&textures);
            let mut list = RenderList::new();
            scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

            let runs = 20;
            let started = std::time::Instant::now();
            for _ in 0..runs {
                device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
                execute(&mut device, &target, &list, &frame).expect("execute");
            }
            device.flush(&target).expect("flush");
            let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
            let note = if count == 0 { "  <- clear and resolve alone" } else { "" };
            println!("  {label:18} {count:5} shapes  {each:6.2} ms{note}");
            if count == 0 {
                empty = each;
            }
            points.push((count as f64, each));
        }
        // Slope between the two largest counts, where the fixed cost of a clear
        // and a resolve has been left behind.
        let (n0, t0) = points[2];
        let (n1, t1) = points[3];
        let per = (t1 - t0) / (n1 - n0) * 1000.0;
        println!("  {label:18} marginal cost {per:.3} us per shape");
        slopes.push(per);
    }

    // And what that is worth on a real frame, which is the only number that
    // decides whether merging draws is work worth doing. Measured from the
    // decks that are here rather than pinned: the numbers this used to carry
    // were the retired reference decks' command counts and frame times
    // (ADR-0017) relabelled with the surviving decks' names, so the
    // percentage it printed was about two decks nobody can run.
    let submission = slopes[1];
    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let rgba = walk.background.to_rgba8().map(|c| f32::from(c) / 255.0);
        let scenes = walk.states();
        let frame = scene_render::Frame::new(&walk.session.deck.textures);
        let lists: Vec<RenderList<'_>> = scenes
            .iter()
            .map(|(scene, camera)| {
                let mut list = RenderList::new();
                scene_render::record(scene, *camera, &frame, &mut list);
                list
            })
            .collect();
        if lists.is_empty() {
            continue;
        }
        let commands: usize = lists.iter().map(|list| list.commands().len()).sum();

        // Once through for the cold uploads and shader compiles, then timed
        // over the whole deck and reported per state, which is what one frame
        // of it is.
        for list in &lists {
            device.clear(&target, rgba);
            execute(&mut device, &target, list, &frame).expect("execute");
        }
        device.flush(&target).expect("flush");
        let runs = 5;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            for list in &lists {
                device.clear(&target, rgba);
                execute(&mut device, &target, list, &frame).expect("execute");
            }
        }
        device.flush(&target).expect("flush");
        let frame_ms = started.elapsed().as_secs_f64() * 1000.0 / (runs * lists.len()) as f64;

        let per_state = commands as f64 / lists.len() as f64;
        let cost = per_state * submission / 1000.0;
        println!(
            "\n  {which}: {} states, {per_state:.0} commands a state, {cost:.3} ms of \
             submission against a {frame_ms:.2} ms frame ({:.1}%); an empty frame is \
             {empty:.2} ms ({:.0}% of it)",
            lists.len(),
            cost * 100.0 / frame_ms,
            empty * 100.0 / frame_ms
        );
    }
}

/// Where a real deck's GPU frame goes, measured on the GPU's own clock.
///
/// The question left open twice: submission is about 0.04 ms a state, so what
/// is the rest? Two earlier attempts to answer it were thrown away, one because
/// it stopped the clock while the GPU was still working and one because
/// synchronising cost more than the thing it timed. `Device::timer` is the
/// instrument built to replace them, and `tests/timing.rs` is where it is
/// checked before anything here trusts it.
///
/// The method is subtraction: draw every state, then draw them again with a
/// category of node hidden, and take the difference. `Scene::set_visible` is the
/// deck's own mechanism and a hidden node is exactly what the recorder already
/// skips, so nothing here is a path only the measurement uses.
///
/// **Every list is recorded before the window opens.** A timestamp records when
/// the GPU passes a point in the command stream, so CPU work between the two
/// marks shows up as the GPU sitting idle -- recording inside the window would
/// measure the recorder.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn where_a_gpu_frame_goes() {
    use stage_core::Transform;
    use stage_scene::NodeKind;

    let mut device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format_args!("{error}"));
            return;
        }
    };
    let (width, height) = (1920u32, 1080u32);
    let target = device.render_target(width, height).expect("a render target");
    let timer = device.timer().expect("a timer");

    for which in ["stress", "demo"] {
        let mut walk = Walk::open(which, width);
        let background = walk.background;
        // Cloned out of the walk, because the figures are hidden further down
        // by mutating the scenes -- which the session owns, and which a walk
        // through it would put back on the next state change.
        let scenes = walk.states();
        let mut deck_scenes: Vec<stage_scene::Scene> =
            scenes.iter().map(|(scene, _)| scene.clone()).collect();
        let cameras: Vec<Transform> = scenes.iter().map(|(_, camera)| *camera).collect();
        let states = deck_scenes.len();
        let session = walk.session;
        let rgba = background.to_rgba8().map(|c| f32::from(c) / 255.0);

        // The whole deck in one window rather than one window a state: the
        // difference between two conditions is what is wanted, and bracketing
        // the lot keeps the per-state clears identical on both sides so they
        // cancel.
        let sweep = |device: &mut Device, scenes: &[stage_scene::Scene]| {
            let frame = scene_render::Frame::new(&session.deck.textures);
            let mut lists = Vec::with_capacity(states);
            let mut images = 0usize;
            // How many device pixels the figures actually cover, which is the
            // question "why is one deck's figure dearer than another's" turns
            // into. Clamped to the frame: a figure hanging off the edge is not
            // paid for outside it.
            let mut megapixels = 0.0f64;
            for (scene, camera) in scenes.iter().zip(&cameras) {
                let mut list = RenderList::new();
                scene_render::record(scene, *camera, &frame, &mut list);
                for command in list.commands() {
                    if !matches!(command, stage_render::RenderCommand::Image { .. }) {
                        continue;
                    }
                    let Some(bounds) = command.device_bounds() else { continue };
                    let w = (bounds.max.x.to_pt().min(f64::from(width))
                        - bounds.min.x.to_pt().max(0.0))
                    .max(0.0);
                    let h = (bounds.max.y.to_pt().min(f64::from(height))
                        - bounds.min.y.to_pt().max(0.0))
                    .max(0.0);
                    megapixels += w * h / 1.0e6;
                }
                lists.push(list);
            }

            let mut counted = false;
            let mut round = |device: &mut Device| {
                device.begin_timing(&timer);
                for list in &lists {
                    device.clear(&target, rgba);
                    let drawn = execute(device, &target, list, &frame).expect("execute");
                    // Counted on one round only. Accumulating across rounds and
                    // dividing by an assumed round count is arithmetic that
                    // goes wrong the moment the loop breaks early, which it is
                    // designed to do.
                    if !counted {
                        images += drawn.images_drawn;
                    }
                }
                counted = true;
                device.end_timing(&timer);
                device.read_timing(&timer).expect("read the clock")
            };

            // Rounds until one stops being faster than the last, with a floor,
            // exactly as `tests/timing.rs` does and for the same reason: a card
            // that has not boosted yet also produces two rounds that agree.
            let mut previous = f64::INFINITY;
            let mut best = f64::INFINITY;
            for index in 0..24 {
                let Some(ms) = round(device) else { continue };
                best = best.min(ms);
                if index >= 5 && ms > previous * 0.95 {
                    break;
                }
                previous = ms;
            }
            (best, images, megapixels)
        };

        let (whole, _, megapixels) = sweep(&mut device, &deck_scenes);
        let resident = device.uploaded_bytes();

        // The same again with a budget nothing can exceed. If a deck's textures
        // do not fit, the LRU evicts one to make room for the next and every
        // round re-uploads every figure -- which would look exactly like a
        // figure being expensive to *draw*, and is not.
        // Restored to whatever the *device* chose, not to a number written
        // here. This line said 256 MiB once, which was the default at the time
        // -- and the moment the budget started being sized from the card, that
        // stale constant silently put the second deck of the loop back on the
        // old budget and hid the very fix it was measuring.
        let chosen = device.upload_budget();
        device.set_upload_budget(8 * 1024 * 1024 * 1024);
        let (unbounded, _, _) = sweep(&mut device, &deck_scenes);
        let held = device.uploaded_bytes();
        device.set_upload_budget(chosen);

        let mut hidden = 0usize;
        for scene in &mut deck_scenes {
            let ids: Vec<_> = scene
                .nodes()
                .iter()
                .filter(|node| matches!(node.kind, NodeKind::Image(_) | NodeKind::Video(_)))
                .map(|node| node.id)
                .collect();
            hidden += ids.len();
            for id in ids {
                scene.set_visible(id, false);
            }
        }
        let (without_figures, still, _) = sweep(&mut device, &deck_scenes);
        assert_eq!(still, 0, "the figures were meant to be hidden");

        let states_f = states as f64;
        println!("\n{which}: {states} states at {width}x{height}, {hidden} figures");
        println!("  whole deck        {whole:7.3} ms   {:6.3} ms a state", whole / states_f);
        println!(
            "  without figures   {without_figures:7.3} ms   {:6.3} ms a state",
            without_figures / states_f
        );
        let figures = whole - without_figures;
        println!(
            "  the figures       {figures:7.3} ms   {:5.1}% of the frame, {:6.4} ms each",
            figures * 100.0 / whole,
            if hidden == 0 { 0.0 } else { figures / hidden as f64 }
        );
        println!(
            "                    {megapixels:7.1} Mpx covered across the deck,              {:6.3} ms a megapixel",
            if megapixels <= 0.0 { 0.0 } else { figures / megapixels }
        );
        println!(
            "  at the chosen {:.0} MiB budget the deck holds {:.0} MiB; given 8 GiB it holds {:.0} MiB",
            chosen as f64 / 1.048_576e6,
            resident as f64 / 1.048_576e6,
            held as f64 / 1.048_576e6
        );
        println!(
            "  whole deck, unbounded {unbounded:7.3} ms   {:6.3} ms a state ({:.2}x)",
            unbounded / states_f,
            whole / unbounded.max(f64::MIN_POSITIVE)
        );
    }
}

/// Every card on this machine, drawing the same real slides.
///
/// The measurement behind ADR-0016, and the one that says whether choosing an
/// adapter was worth doing. Two questions at once:
///
/// - **Does each card draw the same picture?** Compared against the software
///   renderer, which is the reference (§64), rather than against each other.
///   Two cards need not agree pixel for pixel in principle -- a multisample
///   pattern is the vendor's -- but each must agree with the reference to
///   within the same coverage-quantisation bound the census uses.
/// - **What does each cost?** Which is why the choice matters at all.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_each_adapter_draws_and_what_it_costs() {
    use stage_render::Canvas;
    use stage_render_d3d11::adapter;

    let Ok(found) = adapter::adapters() else {
        stage_testkit::skip("no DXGI here");
        return;
    };
    // Every card, not only what the policy would present on. This draws
    // offscreen and reads back, which is a supported path on a card that
    // drives no display -- it is *presenting* from one that is not (ADR-0016,
    // third amendment) -- and what a display-less card costs to draw is a
    // real number: on the AMD desktop the RX 9070 XT draws faster than the
    // integrated part that has the monitor, and a reader of this census
    // should see both numbers and the sentence saying why only one presents.
    let order: Vec<usize> = (0..found.len()).filter(|&i| !found[i].software).collect();
    if order.is_empty() {
        stage_testkit::skip("no hardware adapter");
        return;
    }
    let offered = adapter::preference(&found);
    for &which in &order {
        let card = &found[which];
        match card.why_not_presentable() {
            Some(why) => println!(
                "  {card}
    drawn offscreen here; not offered for presenting: {why}"
            ),
            None if offered.first() == Some(&which) => {
                println!(
                    "  {card}
    what a presentation would run on"
                );
            }
            None => println!("  {card}"),
        }
    }

    let (width, height) = (1920u32, 1080u32);
    // Both decks, not only the small one. The demo is five designed slides; the
    // stress deck is forty, and is where every drawing kind this project has is
    // exercised a comparable number of times -- including the blend (§19c),
    // whose partial mix is an opacity layer over a texture and which was
    // therefore in front of no card at all while this drew the demo alone.
    for which_deck in ["demo", "stress"] {
        let mut walk = Walk::open(which_deck, width);
        let background = walk.background;
        let scenes = walk.states();
        let states = scenes.len();
        let session = walk.session;

        for &which in &order {
            let card = &found[which];
            let mut device = match Device::with_adapter(&which.to_string()) {
                Ok(device) => device,
                Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
                Err(error) => {
                    stage_testkit::skip(format_args!("{card}: {error}"));
                    continue;
                }
            };
            let target = device.render_target(width, height).expect("a render target");
            let clear = background.to_rgba8().map(|c| f32::from(c) / 255.0);

            let (mut compared, mut worst_overall, mut worst_mean) = (0usize, 0u8, 0.0f64);
            let (mut total, mut worst_frame) = (0.0f64, 0.0f64);
            let mut declined = 0usize;
            for (scene, camera) in &scenes {
                let frame = scene_render::Frame::new(&session.deck.textures);
                let mut list = RenderList::new();
                scene_render::record(scene, *camera, &frame, &mut list);

                device.clear(&target, clear);
                let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
                if !drawn.complete() {
                    // Counted rather than passed over in silence. A card that
                    // draws thirty-nine of forty slides is a finding, and the
                    // bare `continue` this replaces made it read as a card that
                    // drew them all: the mean was over what was compared either
                    // way, and only the count said otherwise.
                    declined += 1;
                    continue;
                }
                let gpu = device.read_back(&target).expect("read back");

                let mut canvas = Canvas::filled(width, height, background);
                scene_render::execute(&list, &mut canvas, None, &frame);
                let software: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();

                let mut worst = 0u8;
                let mut sum = 0u64;
                for (a, b) in gpu.iter().zip(&software) {
                    let d = a.abs_diff(*b);
                    worst = worst.max(d);
                    sum += u64::from(d);
                }
                worst_overall = worst_overall.max(worst);
                worst_mean = worst_mean.max(sum as f64 / gpu.len() as f64);

                // Several frames, one flush. A read-back is not something a
                // presenter pays for, so timing one per frame measures the
                // harness -- the same correction
                // `what_a_real_frame_costs_on_each_backend` makes, and it is
                // worth a factor of four.
                let runs = 20;
                let started = std::time::Instant::now();
                for _ in 0..runs {
                    device.clear(&target, clear);
                    execute(&mut device, &target, &list, &frame).expect("execute");
                }
                device.read_back(&target).expect("flush");
                let ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
                total += ms;
                worst_frame = worst_frame.max(ms);
                compared += 1;
            }

            if compared == 0 {
                eprintln!("  {card}: drew nothing in full");
                continue;
            }
            println!();
            println!("{which_deck}, adapter {which}: {card}");
            println!(
                "  {compared} of {states} states at {width}x{height}, {} samples, budget {} MiB{}",
                target.samples(),
                device.upload_budget() / (1024 * 1024),
                if declined == 0 { String::new() } else { format!(" ({declined} declined)") }
            );
            println!(
                "  frame     mean {:6.2} ms, worst {worst_frame:6.2} ms",
                total / compared as f64
            );
            println!(
                "  agreement worst channel {worst_overall}, worst per-state mean {worst_mean:.4}"
            );
        }
    }
}
