//! The presentation window on a Mac (ADR-0003, the update of 2026-10-23).
//!
//! The same names, signatures and promises as Windows' `window.rs`, made of
//! AppKit through the Objective-C runtime by hand (`super::objc`).
//!
//! # The pump
//!
//! [`Window::poll_events`] takes every event AppKit has queued, with
//! `nextEventMatchingMask:` and a date already past, so it never blocks --
//! ADR-0003's pump-then-render loop, unchanged. Keys, the mouse and the wheel
//! are read off each event *before* it is dispatched, so no view of ours has to
//! exist to receive them: the content view is AppKit's own, used only for its
//! layer (`surface.rs`). Mouse events are then dispatched as usual, so the
//! title bar drags and the edges resize; key events are not, because a view
//! that does not handle a key beeps.
//!
//! What has no event of its own -- the size, the scale, the keyboard focus --
//! is compared with what was last reported, once per pump. The close button is
//! the exception: it asks the window's delegate, which says no and records the
//! request, and the runtime decides, as it does for `WM_CLOSE`.
//!
//! # Units
//!
//! AppKit works in points with the origin at the bottom left. Everything that
//! leaves this module is what Windows' does: physical pixels from the top left
//! of the content for events and sizes (ADR-0002), and for [`WindowConfig`]
//! and [`Window::placement`] the logical size -- points here, which is what a
//! Mac calls a pixel at the standard scale -- with the position from the top
//! left of the main screen.
//!
//! # Fullscreen
//!
//! Borderless, as on Windows: the window drops its frame and covers the screen
//! it is on, and the menu bar and Dock are hidden while it does. Not a Mac's
//! own fullscreen, which is an animated move to a Space of its own: that takes
//! most of a second, cannot be asked whether it has finished, and does not
//! allow a window that is not yet on screen to start out in it -- which the
//! reload handover needs.
//!
//! # What blocks the pump
//!
//! Live resizing runs AppKit's own loop until the mouse is let go, and the
//! frame is not redrawn meanwhile: the picture stretches, then snaps. Windows
//! has the same pause in its modal size loop (`in_size_move`).

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;

use crate::error::{Error, Result};
use crate::event::{Modifiers, MouseButton, PlatformEvent};
use crate::macos::keys;
use crate::macos::objc::{
    self, Bool, CGFloat, Class, Id, NIL, NO, NSPoint, NSRect, NSSize, Pool, Sel, YES, send,
};

/// What a [`crate::surface::Surface`] is made from: the content view, whose
/// layer shows each frame.
#[derive(Clone, Copy, Debug)]
pub struct Handle(pub(crate) Id);

/// The scale Windows calls 100%, as dots per inch.
const BASE_DPI: f64 = 96.0;

// `NSWindowStyleMask*`.
const TITLED: u64 = 1;
const CLOSABLE: u64 = 1 << 1;
const MINIATURIZABLE: u64 = 1 << 2;
const RESIZABLE: u64 = 1 << 3;
/// `NSBackingStoreBuffered`.
const BUFFERED: u64 = 2;
/// `NSApplicationActivationPolicyRegular`: a Dock icon and a menu bar.
const REGULAR: i64 = 0;
// `NSApplicationPresentationOptions`.
const HIDE_DOCK: u64 = 1 << 1;
const HIDE_MENU_BAR: u64 = 1 << 3;

// `NSEventType`.
const LEFT_DOWN: u64 = 1;
const LEFT_UP: u64 = 2;
const RIGHT_DOWN: u64 = 3;
const RIGHT_UP: u64 = 4;
const MOVED: u64 = 5;
const LEFT_DRAGGED: u64 = 6;
const RIGHT_DRAGGED: u64 = 7;
const KEY_DOWN: u64 = 10;
const KEY_UP: u64 = 11;
const FLAGS_CHANGED: u64 = 12;
const SCROLL: u64 = 22;
const OTHER_DOWN: u64 = 25;
const OTHER_UP: u64 = 26;
const OTHER_DRAGGED: u64 = 27;
const GESTURE: u64 = 29;
const MAGNIFY: u64 = 30;

/// Points of trackpad travel that count as one notch of a wheel.
///
/// A wheel reports lines, about one a detent, and is passed on as it is. A
/// trackpad reports points, continuously, and a light two-finger stroke is a
/// few hundred of them: at forty to the notch it moves the view as far as a
/// few clicks of a wheel. A judgement, not a measurement; a person at a
/// trackpad is the one who can say whether it feels right.
const POINTS_PER_NOTCH: f64 = 40.0;

/// Notches of wheel per unit of pinch, when the fingers cannot be seen.
///
/// A pinch is meant to be followed by the fingers ([`Pinch`]). This is what is
/// left when the system reports the pinch without them: its own number, taken
/// as a rate.
const NOTCHES_PER_MAGNIFICATION: f64 = 10.0;

/// The two fingers of a pinch, so that the picture keeps to them: twice as far
/// apart is twice as large, wherever in the pinch that happens.
///
/// `NSEvent.magnification` does not say that. Measured on a trackpad against
/// where the fingers were, it is proportional to how far they have *moved*,
/// about 0.01 a point, whether they began close together or far apart. Taken as
/// a rate, as it was, the picture lagged behind the fingers as they parted from
/// close together and ran ahead of them once they were wide.
#[derive(Default)]
struct Pinch {
    /// How far apart two fingers are now, if there are exactly two.
    apart: Option<f64>,
    /// How far apart they were when the last of the pinch was passed on.
    passed: Option<f64>,
    /// This pinch has been followed by the fingers, so what the system still
    /// reports of it once one has lifted is not a second opinion to act on.
    followed: bool,
}

impl Pinch {
    /// Fingers seen on the trackpad, in points. Any number but two is not a
    /// pinch, and what follows is measured afresh.
    fn seen(&mut self, fingers: &[NSPoint]) {
        self.apart = match fingers {
            [a, b] => Some((a.x - b.x).hypot(a.y - b.y)).filter(|apart| *apart >= 1.0),
            _ => None,
        };
        if self.apart.is_none() {
            self.passed = None;
        }
    }

    /// The system reports some pinch: how many notches of wheel that is.
    fn notches(&mut self, magnification: f64, begins: bool) -> f64 {
        if begins {
            (self.passed, self.followed) = (None, false);
        }
        let Some(apart) = self.apart else {
            return if self.followed { 0.0 } else { magnification * NOTCHES_PER_MAGNIFICATION };
        };
        self.followed = true;
        let passed = self.passed.replace(apart);
        // The wheel's own rate, a tenth a notch (`input::Bindings`).
        passed.map_or(0.0, |passed| (apart / passed).ln() / 1.1_f64.ln())
    }
}

/// How to make a window: the same fields as on Windows.
#[derive(Clone, Debug)]
pub struct WindowConfig {
    /// The title bar text.
    pub title: String,
    /// The desired content width in logical pixels (points).
    pub width: u32,
    /// The desired content height in logical pixels (points).
    pub height: u32,
    /// Where to put the window's top-left corner, in points from the top left
    /// of the main screen.
    pub at: Option<(i32, i32)>,
    /// Whether to put it on screen immediately; see Windows' `WindowConfig`.
    pub visible: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self { title: "stage".into(), width: 1280, height: 720, at: None, visible: true }
    }
}

/// Does nothing: a Mac scales every window, and says by how much
/// ([`Window::scale_factor`]).
pub fn init_dpi_awareness() -> bool {
    true
}

/// What the window's delegate shares with the window: one flag.
#[derive(Default)]
struct Shared {
    close_requested: Cell<bool>,
}

/// The frame and style to go back to from fullscreen.
#[derive(Clone, Copy, Debug)]
struct Windowed {
    frame: NSRect,
    style: u64,
}

/// A window, on the main thread, with the state the pump compares against.
pub struct Window {
    window: Id,
    view: Id,
    delegate: Id,
    /// Boxed so the delegate's pointer to it stays put.
    shared: Box<Shared>,
    closed: bool,
    size: (u32, u32),
    scale: f64,
    focused: bool,
    /// Which mouse buttons are down, as a bitmask by `MouseButton` order.
    buttons: u8,
    /// Which modifiers the last change of them said were held, so that a
    /// change is said once (`PlatformEvent::ModifiersChanged`).
    modifiers: Modifiers,
    pointer_hidden: bool,
    /// Whether the pointer is a crosshair ([`Window::crosshair_pointer`]).
    pointer_crosshair: bool,
    /// The deck's own crosshair ([`Window::own_crosshair`]), the `NSCursor`
    /// painted from it (+1, released in `Drop`; nil for none), and the backing
    /// scale it was painted at.
    own_crosshair: Option<crate::CrosshairLook>,
    own_cursor: Id,
    own_cursor_scale: f64,
    /// The deck's own regular pointer ([`Window::own_pointer`]), its `NSCursor`
    /// (+1, released in `Drop`; nil for none, and then AppKit's arrow is the
    /// pointer) and the scale it was painted at; and whether it is the cursor
    /// this window last set, so that leaving the content puts the arrow back.
    own_pointer: Option<crate::PointerLook>,
    pointer_cursor: Id,
    pointer_cursor_scale: f64,
    showing_pointer: bool,
    /// Whether the last movement seen was over the content, so that leaving
    /// it is said once (`PlatformEvent::PointerLeft`).
    pointer_inside: bool,
    /// Where the fingers of a pinch are.
    pinch: Pinch,
    windowed: Option<Windowed>,
}

/// A surface for a GPU to present into: there is no GPU backend on a Mac, so
/// none can be made.
#[derive(Debug)]
pub struct GpuSurface {
    never: std::convert::Infallible,
    /// Not `Send`, as the real one is not, so that code which moves one between
    /// threads fails to build here as well.
    _here: std::marker::PhantomData<*const ()>,
}

impl GpuSurface {
    /// Unreachable: there is no surface.
    pub fn raw_handle(&self) -> Handle {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn is_open(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn resize(&self, _width: u32, _height: u32) {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn destroy(&mut self) {
        match self.never {}
    }
}

/// The application, set up once: a regular app, so that its window can take
/// the keyboard, and launched, since nothing calls `[NSApp run]`.
fn application() -> Id {
    static READY: OnceLock<usize> = OnceLock::new();
    let app = *READY.get_or_init(|| {
        // SAFETY: AppKit is linked; these are the documented calls, made on the
        // main thread (checked by the only caller).
        unsafe {
            let app = send!(Id; objc::class(b"NSApplication\0"), b"sharedApplication\0");
            send!(Bool; app, b"setActivationPolicy:\0", REGULAR => i64);
            send!((); app, b"finishLaunching\0");
            app as usize
        }
    });
    app as Id
}

/// Whether this is the main thread, which is the only one AppKit allows a
/// window on.
fn on_the_main_thread() -> bool {
    // SAFETY: a class method with no arguments.
    unsafe { send!(Bool; objc::class(b"NSThread\0"), b"isMainThread\0") != NO }
}

/// `BOOL` in a method's type encoding.
#[cfg(target_arch = "x86_64")]
const BOOL_TYPE: &[u8] = b"c";
#[cfg(not(target_arch = "x86_64"))]
const BOOL_TYPE: &[u8] = b"B";

/// The method types `"<BOOL>@:"` and `"<BOOL>@:@"`, NUL-terminated.
fn types(with_argument: bool) -> Vec<u8> {
    let mut types = BOOL_TYPE.to_vec();
    types.extend_from_slice(if with_argument { b"@:@\0" } else { b"@:\0" });
    types
}

/// A window class that can take the keyboard without a title bar, which a
/// borderless window otherwise cannot: `StageWindow`.
fn window_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        extern "C" fn yes(_this: Id, _selector: Sel) -> Bool {
            YES
        }
        // SAFETY: a new subclass of `NSWindow`, given two methods with the
        // signature their encodings state, and registered once.
        unsafe {
            let class = objc::objc_allocateClassPair(
                objc::class(b"NSWindow\0"),
                c"StageWindow".as_ptr(),
                0,
            );
            let encoding = types(false);
            let imp = yes as extern "C" fn(Id, Sel) -> Bool as *const c_void;
            objc::class_addMethod(
                class,
                objc::sel(b"canBecomeKeyWindow\0"),
                imp,
                encoding.as_ptr().cast(),
            );
            objc::class_addMethod(
                class,
                objc::sel(b"canBecomeMainWindow\0"),
                imp,
                encoding.as_ptr().cast(),
            );
            objc::objc_registerClassPair(class);
            class as usize
        }
    }) as Class
}

/// The ivar a delegate keeps its `Shared` in.
const SHARED_IVAR: &[u8] = b"stageShared\0";

/// A window delegate that turns the close button into a request:
/// `StageWindowDelegate`.
fn delegate_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        extern "C" fn should_close(this: Id, _selector: Sel, _sender: Id) -> Bool {
            // SAFETY: `this` is a `StageWindowDelegate`, whose ivar holds the
            // `Shared` its window owns and outlives it (the window clears the
            // delegate before dropping it).
            unsafe {
                if let Some(shared) = shared_of(this) {
                    shared.close_requested.set(true);
                }
            }
            NO
        }
        // SAFETY: a new subclass of `NSObject` with one pointer-sized ivar and
        // one method of the stated signature, registered once.
        unsafe {
            let class = objc::objc_allocateClassPair(
                objc::class(b"NSObject\0"),
                c"StageWindowDelegate".as_ptr(),
                0,
            );
            objc::class_addIvar(
                class,
                SHARED_IVAR.as_ptr().cast(),
                std::mem::size_of::<*const Shared>(),
                std::mem::align_of::<*const Shared>().trailing_zeros() as u8,
                c"^v".as_ptr(),
            );
            let encoding = types(true);
            objc::class_addMethod(
                class,
                objc::sel(b"windowShouldClose:\0"),
                should_close as extern "C" fn(Id, Sel, Id) -> Bool as *const c_void,
                encoding.as_ptr().cast(),
            );
            objc::objc_registerClassPair(class);
            class as usize
        }
    }) as Class
}

/// Where a delegate's `Shared` pointer lives inside it.
///
/// # Safety
///
/// `delegate` must be a `StageWindowDelegate`.
unsafe fn shared_slot(delegate: Id) -> *mut *const Shared {
    // SAFETY: the class has the ivar (see `delegate_class`).
    unsafe {
        let ivar = objc::class_getInstanceVariable(
            objc::object_getClass(delegate),
            SHARED_IVAR.as_ptr().cast(),
        );
        delegate.cast::<u8>().offset(objc::ivar_getOffset(ivar)).cast()
    }
}

/// The `Shared` a delegate points at, if it still points at one.
///
/// # Safety
///
/// `delegate` must be a `StageWindowDelegate` whose pointer is null or live.
unsafe fn shared_of<'a>(delegate: Id) -> Option<&'a Shared> {
    // SAFETY: as the caller promised.
    unsafe { (*shared_slot(delegate)).as_ref() }
}

/// The height of the main screen in points: the line AppKit's upward `y` is
/// measured from, and the one a top-left position is turned around at.
fn main_screen_height() -> CGFloat {
    // SAFETY: class and instance methods with no arguments; `screens` is
    // never empty while there is a display, and an empty one answers nil,
    // which `send_rect` cannot be asked about -- hence the check.
    unsafe {
        let screens = send!(Id; objc::class(b"NSScreen\0"), b"screens\0");
        if screens.is_null() || send!(usize; screens, b"count\0") == 0 {
            return 0.0;
        }
        let main = send!(Id; screens, b"objectAtIndex:\0", 0usize => usize);
        objc::send_rect(main, b"frame\0").size.height
    }
}

/// Every screen's frame, in AppKit's coordinates.
fn screen_frames() -> Vec<NSRect> {
    // SAFETY: as in `main_screen_height`, for each index below the count.
    unsafe {
        let screens = send!(Id; objc::class(b"NSScreen\0"), b"screens\0");
        if screens.is_null() {
            return Vec::new();
        }
        (0..send!(usize; screens, b"count\0"))
            .map(|n| {
                objc::send_rect(send!(Id; screens, b"objectAtIndex:\0", n => usize), b"frame\0")
            })
            .collect()
    }
}

/// Which display a window opens on when nothing says otherwise: the main
/// screen, as the first, when there is one.
#[must_use]
pub fn primary_display() -> Option<usize> {
    let _pool = Pool::new();
    (!screen_frames().is_empty()).then_some(0)
}

/// Whether a rectangle -- top-left in points from the top left of the main
/// screen, and a size -- is on any screen, at least in part.
pub fn on_a_display(x: i32, y: i32, width: u32, height: u32) -> bool {
    let _pool = Pool::new();
    let top = main_screen_height();
    let (x, width, height) = (f64::from(x), f64::from(width), f64::from(height));
    let bottom = top - f64::from(y) - height;
    screen_frames().iter().any(|screen| {
        x < screen.origin.x + screen.size.width
            && x + width > screen.origin.x
            && bottom < screen.origin.y + screen.size.height
            && bottom + height > screen.origin.y
    })
}

impl Window {
    /// Creates a window, shown or not as `config` says.
    ///
    /// # Errors
    ///
    /// Off the main thread, which AppKit does not allow, or when AppKit will
    /// not make one -- no window server, as for a process with no login
    /// session behind it.
    pub fn new(config: &WindowConfig) -> Result<Self> {
        if !on_the_main_thread() {
            return Err(Error {
                call: "a window off the main thread, which a Mac does not allow",
                code: 0,
            });
        }
        let _pool = Pool::new();
        let app = application();
        let content =
            NSRect::new(0.0, 0.0, f64::from(config.width.max(1)), f64::from(config.height.max(1)));
        // SAFETY: the designated initialiser of `NSWindow` (our subclass adds
        // only two answers), then documented setters, each with the type its
        // selector takes. Ownership: `alloc`/`init` is ours (+1), released in
        // `Drop`; the title string is released after it is copied.
        let (window, view, delegate) = unsafe {
            let blank = send!(Id; window_class(), b"alloc\0");
            let window = send!(Id; blank, b"initWithContentRect:styleMask:backing:defer:\0",
                content => NSRect,
                TITLED | CLOSABLE | MINIATURIZABLE | RESIZABLE => u64,
                BUFFERED => u64,
                NO => Bool);
            if window.is_null() {
                return Err(Error { call: "NSWindow initWithContentRect:", code: 0 });
            }
            send!((); window, b"setReleasedWhenClosed:\0", NO => Bool);
            send!((); window, b"setAcceptsMouseMovedEvents:\0", YES => Bool);
            let title = objc::ns_string(&config.title);
            send!((); window, b"setTitle:\0", title => Id);
            objc::release(title);
            // The title bar's own backdrop off, and the system's window colour
            // behind it, which looks the same but for one thing: from macOS 27
            // the backdrop ends in a line drawn over the top row of the
            // content, and that row is the slide's. (`titlebarSeparatorStyle`
            // is another line, and leaves this one.) What is black before the
            // first frame and past the edge of a resize is the content's layer.
            send!((); window, b"setTitlebarAppearsTransparent:\0", YES => Bool);

            let delegate = send!(Id; send!(Id; delegate_class(), b"alloc\0"), b"init\0");
            send!((); window, b"setDelegate:\0", delegate => Id);

            let view = send!(Id; window, b"contentView\0");
            send!((); view, b"setWantsLayer:\0", YES => Bool);
            // Where the fingers are on a trackpad, for a pinch to follow them:
            // `NSTouchTypeMaskIndirect`.
            send!((); view, b"setAllowedTouchTypes:\0", 1 << 1 => u64);
            send!((); view, b"setAcceptsTouchEvents:\0", YES => Bool);
            let layer = send!(Id; view, b"layer\0");
            let black = send!(Id; objc::class(b"NSColor\0"), b"blackColor\0");
            let black = send!(Id; black, b"CGColor\0");
            send!((); layer, b"setBackgroundColor:\0", black => Id);

            match config.at {
                Some((x, y)) => {
                    let corner =
                        NSPoint { x: f64::from(x), y: main_screen_height() - f64::from(y) };
                    send!((); window, b"setFrameTopLeftPoint:\0", corner => NSPoint);
                }
                None => send!((); window, b"center\0"),
            }
            (window, view, delegate)
        };
        let shared = Box::new(Shared::default());
        // SAFETY: the delegate made above; the pointer outlives it, because
        // `Drop` clears the delegate before the box goes.
        unsafe { *shared_slot(delegate) = &raw const *shared };
        let mut made = Self {
            window,
            view,
            delegate,
            shared,
            closed: false,
            size: (0, 0),
            scale: 1.0,
            focused: false,
            buttons: 0,
            modifiers: Modifiers::NONE,
            pointer_hidden: false,
            pointer_crosshair: false,
            own_crosshair: None,
            own_cursor: NIL,
            own_cursor_scale: 0.0,
            own_pointer: None,
            pointer_cursor: NIL,
            pointer_cursor_scale: 0.0,
            showing_pointer: false,
            pointer_inside: false,
            pinch: Pinch::default(),
            windowed: None,
        };
        made.scale = made.scale_factor();
        made.size = made.client_size();
        if config.visible {
            made.show();
        }
        let _ = app;
        Ok(made)
    }

    /// Puts the window on screen and gives it the keyboard.
    pub fn show(&mut self) {
        // SAFETY: documented calls on the shared application and our window.
        unsafe {
            send!((); application(), b"activateIgnoringOtherApps:\0", YES => Bool);
            send!((); self.window, b"makeKeyAndOrderFront:\0", NIL => Id);
        }
    }

    /// Puts the window on screen and leaves the keyboard where it is.
    pub fn show_without_taking_focus(&mut self) {
        // SAFETY: a documented call on our window.
        unsafe { send!((); self.window, b"orderFrontRegardless\0") };
    }

    /// Whether this window has the keyboard.
    pub fn has_focus(&self) -> bool {
        // SAFETY: a documented query on our window.
        unsafe { send!(Bool; self.window, b"isKeyWindow\0") != NO }
    }

    /// Whether the window is on screen (shown, as on Windows: minimised and
    /// covered both count).
    pub fn is_visible(&self) -> bool {
        // SAFETY: a documented query on our window.
        !self.closed && unsafe { send!(Bool; self.window, b"isVisible\0") != NO }
    }

    /// Whether the window is covering its screen.
    pub fn is_fullscreen(&self) -> bool {
        self.windowed.is_some()
    }

    /// Enters or leaves borderless fullscreen on the screen the window is on,
    /// and says whether it worked. Idempotent, as on Windows.
    pub fn set_fullscreen(&mut self, on: bool) -> bool {
        if on == self.is_fullscreen() {
            return true;
        }
        let _pool = Pool::new();
        // SAFETY: documented calls on our window, its screen and the shared
        // application, with the types their selectors take.
        unsafe {
            if on {
                let mut screen = send!(Id; self.window, b"screen\0");
                if screen.is_null() {
                    screen = send!(Id; objc::class(b"NSScreen\0"), b"mainScreen\0");
                }
                if screen.is_null() {
                    return false;
                }
                let whole = objc::send_rect(screen, b"frame\0");
                self.windowed = Some(Windowed {
                    frame: objc::send_rect(self.window, b"frame\0"),
                    style: send!(u64; self.window, b"styleMask\0"),
                });
                send!((); application(), b"setPresentationOptions:\0", HIDE_DOCK | HIDE_MENU_BAR => u64);
                send!((); self.window, b"setStyleMask:\0", 0u64 => u64);
                // A window with a shadow is given a light outline with it, and
                // the outline is drawn over the content: a pale rim round the
                // whole screen.
                send!((); self.window, b"setHasShadow:\0", NO => Bool);
                send!((); self.window, b"setFrame:display:\0", whole => NSRect, YES => Bool);
            } else if let Some(windowed) = self.windowed.take() {
                send!((); application(), b"setPresentationOptions:\0", 0u64 => u64);
                send!((); self.window, b"setStyleMask:\0", windowed.style => u64);
                send!((); self.window, b"setHasShadow:\0", YES => Bool);
                send!((); self.window, b"setFrame:display:\0", windowed.frame => NSRect, YES => Bool);
            }
            if self.is_visible() {
                send!((); self.window, b"makeKeyAndOrderFront:\0", NIL => Id);
            }
        }
        true
    }

    /// Swaps between fullscreen and windowed, and says whether it worked.
    pub fn toggle_fullscreen(&mut self) -> bool {
        let on = !self.is_fullscreen();
        self.set_fullscreen(on)
    }

    /// Hides the pointer, or shows it again. Cheap to call every frame: it
    /// acts only when the answer changes, so the hides and unhides AppKit
    /// counts stay balanced.
    pub fn hide_pointer(&mut self, hidden: bool) {
        if hidden == self.pointer_hidden {
            return;
        }
        self.pointer_hidden = hidden;
        // SAFETY: class methods with no arguments, called in balanced pairs.
        unsafe {
            let cursor = objc::class(b"NSCursor\0");
            if hidden {
                send!((); cursor, b"hide\0");
            } else {
                send!((); cursor, b"unhide\0");
            }
        }
    }

    /// Whether the pointer is hidden ([`Window::hide_pointer`]).
    pub fn hides_pointer(&self) -> bool {
        self.pointer_hidden
    }

    /// Makes the pointer a crosshair, or the arrow again (§25).
    ///
    /// Set again on every call while it is on, because AppKit puts the arrow
    /// back on its own -- crossing the title bar, a resize -- and a call per
    /// frame is one message. Turned off once.
    ///
    /// With a deck's own pointer ([`Window::own_pointer`]) "the arrow" is that
    /// one, and it too is set on every call while the pointer is over the
    /// content and the window has the keyboard, for the same reason. Leaving
    /// the content puts AppKit's arrow back, once, and only if the deck's is
    /// still the cursor: a resize edge's cursor, set on the way out, stays.
    pub fn crosshair_pointer(&mut self, on: bool) {
        let ours = !on && !self.pointer_cursor.is_null() && self.pointer_inside && self.focused;
        if !on && !self.pointer_crosshair && !ours && !self.showing_pointer {
            return;
        }
        let was_crosshair = self.pointer_crosshair;
        self.pointer_crosshair = on;
        // The deck's own, painted again if the window has moved to a screen of
        // another scale since.
        if on && self.own_crosshair.is_some() && self.scale_factor() != self.own_cursor_scale {
            self.make_own_cursor();
        }
        if ours && self.scale_factor() != self.pointer_cursor_scale {
            self.make_own_pointer();
        }
        // SAFETY: class methods returning shared cursors, or a cursor this
        // window made and owns, and `set` on one.
        unsafe {
            let class = objc::class(b"NSCursor\0");
            let cursor: Id = if on && !self.own_cursor.is_null() {
                self.own_cursor
            } else if on {
                send!(Id; class, b"crosshairCursor\0")
            } else if ours {
                self.pointer_cursor
            } else if was_crosshair
                || (self.showing_pointer
                    && send!(Id; class, b"currentCursor\0") == self.pointer_cursor)
            {
                send!(Id; class, b"arrowCursor\0")
            } else {
                // Ours was put away by AppKit already, for a cursor of its own.
                NIL
            };
            if !cursor.is_null() {
                send!((); cursor, b"set\0");
            }
        }
        self.showing_pointer = ours;
    }

    /// Draws the crosshair pointer from a look rather than using AppKit's: an
    /// `NSCursor` painted from [`crate::CrosshairLook::sprite`] at the window's
    /// backing scale, painted again when that scale changes.
    ///
    /// The crosses on joined plots are drawn from the same look
    /// ([`Window::crosshair_look`] answers with it), so the pointer and its
    /// twins are one picture. A cursor that cannot be made leaves AppKit's
    /// crosshair as the pointer.
    pub fn own_crosshair(&mut self, look: crate::CrosshairLook) {
        self.own_crosshair = Some(look);
        self.make_own_cursor();
        if self.pointer_crosshair {
            self.crosshair_pointer(true);
        }
    }

    /// Draws the regular pointer over the content from a look rather than
    /// using AppKit's arrow: an `NSCursor` painted from
    /// [`crate::PointerLook::sprite`] at the window's backing scale, painted
    /// again when that scale changes.
    ///
    /// Everything else the pointer is asked to be comes first: hidden
    /// ([`Window::hide_pointer`]), then a crosshair ([`Window::crosshair_pointer`]),
    /// and outside the content AppKit's cursors as ever. A cursor that cannot
    /// be made leaves AppKit's arrow as the pointer.
    pub fn own_pointer(&mut self, look: crate::PointerLook) {
        self.own_pointer = Some(look);
        self.make_own_pointer();
        if !self.pointer_crosshair {
            self.crosshair_pointer(false);
        }
    }

    /// Paints the deck's crosshair as an `NSCursor` at the current backing
    /// scale, replacing the one it had.
    fn make_own_cursor(&mut self) {
        let Some(look) = self.own_crosshair else { return };
        let scale = self.scale_factor();
        let cursor = cursor_from(&look.sprite(scale), scale);
        if !cursor.is_null() {
            // SAFETY: the cursor this window made (+1), or nil; released once, here.
            unsafe { objc::release(self.own_cursor) };
            self.own_cursor = cursor;
            self.own_cursor_scale = scale;
        }
    }

    /// Paints the deck's pointer as an `NSCursor` at the current backing
    /// scale, replacing the one it had. That one is usually the cursor, so the
    /// new one is set before the old is let go.
    fn make_own_pointer(&mut self) {
        let Some(look) = self.own_pointer else { return };
        let scale = self.scale_factor();
        let cursor = cursor_from(&look.sprite(scale), scale);
        if !cursor.is_null() {
            // SAFETY: `set` on the cursor just made; the one it replaces is
            // this window's (+1), or nil, released once, here.
            unsafe {
                if self.showing_pointer {
                    send!((); cursor, b"set\0");
                }
                objc::release(self.pointer_cursor);
            }
            self.pointer_cursor = cursor;
            self.pointer_cursor_scale = scale;
        }
    }

    /// The deck's own crosshair cursor and the scale it was painted at, for
    /// the tests in `tests/cocoa.rs`, which cannot look at the pointer.
    pub fn own_cursor_size(&self) -> Option<(NSSize, NSPoint, f64)> {
        // SAFETY: a cursor this window owns, or nil.
        unsafe { cursor_size(self.own_cursor) }
            .map(|(size, hot)| (size, hot, self.own_cursor_scale))
    }

    /// The deck's own pointer's cursor and the scale it was painted at, as
    /// [`Window::own_cursor_size`] is for the crosshair.
    pub fn own_pointer_size(&self) -> Option<(NSSize, NSPoint, f64)> {
        // SAFETY: a cursor this window owns, or nil.
        unsafe { cursor_size(self.pointer_cursor) }
            .map(|(size, hot)| (size, hot, self.pointer_cursor_scale))
    }

    /// Whether the pointer is a crosshair ([`Window::crosshair_pointer`]).
    pub fn shows_crosshair(&self) -> bool {
        self.pointer_crosshair
    }

    /// What the system's crosshair pointer looks like: macOS has one,
    /// measured once (`CrosshairLook::MAC`). The deck's own, when it has one
    /// ([`Window::own_crosshair`]).
    pub fn crosshair_look(&self) -> crate::CrosshairLook {
        self.own_crosshair.unwrap_or(crate::CrosshairLook::MAC)
    }

    /// Resizes so the content is the given logical size, in points.
    pub fn resize_client_area(&mut self, logical_width: u32, logical_height: u32) {
        let size = NSSize {
            width: f64::from(logical_width.max(1)),
            height: f64::from(logical_height.max(1)),
        };
        // SAFETY: a documented setter on our window.
        unsafe { send!((); self.window, b"setContentSize:\0", size => NSSize) };
    }

    /// Takes every queued event and returns what they meant, without waiting.
    pub fn poll_events(&mut self) -> Vec<PlatformEvent> {
        let mut events = Vec::new();
        if self.closed {
            return events;
        }
        let _pool = Pool::new();
        let app = application();
        // SAFETY: documented calls on the shared application, inside a pool
        // that releases each event; `NSDefaultRunLoopMode` is a constant.
        unsafe {
            let past = send!(Id; objc::class(b"NSDate\0"), b"distantPast\0");
            loop {
                let event = send!(Id; app, b"nextEventMatchingMask:untilDate:inMode:dequeue:\0",
                    u64::MAX => u64,
                    past => Id,
                    objc::NSDefaultRunLoopMode => Id,
                    YES => Bool);
                if event.is_null() {
                    break;
                }
                if self.read(event, &mut events) {
                    send!((); app, b"sendEvent:\0", event => Id);
                }
            }
            send!((); app, b"updateWindows\0");
        }

        if self.shared.close_requested.take() {
            events.push(PlatformEvent::CloseRequested);
        }
        let scale = self.scale_factor();
        if (scale - self.scale).abs() > f64::EPSILON {
            self.scale = scale;
            events.push(PlatformEvent::DpiChanged { dpi: self.dpi() });
        }
        let size = self.client_size();
        if size != self.size && size.0 > 0 && size.1 > 0 {
            self.size = size;
            events.push(PlatformEvent::Resized { width: size.0, height: size.1 });
        }
        let focused = self.has_focus();
        if focused != self.focused {
            self.focused = focused;
            // A button held when the window lost the keyboard will not be let
            // go here: whatever it was holding has to be dropped now.
            if !focused && self.buttons != 0 {
                self.buttons = 0;
                events.push(PlatformEvent::PointerLost);
            }
            // Nor will a modifier held then: its release goes to the window
            // that has the keyboard. Forgotten here, as Windows forgets it,
            // and losing the focus tells the runtime to let go of the hold.
            if !focused {
                self.modifiers = Modifiers::NONE;
            }
            events.push(PlatformEvent::FocusChanged { focused });
        }
        events
    }

    /// Reads one event into `events`, and says whether AppKit should still be
    /// given it.
    ///
    /// # Safety
    ///
    /// `event` must be a live `NSEvent`.
    unsafe fn read(&mut self, event: Id, events: &mut Vec<PlatformEvent>) -> bool {
        // SAFETY: documented accessors of `NSEvent`, each asked only of the
        // event types that have it.
        unsafe {
            let kind = send!(u64; event, b"type\0");
            if kind == GESTURE || kind == MAGNIFY {
                self.pinch.seen(&fingers(event));
            }
            let ours = send!(Id; event, b"window\0") == self.window;
            let modifiers = keys::modifiers_for(send!(u64; event, b"modifierFlags\0"));
            match kind {
                KEY_DOWN | KEY_UP => {
                    let code = send!(u16; event, b"keyCode\0");
                    let typed =
                        objc::rust_string(send!(Id; event, b"charactersIgnoringModifiers\0"));
                    let key = keys::key_for(code, typed.as_deref());
                    events.push(if kind == KEY_DOWN {
                        let repeat = send!(Bool; event, b"isARepeat\0") != NO;
                        PlatformEvent::KeyDown { key, repeat, modifiers }
                    } else {
                        PlatformEvent::KeyUp { key, modifiers }
                    });
                    // Not dispatched: an unhandled key beeps.
                    false
                }
                // A modifier alone, which AppKit sends as a change of flags
                // rather than a key: said when what is held changes, so that a
                // hold (option, which hides the crosses on joined plots) is
                // known when it starts and when it ends. Option is alt and
                // command is control, as for every key (`keys::modifiers_for`).
                FLAGS_CHANGED => {
                    if modifiers != self.modifiers {
                        self.modifiers = modifiers;
                        events.push(PlatformEvent::ModifiersChanged { modifiers });
                    }
                    true
                }
                LEFT_DOWN | LEFT_UP | RIGHT_DOWN | RIGHT_UP | OTHER_DOWN | OTHER_UP if ours => {
                    let (x, y) = self.position(event);
                    let button = match kind {
                        LEFT_DOWN | LEFT_UP => MouseButton::Left,
                        RIGHT_DOWN | RIGHT_UP => MouseButton::Right,
                        _ => MouseButton::Middle,
                    };
                    let pressed = matches!(kind, LEFT_DOWN | RIGHT_DOWN | OTHER_DOWN);
                    let bit = 1 << button as u8;
                    // A press on the title bar or an edge is the window's, not
                    // the slide's; its release is reported only if its press was.
                    let inside = self.contains(x, y);
                    if pressed && inside {
                        self.buttons |= bit;
                        events.push(PlatformEvent::MouseInput { button, pressed, x, y });
                    } else if !pressed && self.buttons & bit != 0 {
                        self.buttons &= !bit;
                        events.push(PlatformEvent::MouseInput { button, pressed, x, y });
                    }
                    true
                }
                MOVED | LEFT_DRAGGED | RIGHT_DRAGGED | OTHER_DRAGGED if ours => {
                    let (x, y) = self.position(event);
                    let inside = self.contains(x, y);
                    if self.buttons != 0 || inside {
                        events.push(PlatformEvent::MouseMoved { x, y });
                    }
                    // The pointer has gone, with nothing held: said once.
                    if self.buttons == 0 && !inside && self.pointer_inside {
                        events.push(PlatformEvent::PointerLeft);
                    }
                    self.pointer_inside = inside;
                    true
                }
                SCROLL if ours => {
                    let precise = send!(Bool; event, b"hasPreciseScrollingDeltas\0") != NO;
                    let per = if precise { POINTS_PER_NOTCH } else { 1.0 };
                    let down = send!(CGFloat; event, b"scrollingDeltaY\0") / per;
                    let across = send!(CGFloat; event, b"scrollingDeltaX\0") / per;
                    if down != 0.0 {
                        events.push(PlatformEvent::MouseWheel { delta: down as f32, modifiers });
                    }
                    // A Mac's positive horizontal delta moves the content
                    // right, which is scrolling *left*; Windows' positive tilt
                    // is to the right.
                    if across != 0.0 {
                        events.push(PlatformEvent::MouseHWheel { delta: -across as f32 });
                    }
                    false
                }
                MAGNIFY if ours => {
                    let magnification = send!(CGFloat; event, b"magnification\0");
                    // `NSEventPhaseBegan`.
                    let begins = send!(u64; event, b"phase\0") & 1 != 0;
                    let delta = self.pinch.notches(magnification, begins) as f32;
                    if delta != 0.0 {
                        events
                            .push(PlatformEvent::MouseWheel { delta, modifiers: Modifiers::NONE });
                    }
                    false
                }
                _ => true,
            }
        }
    }

    /// An event's position in physical pixels from the content's top left.
    ///
    /// # Safety
    ///
    /// `event` must be a live mouse `NSEvent` of this window.
    unsafe fn position(&self, event: Id) -> (i32, i32) {
        // SAFETY: documented calls with the types their selectors take.
        unsafe {
            let in_window = send!(NSPoint; event, b"locationInWindow\0");
            let in_view = send!(NSPoint; self.view, b"convertPoint:fromView:\0", in_window => NSPoint, NIL => Id);
            let bounds = objc::send_rect(self.view, b"bounds\0");
            let scale = self.scale;
            (
                (in_view.x * scale).floor() as i32,
                ((bounds.size.height - in_view.y) * scale).floor() as i32,
            )
        }
    }

    /// Whether a position, as [`Window::position`] gives it, is in the content.
    fn contains(&self, x: i32, y: i32) -> bool {
        let (width, height) = self.client_size();
        x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height
    }

    /// Whether the window has been closed and the loop should end.
    pub fn should_close(&self) -> bool {
        self.closed
    }

    /// Whether AppKit's live resize is running: never seen from here, because
    /// it does not return to the pump until it is over.
    pub fn in_size_move(&self) -> bool {
        false
    }

    /// Closes the window.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        if self.is_fullscreen() {
            self.set_fullscreen(false);
        }
        self.hide_pointer(false);
        // AppKit's arrow back, so the deck's pointer, released with the window,
        // is not left the cursor.
        if self.showing_pointer {
            self.showing_pointer = false;
            // SAFETY: a class method returning the shared arrow, and `set` on it.
            unsafe {
                let arrow = send!(Id; objc::class(b"NSCursor\0"), b"arrowCursor\0");
                send!((); arrow, b"set\0");
            }
        }
        // SAFETY: documented calls on our window, which is not released when
        // closed (`setReleasedWhenClosed:` above).
        unsafe {
            send!((); self.window, b"setDelegate:\0", NIL => Id);
            send!((); self.window, b"close\0");
        }
        self.closed = true;
    }

    /// What would recreate this window where it is: the frame's top left in
    /// points from the main screen's top left, and the content's size in
    /// points -- the units [`WindowConfig`] takes, so that the two round-trip.
    pub fn placement(&self) -> Option<(i32, i32, u32, u32)> {
        if self.closed {
            return None;
        }
        let _pool = Pool::new();
        // SAFETY: documented queries on our window; `contentRectForFrameRect:`
        // takes and returns an `NSRect`, which on x86-64 is returned in memory.
        unsafe {
            let (frame, content) = match self.windowed {
                // Where it will be again, not the screen it is covering.
                Some(windowed) => {
                    (windowed.frame, content_of(self.window, windowed.frame, windowed.style))
                }
                None => (
                    objc::send_rect(self.window, b"frame\0"),
                    objc::send_rect(self.view, b"bounds\0").size,
                ),
            };
            let top = main_screen_height() - (frame.origin.y + frame.size.height);
            Some((
                frame.origin.x.round() as i32,
                top.round() as i32,
                content.width.round().max(1.0) as u32,
                content.height.round().max(1.0) as u32,
            ))
        }
    }

    /// The content size in physical pixels.
    pub fn client_size(&self) -> (u32, u32) {
        // SAFETY: a documented query on the content view.
        let bounds = unsafe { objc::send_rect(self.view, b"bounds\0") };
        let scale = self.scale_factor();
        ((bounds.size.width * scale).round() as u32, (bounds.size.height * scale).round() as u32)
    }

    /// The scale as dots per inch, where 96 is a Mac's standard scale and 192
    /// a Retina screen's.
    pub fn dpi(&self) -> u32 {
        (BASE_DPI * self.scale_factor()).round() as u32
    }

    /// Physical pixels to a point: 2 on a Retina screen.
    pub fn scale_factor(&self) -> f64 {
        // SAFETY: a documented query on our window.
        let scale = unsafe { send!(CGFloat; self.window, b"backingScaleFactor\0") };
        if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
    }

    /// The content view, for the surface to show frames in.
    pub fn raw_handle(&self) -> Handle {
        Handle(self.view)
    }

    /// The `NSWindow` itself, for the tests in `tests/cocoa.rs`, which post
    /// events to it as AppKit would and cannot otherwise name it.
    #[doc(hidden)]
    pub fn native(&self) -> Id {
        self.window
    }

    /// The window as the window server composited it -- frame, title bar and
    /// all, at the screen's scale -- as sRGB B, G, R, A rows; for the tests, which
    /// cannot look at the screen. `None` where the system will not say.
    ///
    /// A program may read its own windows without the screen-recording
    /// permission. The function that does it is withdrawn from the SDK in
    /// favour of ScreenCaptureKit, but not from the system, so it is looked up
    /// by name rather than linked.
    #[doc(hidden)]
    pub fn composited(&self) -> Option<(u32, u32, Vec<u8>)> {
        unsafe extern "C" {
            fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
        }
        /// `RTLD_DEFAULT` on a Mac.
        const DEFAULT: *mut c_void = -2isize as *mut c_void;
        // `kCGWindowListOptionIncludingWindow`, `kCGWindowImageBoundsIgnoreFraming`.
        const THIS_WINDOW: u32 = 1 << 3;
        const NO_SHADOW: u32 = 1;
        type Capture = unsafe extern "C" fn(NSRect, u32, u32, u32) -> objc::CFTypeRef;
        let _pool = Pool::new();
        // SAFETY: the symbol, if present, has this signature (CGWindow.h);
        // the image and the copy of its data are released here, after the
        // bytes have been copied out.
        unsafe {
            let found = dlsym(DEFAULT, c"CGWindowListCreateImage".as_ptr());
            if found.is_null() {
                return None;
            }
            let capture: Capture = std::mem::transmute(found);
            let number = u32::try_from(send!(isize; self.window, b"windowNumber\0")).ok()?;
            let everywhere = NSRect::new(f64::INFINITY, f64::INFINITY, 0.0, 0.0);
            let image = capture(everywhere, THIS_WINDOW, number, NO_SHADOW);
            if image.is_null() {
                return None;
            }
            let (width, height) = (objc::CGImageGetWidth(image), objc::CGImageGetHeight(image));
            // Drawn into a buffer of a stated format rather than read as it
            // came. What the system hands back is its own choice of bytes and
            // of colour space, and it differs from one Mac to the next.
            let mut pixels = vec![0u8; width * height * 4];
            let context = objc::CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                crate::surface::srgb(),
                objc::kCGBitmapByteOrder32Little | objc::kCGImageAlphaPremultipliedFirst,
            );
            if !context.is_null() {
                let all = NSRect::new(0.0, 0.0, width as f64, height as f64);
                objc::CGContextDrawImage(context, all, image);
                objc::CFRelease(context);
            }
            objc::CFRelease(image);
            if context.is_null() {
                return None;
            }
            Some((u32::try_from(width).ok()?, u32::try_from(height).ok()?, pixels))
        }
    }

    /// The window's class, for the same purpose as on Windows: there is one,
    /// registered once per process, so there is nothing to leak.
    pub fn class_name(&self) -> String {
        "StageWindow".to_string()
    }

    /// There is no GPU backend on a Mac.
    ///
    /// # Errors
    ///
    /// Always.
    pub fn gpu_surface(&self) -> Result<GpuSurface> {
        Err(Error { call: "a GPU surface, which this build has only on Windows", code: 0 })
    }
}

/// The content size a frame would have with a given style, in points.
///
/// # Safety
///
/// `window` must be a live `NSWindow`.
unsafe fn content_of(window: Id, frame: NSRect, style: u64) -> NSSize {
    // SAFETY: the class method `contentRectForFrameRect:styleMask:` of
    // `NSWindow`, which returns an `NSRect`; called through the `_stret` path
    // where that is needed, as `send_rect` is.
    unsafe {
        let class = objc::object_getClass(window);
        #[cfg(target_arch = "x86_64")]
        {
            let mut out = NSRect::default();
            let function: unsafe extern "C" fn(*mut NSRect, Id, Sel, NSRect, u64) =
                std::mem::transmute(objc::objc_msgSend_stret as unsafe extern "C" fn());
            function(
                &raw mut out,
                class,
                objc::sel(b"contentRectForFrameRect:styleMask:\0"),
                frame,
                style,
            );
            out.size
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            send!(NSRect; class, b"contentRectForFrameRect:styleMask:\0", frame => NSRect, style => u64).size
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.close();
        // SAFETY: the window and delegate this owns (+1), released once; the
        // delegate's pointer is cleared first so nothing can follow it.
        unsafe {
            *shared_slot(self.delegate) = std::ptr::null();
            objc::release(self.delegate);
            objc::release(self.window);
            objc::release(self.own_cursor);
            objc::release(self.pointer_cursor);
        }
    }
}

/// An `NSCursor` whose picture is `sprite`, painted at `scale` pixels to the
/// point: owned (+1) by the caller, or nil if AppKit will not make one (or
/// `sprite` has no pixels).
fn cursor_from(sprite: &crate::Sprite, scale: f64) -> Id {
    let n = sprite.size;
    if n == 0 || sprite.rgba.len() < n * n * 4 {
        return NIL;
    }
    // Core Graphics takes premultiplied alpha; the sprite is straight.
    let premultiplied: Vec<u8> = sprite
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u16::from(p[3]);
            let times = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
            [times(p[0]), times(p[1]), times(p[2]), p[3]]
        })
        .collect();
    let _pool = Pool::new();
    // SAFETY: Core Foundation and Core Graphics constructors given a buffer,
    // its length and a row length that describe it (the data is copied);
    // then the documented initialisers of `NSImage` and `NSCursor`, each
    // given the type its selector takes. Every object made here is released
    // here but the cursor, which is the caller's (+1).
    unsafe {
        let length = isize::try_from(premultiplied.len()).unwrap_or(isize::MAX);
        let data = objc::CFDataCreate(std::ptr::null(), premultiplied.as_ptr(), length);
        if data.is_null() {
            return NIL;
        }
        let provider = objc::CGDataProviderCreateWithCFData(data);
        let image = objc::CGImageCreate(
            n,
            n,
            8,
            32,
            n * 4,
            crate::surface::srgb(),
            objc::kCGBitmapByteOrderDefault | objc::kCGImageAlphaPremultipliedLast,
            provider,
            std::ptr::null(),
            false,
            objc::kCGRenderingIntentDefault,
        );
        let mut cursor = NIL;
        if !image.is_null() {
            let points = n as f64 / scale;
            let size = NSSize { width: points, height: points };
            let blank = send!(Id; objc::class(b"NSImage\0"), b"alloc\0");
            let picture = send!(Id; blank, b"initWithCGImage:size:\0", image.cast_mut() => Id, size => NSSize);
            if !picture.is_null() {
                // The hot spot in points from the picture's top left.
                let hot = NSPoint {
                    x: sprite.hotspot.0 as f64 / scale,
                    y: sprite.hotspot.1 as f64 / scale,
                };
                let blank = send!(Id; objc::class(b"NSCursor\0"), b"alloc\0");
                cursor =
                    send!(Id; blank, b"initWithImage:hotSpot:\0", picture => Id, hot => NSPoint);
                objc::release(picture);
            }
            objc::CFRelease(image);
        }
        if !provider.is_null() {
            objc::CFRelease(provider);
        }
        objc::CFRelease(data);
        cursor
    }
}

/// Where the fingers on the trackpad are, in points on the trackpad.
///
/// # Safety
///
/// `event` must be a live `NSEvent` of a gesture: any other kind raises.
unsafe fn fingers(event: Id) -> Vec<NSPoint> {
    /// `NSTouchPhaseTouching`: began, moved or stationary.
    const TOUCHING: u64 = 0b111;
    // SAFETY: documented queries on a gesture event and on the touches it
    // holds, which live as long as it does.
    unsafe {
        let touches =
            send!(Id; event, b"touchesMatchingPhase:inView:\0", TOUCHING => u64, NIL => Id);
        if touches.is_null() {
            return Vec::new();
        }
        let all = send!(Id; touches, b"allObjects\0");
        (0..send!(usize; all, b"count\0"))
            .map(|n| {
                let touch = send!(Id; all, b"objectAtIndex:\0", n => usize);
                let at = send!(NSPoint; touch, b"normalizedPosition\0");
                let pad = send!(NSSize; touch, b"deviceSize\0");
                NSPoint { x: at.x * pad.width, y: at.y * pad.height }
            })
            .collect()
    }
}

/// The size of a cursor's picture and its hot spot, in points; `None` for nil.
///
/// # Safety
///
/// `cursor` must be a live `NSCursor`, or nil.
unsafe fn cursor_size(cursor: Id) -> Option<(NSSize, NSPoint)> {
    if cursor.is_null() {
        return None;
    }
    // SAFETY: documented queries on a cursor, as the caller promised.
    unsafe {
        let image = send!(Id; cursor, b"image\0");
        let hot = send!(NSPoint; cursor, b"hotSpot\0");
        let size = send!(NSSize; image, b"size\0");
        Some((size, hot))
    }
}

#[cfg(test)]
mod tests {
    use super::{NSPoint, Pinch};

    /// How much larger a pinch through these distances makes the picture.
    fn pinched(apart: &[f64]) -> f64 {
        let mut pinch = Pinch::default();
        let mut notches = 0.0;
        for (n, apart) in apart.iter().enumerate() {
            pinch.seen(&[NSPoint { x: 40.0, y: 30.0 }, NSPoint { x: 40.0 + apart, y: 30.0 }]);
            // What the system says of it, which must not matter.
            notches += pinch.notches(0.07, n == 0);
        }
        1.1_f64.powf(notches)
    }

    /// Twice as far apart is twice as large, from wherever the pinch began and
    /// however many steps it came in.
    #[test]
    fn a_pinch_keeps_to_the_fingers() {
        assert!((pinched(&[60.0, 120.0]) - 2.0).abs() < 1e-9);
        assert!((pinched(&[60.0, 61.0, 75.0, 90.0, 119.0, 120.0]) - 2.0).abs() < 1e-9);
        assert!((pinched(&[150.0, 300.0]) - 2.0).abs() < 1e-9);
        assert!((pinched(&[240.0, 60.0]) - 0.25).abs() < 1e-9);
        // Out and back is where it was.
        assert!((pinched(&[60.0, 200.0, 60.0]) - 1.0).abs() < 1e-9);
        assert!((pinched(&[60.0]) - 1.0).abs() < 1e-9, "a pinch that has only begun");
    }

    /// A finger lifted and put down elsewhere does not jump the picture, and
    /// neither does a second pinch that begins at another width.
    #[test]
    fn a_finger_that_lifts_does_not_jump_the_picture() {
        let at = |x: f64| NSPoint { x, y: 0.0 };
        let mut pinch = Pinch::default();
        pinch.seen(&[at(0.0), at(60.0)]);
        assert_eq!(pinch.notches(0.01, true), 0.0);
        pinch.seen(&[at(0.0)]);
        assert_eq!(pinch.notches(0.05, false), 0.0, "one finger is not a pinch");
        pinch.seen(&[at(0.0), at(250.0)]);
        assert_eq!(pinch.notches(0.05, false), 0.0, "measured afresh");
        pinch.seen(&[at(0.0), at(90.0)]);
        assert_eq!(pinch.notches(0.01, true), 0.0, "a new pinch");
    }

    /// Without the fingers, the system's own number is what there is.
    #[test]
    fn a_pinch_with_no_fingers_reported_still_zooms() {
        let mut pinch = Pinch::default();
        assert!((pinch.notches(0.05, true) - 0.5).abs() < 1e-12);
        assert!((pinch.notches(-0.05, false) + 0.5).abs() < 1e-12);
    }
}
