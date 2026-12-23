//! Which card does this machine present on, and is it the right one?
//!
//! ADR-0004 recorded that "D3D11 handles adapter selection", which was true of
//! the machine it was written on and is not true of every machine. This one has
//! two AMD adapters — a discrete card and the processor's integrated graphics —
//! and the implicit choice took the integrated part. The whole GPU backend was
//! running on it, and the texture budget, which is a fraction of the adapter's
//! own memory, was sized from it too.
//!
//! Nothing here asserts a *particular* card, because these tests have to pass
//! on a machine with one adapter, or none. What they assert is that the choice
//! is the one [`stage_render_d3d11::adapter::preference`] made, and that the
//! device is on the adapter that was chosen rather than merely near it.
//!
//! Design: `docs/architecture/render-d3d11.md`, ADR-0016.

// Direct3D, which only Windows has.
#![cfg(windows)]

use stage_render_d3d11::adapter::{self, Adapter};
use stage_render_d3d11::{Device, DeviceError, Driver};

/// The machine's adapters, or `None` where DXGI is not reachable.
///
/// Absent DXGI is a fact about the machine and may skip, the same split every
/// test in this crate keeps. There is no vtable-shaped error to guard against
/// here: `sys.rs` asserts the two new tables' lengths, and a wrong slot in
/// `EnumAdapters1` or `GetDesc1` shows up as nonsense in the values these tests
/// then read.
fn listed() -> Option<Vec<Adapter>> {
    match adapter::adapters() {
        Ok(found) => Some(found),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            None
        }
    }
}

#[test]
fn the_machine_lists_its_adapters() {
    let Some(found) = listed() else { return };
    assert!(!found.is_empty(), "a machine with DXGI has at least one adapter");

    for (index, adapter) in found.iter().enumerate() {
        assert_eq!(adapter.index, Some(index as u32), "enumeration fills in the position");
        assert!(!adapter.name.is_empty(), "an adapter with no name is a bad read");
        // A description read through a wrong vtable slot, or a struct of the
        // wrong size, comes back as a screenful of replacement characters or as
        // an empty string. Neither is a legitimate adapter name.
        assert!(
            adapter.name.chars().all(|c| !c.is_control()),
            "control characters in {:?} mean the description was read wrongly",
            adapter.name
        );
        assert!(
            adapter.luid != [0, 0] || adapter.software,
            "a real adapter has a locally unique identifier"
        );
    }
}

#[test]
fn what_this_machine_has() {
    // A diagnostic rather than an assertion, and deliberately not `#[ignore]`:
    // it is three lines, it runs in a millisecond, and when a measurement
    // somebody wrote down turns out to have been taken on the wrong card,
    // this is the line in the test output that says so.
    let Some(found) = listed() else { return };
    for adapter in &found {
        let outputs = adapter.outputs.unwrap_or(0);
        println!(
            "  adapter {} {adapter} [{}] {outputs} output(s)",
            adapter.index.unwrap_or_default(),
            adapter.vendor_name(),
        );
    }
    let order = adapter::preference(&found);
    match order.first() {
        Some(&best) => println!("  preferred: {}", found[best]),
        None => println!("  preferred: none (nothing but software adapters)"),
    }
}

#[test]
fn the_device_lands_on_the_adapter_that_was_chosen() {
    // The claim this whole change rests on, and the reason `Device::adapter`
    // is read back off the device rather than remembered from the request:
    // "we asked for the big card" and "we are running on the big card" are
    // different statements, and only the second one matters.
    let Some(found) = listed() else { return };
    let order = adapter::preference(&found);
    let Some(&best) = order.first() else {
        stage_testkit::skip("nothing but software adapters");
        return;
    };

    let device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            return;
        }
    };
    if device.driver() == Driver::Warp {
        stage_testkit::skip("no hardware device");
        return;
    }
    let on = device.adapter().expect("a hardware device exposes DXGI");
    assert_eq!(
        on.luid, found[best].luid,
        "the device is on {on} but the preferred adapter is {}",
        found[best]
    );
}

#[test]
fn the_texture_budget_follows_the_card_that_was_chosen() {
    // The budget is a quarter of the adapter's own memory, so choosing the
    // wrong adapter silently shrinks it. On the machine this was written on
    // that was 505 MiB from the integrated part instead of 4 GiB from the
    // card, and one reference deck already needs 302.
    let device = match Device::new() {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            return;
        }
    };
    let Some(on) = device.adapter() else {
        stage_testkit::skip("no DXGI on this device");
        return;
    };
    assert_eq!(
        device.upload_budget(),
        Device::texture_budget_for(Some(on.video_memory)),
        "the budget must be the chosen card's, not some other card's"
    );
    println!("  presenting on {on}, texture budget {} MiB", device.upload_budget() / (1024 * 1024));
}

#[test]
fn an_adapter_can_be_named() {
    // What `--adapter` does. Naming the card the policy would have picked
    // anyway is the case that can be asserted on any machine: it must land on
    // the same device rather than on whatever DXGI lists first.
    let Some(found) = listed() else { return };
    let order = adapter::preference(&found);
    let Some(&best) = order.first() else { return };
    let name = found[best].name.clone();

    let device = match Device::with_adapter(&name) {
        Ok(device) => device,
        Err(error @ DeviceError::Vtable { .. }) => panic!("{error}"),
        Err(error) => {
            stage_testkit::skip(format!("{error}"));
            return;
        }
    };
    let on = device.adapter().expect("a hardware device exposes DXGI");
    assert_eq!(on.luid, found[best].luid, "naming an adapter must select that adapter");

    // And by index, which is the other form.
    let by_index = Device::with_adapter(&best.to_string()).expect("the same adapter, by position");
    assert_eq!(
        by_index.adapter().expect("DXGI").luid,
        found[best].luid,
        "an index selects the same card its name does"
    );
}

#[test]
fn naming_an_adapter_that_is_not_here_is_an_error_rather_than_a_substitution() {
    // The failure mode worth guarding: a presenter who typed `--adapter=nvidia`
    // on an AMD machine must not be quietly given the AMD card and told
    // nothing. This is why `NoSuchAdapter` is its own variant rather than an
    // `Unavailable` -- and why `Device::new`'s WARP fallback refuses it too.
    let Some(found) = listed() else { return };
    let absent = "no-such-card-9e3f1a";
    assert!(
        !found.iter().any(|a| a.name.to_lowercase().contains(absent)),
        "the sentinel has to actually be absent"
    );

    match Device::with_adapter(absent) {
        Err(DeviceError::NoSuchAdapter { wanted, available }) => {
            assert_eq!(wanted, absent);
            assert_eq!(available.len(), found.len(), "the error lists what the machine does have");
            let said = DeviceError::NoSuchAdapter { wanted, available }.to_string();
            assert!(said.contains(absent), "names what was asked for: {said}");
            for adapter in &found {
                assert!(said.contains(&adapter.name), "names what is here: {said}");
            }
        }
        Err(other) => panic!("wrong error for an adapter that is not here: {other}"),
        Ok(device) => panic!(
            "a card that does not exist produced a device on {}",
            device.adapter().map_or_else(|| "an unknown adapter".to_string(), ToString::to_string)
        ),
    }
}

#[test]
fn an_absent_adapter_never_becomes_a_warp_device() {
    // `Device::new` falls back to WARP when there is no hardware. A named
    // adapter must not take that path: WARP is not what was asked for, and
    // presenting a talk through it would be slower than the software renderer
    // the caller already has.
    if listed().is_none() {
        return;
    }
    match Device::with_adapter("no-such-card-9e3f1a") {
        Err(error) => assert!(matches!(error, DeviceError::NoSuchAdapter { .. }), "{error}"),
        Ok(_) => panic!("a card that does not exist must not become a WARP device"),
    }
}

#[test]
fn the_card_driving_the_primary_display_is_preferred_for_a_window_on_it() {
    // What `<deck> adapters` stars, and what a swapchain on a window opened
    // where windows open by default is planned with. Vacuous on a machine
    // whose displays no enumerated adapter drives -- a non-interactive window
    // station, a remote desktop -- and it says so.
    let Some(found) = listed() else { return };
    let Some(primary) = stage_platform::primary_display() else {
        stage_testkit::skip("no primary display");
        return;
    };
    let owners: Vec<&Adapter> = found.iter().filter(|adapter| adapter.drives(primary)).collect();
    if owners.is_empty() {
        stage_testkit::skip("no enumerated adapter drives the primary display");
        return;
    }
    for adapter in &found {
        for screen in &adapter.displays {
            println!("  {} drives {} ({:#x})", adapter.name, screen.name, screen.monitor);
        }
    }
    let order = adapter::preference_for(&found, Some(primary));
    let best = order.first().copied().expect("a card that drives a display is offered");
    assert!(
        found[best].drives(primary),
        "{} is preferred for a window on the primary display, which it does not drive",
        found[best]
    );
    assert_eq!(found[best].outputs, Some(found[best].displays.len() as u32));
}

#[test]
fn the_software_adapter_is_never_the_preferred_one() {
    // On most machines this is vacuous, and on a machine with no card at all it
    // is the whole point: the Microsoft Basic Render Driver enumerates like any
    // other adapter, and presenting through it would be worse than the fallback
    // a caller already has. `Driver::Warp` remains reachable on purpose, for
    // running these tests where there is no GPU.
    let Some(found) = listed() else { return };
    for &index in &adapter::preference(&found) {
        assert!(!found[index].software, "{} is a software adapter", found[index]);
    }
}
