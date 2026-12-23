//! The GPU's own clock, and whether it can be believed.
//!
//! A measurement instrument has to be checked before its readings are, and this
//! backend has now had two timings that looked like results and were not: one
//! that stopped the clock while the GPU was still working, and one whose
//! synchronisation cost more than the thing it was timing. `Timer` is the
//! replacement, and these are the tests that say it works — not that a number
//! came out, but that the number *responds to the thing it claims to measure*.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Size, Transform};
use stage_render::{RenderList, TextureCache, scene_render};
use stage_render_d3d11::{Device, DeviceError, Timer, execute};
use stage_scene::{Scene, Shape};

const W: u32 = 1920;
const H: u32 = 1080;

/// Held for the length of every test in this file.
///
/// These measure a shared piece of hardware, and cargo runs a binary's tests on
/// several threads by default. Two of them timing the GPU at once do not merely
/// add noise: the readings stop being repeatable at all, which is the one
/// property the file exists to establish. The rest of this crate's measurements
/// ask for `--test-threads=1`; the gate runs `cargo test --workspace` and cannot
/// pass a flag per binary, so this enforces it instead of requesting it.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes the lock, surviving a panic in a test that held it before.
fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn device() -> Option<Device> {
    match Device::new() {
        Ok(device) => Some(device),
        // A missing device is a machine without a GPU; a wrong vtable is a bug
        // in this crate and must never read as "skipped". Same split as the
        // rest of the suite.
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            println!("no device on this machine ({error}); skipping");
            None
        }
    }
}

/// A scene of `count` filled rectangles, each `size` across.
fn rectangles(count: usize, size: f64) -> Scene {
    let mut scene = Scene::new();
    for i in 0..count {
        let x = ((i * 37) % 1600) as f64;
        let y = ((i * 53) % 900) as f64;
        scene.add_shape(
            None,
            Shape::filled(
                Path::rect(Rect::from_origin_size(
                    Point::new(Abs::pt(x), Abs::pt(y)),
                    Size::new(Abs::pt(size), Abs::pt(size)),
                )),
                Paint::solid(Color::rgb(200, 80, 40)),
            ),
        );
    }
    scene
}

/// Draws a scene repeatedly and reports what the GPU clock says it costs.
///
/// The minimum over a round of runs: a frame can be interrupted but cannot be
/// faster than it is. A disjoint window is discarded rather than counted, which
/// is the whole point of asking for one.
///
/// # Rounds until the reading stops falling
///
/// A GPU idles at a low clock and takes sustained work to boost, and **a
/// minimum does not save you from that** — if the card is asleep for all twenty
/// runs, all twenty are slow and so is their minimum.
///
/// Two fixed warm-ups were tried and both were too short. One draw left a test
/// whose first scene was empty measuring 2000 rectangles at 3.5 ms where
/// another test measured 4000 at 1.5. Forty milliseconds was better and still
/// wrong: the same scene measured twice in a row read 3.46 ms and then 0.70,
/// reproducibly, because the second reading inherited the first one's work.
///
/// Guessing a longer constant would only move the boundary. This runs rounds
/// until one stops being meaningfully faster than the round before it, which is
/// the card telling us it has finished boosting rather than us assuming when.
fn gpu_ms(
    device: &mut Device,
    target: &stage_render_d3d11::RenderTarget,
    timer: &Timer,
    scene: &Scene,
    runs: usize,
) -> f64 {
    let textures = TextureCache::new();
    let frame = scene_render::Frame::new(&textures);
    let mut list = RenderList::new();
    scene_render::record(scene, Transform::IDENTITY, &frame, &mut list);

    // The target is the caller's and is reused between scenes. It was allocated
    // per call once, and a fresh 1920x1080 eight-sample target costs enough on
    // first use that whichever scene got a new one read high -- the same order
    // effect as the vertex buffer, in a different resource.
    let mut round = || {
        let mut best = f64::INFINITY;
        let mut disjoint = 0usize;
        for _ in 0..runs {
            device.clear(target, [0.0, 0.0, 0.0, 1.0]);
            device.begin_timing(timer);
            execute(device, target, &list, &frame).expect("execute");
            device.end_timing(timer);
            match device.read_timing(timer).expect("read the clock") {
                Some(ms) => best = best.min(ms),
                None => disjoint += 1,
            }
        }
        assert!(
            disjoint < runs,
            "every window was disjoint, so nothing was measured -- \
             the GPU never held a steady clock"
        );
        best
    };

    // A floor of six rounds before convergence is allowed, because "two rounds
    // agreed" is also what a card that has not started boosting yet looks like.
    // Without it, a test whose only measurement started cold stopped after two
    // slow rounds and reported 1000 rectangles at 1.40 ms while another test
    // measured 2000 of them at 0.76.
    const SETTLED: usize = 6;
    let mut previous = round();
    let mut best = previous;
    for index in 0..24 {
        let this = round();
        best = best.min(this);
        if index + 2 >= SETTLED && this > previous * 0.95 {
            return best;
        }
        previous = this;
    }
    best
}

#[test]
fn the_clock_reports_something_and_it_is_not_absurd() {
    let _exclusive = exclusive();
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a render target");
    let timer = device.timer().expect("a timer");
    let ms = gpu_ms(&mut device, &target, &timer, &rectangles(1000, 40.0), 20);
    println!("  1000 rectangles: {ms:.3} ms on the GPU clock");

    // Deliberately loose. A tight bound here would be a claim about this
    // machine's GPU, which is not what is being tested; what is being tested is
    // that the number is a duration rather than a stuck zero or a garbage
    // division. Both failure modes this replaces would land outside it.
    assert!(ms > 0.0, "a thousand rectangles cannot take no time at all");
    assert!(ms < 1000.0, "a thousand rectangles cannot take a second: {ms} ms");
}

#[test]
fn drawing_more_takes_longer() {
    // The property that makes the instrument worth anything: the reading has to
    // move with the work. The two timings that this type replaces both failed
    // exactly here -- one of them reported a *negative* cost for adding the
    // figures to a deck, which is how it announced that it was noise.
    let _exclusive = exclusive();
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a render target");
    let timer = device.timer().expect("a timer");

    let few = gpu_ms(&mut device, &target, &timer, &rectangles(200, 40.0), 20);
    let many = gpu_ms(&mut device, &target, &timer, &rectangles(4000, 40.0), 20);
    println!("  200 rectangles {few:.3} ms, 4000 rectangles {many:.3} ms ({:.1}x)", many / few);

    assert!(
        many > few * 2.0,
        "twenty times the shapes must take clearly longer, not {many:.3} ms against {few:.3}"
    );
}

#[test]
fn covering_more_pixels_takes_longer() {
    // The other axis, and the one a CPU-side timing is blind to by
    // construction: identical draw counts, identical vertex buffers -- only the
    // area covered differs. A clock that stops before the GPU has drawn
    // anything cannot tell these apart at all.
    //
    // **Twenty shapes rather than two thousand, and a huge size difference
    // rather than a modest one.** A first version used 2000 rectangles at 3 and
    // 90 pixels and found them within 30% of each other, with the *small* ones
    // dearer. That is not a broken instrument, it is how GPUs work: a triangle
    // smaller than the rasterizer's quad wastes most of what it schedules, so
    // two thousand three-pixel rectangles are dominated by per-triangle
    // overhead rather than by their nine pixels. Comparing sizes at a high
    // count measures that overhead twice and the fill rate barely at all.
    //
    // At twenty shapes the per-draw cost is identical by construction and the
    // covered area differs by a factor of 250,000, so nothing else is left to
    // explain a difference.
    let _exclusive = exclusive();
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a render target");
    let timer = device.timer().expect("a timer");

    let small = gpu_ms(&mut device, &target, &timer, &rectangles(20, 3.0), 20);
    let large = gpu_ms(&mut device, &target, &timer, &rectangles(20, 1500.0), 20);
    // `small` can be below the clock's resolution, so the ratio is not printed
    // as a number that would read as infinite.
    println!("  20 rects at 3px {small:.4} ms, at 1500px {large:.4} ms");

    assert!(
        large > small * 5.0,
        "twenty shapes covering 250,000 times the area must take clearly longer, not {large:.4} ms against {small:.4}"
    );
}

#[test]
fn an_empty_frame_costs_almost_nothing_on_the_gpu() {
    // What the harness itself is worth, measured with the instrument rather
    // than assumed. A clear of a multisampled target is real work, so this is
    // not asserted to be zero -- only to be small beside the frames above,
    // which is what lets those be read as drawing rather than as overhead.
    let _exclusive = exclusive();
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a render target");
    let timer = device.timer().expect("a timer");

    let empty = gpu_ms(&mut device, &target, &timer, &Scene::new(), 20);
    let drawn = gpu_ms(&mut device, &target, &timer, &rectangles(2000, 40.0), 20);
    println!("  empty frame {empty:.3} ms, 2000 rectangles {drawn:.3} ms");

    assert!(empty < drawn, "an empty frame must be cheaper than a full one");
}

#[test]
fn the_same_scene_reads_the_same_every_time() {
    // Repeatability, which is what makes a *difference* between two readings
    // mean anything. Both timings that this type replaces would have failed
    // here: one of them produced a spread wide enough to make a deck's figures
    // cost minus sixteen milliseconds.
    //
    // Within one warmed session only. Absolute readings are **not** comparable
    // across sessions or across test functions -- a GPU's clock depends on what
    // it has been doing, and forty milliseconds of warm-up gets it boosted
    // rather than pinned. Every use of this timer must therefore compare
    // readings taken close together, which is what this test measures the
    // validity of.
    let _exclusive = exclusive();
    let Some(mut device) = device() else { return };
    let target = device.render_target(W, H).expect("a render target");
    let timer = device.timer().expect("a timer");
    let scene = rectangles(2000, 40.0);

    // Five readings, not two. The spread between them is the resolution of
    // this instrument: a difference smaller than it is not measurable, and
    // anything built on this timer has to be sized against it rather than
    // against the number of decimal places printed.
    let readings: Vec<f64> =
        (0..5).map(|_| gpu_ms(&mut device, &target, &timer, &scene, 20)).collect();
    let low = readings.iter().copied().fold(f64::INFINITY, f64::min);
    let high = readings.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let spread = (high - low) / high;
    println!("  same scene five times: {readings:.4?} ms, {:.1}% spread", spread * 100.0);

    assert!(
        spread < 0.25,
        "five readings of one scene must agree within a quarter, not {low:.4} to {high:.4}"
    );
}

#[test]
fn the_texture_budget_is_sized_from_the_card() {
    // The policy, checked without a GPU. `texture_budget_for` is pure so that
    // the interesting cases -- an integrated part reporting nothing, a card
    // reporting less than the old constant -- can be asserted on any machine
    // rather than only on one that happens to have them.
    let mib = 1024 * 1024;

    // A card with memory of its own gets a quarter of it.
    assert_eq!(Device::texture_budget_for(Some(8 * 1024 * mib)), 2 * 1024 * mib);
    assert_eq!(Device::texture_budget_for(Some(6210715648)), 6210715648 / 4);

    // And the floor, which is the half that matters. An integrated part
    // commonly reports nothing dedicated and borrows the system's memory; a
    // quarter of nothing would be *worse* than the constant this replaces,
    // which is the one outcome the change must not have.
    assert_eq!(Device::texture_budget_for(None), 256 * mib);
    assert_eq!(Device::texture_budget_for(Some(0)), 256 * mib);
    assert_eq!(Device::texture_budget_for(Some(128 * mib)), 256 * mib);

    // 302 MiB is what the ergodic deck needs, and 256 is what it used to be
    // given. Anything above a gigabyte of video memory must now clear it.
    assert!(
        Device::texture_budget_for(Some(2 * 1024 * mib)) > 302 * mib,
        "a two-gigabyte card must hold a deck that needs 302 MiB"
    );
}

#[test]
fn a_real_card_gives_a_deck_room_to_fit() {
    // The end of it, on the machine actually running this. What made the cliff
    // is that a working set 18% over the budget costs three to four times the
    // frame time; what this asserts is that the budget is no longer the thing
    // in the way.
    let _exclusive = exclusive();
    let Some(device) = device() else { return };
    let Some(memory) = device.video_memory() else {
        println!("no DXGI on this device; the floor applies and there is nothing to check");
        return;
    };
    let budget = device.upload_budget();
    println!(
        "  adapter reports {:.2} GiB, texture budget {:.0} MiB",
        memory as f64 / 1.073_741_824e9,
        budget as f64 / 1.048_576e6
    );
    assert_eq!(budget, Device::texture_budget_for(Some(memory)), "the budget must follow the card");
    assert!(budget >= 256 * 1024 * 1024, "never below the floor");
}
