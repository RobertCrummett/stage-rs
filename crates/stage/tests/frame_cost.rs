//! What one frame costs the software renderer (§30, §68).
//!
//! §30 asks for a stable sixty frames a second, and the renderer a talk uses
//! by default is the software rasterizer — the D3D11 backend is measured by
//! `crates/render-d3d11/tests/coverage.rs`, which was a stub when this file was
//! written. Whether that is a problem is a measurement, not an opinion, and
//! nothing measured it: the `D` overlay reports a frame rate to a presenter
//! standing in front of a window, which is the worst possible moment to learn
//! the answer.
//!
//! Reported rather than asserted. A threshold here would fail on somebody
//! else's machine for reasons that are about their machine.
//!
//! # Run these one at a time
//!
//! ```sh
//! cargo test --release -p stage --test frame_cost -- --ignored --nocapture --test-threads=1
//! ```
//!
//! **`--test-threads=1` is not optional.** These benchmarks each take every
//! core, and `cargo test` runs them concurrently by default, so they compete
//! with each other and report each other's contention as their own cost. Run in
//! parallel, `400 boxes` measured 118.5 ms against a true 27.6 — a 4.3x error,
//! and in the direction that sends the next day's work to the wrong subsystem.

use std::time::Instant;

use stage_core::{Color, Size, Transform};
use stage_render::{Canvas, scene_render};
use stage_runtime::Session;

/// A deck, with the assets this repository commits beside it.
///
/// **Not an `Option`, deliberately.** This probed `examples/<deck>/Figures`
/// after ADR-0017 moved the assets to `examples/assets`, found nothing, and
/// returned `None` — so this whole file printed "figures are not here" and
/// measured nothing for eleven commits. The figures it names are committed, so
/// their absence is a rename rather than a machine without them, and it must be
/// a failure. The inventory in `stage_testkit::required_assets` and its guard
/// are the general form of that rule.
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

/// How long it takes to draw every state once, at a real projector size.
///
/// The number §30's "sixty frames a second" is about, and the one nothing
/// measured until it turned out to be 78 ms.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_a_frame_costs_at_1920() {
    for which in ["stress", "demo"] {
        let deck = deck(which);
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let states = compiled.len();
        let page = Size::new(compiled.page.width, compiled.page.height);
        let scale = 1920.0 / page.width.to_pt();
        let height = (page.height.to_pt() * scale).round() as u32;
        let background = compiled.page.fill.unwrap_or(Color::BLACK);

        let mut session = Session::new(compiled);
        session.set_viewport(page);

        let mut worst = 0.0f64;
        let mut total = 0.0f64;
        let mut drawn = 0usize;
        for slide in 0..states {
            let Some(scene) = session.deck.slide(slide) else { continue };
            // Twice: the first pass warms whatever the cache warms, and a
            // presenter's second look at a slide is the common case.
            for pass in 0..2 {
                let mut canvas = Canvas::filled(1920, height, background);
                let started = Instant::now();
                scene_render::render(
                    scene,
                    &mut canvas,
                    Transform::uniform_scale(scale),
                    None,
                    &session.deck.textures,
                );
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                if pass == 1 {
                    worst = worst.max(ms);
                    total += ms;
                    drawn += 1;
                }
            }
        }
        let mean = if drawn > 0 { total / drawn as f64 } else { 0.0 };
        println!(
            "{which}: {drawn} slide(s) at 1920x{height} -- mean {mean:.1} ms, worst {worst:.1} ms \
             (16.7 ms is one frame at 60 Hz)"
        );
    }
}

/// Where the time goes, by content type.
///
/// §68 forbids optimising on intuition. Before anything is done about 78 ms a
/// frame, this says which of the three things a slide is made of costs it:
/// a full-bleed raster, vector paths, or text.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_each_kind_of_content_costs() {
    use stage_deck::prelude::*;

    let page = stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: Some(Color::BLACK),
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            font: Some("Arial".into()),
            size: Some(pt(40.0)),
            fill: Some(Color::WHITE),
            ..stage_doc::TextStyle::default()
        },
    };

    // Text: a slide's worth of words.
    let words: Content = (0..12)
        .map(|n| {
            place(Top + Left)
                .at(inches(0.6), inches(0.4 + f64::from(n) * 0.7))
                .body(text("The quick brown fox jumps over the lazy dog, twice over."))
        })
        .fold(Content::new(), |all, line| all + line);

    // Paths: many small filled shapes, the shape of a chart.
    let shapes: Content = (0..400)
        .map(|n| {
            let (x, y) = (f64::from(n % 40) * 0.4, f64::from(n / 40) * 0.9);
            place(Top + Left).at(inches(0.2 + x), inches(0.2 + y)).body(
                boxed().width(inches(0.35)).height(inches(0.8)).fill(Color::rgb(140, 197, 251)),
            )
        })
        .fold(Content::new(), |all, one| all + one);

    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    // The nine-megapixel earth, which is the largest raster in
    // `examples/assets`. This named a topographic map from a retired
    // reference deck (ADR-0017) for a while after it was gone, and the
    // measurement quietly became one of a missing-image placeholder.
    let raster =
        place(Top + Left).at(inches(0.0), inches(0.0)).body(image("earth.jpg").width(inches(16.0)));

    // An empty slide is the floor: whatever it costs is paid before anything is
    // drawn, and is the same on every frame of every deck.
    let full_bleed = place(Top + Left)
        .at(inches(0.0), inches(0.0))
        .body(boxed().width(inches(16.0)).height(inches(9.0)).fill(Color::rgb(20, 20, 30)));
    let one_box = place(Top + Left)
        .at(inches(1.0), inches(1.0))
        .body(boxed().width(inches(2.0)).height(inches(1.0)).fill(Color::WHITE));
    for (name, content) in [
        ("nothing at all", Content::new()),
        ("one full-screen rectangle", full_bleed),
        ("one box", one_box),
        ("text", words),
        ("400 boxes", shapes),
        ("one full-bleed raster", raster),
    ] {
        // No page fill: the canvas is already black, and a full-screen
        // rectangle drawn over it is the thing being measured elsewhere.
        let deck = stage::Deck::new()
            .size(page.width, page.height)
            .no_fill()
            .font("Arial")
            .assets(root.clone())
            .slide(content);
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let Some(scene) = compiled.slides.first().cloned() else { continue };
        let textures = &compiled.textures;

        let scale = 1920.0 / page.width.to_pt();
        let mut best = f64::INFINITY;
        for _ in 0..3 {
            let mut canvas = Canvas::filled(1920, 1080, Color::BLACK);
            let started = Instant::now();
            scene_render::render(
                &scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                textures,
            );
            best = best.min(started.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{name}: {best:.1} ms");
    }
}

/// Rendering across threads draws exactly what one thread draws.
///
/// The claim the whole thing rests on: a band's pixels depend on the scene and
/// on nothing in any other band, so splitting the canvas cannot change the
/// picture. Compared pixel for pixel, on real slides with images, text, vector
/// figures and transparency — not on a synthetic scene that might miss the case
/// that breaks.
#[test]
fn bands_draw_the_same_pixels_as_one_thread() {
    let deck = deck("stress");
    let mut compiled = deck.compile_lazily();
    compiled.finish_loading();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let scale = 1280.0 / page.width.to_pt();
    let height = (page.height.to_pt() * scale).round() as u32;
    let background = compiled.page.fill.unwrap_or(Color::BLACK);
    let states = compiled.len();
    let session = Session::new(compiled);

    let mut compared = 0;
    for slide in 0..states {
        let Some(scene) = session.deck.slide(slide) else { continue };
        let draw = |threads: usize| {
            let mut canvas = Canvas::filled(1280, height, background);
            scene_render::render_across(
                scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
                threads,
            );
            canvas
        };
        let one = draw(1);
        let many = draw(8);
        assert_eq!(
            one.pixels(),
            many.pixels(),
            "slide {} differs between one thread and eight",
            slide + 1
        );
        compared += 1;
    }
    assert!(compared > 20, "only {compared} slides compared");
    println!("{compared} slides identical across one thread and eight");
}

/// What the cores are worth, and where adding more stops helping.
///
/// The band count is capped at sixteen because of what this prints: sixteen
/// bands gave a mean frame of 15.1 ms, thirty-two 15.3, and sixty-four 19.9.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture"]
fn what_threads_buy() {
    let deck = deck("stress");
    let mut compiled = deck.compile_lazily();
    compiled.finish_loading();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let scale = 1920.0 / page.width.to_pt();
    let height = (page.height.to_pt() * scale).round() as u32;
    let background = compiled.page.fill.unwrap_or(Color::BLACK);
    let states = compiled.len();
    let session = Session::new(compiled);

    println!("{} cores available", std::thread::available_parallelism().map_or(0, |n| n.get()));
    for threads in [1usize, 2, 4, 8, 16] {
        let mut total = 0.0;
        let mut worst = 0.0f64;
        let mut drawn = 0;
        let mut slowest = 0usize;
        let mut clipped = false;
        for slide in 0..states {
            let Some(scene) = session.deck.slide(slide) else { continue };
            let mut canvas = Canvas::filled(1920, height, background);
            let started = Instant::now();
            scene_render::render_across(
                scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
                threads,
            );
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            total += ms;
            if ms > worst {
                worst = ms;
                slowest = slide + 1;
                clipped = scene.nodes().iter().any(|n| n.clip.is_some());
            }
            drawn += 1;
        }
        println!(
            "{threads:2} thread(s): mean {:.1} ms, worst {:.1} ms (slowest slide {slowest},              clips: {clipped})",
            total / f64::from(drawn),
            worst
        );
    }
}

/// What it costs to hand a finished frame to the window.
///
/// The renderer draws into `f32` colour and the window wants bytes, so every
/// frame is converted and copied. That is not part of `scene_render` and so was
/// never in any of the numbers above — which is exactly how a measured
/// improvement fails to show up in practice.
#[test]
fn what_presenting_a_frame_costs() {
    let canvas = Canvas::filled(1920, 1080, Color::rgb(20, 30, 40));

    let mut best = f64::INFINITY;
    for _ in 0..5 {
        let started = Instant::now();
        let rgba: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        best = best.min(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(rgba.len(), 1920 * 1080 * 4);
    }
    println!("allocate and convert, as the frame loop does: {best:.1} ms");

    // Against writing into a buffer that already exists.
    let mut reused = vec![0u8; 1920 * 1080 * 4];
    let mut best_reused = f64::INFINITY;
    for _ in 0..5 {
        let started = Instant::now();
        for (out, colour) in reused.as_chunks_mut::<4>().0.iter_mut().zip(canvas.pixels()) {
            out.copy_from_slice(&colour.to_rgba8());
        }
        best_reused = best_reused.min(started.elapsed().as_secs_f64() * 1000.0);
    }
    println!("into a buffer that already exists:          {best_reused:.1} ms");

    // What the frame loop actually does now.
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut best_parallel = f64::INFINITY;
    for _ in 0..5 {
        let started = Instant::now();
        canvas.write_rgba8_into(&mut reused, threads);
        best_parallel = best_parallel.min(started.elapsed().as_secs_f64() * 1000.0);
    }
    println!("across {threads} cores, as the loop does now:      {best_parallel:.1} ms");

    // And it produces exactly what the simple spelling did, which is the only
    // thing that must not change.
    let simple: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    assert_eq!(simple, reused, "the parallel conversion differs from the plain one");

    // What the loop really does: BGRA, straight into the window's own buffer,
    // which is one pass rather than a quantise and then a swizzle.
    let mut bgra = vec![0u8; 1920 * 1080 * 4];
    let mut best_bgra = f64::INFINITY;
    for _ in 0..5 {
        let started = Instant::now();
        canvas.write_bgra8_into(&mut bgra, threads);
        best_bgra = best_bgra.min(started.elapsed().as_secs_f64() * 1000.0);
    }
    println!("BGRA straight into the surface:            {best_bgra:.1} ms");

    // The channel order really is swapped, and nothing else is.
    for (rgba, bgra) in
        reused.as_chunks::<4>().0.iter().zip(bgra.as_chunks::<4>().0.iter()).take(4096)
    {
        assert_eq!([rgba[2], rgba[1], rgba[0], rgba[3]], *bgra);
    }

    // And what the old path cost on top: a second walk of every pixel.
    let mut best_swizzle = f64::INFINITY;
    for _ in 0..5 {
        let started = Instant::now();
        for (out, src) in
            bgra.as_chunks_mut::<4>().0.iter_mut().zip(reused.as_chunks::<4>().0.iter())
        {
            out[0] = src[2];
            out[1] = src[1];
            out[2] = src[0];
            out[3] = src[3];
        }
        best_swizzle = best_swizzle.min(started.elapsed().as_secs_f64() * 1000.0);
    }
    println!("the swizzle pass that is now gone:         {best_swizzle:.1} ms");
}

/// What writing a frame to disk costs.
///
/// `render`, `record` and the whole golden suite pay this per image, and it was
/// never measured either: a batch render of the radiometric deck is 16.6 s, of
/// which 6.0 is compiling and decoding figures and about 0.7 is drawing. The
/// rest is here.
#[test]
fn what_encoding_a_png_costs() {
    let canvas = Canvas::filled(1920, 1080, Color::rgb(20, 30, 40));
    let mut bytes = vec![0u8; 1920 * 1080 * 4];
    canvas.write_rgba8_into(&mut bytes, 1);

    let mut best = f64::INFINITY;
    let mut size = 0;
    for _ in 0..3 {
        let started = Instant::now();
        let png = stage_image::png::encode_rgba8(1920, 1080, &bytes).expect("encodes");
        best = best.min(started.elapsed().as_secs_f64() * 1000.0);
        size = png.len();
    }
    println!("encode 1920x1080 to PNG: {best:.0} ms, {} KB", size / 1024);
}

/// What a real slide is actually made of, and what the shapes cost.
///
/// The content benchmark above uses a slide that is *only* text, or *only*
/// boxes. That says what each kind costs and not what a talk is made of, and
/// the two answers can differ by an order of magnitude — every glyph is one
/// filled path, so a paragraph is hundreds of shapes and a figure is one image.
///
/// This counts them on the reference decks, so a decision about the glyph
/// cache is made against real content.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn what_a_real_slide_is_made_of() {
    for which in ["stress", "demo"] {
        let deck = deck(which);
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let states = compiled.len();
        let page = Size::new(compiled.page.width, compiled.page.height);
        let scale = 1920.0 / page.width.to_pt();
        let height = (page.height.to_pt() * scale).round() as u32;
        let background = compiled.page.fill.unwrap_or(Color::BLACK);

        let mut session = Session::new(compiled);
        session.set_viewport(page);

        let (mut shapes, mut images, mut worst_shapes, mut worst_at) = (0usize, 0usize, 0usize, 0);
        for slide in 0..states {
            let Some(scene) = session.deck.slide(slide) else { continue };
            let mut canvas = Canvas::filled(1920, height, background);
            let stats = scene_render::render(
                scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
            );
            shapes += stats.shapes_drawn;
            images += stats.images_drawn;
            if stats.shapes_drawn > worst_shapes {
                worst_shapes = stats.shapes_drawn;
                worst_at = slide;
            }
        }
        let per = shapes.checked_div(states).unwrap_or(0);
        println!(
            "{which}: {states} state(s) -- {shapes} shape(s) total, {per} a slide,              {images} image(s); busiest slide {worst_at} with {worst_shapes} shapes"
        );
    }
}

/// What the glyph cache is worth on a real deck, at a real projector size.
///
/// The synthetic benchmark (`stage-render`'s `atlas_bench`) measures twelve
/// lines of dense body text, which is not what a slide looks like. This is.
///
/// Three numbers, because only their relationship means anything:
///
/// - **cold** — the frame a state is first shown on. Every glyph is on its
///   first sighting, so nothing is cached and this must equal the uncached
///   cost. If it does not, the cache is charging for a frame it did not help.
/// - **warm** — every redraw after that: a live value ticking, a step fading,
///   a video playing, an overlay toggled. This is the common case for a slide
///   somebody is talking over.
/// - **moving** — a camera flight, where every glyph lands somewhere new every
///   frame and the cache must cost as close to nothing as bookkeeping allows.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn what_the_glyph_cache_is_worth() {
    let all = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    // Four as well as everything: a lecture-room laptop is not a workstation,
    // and a saving that only shows on twenty cores is not one a presenter gets.
    let mut counts = vec![4, all];
    counts.dedup();
    for cores in counts {
        for which in ["stress", "demo"] {
            let deck = deck(which);
            let mut compiled = deck.compile_lazily();
            compiled.finish_loading();
            let states = compiled.len();
            let page = Size::new(compiled.page.width, compiled.page.height);
            let scale = 1920.0 / page.width.to_pt();
            let height = (page.height.to_pt() * scale).round() as u32;
            let background = compiled.page.fill.unwrap_or(Color::BLACK);
            let camera = Transform::uniform_scale(scale);

            let mut session = Session::new(compiled);
            session.set_viewport(page);

            let mut plain = 0.0f64;
            let (mut cold, mut warm, mut moving) = (0.0f64, 0.0f64, 0.0f64);
            let (mut warm_worst, mut blitted) = (0.0f64, 0usize);
            let mut drawn = 0usize;

            for slide in 0..states {
                let Some(scene) = session.deck.slide(slide) else { continue };
                drawn += 1;
                let textures = &session.deck.textures;

                let draw = |atlas: Option<&mut stage_render::GlyphAtlas>| {
                    let mut canvas = Canvas::filled(1920, height, background);
                    match atlas {
                        Some(atlas) => {
                            scene_render::prepare(scene, camera, canvas.tolerance(), atlas);
                            let frame = scene_render::Frame::new(textures).with_glyphs(atlas);
                            let started = Instant::now();
                            let stats = scene_render::render_across_with(
                                scene,
                                &mut canvas,
                                camera,
                                None,
                                &frame,
                                cores,
                            );
                            (started.elapsed().as_secs_f64() * 1000.0, stats.glyphs_blitted)
                        }
                        None => {
                            let started = Instant::now();
                            scene_render::render_across(
                                scene,
                                &mut canvas,
                                camera,
                                None,
                                textures,
                                cores,
                            );
                            (started.elapsed().as_secs_f64() * 1000.0, 0)
                        }
                    }
                };

                // Uncached, twice, taking the second so both paths are warm in
                // every sense except the one being measured.
                draw(None);
                plain += draw(None).0;

                let mut atlas = stage_render::GlyphAtlas::new();
                cold += draw(Some(&mut atlas)).0;
                // Second sighting admits; third and later hit.
                draw(Some(&mut atlas));
                let (ms, hit) = draw(Some(&mut atlas));
                warm += ms;
                warm_worst = warm_worst.max(ms);
                blitted += hit;

                // A camera that never lands twice in the same place.
                let mut flight = stage_render::GlyphAtlas::new();
                let mut total = 0.0;
                for step in 0..3 {
                    let moved =
                        Transform::uniform_scale(scale * (1.0 + f64::from(step) * 0.004_37));
                    let mut canvas = Canvas::filled(1920, height, background);
                    scene_render::prepare(scene, moved, canvas.tolerance(), &mut flight);
                    let frame = scene_render::Frame::new(textures).with_glyphs(&flight);
                    let started = Instant::now();
                    scene_render::render_across_with(
                        scene,
                        &mut canvas,
                        moved,
                        None,
                        &frame,
                        cores,
                    );
                    total += started.elapsed().as_secs_f64() * 1000.0;
                }
                moving += total / 3.0;
            }

            let n = drawn.max(1) as f64;
            println!(
                "{which}: {drawn} states at 1920 across {cores} cores\n  \
             uncached {:>6.1} ms   cold {:>6.1} ms   warm {:>6.1} ms   moving {:>6.1} ms\n  \
             warm is {:.2}x uncached, moving is {:.2}x; worst warm frame {warm_worst:.1} ms; \
             {blitted} glyphs blitted",
                plain / n,
                cold / n,
                warm / n,
                moving / n,
                warm / plain,
                moving / plain,
            );
        }
    }
}

/// Where a software frame actually goes, now.
///
/// The breakdown in `docs/architecture/rendering.md` predates the command seam,
/// the glyph cache and the row sampler, and one of its conclusions has since
/// been retracted. This measures the current phases against each other so the
/// next piece of work is chosen from data rather than from that history.
///
/// **Minimums, not means.** A frame time has a floor and a long tail: the floor
/// is what the machine can do and the tail is what else it was doing. Averaging
/// measures the other programs, which is how a earlier reading in this
/// repository turned out to be noise.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn where_a_software_frame_goes() {
    use stage_render::RenderList;

    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let (width, height) = (1920u32, 1080u32);

    for which in ["stress", "demo"] {
        let deck = deck(which);
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let scale = f64::from(width) / compiled.page.width.to_pt();
        let background = compiled.page.fill.unwrap_or(Color::BLACK);
        let states = compiled.len();
        let session = Session::new(compiled);

        fn best(mut run: impl FnMut()) -> f64 {
            run();
            (0..7)
                .map(|_| {
                    let started = Instant::now();
                    run();
                    started.elapsed().as_secs_f64() * 1000.0
                })
                .fold(f64::INFINITY, f64::min)
        }

        let (mut record, mut one, mut banded, mut pooled, mut in_bands, mut present, mut counted) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0usize);
        for slide in 0..states {
            let Some(scene) = session.deck.slide(slide) else { continue };
            let camera = Transform::uniform_scale(scale);
            let frame = scene_render::Frame::new(&session.deck.textures);

            record += best(|| {
                let mut list = RenderList::new();
                scene_render::record(scene, camera, &frame, &mut list);
            });

            // Drawing on one thread, with no band copies at all: the pixel work
            // and nothing else.
            let mut canvas = Canvas::filled(width, height, background);
            let mut list = RenderList::new();
            scene_render::record(scene, camera, &frame, &mut list);
            one += best(|| {
                canvas.clear(background);
                scene_render::execute(&list, &mut canvas, None, &frame);
            });

            // The same drawing across the cores, which adds the band copies and
            // the thread spawns.
            let mut across = Canvas::filled(width, height, background);
            banded += best(|| {
                across.clear(background);
                scene_render::render_across_with(scene, &mut across, camera, None, &frame, cores);
            });

            // And through a pool held across frames, which is what the live
            // renderer does. The difference is the sixteen band allocations
            // that no longer happen.
            let mut bands = stage_render::Bands::new();
            pooled += best(|| {
                // No clear: the bands fill themselves with the page colour,
                // which is what `SoftwareRenderer` does for the first draw of a
                // frame. Clearing here as well would be writing the canvas
                // twice, which is the thing this measures the removal of.
                bands.execute_across_from(
                    &list,
                    &mut across,
                    &frame,
                    cores,
                    stage_render::Seed::Fill(background),
                );
            });

            // And the way the live renderer does it: the bands *are* the frame,
            // so there is no copy back and the window is written straight from
            // them. `banded + pooled` above still copies back.
            let mut owned = stage_render::Bands::new();
            owned.fit_frame(width, height, cores, 0.1);
            let mut window = vec![0u8; (width * height * 4) as usize];
            in_bands += best(&mut || {
                owned.draw(&list, &frame, Some(background));
                owned.write_bgra8_into(&mut window);
            });

            // Handing it to the window: quantise to bytes in the window's own
            // channel order.
            let mut out = vec![0u8; (width * height * 4) as usize];
            present += best(|| across.write_bgra8_into(&mut out, cores));

            counted += 1;
        }

        let n = counted as f64;
        println!("\n{which}: {counted} states at {width}x{height}, {cores} cores, per-state means");
        println!("  record                 {:6.2} ms", record / n);
        println!("  draw, one thread       {:6.2} ms", one / n);
        println!("  draw, banded           {:6.2} ms", banded / n);
        println!("  draw, banded + pooled  {:6.2} ms", pooled / n);
        println!("  hand to the window     {:6.2} ms", present / n);
        println!(
            "  draw + window, in bands{:6.2} ms  (against {:.2} for the two above)",
            in_bands / n,
            (pooled + present) / n
        );
        println!(
            "  banding saves          {:6.2} ms of {:.2}, and the present is {:.0}% of the total",
            one / n - banded / n,
            one / n,
            present / (banded + present) * 100.0,
        );
    }
}

/// What the band copies cost, and what a cheaper canvas would save.
///
/// The two candidates for the largest cost in a software frame, sized against
/// each other so the choice between them is not a guess. One moves every
/// reference image and one does not, so the numbers matter.
#[test]
#[ignore = "a measurement, not an assertion: run with --ignored --nocapture --test-threads=1"]
fn what_the_two_remedies_would_buy() {
    use stage_render::RenderList;

    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let (width, height) = (1920u32, 1080u32);
    let bands = 16u32;

    let best = |run: &mut dyn FnMut()| {
        run();
        (0..7)
            .map(|_| {
                let started = Instant::now();
                run();
                started.elapsed().as_secs_f64() * 1000.0
            })
            .fold(f64::INFINITY, f64::min)
    };

    for which in ["stress", "demo"] {
        let deck = deck(which);
        let mut compiled = deck.compile_lazily();
        compiled.finish_loading();
        let scale = f64::from(width) / compiled.page.width.to_pt();
        let background = compiled.page.fill.unwrap_or(Color::BLACK);
        let states = compiled.len();
        let session = Session::new(compiled);

        let (mut banded, mut bare, mut pooled, mut convert, mut copy, mut counted) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0usize);
        for slide in 0..states {
            let Some(scene) = session.deck.slide(slide) else { continue };
            let camera = Transform::uniform_scale(scale);
            let frame = scene_render::Frame::new(&session.deck.textures);
            let mut list = RenderList::new();
            scene_render::record(scene, camera, &frame, &mut list);

            let mut canvas = Canvas::filled(width, height, background);
            banded += best(&mut || {
                canvas.clear(background);
                scene_render::render_across_with(scene, &mut canvas, camera, None, &frame, cores);
            });

            // The same drawing, band by band, with no seeding and no copying
            // back: what banding would cost if a band could write into the
            // canvas's own rows.
            let rows = height.div_ceil(bands);
            let mut strips: Vec<Canvas> = (0..bands)
                .map(|i| Canvas::band(width, i * rows, rows.min(height - i * rows), 0.1))
                .collect();
            bare += best(&mut || {
                std::thread::scope(|scope| {
                    for strip in &mut strips {
                        let frame = &frame;
                        let list = &list;
                        scope.spawn(move || {
                            strip.clear(background);
                            scene_render::execute(list, strip, None, frame);
                        });
                    }
                });
            });

            // The same again, but seeded and copied back exactly as
            // `render_across_with` does. The difference from `bare` is the
            // copies; the difference from `banded` is the allocation and the
            // zeroing of sixteen band buffers.
            let row_pixels = width as usize;
            let band_pixels = row_pixels * rows as usize;
            pooled += best(&mut || {
                std::thread::scope(|scope| {
                    for (strip, chunk) in strips.iter_mut().zip(canvas.pixels().chunks(band_pixels))
                    {
                        let frame = &frame;
                        let list = &list;
                        scope.spawn(move || {
                            strip.pixels_mut()[..chunk.len()].copy_from_slice(chunk);
                            scene_render::execute(list, strip, None, frame);
                        });
                    }
                });
                for (chunk, strip) in canvas.pixels_mut().chunks_mut(band_pixels).zip(&strips) {
                    chunk.copy_from_slice(&strip.pixels()[..chunk.len()]);
                }
            });

            // The two passes that would go away: seeding a band and copying it
            // back, which is the canvas read once and written once.
            let source: Vec<stage_core::Color> = canvas.pixels().to_vec();
            let mut sink = vec![stage_core::Color::BLACK; source.len()];
            copy += best(&mut || {
                sink.copy_from_slice(&source);
            });

            let mut out = vec![0u8; (width * height * 4) as usize];
            convert += best(&mut || canvas.write_bgra8_into(&mut out, cores));
            counted += 1;
        }

        let n = counted as f64;
        println!("\n{which}: {counted} states at {width}x{height}, {cores} cores");
        println!("  banded draw, as it is        {:6.2} ms", banded / n);
        println!("  the same with no band copies {:6.2} ms", bare / n);
        println!("  pooled buffers, still copied {:6.2} ms", pooled / n);
        println!("  one full canvas copy         {:6.2} ms", copy / n);
        println!("  f32 -> BGRA8 for the window  {:6.2} ms", convert / n);
        println!("  pooling the buffers alone would save {:6.2} ms", (banded - pooled) / n);
        println!("  and removing the copies too,         {:6.2} ms", (banded - bare) / n);
    }
}
