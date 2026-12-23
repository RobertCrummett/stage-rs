//! End-to-end tests that create a real window.
//!
//! The message-translation layer is unit-tested headlessly in `event.rs`;
//! these cover the part that can only be verified against the real operating
//! system — that the class registers, the handle is valid, messages actually
//! reach the window procedure, and the state pointer round-trips through the
//! user-data slot.
//!
//! Each test creates its own window with a uniquely-named class, so they are
//! safe to run in parallel. Windows are thread-affine and each test body is its
//! own thread, which is exactly the ownership model `Window` assumes.

// A real window and real processes, through Win32.
#![cfg(windows)]

use stage_platform::sys;
use stage_platform::{PlatformEvent, PointerLook, Window, WindowConfig};

/// Says a test stood down, in the one format the workspace counts.
///
/// `stage_testkit::skip` is the canonical version, and this repeats its three
/// lines rather than taking the dependency: the prefix is what makes a run
/// countable (`cargo test … --nocapture 2>&1 | grep -c '^SKIP: '`), and neither
/// this crate nor `stage-live` should acquire a test dependency on an image
/// library to print one line. If the format ever changes, it changes in both.
fn skip(reason: &str) {
    eprintln!("SKIP: {reason}");
}

/// Whether this session has a desktop that can put a window on a screen.
///
/// Everything else here works without one: a window created on a service
/// window station registers its class, gets a handle, has a client area and
/// receives messages, which is why the other tests in this file are
/// unconditional. What it never does is *appear* — and `IsWindowVisible`
/// answers no for every window in such a session, the desktop window itself
/// included, which is what this asks.
///
/// So the two visibility tests below skip rather than fail there, the way the
/// font-dependent tests skip where Arial is not installed (§36). This is not a
/// weakening of them: the question is asked of the desktop, not of our window,
/// so a live desktop plus an invisible window of ours is still a failure. It is
/// only the case where *nothing* is visible that is declined, because there the
/// assertion is not false, it is unanswerable.
///
/// It comes up in ordinary use rather than in some exotic configuration: a
/// session over SSH, a locked machine, a scheduled task, and any CI runner
/// without an interactive desktop (§37).
fn desktop_is_live() -> bool {
    // SAFETY: neither call takes an argument that can be wrong, and both only
    // read.
    unsafe { sys::IsWindowVisible(sys::GetDesktopWindow()) != 0 }
}

/// Pumps until a matching event arrives or the budget is exhausted.
///
/// Bounded rather than unbounded so a regression fails the test instead of
/// hanging the suite.
fn pump_until(window: &mut Window, mut want: impl FnMut(&PlatformEvent) -> bool) -> bool {
    for _ in 0..1000 {
        if window.poll_events().iter().any(&mut want) {
            return true;
        }
        std::thread::yield_now();
    }
    false
}

#[test]
fn window_opens_and_reports_a_valid_handle() {
    let window =
        Window::new(&WindowConfig { title: "stage test: handle".into(), ..Default::default() })
            .expect("window creation");

    assert!(!window.raw_handle().is_null());
    assert!(!window.should_close());
    assert!(!window.in_size_move());
}

#[test]
fn the_crosshair_look_is_read_from_the_systems_own_pointer() {
    // Whatever the user has chosen for the pointer, a crosshair is a core with
    // arms several pixels long, narrower than it is long, outlined. What this
    // machine's is gets printed, for whoever is matching a drawn cross to it.
    let Ok(window) = Window::new(&WindowConfig {
        title: "stage test: crosshair look".into(),
        ..Default::default()
    }) else {
        return skip("no desktop to open a window on");
    };
    let look = window.crosshair_look();
    eprintln!("the system crosshair: {look:?}");
    assert!(look.reach >= 4.0 && look.reach <= 64.0, "{look:?}");
    assert!(look.core > 0.0 && look.core < look.reach, "{look:?}");
    assert!(look.outline >= 0.0 && look.outline < look.reach, "{look:?}");
    assert_eq!(look.core_rgba[3], 255, "an opaque core: {look:?}");
}

#[test]
fn dpi_awareness_reports_a_real_scale() {
    let window =
        Window::new(&WindowConfig { title: "stage test: dpi".into(), ..Default::default() })
            .expect("window creation");

    let dpi = window.dpi();
    // A DPI-unaware process is always told 96 regardless of the display. We
    // cannot assert a specific value (the test may run on any monitor), but a
    // plausible range catches the case where awareness silently failed to
    // apply and every value is the virtualized default.
    assert!((72..=480).contains(&dpi), "implausible dpi {dpi}");
    assert!((window.scale_factor() - f64::from(dpi) / 96.0).abs() < 1e-12);
}

#[test]
fn client_area_matches_the_requested_logical_size() {
    let config = WindowConfig {
        title: "stage test: size".into(),
        width: 800,
        height: 450,
        ..Default::default()
    };
    let window = Window::new(&config).expect("window creation");

    let (w, h) = window.client_size();
    let scale = window.scale_factor();
    let expected_w = (f64::from(config.width) * scale).round() as i32;
    let expected_h = (f64::from(config.height) * scale).round() as i32;

    // This is the assertion that caught the original bug: sizing the frame at
    // the 96-DPI baseline left the client area ~17% short on a 120-DPI display,
    // because the frame is thicker there. Tolerance covers rounding only.
    assert!(
        (w as i32 - expected_w).abs() <= 2,
        "client width {w} but expected ~{expected_w} at scale {scale}"
    );
    assert!(
        (h as i32 - expected_h).abs() <= 2,
        "client height {h} but expected ~{expected_h} at scale {scale}"
    );
}

#[test]
fn close_is_a_request_the_runtime_may_decline() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: close".into(), ..Default::default() })
            .expect("window creation");

    // SAFETY: the handle is valid and WM_CLOSE takes no parameters.
    unsafe { sys::PostMessageW(window.raw_handle(), sys::WM_CLOSE, 0, 0) };

    assert!(
        pump_until(&mut window, |e| matches!(e, PlatformEvent::CloseRequested)),
        "CloseRequested was never delivered"
    );

    // The crucial half: the window must still be alive. DefWindowProcW would
    // have destroyed it, which would take the decision away from the runtime.
    assert!(!window.should_close(), "WM_CLOSE destroyed the window on its own");
    assert!(!window.raw_handle().is_null());
}

#[test]
fn explicit_close_ends_the_loop() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: quit".into(), ..Default::default() })
            .expect("window creation");

    window.close();
    // Destruction posts WM_DESTROY, whose handler posts the thread-level
    // WM_QUIT that the pump watches for.
    for _ in 0..1000 {
        window.poll_events();
        if window.should_close() {
            break;
        }
        std::thread::yield_now();
    }
    assert!(window.should_close(), "close() did not end the loop");
}

#[test]
fn keyboard_messages_reach_the_event_queue() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: keys".into(), ..Default::default() })
            .expect("window creation");

    // SAFETY: the handle is valid; these are well-formed keyboard messages.
    unsafe {
        sys::PostMessageW(window.raw_handle(), sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 0);
    }

    // Proves the whole chain: PeekMessage -> DispatchMessage -> wndproc ->
    // state pointer recovered from the user-data slot -> event queued.
    assert!(
        pump_until(&mut window, |e| matches!(
            e,
            PlatformEvent::KeyDown { key: stage_platform::Key::Right, .. }
        )),
        "key event never arrived"
    );
}

#[test]
fn modifier_state_survives_across_messages() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: mods".into(), ..Default::default() })
            .expect("window creation");

    // SAFETY: the handle is valid; these are well-formed keyboard messages.
    unsafe {
        let h = window.raw_handle();
        sys::PostMessageW(h, sys::WM_KEYDOWN, sys::VK_SHIFT as usize, 0);
        sys::PostMessageW(h, sys::WM_KEYDOWN, sys::VK_LEFT as usize, 0);
    }

    // The modifier lives in state owned by Window, not in a local, so this
    // also proves the state pointer is stable across separate dispatches.
    assert!(
        pump_until(&mut window, |e| matches!(
            e,
            PlatformEvent::KeyDown { modifiers: stage_platform::Modifiers { shift: true, .. }, .. }
        )),
        "shift state was not carried across messages"
    );
}

#[test]
fn alt_tapped_alone_does_not_stop_the_window_in_its_menu() {
    // Alt pressed and let go with nothing between is, to the default window
    // procedure, the keyboard asking for the window's menu: it entered the
    // menu's own loop, which kept the thread -- and so `poll_events`, and
    // every frame of a talk -- until a key or a click ended it. Alt held is a
    // gesture now (the crosses on joined plots go while it is), so a hand lets
    // go of it alone all the time.
    let mut window =
        Window::new(&WindowConfig { title: "stage test: alt".into(), ..Default::default() })
            .expect("window creation");
    let _ = window.poll_events();

    // Should the menu take the thread after all, this lets it go again, so
    // that the test fails on the time rather than hanging the suite.
    let handle = window.raw_handle() as usize;
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let rescue = std::thread::spawn(move || {
        if finished.recv_timeout(std::time::Duration::from_secs(3)).is_err() {
            const WM_CANCELMODE: u32 = 0x001F;
            // SAFETY: posting to a window that may have gone is harmless: the
            // call fails and nothing is sent.
            unsafe { sys::PostMessageW(handle as sys::HWND, WM_CANCELMODE, 0, 0) };
        }
    });

    let started = std::time::Instant::now();
    // SAFETY: the handle is valid; these are the messages alt sends, with the
    // context bit a held alt sets and the transition bits of a release.
    unsafe {
        let h = window.raw_handle();
        sys::PostMessageW(h, sys::WM_SYSKEYDOWN, sys::VK_MENU as usize, 0x2000_0001);
        sys::PostMessageW(h, sys::WM_SYSKEYUP, sys::VK_MENU as usize, 0xC000_0001_u32 as isize);
        sys::PostMessageW(h, sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 0);
    }
    let mut seen = Vec::new();
    let arrived = pump_until(&mut window, |e| {
        seen.push(*e);
        matches!(e, PlatformEvent::KeyDown { key: stage_platform::Key::Right, .. })
    });
    let took = started.elapsed();
    let _ = done.send(());
    rescue.join().expect("the rescue thread");
    assert!(arrived, "the key after alt never arrived: {seen:?}");
    assert!(took < std::time::Duration::from_secs(2), "the window was in its menu for {took:?}");
    // And both halves of the hold were said.
    let alt = stage_platform::Modifiers { alt: true, ..stage_platform::Modifiers::NONE };
    let held: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            PlatformEvent::ModifiersChanged { modifiers } => Some(*modifiers),
            _ => None,
        })
        .collect();
    assert_eq!(held, vec![alt, stage_platform::Modifiers::NONE], "{seen:?}");
}

#[test]
fn alt_and_space_does_not_open_the_system_menu_over_a_talk() {
    // A presenter holding alt to point who taps space to step on: the default
    // procedure opened the system menu over the slide, in its own loop, until
    // Escape. Space while alt is down means nothing here, and must not mean
    // that. Both ways it arrives: the keys, and the command they become.
    let mut window =
        Window::new(&WindowConfig { title: "stage test: alt space".into(), ..Default::default() })
            .expect("window creation");
    let _ = window.poll_events();

    let handle = window.raw_handle() as usize;
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let rescue = std::thread::spawn(move || {
        if finished.recv_timeout(std::time::Duration::from_secs(3)).is_err() {
            const WM_CANCELMODE: u32 = 0x001F;
            // SAFETY: as above.
            unsafe { sys::PostMessageW(handle as sys::HWND, WM_CANCELMODE, 0, 0) };
        }
    });

    let started = std::time::Instant::now();
    // SAFETY: the handle is valid; alt down, space down and up with the
    // context bit alt sets, alt up, and then the command itself as the
    // default procedure would send it for alt and space.
    unsafe {
        let h = window.raw_handle();
        sys::PostMessageW(h, sys::WM_SYSKEYDOWN, sys::VK_MENU as usize, 0x2000_0001);
        sys::PostMessageW(h, sys::WM_SYSKEYDOWN, sys::VK_SPACE as usize, 0x2000_0001);
        sys::PostMessageW(h, sys::WM_SYSKEYUP, sys::VK_SPACE as usize, 0xE000_0001_u32 as isize);
        sys::PostMessageW(h, sys::WM_SYSKEYUP, sys::VK_MENU as usize, 0xC000_0001_u32 as isize);
        sys::PostMessageW(h, sys::WM_SYSCOMMAND, sys::SC_KEYMENU, b' ' as isize);
        sys::PostMessageW(h, sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 0);
    }
    let mut seen = Vec::new();
    let arrived = pump_until(&mut window, |e| {
        seen.push(*e);
        matches!(e, PlatformEvent::KeyDown { key: stage_platform::Key::Right, .. })
    });
    let took = started.elapsed();
    let _ = done.send(());
    rescue.join().expect("the rescue thread");
    assert!(arrived, "the key after alt and space never arrived: {seen:?}");
    assert!(took < std::time::Duration::from_secs(2), "the system menu was open for {took:?}");
    // Space with alt was still a key, for the runtime to make nothing of.
    assert!(
        seen.iter().any(|e| matches!(
            e,
            PlatformEvent::KeyDown {
                key: stage_platform::Key::Space,
                modifiers: stage_platform::Modifiers { alt: true, .. },
                ..
            }
        )),
        "{seen:?}"
    );
}

#[test]
fn many_windows_can_coexist() {
    // Each window registers its own class; a shared name would fail the second
    // registration, and a leaked class would fail on re-run.
    let windows: Vec<Window> = (0..4)
        .map(|i| {
            Window::new(&WindowConfig {
                title: format!("stage test: multi {i}"),
                width: 320,
                height: 180,
                ..Default::default()
            })
            .expect("window creation")
        })
        .collect();

    assert_eq!(windows.len(), 4);
    for w in &windows {
        assert!(!w.raw_handle().is_null());
    }
}

/// Whether a window class of this name is registered to this process.
///
/// The only way to check from outside that `Window::drop` unregisters what it
/// registered. A leak here has no local symptom at all: the process simply
/// accumulates atoms until, thousands of windows later, registration starts
/// failing with nothing pointing back at the cause.
fn class_is_registered(name: &str) -> bool {
    let wide = sys::wide(name);
    let mut out = sys::WNDCLASSEXW::default();
    // The module handle the class was registered under, which is what
    // `GetClassInfoExW` matches on. A null instance asks only about the
    // *system* classes and answers no for every one of ours, which is how this
    // helper first passed by finding nothing anywhere.
    // SAFETY: null asks for the current process's module handle; `wide` is
    // NUL-terminated and outlives the call, and `out` is a live out-parameter.
    unsafe {
        let instance = sys::GetModuleHandleW(std::ptr::null());
        sys::GetClassInfoExW(instance, wide.as_ptr(), &mut out) != 0
    }
}

#[test]
fn dropping_a_window_unregisters_its_class() {
    // This used to assert nothing at all: it created fifty windows in a loop
    // and dropped them, which passes whether or not `UnregisterClassW` runs.
    // Now the class is named and the system is asked, on both sides of the
    // drop.
    let name = {
        let w = Window::new(&WindowConfig {
            title: "stage test: class".into(),
            width: 200,
            height: 200,
            ..Default::default()
        })
        .expect("window creation");
        let name = w.class_name();
        assert!(name.starts_with("stage_window_class_"), "unexpected class name {name}");
        assert!(class_is_registered(&name), "{name} should be registered while the window lives");
        name
    };
    assert!(!class_is_registered(&name), "{name} is still registered after the window was dropped");
}

#[test]
fn dropping_and_recreating_reuses_the_class_name_space() {
    // The churn half of the test above: fifty registrations and fifty
    // unregistrations in sequence, each with a name of its own, none of which
    // may survive its window.
    let mut names = Vec::new();
    for i in 0..50 {
        let w = Window::new(&WindowConfig {
            title: format!("stage test: churn {i}"),
            width: 200,
            height: 200,
            ..Default::default()
        })
        .expect("window creation");
        names.push(w.class_name());
        drop(w);
    }
    assert!(names.iter().all(|name| !class_is_registered(name)), "a class outlived its window");
}

/// Packs a client-area point into a mouse message's `lParam`.
fn at(x: i32, y: i32) -> isize {
    ((x & 0xFFFF) | ((y & 0xFFFF) << 16)) as isize
}

/// A click is a press and a release, with nothing in between.
///
/// The regression this file exists for, and the one it did not have: taking the
/// mouse capture on a press means giving it back on the release, and
/// `ReleaseCapture` delivers `WM_CAPTURECHANGED` **synchronously** — the window
/// procedure re-enters before the button-up it is handling has been translated.
/// The queue then read `[press, PointerLost, release]`, and the runtime's input
/// layer clears its drag on `PointerLost` and finds none left on the release.
/// No click, and so no hyperlink ever followed (§13).
///
/// `SendMessageW` rather than `PostMessageW`, so the procedure runs inline and
/// the capture can be observed between the two halves of the click.
#[test]
fn a_click_is_not_interrupted_by_the_capture_it_takes() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: click".into(), ..Default::default() })
            .expect("window creation");
    let h = window.raw_handle();

    // SAFETY: the handle is valid and these are well-formed mouse messages
    // whose lParam is a point inside the client area.
    unsafe { sys::SendMessageW(h, sys::WM_LBUTTONDOWN, 1, at(10, 10)) };
    // Reported rather than asserted: a background window may be given the
    // capture conditionally, and where it is not held at all the synchronous
    // WM_CAPTURECHANGED never arrives and this test cannot see the bug. The
    // assertions below are still the right ones either way.
    let held = sys::GetCapture() == h;
    // SAFETY: as above.
    unsafe { sys::SendMessageW(h, sys::WM_LBUTTONUP, 0, at(10, 10)) };
    println!("the window {} the capture", if held { "held" } else { "was not given" });

    let events = window.poll_events();
    let shape: Vec<String> = events.iter().map(|e| format!("{e:?}")).collect();
    assert!(
        !events.iter().any(|e| matches!(e, PlatformEvent::PointerLost)),
        "a click reported its own capture as lost: {shape:?}",
    );
    let buttons: Vec<bool> = events
        .iter()
        .filter_map(|e| match e {
            PlatformEvent::MouseInput { pressed, .. } => Some(*pressed),
            _ => None,
        })
        .collect();
    assert_eq!(buttons, vec![true, false], "press then release, in that order: {shape:?}");
}

/// And a capture taken away by somebody else is still reported.
///
/// The other half of the same fix: only an *unsolicited* loss means no
/// button-up is coming, and that one must still clear a held drag or the next
/// movement of the mouse pans the camera with nothing down.
#[test]
fn an_unsolicited_loss_of_the_capture_is_still_reported() {
    let mut window =
        Window::new(&WindowConfig { title: "stage test: stolen".into(), ..Default::default() })
            .expect("window creation");
    let h = window.raw_handle();

    // SAFETY: the handle is valid; WM_CAPTURECHANGED's lParam is the window
    // that took the capture, and null stands for "nobody this window knows".
    unsafe { sys::SendMessageW(h, sys::WM_CAPTURECHANGED, 0, 0) };

    assert!(
        window.poll_events().iter().any(|e| matches!(e, PlatformEvent::PointerLost)),
        "a capture taken away mid-drag must be reported",
    );
}

/// A window opened at a place is at that place, and says so.
///
/// The pair that makes reload not move the window: `WindowConfig::at` puts it
/// somewhere, `Window::placement` reads it back, and a reload loop feeds one to
/// the other. If they disagreed by the height of a title bar the window would
/// creep across the screen, one save at a time.
#[test]
fn a_window_opens_where_it_is_told_and_reports_it() {
    let wanted = (140, 96);
    let window = Window::new(&WindowConfig {
        title: "stage test: placement".into(),
        width: 640,
        height: 360,
        at: Some(wanted),
        ..Default::default()
    })
    .expect("window creation");

    let (x, y, width, height) = window.placement().expect("an open window has a placement");
    assert_eq!((x, y), wanted, "opened somewhere other than where it was told");
    // The size it reports is the *client* area in logical pixels, which is what
    // it was asked for -- within a pixel, since a physical size is divided by a
    // fractional scale to get back there.
    assert!(width.abs_diff(640) <= 1 && height.abs_diff(360) <= 1, "{width}x{height}");

    // And what it reports is what would reopen it there: feeding the reported
    // position back must not move it.
    let again = Window::new(&WindowConfig {
        title: "stage test: placement again".into(),
        width,
        height,
        at: Some((x, y)),
        ..Default::default()
    })
    .expect("window creation");
    assert_eq!(
        again.placement(),
        Some((x, y, width, height)),
        "reopening from a reported placement moved the window"
    );
}

/// A window can be built out of sight and put on screen when it is ready.
///
/// The handover in a reload loop: the replacement is created behind the window
/// already showing, drawn into, and only then made visible — so what an author
/// sees is the slide changing rather than the desktop appearing between two
/// windows. Without the deferred half, the new window is on screen for however
/// long its first frame takes, with nothing in it.
#[test]
fn a_window_can_be_created_hidden_and_shown_later() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window = Window::new(&WindowConfig {
        title: "stage test: hidden".into(),
        width: 320,
        height: 180,
        visible: false,
        ..Default::default()
    })
    .expect("window creation");

    assert!(!window.raw_handle().is_null(), "a hidden window is still a window");
    assert!(!window.is_visible(), "it should not be on screen yet");
    // Everything else about it works: it has a size to render into, which is
    // the whole point of building it before showing it.
    let (w, h) = window.client_size();
    assert!(w > 0 && h > 0, "a hidden window still has a client area: {w}x{h}");

    // On a machine with desktop composition it is *cloaked* rather than
    // withheld: shown as far as Win32 is concerned, so it has a surface the
    // renderer can draw a whole frame into, and kept off the screen by the
    // compositor until it is revealed. That is what removes the last of the
    // flash — a window that has never been shown has nothing to draw into, so
    // the frame has to arrive after the window does, and handing a frame over
    // was measured at 7 ms.
    //
    // Where composition is off this falls back to genuinely hidden, which is
    // still correct and merely slower to reveal, so both are accepted — and
    // which one happened is printed rather than asserted.
    // SAFETY: the handle is valid and `IsWindowVisible` only reads.
    let cloaked = unsafe { sys::IsWindowVisible(window.raw_handle()) != 0 };
    println!("built {}", if cloaked { "cloaked" } else { "hidden" });

    window.show();
    assert!(window.is_visible(), "it should be on screen now");
    window.show();
    assert!(window.is_visible(), "showing twice is not an error");

    window.close();
    assert!(!window.is_visible(), "a closed window is not on screen");
}

/// The ordinary case is unchanged: a window nobody said anything about shows.
#[test]
fn a_window_is_visible_unless_asked_otherwise() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let window =
        Window::new(&WindowConfig { title: "stage test: visible".into(), ..Default::default() })
            .expect("window creation");
    assert!(window.is_visible());
}

/// Fullscreen covers the monitor and comes back to where it was.
///
/// The bookkeeping is unit-tested in the crate; this is the half that needs a
/// desktop, and it is the half that was wrong in every previous attempt at this
/// in other projects: the window comes back the size it was, not the size the
/// system thinks a restored window should be.
#[test]
fn fullscreen_covers_the_monitor_and_gives_the_window_back() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window = Window::new(&WindowConfig {
        title: "stage test: fullscreen".into(),
        width: 640,
        height: 360,
        ..Default::default()
    })
    .expect("window creation");

    let before = window.placement().expect("a placement");
    let (client_before, _) = window.client_size();
    assert!(!window.is_fullscreen(), "it starts windowed");

    assert!(window.toggle_fullscreen(), "the window said where it was");
    assert!(window.is_fullscreen());
    // Pump, because the resize arrives as a message and the client size is read
    // from the window rather than remembered.
    window.poll_events();
    let (client_full, _) = window.client_size();
    assert!(
        client_full > client_before,
        "fullscreen must be wider than a 640-point window: {client_before} then {client_full}",
    );

    assert!(window.toggle_fullscreen(), "and back");
    assert!(!window.is_fullscreen());
    window.poll_events();
    assert_eq!(window.placement(), Some(before), "it came back exactly where it was");
}

/// A fullscreen window's placement is the window it will come back to.
///
/// What a reload reopens from (§58). Reporting the monitor's rectangle instead
/// made the replacement a *framed* window with a client area the size of the
/// whole screen -- title bar and edges off it -- on every save. Whether it was
/// fullscreen is a separate fact, carried separately.
#[test]
fn a_fullscreen_window_reports_where_it_would_come_back_to() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window = Window::new(&WindowConfig {
        title: "stage test: fullscreen placement".into(),
        width: 640,
        height: 360,
        ..Default::default()
    })
    .expect("window creation");
    let before = window.placement().expect("a placement");

    assert!(window.set_fullscreen(true));
    window.poll_events();
    assert_eq!(window.placement(), Some(before), "the window underneath, not the monitor");
    window.set_fullscreen(false);
}

/// A window closed on this thread does not close the next one.
///
/// `WM_QUIT` belongs to the *thread*: `Window::close` destroys the window,
/// whose `WM_DESTROY` handler posts the quit, and if nobody pumps afterwards it
/// simply waits in the queue. The next window's first `poll_events` found it
/// and shut down before drawing a frame — which is exactly what a reload
/// handover does, and what a test that makes two windows in a row does.
#[test]
fn a_stale_quit_does_not_close_the_next_window() {
    let mut first =
        Window::new(&WindowConfig { title: "stage test: first".into(), ..Default::default() })
            .expect("window creation");
    first.close();
    // Deliberately *not* pumped: the quit is left in the queue, which is the
    // whole of the condition being tested.
    drop(first);

    let mut second =
        Window::new(&WindowConfig { title: "stage test: second".into(), ..Default::default() })
            .expect("window creation");
    second.poll_events();
    assert!(!second.should_close(), "the second window inherited the first one's quit");
}

/// Any program on the desktop may send this window any message. The one that
/// says the display's scale has changed carries a pointer, and following one
/// that points nowhere ended the talk.
#[test]
fn a_change_of_scale_with_a_bad_pointer_is_survived() {
    let mut window = Window::new(&WindowConfig {
        title: "stage test: scale".into(),
        width: 400,
        height: 300,
        ..Default::default()
    })
    .expect("window creation");
    window.poll_events();
    window.own_pointer(PointerLook {
        core_rgba: [255, 0, 191, 255],
        outline_rgba: [0, 0, 0, 255],
        ..PointerLook::default()
    });
    let handle = window.raw_handle();
    let place = || {
        let mut rect = sys::RECT::default();
        // SAFETY: a live window and a valid out-parameter.
        assert_ne!(unsafe { sys::GetWindowRect(handle, &mut rect) }, 0);
        (rect.left, rect.top, rect.right, rect.bottom)
    };
    let before = place();

    // Nowhere, almost nowhere, and an address no program can read; and a scale
    // no display has, which must not be painted a cursor for.
    for bad in [0isize, 0x10, 0x7FFF_FFFF_0000, -8] {
        // SAFETY: a live window; what the message carries is the test.
        unsafe { sys::SendMessageW(handle, sys::WM_DPICHANGED, 0xFFFF_FFFF, bad) };
    }
    assert_eq!(place(), before, "a rectangle was read from nowhere");

    // A rectangle with no inside is not one to move to.
    let empty = sys::RECT { left: 50, top: 50, right: 50, bottom: 50 };
    // SAFETY: as above, with a pointer that is good for the call.
    unsafe {
        sys::SendMessageW(handle, sys::WM_DPICHANGED, 0x0060_0060, (&raw const empty) as isize)
    };
    assert_eq!(place(), before);

    // And what Windows itself sends still moves it.
    let asked = sys::RECT { left: 80, top: 90, right: 680, bottom: 590 };
    // SAFETY: as above.
    unsafe {
        sys::SendMessageW(handle, sys::WM_DPICHANGED, 0x0060_0060, (&raw const asked) as isize)
    };
    assert_eq!(place(), (80, 90, 680, 590));
}

/// A swapchain's child window covers the client area and can be unmade twice.
///
/// `GpuSurface` is what a presentation's swapchain is bound to, and what the
/// frame loop destroys when the driver behind it stops answering — so the
/// things worth checking are that it exists at the right size, that it survives
/// the sizes nothing can be drawn at, and that unmaking it is safe however
/// often and however late it happens.
#[test]
fn a_gpu_surface_fills_the_client_area() {
    let window = Window::new(&WindowConfig {
        title: "stage test: surface".into(),
        width: 400,
        height: 300,
        ..Default::default()
    })
    .expect("window creation");

    let surface = window.gpu_surface().expect("a child surface");
    assert!(surface.is_open());
    assert!(!surface.raw_handle().is_null());

    let (want_w, want_h) = window.client_size();
    let mut rect = sys::RECT::default();
    // SAFETY: the child's handle is live and `rect` is a valid out-parameter.
    assert_ne!(unsafe { sys::GetClientRect(surface.raw_handle(), &mut rect) }, 0);
    assert_eq!(
        (rect.width() as u32, rect.height() as u32),
        (want_w, want_h),
        "the child does not cover the client area"
    );
}

#[test]
fn resizing_a_gpu_surface_to_nothing_clamps_rather_than_vanishing() {
    let window = Window::new(&WindowConfig {
        title: "stage test: surface size".into(),
        width: 400,
        height: 300,
        ..Default::default()
    })
    .expect("window creation");
    let surface = window.gpu_surface().expect("a child surface");

    // A minimised window reports 0x0, and a swapchain cannot be made at that
    // size. One pixel each way is what the surface clamps to.
    surface.resize(0, 0);
    let mut rect = sys::RECT::default();
    // SAFETY: the child's handle is live and `rect` is a valid out-parameter.
    assert_ne!(unsafe { sys::GetClientRect(surface.raw_handle(), &mut rect) }, 0);
    assert_eq!((rect.width(), rect.height()), (1, 1), "a zero-size child window");

    surface.resize(256, 128);
    // SAFETY: as above.
    assert_ne!(unsafe { sys::GetClientRect(surface.raw_handle(), &mut rect) }, 0);
    assert_eq!((rect.width(), rect.height()), (256, 128));
}

#[test]
fn destroying_a_gpu_surface_twice_is_not_an_error() {
    let window = Window::new(&WindowConfig {
        title: "stage test: surface twice".into(),
        ..Default::default()
    })
    .expect("window creation");
    let mut surface = window.gpu_surface().expect("a child surface");

    surface.destroy();
    assert!(!surface.is_open());
    // Idempotent, because the frame loop destroys it when the driver stops
    // answering and `Drop` destroys it again afterwards.
    surface.destroy();
    assert!(!surface.is_open());
    // And resizing something that is gone does nothing rather than faulting.
    surface.resize(64, 64);
}

#[test]
fn a_gpu_surface_outliving_its_window_drops_cleanly() {
    // Destroying a parent takes its children with it, so the handle the
    // surface holds is no longer a window by the time `Drop` runs. That must
    // be a failed `DestroyWindow` and nothing else — the frame loop owns the
    // surface beside the guard's channels and has no ordering guarantee
    // against the window being closed first.
    let mut window = Window::new(&WindowConfig {
        title: "stage test: surface orphan".into(),
        ..Default::default()
    })
    .expect("window creation");
    let surface = window.gpu_surface().expect("a child surface");
    window.close();
    drop(surface);
    drop(window);
}

/// Asking for the state it is already in is not an error.
#[test]
fn setting_fullscreen_twice_changes_nothing_the_second_time() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window =
        Window::new(&WindowConfig { title: "stage test: idempotent".into(), ..Default::default() })
            .expect("window creation");
    assert!(window.set_fullscreen(false), "already windowed");
    assert!(window.set_fullscreen(true));
    let full = window.placement();
    assert!(window.set_fullscreen(true), "again");
    assert_eq!(window.placement(), full, "and nothing moved");
    window.set_fullscreen(false);
}

/// A window hides its pointer over the page when asked, and only then.
///
/// What the spotlight asks for: an arrow in the middle of the light is the one
/// thing nobody is meant to look at. Everywhere else the arrow is how the
/// presenter points, fullscreen included -- hiding it whenever the window was
/// fullscreen left nothing to tell where the hand was.
#[test]
fn a_window_hides_its_pointer_when_asked_and_fullscreen_alone_does_not() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window = Window::new(&WindowConfig {
        title: "stage test: fullscreen pointer".into(),
        width: 640,
        height: 360,
        ..Default::default()
    })
    .expect("window creation");
    // What Windows sends when the pointer moves over the client area.
    let ask = |window: &Window| {
        let hwnd = window.raw_handle();
        let over_the_page = sys::HTCLIENT | ((sys::WM_MOUSEMOVE as isize) << 16);
        // SAFETY: a live window this thread owns, and the message's documented parameters.
        unsafe {
            sys::SendMessageW(hwnd, sys::WM_SETCURSOR, hwnd as usize, over_the_page);
            sys::GetCursor()
        }
    };
    assert!(!window.hides_pointer(), "a window opens with its pointer");
    assert!(!ask(&window).is_null(), "and shows it over the page");

    assert!(window.set_fullscreen(true));
    window.poll_events();
    assert!(!window.hides_pointer());
    assert!(!ask(&window).is_null(), "fullscreen alone keeps the arrow");

    window.hide_pointer(true);
    assert!(window.hides_pointer());
    assert!(ask(&window).is_null(), "asked, the page has no pointer over it");

    window.hide_pointer(false);
    assert!(!ask(&window).is_null(), "and the arrow comes back when it is wanted");

    // A crosshair when asked, the arrow again after; and hiding wins over it.
    // SAFETY: a shared system cursor, by ordinal, with no instance.
    let cross = unsafe { sys::LoadCursorW(std::ptr::null_mut(), sys::IDC_CROSS as *const u16) };
    window.crosshair_pointer(true);
    assert!(window.shows_crosshair());
    assert_eq!(ask(&window), cross, "asked, the pointer is a crosshair");
    window.hide_pointer(true);
    assert!(ask(&window).is_null(), "a hidden pointer stays hidden");
    window.hide_pointer(false);
    window.crosshair_pointer(false);
    assert!(!window.shows_crosshair());
    assert_ne!(ask(&window), cross, "and the arrow comes back");
    assert!(window.set_fullscreen(false));
}

/// `Deck::pointer`: the deck's arrow over the page, wherever the pointer is
/// not hidden or a crosshair, and the system's arrow over the title bar and
/// wherever a deck says nothing. How the pink arrow looks on a screen is for a
/// person to see.
#[test]
fn a_decks_own_pointer_is_the_arrow_over_the_page_and_gives_way_to_the_rest() {
    if !desktop_is_live() {
        skip("no desktop is showing anything in this session");
        return;
    }
    let mut window = Window::new(&WindowConfig {
        title: "stage test: own pointer".into(),
        width: 640,
        height: 360,
        ..Default::default()
    })
    .expect("window creation");
    // What Windows sends when the pointer moves over a part of the window.
    const HTCAPTION: isize = 2;
    let ask = |window: &Window, part: isize| {
        let hwnd = window.raw_handle();
        // SAFETY: a live window this thread owns, and the message's documented parameters.
        unsafe {
            sys::SendMessageW(
                hwnd,
                sys::WM_SETCURSOR,
                hwnd as usize,
                part | ((sys::WM_MOUSEMOVE as isize) << 16),
            );
            sys::GetCursor()
        }
    };
    // SAFETY: shared system cursors, by ordinal, with no instance.
    let (arrow, cross) = unsafe {
        (
            sys::LoadCursorW(std::ptr::null_mut(), sys::IDC_ARROW as *const u16),
            sys::LoadCursorW(std::ptr::null_mut(), sys::IDC_CROSS as *const u16),
        )
    };
    assert_eq!(
        ask(&window, sys::HTCLIENT),
        arrow,
        "a deck that says nothing has the system's arrow"
    );

    window.own_pointer(PointerLook {
        core_rgba: [255, 0, 191, 255],
        outline_rgba: [0, 0, 0, 255],
        ..PointerLook::default()
    });
    let own = ask(&window, sys::HTCLIENT);
    assert!(!own.is_null(), "a pointer over the page");
    assert_ne!(own, arrow, "and it is the deck's");
    assert_ne!(own, cross);
    assert_eq!(ask(&window, HTCAPTION), arrow, "the title bar keeps the system's");
    assert_eq!(ask(&window, sys::HTCLIENT), own, "and the page has the deck's again");

    window.crosshair_pointer(true);
    assert_eq!(ask(&window, sys::HTCLIENT), cross, "a crosshair over a plot comes first");
    window.hide_pointer(true);
    assert!(ask(&window, sys::HTCLIENT).is_null(), "and a hidden pointer before that");
    window.crosshair_pointer(false);
    assert!(ask(&window, sys::HTCLIENT).is_null(), "hidden, with no crosshair either");
    window.hide_pointer(false);
    assert_eq!(ask(&window, sys::HTCLIENT), own, "and then the deck's arrow is back");

    // Made again while it is the one showing, as on moving to a screen of another scale: the new arrow is put
    // there before the old is destroyed, so the pointer never goes missing in between.
    window.own_pointer(PointerLook { scale: 2.0, ..PointerLook::default() });
    // SAFETY: a plain query of this thread's cursor.
    let now = unsafe { sys::GetCursor() };
    assert!(!now.is_null(), "a pointer the moment it is made again");
    assert_ne!(now, own, "and it is the new one");
    assert_eq!(ask(&window, sys::HTCLIENT), now, "which the page then keeps");
}
