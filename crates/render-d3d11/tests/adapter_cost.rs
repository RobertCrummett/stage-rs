//! What a present costs on each adapter, on this machine (ADR-0016, ADR-0020).
//!
//! The policy is "the adapter driving a display, then by memory", and the
//! reason is a measurement rather than a principle: on the AMD development
//! machine the monitor was plugged into the integrated Radeon, the policy of
//! the day chose the 16 GiB RX 9070 XT, every frame had to cross adapters to
//! reach the screen, and each `Present` took **two seconds**. A talk at half a
//! frame per second reads as frozen.
//!
//! That number is the whole argument, and until now it existed only in prose.
//! This measures it, per adapter, on whatever machine is running — so the claim
//! can be checked on a laptop as well as on the desktop it came from, and so
//! that a future policy change has something to be wrong against.
//!
//! # Why it asserts almost nothing
//!
//! The interesting number is a *ratio* between adapters on one machine, and
//! neither the number nor which card wins is a property this project controls.
//! So the only assertion is the one that would have caught the original defect:
//! **the adapter the policy chooses must not be dramatically slower to present
//! than one it passed over.** An order of magnitude is the bar, which the AMD
//! machine's two seconds against a millisecond cleared by three.
//!
//! Run it on its own to see the numbers:
//!
//! ```text
//! cargo test -p stage-render-d3d11 --test adapter_cost -- --nocapture
//! ```

// Direct3D, which only Windows has.
#![cfg(windows)]

use std::time::{Duration, Instant};

use stage_platform::{Window, WindowConfig};
use stage_render_d3d11::{DeviceError, Presenter, adapter};

/// Big enough that the present has real pixels to move — the cross-adapter copy
/// the AMD machine paid for is proportional to them, and a 320x180 window would
/// have hidden it.
///
/// `STAGE_PRESENT_SIZE=WxH` overrides it. That is how the *shape* of a cost is
/// found rather than its value: a copy across adapters grows with the pixels
/// and a weak card's clear barely does, so measuring at two sizes says which
/// of the two a slow adapter is suffering from.
fn size() -> (u32, u32) {
    let Ok(asked) = std::env::var("STAGE_PRESENT_SIZE") else { return (1280, 720) };
    let Some((w, h)) = asked.split_once('x') else { return (1280, 720) };
    match (w.trim().parse(), h.trim().parse()) {
        (Ok(w), Ok(h)) => (w, h),
        _ => (1280, 720),
    }
}

/// Presents to time. Enough to see past one slow first frame.
const FRAMES: usize = 30;

/// What presenting cost on one adapter.
struct Cost {
    adapter: adapter::Adapter,
    /// `None` when no device could be made on it, which is not a failure: a
    /// hybrid laptop can refuse a swapchain on the card without the display.
    presents: Option<Duration>,
}

/// Times `FRAMES` presents on one named adapter, or reports why not.
///
/// A window each time rather than one reused: a swapchain is bound to the
/// device it was made with, so measuring a second adapter means a second
/// device, and a second device wants its own window rather than a swapchain
/// swapped underneath the first.
fn cost_of(named: &adapter::Adapter) -> Cost {
    let (w, h) = size();
    let config = WindowConfig {
        title: format!("stage: {}", named.name),
        width: w,
        height: h,
        ..WindowConfig::default()
    };
    let Ok(window) = Window::new(&config) else {
        return Cost { adapter: named.clone(), presents: None };
    };
    let wanted = named.index.map(|index| index.to_string()).unwrap_or_else(|| named.name.clone());
    let mut presenter = match Presenter::for_window(&window, w, h, Some(&wanted)) {
        Ok(presenter) => presenter,
        // A wrong vtable is a defect in this crate and must never read as a
        // machine's limitation. Everything else here is one.
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            println!("    no device: {error}");
            return Cost { adapter: named.clone(), presents: None };
        }
    };

    // On the card the device actually landed on, which is the fact worth
    // reporting: a request that silently fell back would otherwise be timed as
    // though it had been honoured.
    let on = presenter.device().adapter().map(|a| a.name.clone()).unwrap_or_default();
    if on != named.name {
        println!("    asked for {}, got {on}", named.name);
    }

    // One present outside the measurement. The first is always the expensive
    // one — the swapchain's buffers are allocated on it — and including it
    // measures start-up rather than steady state.
    presenter.clear([0.1, 0.1, 0.12, 1.0]);
    let _ = presenter.present(false);

    let started = Instant::now();
    for frame in 0..FRAMES {
        // A different colour each time, so nothing downstream can decide the
        // frame is unchanged and skip the copy this is measuring.
        let k = frame as f32 / FRAMES as f32;
        presenter.clear([k, 1.0 - k, 0.5, 1.0]);
        if let Err(error) = presenter.present(false) {
            println!("    present failed after {frame} frame(s): {error}");
            return Cost { adapter: named.clone(), presents: None };
        }
    }
    let each = started.elapsed() / FRAMES as u32;
    Cost { adapter: named.clone(), presents: Some(each) }
}

#[test]
fn the_chosen_adapter_is_not_the_slow_one_to_present_from() {
    let Ok(found) = adapter::adapters() else {
        stage_testkit::skip("no DXGI here");
        return;
    };
    if Window::new(&WindowConfig::default()).is_err() {
        stage_testkit::skip("no interactive desktop here");
        return;
    }
    // The windows this opens go where a window goes by default, which is
    // the primary display, so that is the display the plan is made for.
    let primary = stage_platform::primary_display();
    let offered = adapter::preference_for(&found, primary);

    let (w, h) = size();
    // Two kinds of adapter are not measured, and it is said why for each.
    //
    // One Windows has no supported path to the screen from at all
    // (`why_not_presentable`). Presenting from it is not slow, it is
    // undefined: on the AMD machine it was two seconds a frame and then a
    // device that never came up again until a reboot -- and a test that does
    // it holds a window open for as long as the driver likes.
    //
    // The other drives a display, but not the one the window is on -- the
    // desktop with a headset on the big card and the monitor on the small
    // one. That is a defined path (the compositor copies the frame across)
    // and the policy never chooses it, so measuring it here would time a
    // thing no presentation does; and on this machine it has not been
    // measured, which is a reason to leave it to a deliberate experiment
    // rather than to a test that runs on every commit. The hybrid-discrete
    // card of a laptop is the exception, since presenting through the
    // integrated part is exactly its supported path.
    let mut order = Vec::new();
    for &index in &offered {
        let adapter = &found[index];
        let through_the_integrated_part = adapter.role.is_some_and(|role| role.hybrid_discrete);
        match primary {
            Some(monitor) if !adapter.drives(monitor) && !through_the_integrated_part => {
                println!("  {adapter}");
                println!("    not measured: drives a display, but not the one the window is on");
            }
            _ => order.push(index),
        }
    }
    for adapter in &found {
        if let Some(why) = adapter.why_not_presentable() {
            println!(
                "  {adapter}
    not measured: {why}"
            );
        }
    }
    let Some(&best) = order.first() else {
        stage_testkit::skip("nothing the policy would present on here");
        return;
    };
    println!("presenting {FRAMES} frames of {w}x{h} on each adapter the policy offers");
    println!("for a window on the primary display:");
    let costs: Vec<Cost> = order
        .iter()
        .map(|&index| {
            println!(
                "  {} ({} display(s))",
                found[index],
                match found[index].outputs {
                    Some(n) => n.to_string(),
                    None => "?".to_string(),
                }
            );
            let cost = cost_of(&found[index]);
            match cost.presents {
                Some(each) => println!("    {:.3} ms a present", each.as_secs_f64() * 1e3),
                None => println!("    not measured"),
            }
            cost
        })
        .collect();

    let Some(chosen) = costs.first().and_then(|cost| cost.presents) else {
        println!("the chosen adapter would not present here; nothing to compare");
        return;
    };
    println!("the policy chose {} at {:.3} ms", found[best], chosen.as_secs_f64() * 1e3);

    // The one assertion, and the shape of the defect this file exists for:
    // an order of magnitude, not a percentage. Present cost varies with the
    // compositor, the power state and what else is on screen, so a tight bound
    // would fail for reasons that have nothing to do with the policy — while
    // the failure it guards against was three orders out.
    for other in costs.iter().skip(1) {
        let Some(each) = other.presents else { continue };
        assert!(
            chosen <= each * 10,
            "the policy chose {} at {:.3} ms a present, but {} manages {:.3} ms -- \
             the chosen card is presenting across adapters (ADR-0016)",
            costs[0].adapter,
            chosen.as_secs_f64() * 1e3,
            other.adapter,
            each.as_secs_f64() * 1e3,
        );
    }
}
