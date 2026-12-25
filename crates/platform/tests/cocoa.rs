//! The Mac window, checked from inside the process (`harness = false`).
//!
//! Nobody is looking at the screen these run on, and a screenshot needs a
//! permission a test cannot grant itself. So each check asks AppKit the way a
//! person's hand and eye would reach it: events are made as the system makes
//! them and posted to the application's queue, and the frame is read back from
//! the layer the window server composites. What only a person can confirm --
//! how it looks on a Retina panel, how a resize by hand feels -- is not here.
//!
//! A window server is needed, and so is the main thread: run with
//! `cargo test -p stage-platform --test cocoa` from a logged-in session.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;

    use stage_platform::macos::objc::{self, Bool, Id, NIL, NO, NSPoint, Pool, Sel};
    use stage_platform::{
        Key, Modifiers, MouseButton, PlatformEvent, Surface, Window, WindowConfig,
    };

    /// `objc_msgSend` with a stated signature, as the crate's own `send!`.
    macro_rules! send {
        ($ret:ty; $receiver:expr, $selector:expr $(, $argument:expr => $kind:ty)* $(,)?) => {{
            let function: unsafe extern "C" fn(Id, Sel $(, $kind)*) -> $ret =
                std::mem::transmute(objc::objc_msgSend as unsafe extern "C" fn());
            function($receiver, objc::sel($selector) $(, $argument)*)
        }};
    }

    // `NSEventType` and `NSEventModifierFlags`.
    const KEY_DOWN: u64 = 10;
    const KEY_UP: u64 = 11;
    const LEFT_DOWN: u64 = 1;
    const LEFT_UP: u64 = 2;
    const MOVED: u64 = 5;
    const FLAGS_CHANGED: u64 = 12;
    const COMMAND: u64 = 1 << 20;
    const SHIFT: u64 = 1 << 17;
    const OPTION: u64 = 1 << 19;
    const CAPS_LOCK: u64 = 1 << 16;

    pub(super) fn run() {
        let checks: [(&str, fn()); 9] = [
            ("a deck's own crosshair is the pointer, painted at the window's scale", own_crosshair),
            ("a deck's own arrow is painted at the window's scale", own_pointer),
            ("keys arrive as the bindings name them", keys),
            ("a modifier alone is a change in what is held", modifiers),
            ("the mouse is in physical pixels from the top left", mouse),
            ("a frame reaches the layer unchanged", frame),
            ("the close button asks rather than closes", close_button),
            ("fullscreen covers the screen and comes back", fullscreen),
            ("a window reopens where it was", placement),
        ];
        for (name, check) in checks {
            check();
            println!("ok: {name}");
        }
        println!("cocoa: {} checks passed", checks.len());
    }

    fn window(title: &str) -> Window {
        Window::new(&WindowConfig {
            title: title.into(),
            width: 640,
            height: 360,
            at: None,
            visible: true,
        })
        .expect("a window; is there a logged-in session?")
    }

    /// `Deck::crosshair`: the cursor is painted from the look's picture at the backing scale -- its size in
    /// points and its hot spot are the picture's over that scale -- and the twins are told the same look. How the
    /// pink pointer looks on the panel is for a person to see.
    fn own_crosshair() {
        let _pool = Pool::new();
        let mut window = window("own crosshair");
        let pink = stage_platform::CrosshairLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..stage_platform::CrosshairLook::default()
        };
        assert_eq!(
            window.crosshair_look(),
            stage_platform::CrosshairLook::MAC,
            "AppKit's until a deck says"
        );
        window.own_crosshair(pink);
        assert_eq!(window.crosshair_look(), pink, "the twins copy the deck's");
        let (size, hot, scale) = window.own_cursor_size().expect("a cursor painted from the look");
        let sprite = pink.sprite(scale);
        let points = sprite.size as f64 / scale;
        assert!(
            (size.width - points).abs() < 1e-9 && (size.height - points).abs() < 1e-9,
            "{size:?} at {scale}"
        );
        assert!((hot.x - sprite.hotspot.0 as f64 / scale).abs() < 1e-9, "{hot:?}");
        assert!((hot.y - sprite.hotspot.1 as f64 / scale).abs() < 1e-9, "{hot:?}");
        window.crosshair_pointer(true);
        assert!(window.shows_crosshair());
        window.crosshair_pointer(false);
        assert!(!window.shows_crosshair());
    }

    /// `Deck::pointer`: the arrow's cursor is painted from the look's picture at the backing scale, its hot spot
    /// the arrow's tip at the picture's top left. Whether the pink arrow is the cursor over the content is for a
    /// person to see; that turning a crosshair on and off over it is safe is checked here.
    fn own_pointer() {
        let _pool = Pool::new();
        let mut window = window("own pointer");
        assert!(window.own_pointer_size().is_none(), "AppKit's arrow until a deck says");
        let pink = stage_platform::PointerLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..stage_platform::PointerLook::default()
        };
        window.own_pointer(pink);
        let (size, hot, scale) = window.own_pointer_size().expect("a cursor painted from the look");
        let sprite = pink.sprite(scale);
        let points = sprite.size as f64 / scale;
        assert!(
            (size.width - points).abs() < 1e-9 && (size.height - points).abs() < 1e-9,
            "{size:?} at {scale}"
        );
        assert_eq!((hot.x, hot.y), (0.0, 0.0), "the tip");
        window.crosshair_pointer(true);
        assert!(window.shows_crosshair());
        window.crosshair_pointer(false);
        assert!(!window.shows_crosshair());
    }

    /// Everything the pump returns over a moment, so that posted events and
    /// what AppKit does about them have all arrived.
    fn drain(window: &mut Window) -> Vec<PlatformEvent> {
        let mut all = Vec::new();
        for _ in 0..20 {
            all.extend(window.poll_events());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        all
    }

    /// Posts an event to the application's queue, as the system would.
    fn post(event: Id) {
        // SAFETY: the shared application exists once a window has been made.
        unsafe {
            let app = send!(Id; objc::class(b"NSApplication\0"), b"sharedApplication\0");
            send!((); app, b"postEvent:atStart:\0", event => Id, NO => Bool);
        }
    }

    fn key(window: &Window, kind: u64, code: u16, typed: &str, flags: u64, repeat: bool) -> Id {
        // SAFETY: the documented factory of key events; the strings are
        // released after it has copied them.
        unsafe {
            let number = send!(isize; window.native(), b"windowNumber\0");
            let typed = objc::ns_string(typed);
            let event = send!(Id; objc::class(b"NSEvent\0"),
                b"keyEventWithType:location:modifierFlags:timestamp:windowNumber:context:characters:charactersIgnoringModifiers:isARepeat:keyCode:\0",
                kind => u64,
                NSPoint::default() => NSPoint,
                flags => u64,
                0.0 => f64,
                number => isize,
                NIL => Id,
                typed => Id,
                typed => Id,
                Bool::from(repeat) => Bool,
                code => u16);
            objc::release(typed);
            event
        }
    }

    /// A mouse event at a point in the window, in points from its bottom left
    /// -- AppKit's own coordinates, which the window has to turn around.
    fn mouse_event(window: &Window, kind: u64, at: NSPoint) -> Id {
        // SAFETY: the documented factory of mouse events.
        unsafe {
            let number = send!(isize; window.native(), b"windowNumber\0");
            send!(Id; objc::class(b"NSEvent\0"),
                b"mouseEventWithType:location:modifierFlags:timestamp:windowNumber:context:eventNumber:clickCount:pressure:\0",
                kind => u64,
                at => NSPoint,
                0u64 => u64,
                0.0 => f64,
                number => isize,
                NIL => Id,
                0isize => isize,
                1isize => isize,
                1.0f32 => f32)
        }
    }

    fn keys() {
        let _pool = Pool::new();
        let mut window = window("keys");
        drain(&mut window);
        post(key(&window, KEY_DOWN, 124, "\u{F703}", 0, false));
        post(key(&window, KEY_UP, 124, "\u{F703}", 0, false));
        post(key(&window, KEY_DOWN, 9, "v", 0, false));
        post(key(&window, KEY_DOWN, 9, "v", 0, true));
        post(key(&window, KEY_DOWN, 12, "q", COMMAND, false));
        post(key(&window, KEY_DOWN, 43, "<", SHIFT, false));
        let keys: Vec<PlatformEvent> = drain(&mut window)
            .into_iter()
            .filter(|event| {
                matches!(event, PlatformEvent::KeyDown { .. } | PlatformEvent::KeyUp { .. })
            })
            .collect();
        let none = Modifiers::NONE;
        let command = Modifiers { ctrl: true, ..none };
        let shift = Modifiers { shift: true, ..none };
        assert_eq!(
            keys,
            vec![
                PlatformEvent::KeyDown { key: Key::Right, repeat: false, modifiers: none },
                PlatformEvent::KeyUp { key: Key::Right, modifiers: none },
                PlatformEvent::KeyDown { key: Key::Letter('V'), repeat: false, modifiers: none },
                PlatformEvent::KeyDown { key: Key::Letter('V'), repeat: true, modifiers: none },
                PlatformEvent::KeyDown { key: Key::Letter('Q'), repeat: false, modifiers: command },
                PlatformEvent::KeyDown { key: Key::Comma, repeat: false, modifiers: shift },
            ]
        );
    }

    fn modifiers() {
        // Option held and let go, as AppKit says it: a change of flags, with
        // the key's position (`kVK_Option`, 58) and no characters. Said each
        // time what is held changes, and not for caps lock, which changes the
        // flags and nothing a binding reads.
        let _pool = Pool::new();
        let mut window = window("modifiers");
        drain(&mut window);
        post(key(&window, FLAGS_CHANGED, 58, "", OPTION, false));
        post(key(&window, FLAGS_CHANGED, 57, "", OPTION | CAPS_LOCK, false));
        post(key(&window, FLAGS_CHANGED, 55, "", OPTION | CAPS_LOCK | COMMAND, false));
        post(key(&window, FLAGS_CHANGED, 58, "", CAPS_LOCK, false));
        post(key(&window, FLAGS_CHANGED, 55, "", CAPS_LOCK, false));
        let all = drain(&mut window);
        let held: Vec<Modifiers> = all
            .iter()
            .filter_map(|event| match event {
                PlatformEvent::ModifiersChanged { modifiers } => Some(*modifiers),
                _ => None,
            })
            .collect();
        let none = Modifiers::NONE;
        let option = Modifiers { alt: true, ..none };
        assert_eq!(
            held,
            vec![option, Modifiers { ctrl: true, ..option }, none],
            "option, then command with it, then neither: {all:?}"
        );
        assert!(
            !all.iter().any(|event| matches!(event, PlatformEvent::KeyDown { .. })),
            "a modifier is never a key: {all:?}"
        );
    }

    fn mouse() {
        let _pool = Pool::new();
        let mut window = window("mouse");
        drain(&mut window);
        let scale = window.scale_factor();
        let (_, height) = window.client_size();
        let points_high = f64::from(height) / scale;
        // 100 points in, 50 points down from the top of the content.
        let at = NSPoint { x: 100.0, y: points_high - 50.0 };
        let (x, y) = ((100.0 * scale) as i32, (50.0 * scale) as i32);
        post(mouse_event(&window, MOVED, at));
        post(mouse_event(&window, LEFT_DOWN, at));
        post(mouse_event(&window, LEFT_UP, at));
        let seen: Vec<PlatformEvent> = drain(&mut window)
            .into_iter()
            .filter(|event| {
                matches!(event, PlatformEvent::MouseMoved { .. } | PlatformEvent::MouseInput { .. })
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                PlatformEvent::MouseMoved { x, y },
                PlatformEvent::MouseInput { button: MouseButton::Left, pressed: true, x, y },
                PlatformEvent::MouseInput { button: MouseButton::Left, pressed: false, x, y },
            ],
            "at scale {scale}"
        );
        // A press on the title bar is the window's, not the slide's.
        post(mouse_event(&window, LEFT_DOWN, NSPoint { x: 100.0, y: points_high + 10.0 }));
        post(mouse_event(&window, LEFT_UP, NSPoint { x: 100.0, y: points_high + 10.0 }));
        let stray =
            drain(&mut window).into_iter().any(|e| matches!(e, PlatformEvent::MouseInput { .. }));
        assert!(!stray, "a title bar click reached the slide");
    }

    fn frame() {
        let _pool = Pool::new();
        let mut window = window("frame");
        drain(&mut window);
        let (width, height) = window.client_size();
        let mut surface = Surface::new(window.raw_handle(), width, height);
        // A pattern no two rows or columns share, in the order presented.
        for (n, pixel) in surface.pixels_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (n % width as usize, n / width as usize);
            pixel.copy_from_slice(&[(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8, 255]);
        }
        let started = std::time::Instant::now();
        surface.present().expect("presented");
        let took = started.elapsed();
        let (shown_width, shown_height, shown) = surface.shown().expect("the layer has the frame");
        assert_eq!((shown_width, shown_height), (width, height));
        assert!(shown == surface.pixels(), "the layer's pixels are not the buffer's");
        println!("   present of {width}x{height}: {:.1} ms", took.as_secs_f64() * 1e3);

        // And what the window server composited: the window as it is on the
        // screen, read back. A program may read its own windows without the
        // screen-recording permission; the function is withdrawn from the SDK
        // but not from the system, so it is looked up rather than linked.
        drain(&mut window);
        let Some((captured_width, captured_height, captured)) = window.composited() else {
            println!("   (this system would not capture the window; the layer check stands alone)");
            return;
        };
        // The capture is the whole window at the screen's scale, title bar
        // and all; the content is its bottom `height` rows.
        assert_eq!(captured_width, width, "the capture is the window's width");
        let top = captured_height.checked_sub(height).expect("the content fits in the window");
        let (mut worst, mut off) = (0u8, 0usize);
        let mut where_off = (usize::MAX, usize::MAX, 0usize, 0usize);
        for y in 0..height as usize {
            let row = &captured[((top as usize + y) * width as usize) * 4..][..width as usize * 4];
            let want = &surface.pixels()[y * width as usize * 4..][..width as usize * 4];
            for (x, (got, want)) in
                row.as_chunks::<4>().0.iter().zip(want.as_chunks::<4>().0).enumerate()
            {
                // A window's bottom corners are rounded off by the window
                // server, and what shows there is whatever is behind it.
                let corner = (CORNER * window.scale_factor()) as usize;
                let (w, h) = (width as usize, height as usize);
                if y + corner >= h && (x < corner || x + corner >= w) {
                    continue;
                }
                let d =
                    got[..3].iter().zip(&want[..3]).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                if d > 2 {
                    off += 1;
                    where_off = (
                        where_off.0.min(x),
                        where_off.1.min(y),
                        where_off.2.max(x),
                        where_off.3.max(y),
                    );
                }
                worst = worst.max(d);
            }
        }
        println!(
            "   on screen: worst channel {worst} apart, {off} pixels more than 2 apart, within {where_off:?}"
        );
        // sRGB to the display's space and back, in eight bits each way: a level
        // or two on most screens, and up to nine in the most saturated colours
        // on one with a wide gamut. A wrong byte order, a flip or a stretch of
        // this pattern is a hundred and more.
        assert!(worst <= 12, "the screen does not show the frame: {worst} apart");
    }

    /// How far, in points, the rounding of a window's corners reaches in.
    const CORNER: f64 = 24.0;

    fn close_button() {
        let _pool = Pool::new();
        let mut window = window("close");
        drain(&mut window);
        // SAFETY: `performClose:` is what the close button sends.
        unsafe { send!((); window.native(), b"performClose:\0", NIL => Id) };
        let events = drain(&mut window);
        assert!(events.contains(&PlatformEvent::CloseRequested), "{events:?}");
        assert!(window.is_visible() && !window.should_close(), "the runtime decides, not AppKit");
        window.close();
        assert!(window.should_close() && !window.is_visible());
    }

    fn fullscreen() {
        let _pool = Pool::new();
        let mut window = window("fullscreen");
        drain(&mut window);
        let before = window.client_size();
        assert!(window.set_fullscreen(true));
        assert!(window.is_fullscreen());
        let resized = drain(&mut window).into_iter().rev().find_map(|event| match event {
            PlatformEvent::Resized { width, height } => Some((width, height)),
            _ => None,
        });
        let covering = window.client_size();
        assert_eq!(resized, Some(covering), "the resize arrives as an ordinary event");
        assert!(covering.0 > before.0 && covering.1 > before.1, "{before:?} became {covering:?}");
        // The shadow brings a light outline drawn over the content's edge.
        // SAFETY: a documented getter of a live window.
        let shadow = |window: &Window| unsafe { send!(Bool; window.native(), b"hasShadow\0") } != 0;
        assert!(!shadow(&window), "a pale rim round the screen");
        assert!(window.set_fullscreen(true), "asking again is no change, and fine");
        assert!(window.toggle_fullscreen());
        drain(&mut window);
        assert!(!window.is_fullscreen());
        assert_eq!(window.client_size(), before, "and it comes back to its size");
        assert!(shadow(&window), "and has its shadow again");
    }

    fn placement() {
        let _pool = Pool::new();
        let first = Window::new(&WindowConfig {
            title: "placed".into(),
            width: 500,
            height: 300,
            at: Some((120, 140)),
            visible: true,
        })
        .expect("a window");
        let was = first.placement().expect("a placement");
        assert_eq!((was.0, was.1, was.2, was.3), (120, 140, 500, 300), "where it was asked to be");
        drop(first);
        let again = Window::new(&WindowConfig {
            title: "placed again".into(),
            width: was.2,
            height: was.3,
            at: Some((was.0, was.1)),
            visible: true,
        })
        .expect("a window");
        assert_eq!(again.placement(), Some(was), "reopened from its placement, it has not moved");
        assert!(stage_platform::on_a_display(was.0, was.1, was.2, was.3));
        assert!(!stage_platform::on_a_display(-100_000, -100_000, 10, 10));
        let _ = std::ptr::null::<c_void>();
    }
}
