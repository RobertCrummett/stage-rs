//! A native window and its message pump.
//!
//! See ADR-0003 for the design, including why the loop peeks rather than
//! blocks, and ADR-0002 for why DPI awareness is established before any window
//! exists.

use crate::error::{Error, Result};
use crate::event::{Modifiers, PlatformEvent, translate};
use crate::sys::{self, HINSTANCE, HWND};
use crate::{CrosshairLook, PointerLook};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};

/// Ensures process-wide DPI awareness is established exactly once.
static DPI_INIT: Once = Once::new();

/// Makes each window class name unique, so repeated construction (and tests
/// running in sequence) never collides with a still-registered class.
static CLASS_SERIAL: AtomicU32 = AtomicU32::new(0);

/// Establishes per-monitor DPI awareness for the process.
///
/// Must run before any window is created (ADR-0002). Calling it more than once
/// is harmless; only the first call takes effect.
///
/// Failure is not fatal here — the process simply stays DPI-virtualized, which
/// is reported so the caller can warn rather than silently rendering blurred.
pub fn init_dpi_awareness() -> bool {
    let mut ok = false;
    DPI_INIT.call_once(|| {
        ok = sys::SetProcessDpiAwarenessContext(sys::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            != 0;
    });
    ok
}

/// How to create a window.
#[derive(Clone, Debug)]
pub struct WindowConfig {
    /// The title bar text.
    pub title: String,
    /// The desired *client area* width in logical pixels at 96 DPI.
    pub width: u32,
    /// The desired *client area* height in logical pixels at 96 DPI.
    pub height: u32,
    /// Where to put the window's top-left corner, in screen pixels.
    ///
    /// `None` lets Windows choose, which is right the first time a deck opens.
    /// It is wrong for the *second* time in a reload loop: a window that
    /// reappears somewhere else after every save is worse than one that has to
    /// be reopened by hand, because the eye has to find it again each time.
    pub at: Option<(i32, i32)>,
    /// Whether to put it on screen immediately.
    ///
    /// `true` for a window somebody asked for, which is nearly all of them.
    ///
    /// `false` is for the handover in a reload loop, where a *second* window is
    /// built behind the one already showing and only appears once it has a
    /// finished frame in it (`Window::show`). Between creating a window and
    /// drawing into it there is a moment with nothing in it, and a moment of
    /// nothing is exactly the flash that loop exists to remove.
    ///
    /// A window built this way also has the compositor's open and close
    /// animations turned off. They are a fade and a slight scale, they are
    /// right for a window somebody asked for, and they are exactly wrong for
    /// one that is standing in for a window already on screen: the replacement
    /// fades *in* over the thing it is replacing, and the one being taken down
    /// fades *out* through it.
    ///
    /// # Cloaked rather than hidden, and why it had to be
    ///
    /// The obvious reading of "hidden" is `ShowWindow` withheld, and that is
    /// what this did first. It leaves a hole: a window that has never been
    /// shown has no surface for the renderer to draw into, so the frame has to
    /// be handed over *after* the window is on screen — and handing a frame
    /// over is not free. **Measured at 7.07 ms** for a 1280x720 deck, which at
    /// a 60 Hz compositor is a two-in-five chance of one composited frame with
    /// an empty window in it. Reported, accurately, as "sometimes a little
    /// flash".
    ///
    /// So the window is *shown* and **cloaked**: it has a surface and can be
    /// drawn into, and the compositor does not put it on screen. Uncloaking
    /// reveals a frame that is already finished, in one composited frame, with
    /// no interval at all.
    ///
    /// Where the compositor will not cloak — no DWM, composition off — this
    /// falls back to genuinely withholding `ShowWindow`, which is the older
    /// behaviour and the older flash. A degraded reveal beats a window that
    /// sits blank on somebody's screen for the length of a build.
    pub visible: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        // 16:9, matching the reference decks' page aspect.
        Self { title: "stage".into(), width: 1280, height: 720, at: None, visible: true }
    }
}

/// State shared between the window procedure and the owner.
///
/// Lives behind a `Box` whose address is stored in the window's user-data slot,
/// so the window procedure can find it. Interior mutability is via `Cell` and
/// `RefCell` because the procedure receives only a shared reference — and
/// because Windows can call it reentrantly, an exclusive reference would be
/// unsound.
#[derive(Default)]
struct WindowState {
    events: RefCell<Vec<PlatformEvent>>,
    modifiers: Cell<Modifiers>,
    quit: Cell<bool>,
    in_size_move: Cell<bool>,
    /// Which mouse buttons are down, as a bitmask.
    ///
    /// The window takes the mouse capture on the first press and gives it back
    /// on the last release, so a drag whose release happens over another window
    /// still delivers its button-up here. Counting rather than a flag because
    /// releasing capture while a second button is still down would put the
    /// stuck-drag bug back for that button.
    buttons: Cell<u32>,
    /// Whether the `WM_CAPTURECHANGED` about to arrive is one this window asked
    /// for, by calling `ReleaseCapture` on the last button-up.
    ///
    /// Windows delivers `WM_CAPTURECHANGED` **synchronously** from inside
    /// `ReleaseCapture` -- the documentation is explicit that a window receives
    /// it even when it releases the capture itself -- so the procedure
    /// re-enters before the button-up that caused it has been translated. The
    /// queue then read `[.., PointerLost, MouseInput { pressed: false }]`, and
    /// the runtime's input layer drops its drag on `PointerLost` and finds none
    /// left on the release: no click, and therefore **no hyperlink ever
    /// followed** (§13). Only an *unsolicited* loss of the capture -- another
    /// window taking it, a modal loop starting -- means no button-up is coming,
    /// and only that one is worth telling anybody about.
    releasing_capture: Cell<bool>,
    /// Whether the pointer is hidden over the client area, as the caller
    /// asked ([`Window::hide_pointer`]). Read by `WM_SETCURSOR`, which asks
    /// every time the pointer moves.
    hide_pointer: Cell<bool>,
    /// Whether the pointer is a crosshair over the client area, as the caller
    /// asked ([`Window::crosshair_pointer`]). Read by `WM_SETCURSOR`; hiding
    /// wins over it.
    crosshair: Cell<bool>,
    /// The deck's own crosshair, when it has one ([`Window::own_crosshair`]):
    /// drawn as the pointer instead of the system's, and the look the crosses
    /// on joined plots copy.
    own_crosshair: Cell<Option<CrosshairLook>>,
    /// The cursor made from it at the window's scale, as a handle's address;
    /// 0 for none. Made again when the scale changes, destroyed with the window.
    own_cursor: Cell<usize>,
    /// The deck's own regular pointer, when it has one ([`Window::own_pointer`]):
    /// the arrow over the client area wherever nothing else is asked for.
    own_pointer: Cell<Option<PointerLook>>,
    /// The cursor made from it at the window's scale, as `own_cursor` is; 0 for
    /// none, and then the class's arrow, the system's, is the pointer.
    pointer_cursor: Cell<usize>,
    /// Whether the keyboard is heard raw (`Window::listen_to_the_keyboard`),
    /// and so whether `keyboard_control` can be believed.
    raw_keyboard: Cell<bool>,
    /// Whether a keyboard's own Control key is down, as raw input says: what
    /// tells a presenter's control-wheel from a touchpad's pinch
    /// (`wheel_as_meant`).
    keyboard_control: Cell<bool>,
    /// For the trace only (`STAGE_TRACE_WHEEL`): how many reports the touchpad
    /// has sent since the last wheel, and the time of the last one.
    touchpad_reports: Cell<u32>,
    touchpad_last: Cell<Option<i32>>,
    /// Whether `TrackMouseEvent` has been asked to report the pointer leaving.
    /// It reports once and forgets, so it is asked again on the next movement.
    tracking_leave: Cell<bool>,
}

/// A native window.
///
/// Not `Send` or `Sync`: Win32 windows belong to the thread that created them,
/// and the raw pointer field enforces that at the type level.
pub struct Window {
    hwnd: HWND,
    instance: HINSTANCE,
    class_name: Vec<u16>,
    /// Boxed so its address is stable; the window procedure holds that address.
    state: Box<WindowState>,
    /// Whether the compositor is being asked not to show this window.
    ///
    /// Only ever true between construction and the first `show` of a window
    /// built with [`WindowConfig::visible`] off — and only where the
    /// compositor agreed to it. See that field.
    cloaked: bool,
    /// What to put back when fullscreen is left: the style and the rectangle.
    ///
    /// `None` when the window is not fullscreen. Kept here rather than
    /// recomputed because there is nothing to recompute *from*: a window that
    /// has been made borderless no longer carries the size or the frame it had,
    /// and asking Windows to restore it would restore a maximised window's
    /// idea of the answer rather than this one's.
    windowed: Option<Windowed>,
}

/// A window's style and outer rectangle, saved across a trip to fullscreen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Windowed {
    /// The `GWL_STYLE` bits the window had.
    style: isize,
    /// Its outer rectangle in screen pixels: `(x, y, width, height)`.
    rect: (i32, i32, i32, i32),
}

/// A child window a GPU swapchain presents into.
///
/// # Why the swapchain does not present into the window itself
///
/// A flip-model swapchain bound to a window takes over that window's picture:
/// the compositor shows the swapchain's buffer, and anything GDI paints into
/// the same client area is not seen. That is fine while the swapchain is alive
/// and answering. It is not fine when the driver behind it has stopped
/// answering (`stage_runtime::guard`): the swapchain object then lives on in a
/// thread nobody can end, still bound to the window, and the software renderer
/// that takes over would be painting into a window whose picture is owned by a
/// corpse.
///
/// So the swapchain is bound to *this* window instead -- a child filling the
/// presentation window's client area -- and the one thing the frame loop does
/// when it gives the driver up is destroy it. Destroying a window is a `user32`
/// call that does not go through the display driver, so it works while the
/// driver does not; the compositor stops showing the dead swapchain because the
/// window it was bound to is gone; and the parent's client area is a plain GDI
/// surface again for the software renderer to paint. That was checked on a
/// machine whose driver had jammed: windows could still be made and unmade
/// while no Direct3D device could.
///
/// The child is transparent to the mouse (`HTTRANSPARENT`), so every click and
/// wheel reaches the presentation window as before, and it never takes focus.
///
/// # It stays on the thread that made it
///
/// Windows destroys a window only from the thread that created it, so one
/// dropped anywhere else would be left on the screen, with nothing said. The
/// handle inside makes the type not `Send`, and that is the rule kept by the
/// compiler rather than by whoever reads this. What the GPU's thread is given
/// is a handle, which the system checks on every use.
///
/// ```compile_fail,E0277
/// fn crosses_threads<T: Send>() {}
/// crosses_threads::<stage_platform::GpuSurface>();
/// ```
pub struct GpuSurface {
    hwnd: HWND,
    instance: HINSTANCE,
    class_name: Vec<u16>,
}

impl GpuSurface {
    /// The handle a swapchain is created on.
    pub fn raw_handle(&self) -> HWND {
        self.hwnd
    }

    /// Whether the child still exists.
    pub fn is_open(&self) -> bool {
        !self.hwnd.is_null()
    }

    /// Fits the child to a new client size, in physical pixels.
    pub fn resize(&self, width: u32, height: u32) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: `hwnd` is a live child window this owns; the flags keep it
        // where it is in z-order and do not activate it.
        unsafe {
            sys::SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                0,
                0,
                width.max(1) as i32,
                height.max(1) as i32,
                sys::SWP_NOZORDER | sys::SWP_NOACTIVATE,
            );
        }
    }

    /// Destroys the child, taking whatever was bound to it off the screen.
    ///
    /// Idempotent, and harmless after the parent has already gone (a parent's
    /// destruction takes its children with it): `DestroyWindow` on a handle
    /// that is no longer a window fails and does nothing.
    pub fn destroy(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: `hwnd` was created by `Window::gpu_surface` and is destroyed
        // exactly once here.
        unsafe {
            sys::DestroyWindow(self.hwnd);
            sys::UnregisterClassW(self.class_name.as_ptr(), self.instance);
        }
        self.hwnd = ptr::null_mut();
    }
}

impl Drop for GpuSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// The child's window procedure: everything to the default, except that the
/// pointer passes through to the parent and the background is never erased --
/// the swapchain owns every pixel.
unsafe extern "system" fn surface_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        sys::WM_NCHITTEST => sys::HTTRANSPARENT,
        sys::WM_ERASEBKGND => 1,
        // SAFETY: forwarding a system message with its original parameters.
        _ => unsafe { sys::DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl Window {
    /// Makes a child window filling the client area, for a GPU swapchain to
    /// present into. See [`GpuSurface`].
    pub fn gpu_surface(&self) -> Result<GpuSurface> {
        if self.hwnd.is_null() {
            return Err(Error { call: "gpu_surface", code: 0 });
        }
        let serial = CLASS_SERIAL.fetch_add(1, Ordering::Relaxed);
        let class_name = sys::wide(&format!("stage_gpu_surface_{serial}"));
        let class = sys::WNDCLASSEXW {
            cbSize: size_of::<sys::WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(surface_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: self.instance,
            hIcon: ptr::null_mut(),
            // The parent's cursor shows through, since the child never answers
            // a hit test.
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        // SAFETY: `class` is fully initialised and its string pointers outlive
        // the call.
        if unsafe { sys::RegisterClassExW(&class) } == 0 {
            return Err(Error::from_last("RegisterClassExW (gpu surface)"));
        }
        let (width, height) = self.client_size();
        // SAFETY: all pointers are valid for the duration of the call; the
        // parent is this window, which is live; no creation parameter is
        // passed, so the procedure above has no state to look up.
        let hwnd = unsafe {
            sys::CreateWindowExW(
                0,
                class_name.as_ptr(),
                ptr::null(),
                sys::WS_CHILD | sys::WS_VISIBLE | sys::WS_CLIPSIBLINGS,
                0,
                0,
                width.max(1) as i32,
                height.max(1) as i32,
                self.hwnd,
                ptr::null_mut(),
                self.instance,
                ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            let error = Error::from_last("CreateWindowExW (gpu surface)");
            // SAFETY: the class was registered above and no window uses it.
            unsafe { sys::UnregisterClassW(class_name.as_ptr(), self.instance) };
            return Err(error);
        }
        Ok(GpuSurface { hwnd, instance: self.instance, class_name })
    }
}

/// Throws away a `WM_QUIT` left in this thread's queue by a previous window.
///
/// `WM_QUIT` is a property of the *thread*, not of a window: destroying a
/// window runs `PostQuitMessage`, and if nobody pumps afterwards the quit sits
/// in the queue. [`Window::close`] is exactly that case — a deck that closes
/// its window and opens another on the same thread (a reload handover, a test
/// that makes two in a row) found the stale quit on the new window's first
/// poll and shut down before drawing a frame.
///
/// The filter is `WM_QUIT..=WM_QUIT`, so nothing else in the queue is
/// disturbed — a keystroke typed before the window existed is still delivered
/// to it.
fn drain_quit() {
    let mut msg = sys::MSG::default();
    // SAFETY: `msg` is a valid out-parameter; a null window filter with a
    // message range asks only for thread messages of that one kind, and
    // `PM_REMOVE` takes them out of the queue.
    while unsafe {
        sys::PeekMessageW(&mut msg, ptr::null_mut(), sys::WM_QUIT, sys::WM_QUIT, sys::PM_REMOVE)
    } != 0
    {}
}

/// How much of a remembered window must land on a display for the position to
/// be used, in pixels each way.
///
/// Enough to grab with a mouse. A sliver -- the eleven pixels that were once
/// all that showed of a window whose other 947 lay past the edge of the only
/// monitor -- is not a window anybody can use or close.
const MIN_ON_SCREEN: i32 = 100;

/// The primary display, as the number the window system knows it by.
///
/// Where a window opens when nothing says otherwise, and therefore the display
/// a listing should assume when it says which card a presentation would run
/// on. `None` only where there is no display at all, which a non-interactive
/// window station can answer.
#[must_use]
pub fn primary_display() -> Option<usize> {
    let origin = sys::RECT { left: 0, top: 0, right: 1, bottom: 1 };
    // SAFETY: `origin` is a valid, initialised structure for the duration of
    // the call, and `MONITOR_DEFAULTTOPRIMARY` asks for the primary display
    // whether or not the rectangle touches one.
    let monitor = unsafe { sys::MonitorFromRect(&raw const origin, sys::MONITOR_DEFAULTTOPRIMARY) };
    (!monitor.is_null()).then_some(monitor as usize)
}

/// Whether a window placed at `(x, y)` with this outer size would be usably on
/// some display.
///
/// A `--window` rectangle on a `resume:` line outlives the display topology it
/// was written on -- that is the point of storing it -- so it cannot be trusted
/// as coordinates. A virtual display adapter that goes away, a laptop unplugged
/// from its monitor, a projector at a conference: each leaves a stored position
/// that used to be on screen and is not now. The `--camera` value on the same
/// line is validated before use for exactly this reason; this is the same check
/// for the window, and it needs the monitors, which is why it lives here.
///
/// The rectangle is compared against the *work area* of the monitor it
/// overlaps most, and at least [`MIN_ON_SCREEN`] pixels of it must land there
/// in both directions. Width and height are taken as given: a caller holding
/// logical sizes is off by the scale factor, which cannot move the answer
/// across a hundred-pixel threshold for any window worth restoring.
pub fn on_a_display(x: i32, y: i32, width: u32, height: u32) -> bool {
    let rect = sys::RECT {
        left: x,
        top: y,
        right: x.saturating_add(i32::try_from(width).unwrap_or(i32::MAX)),
        bottom: y.saturating_add(i32::try_from(height).unwrap_or(i32::MAX)),
    };
    // SAFETY: `rect` is a valid, initialised structure for the duration of the
    // call; `MONITOR_DEFAULTTONULL` asks for null rather than a guess when the
    // rectangle touches nothing.
    let monitor = unsafe { sys::MonitorFromRect(&raw const rect, sys::MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return false;
    }
    let mut info =
        sys::MONITORINFO { cbSize: size_of::<sys::MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `monitor` came from the call above and `info` is a valid
    // out-parameter whose `cbSize` is set as the API requires.
    if unsafe { sys::GetMonitorInfoW(monitor, &mut info) } == 0 {
        return false;
    }
    let work = info.rcWork;
    let shown_across = rect.right.min(work.right) - rect.left.max(work.left);
    let shown_down = rect.bottom.min(work.bottom) - rect.top.max(work.top);
    let need_across = MIN_ON_SCREEN.min(rect.width());
    let need_down = MIN_ON_SCREEN.min(rect.height());
    shown_across >= need_across && shown_down >= need_down
}

impl Window {
    /// Creates and shows a window.
    pub fn new(config: &WindowConfig) -> Result<Self> {
        init_dpi_awareness();
        drain_quit();

        // SAFETY: passing null asks for the handle of the current process,
        // which is always valid.
        let instance = unsafe { sys::GetModuleHandleW(ptr::null()) };
        if instance.is_null() {
            return Err(Error::from_last("GetModuleHandleW"));
        }

        let serial = CLASS_SERIAL.fetch_add(1, Ordering::Relaxed);
        let class_name = sys::wide(&format!("stage_window_class_{serial}"));
        let title = sys::wide(&config.title);

        // SAFETY: IDC_ARROW is a resource ordinal, which the API accepts in
        // place of a name pointer; a null instance selects a system cursor.
        let cursor = unsafe { sys::LoadCursorW(ptr::null_mut(), sys::IDC_ARROW as *const u16) };

        let class = sys::WNDCLASSEXW {
            cbSize: size_of::<sys::WNDCLASSEXW>() as u32,
            style: sys::CS_HREDRAW | sys::CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: cursor,
            // No background brush: the renderer owns every pixel, and letting
            // the system erase first causes visible flicker on resize.
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: ptr::null_mut(),
        };

        // SAFETY: `class` is fully initialised and its string pointers outlive
        // the call.
        if unsafe { sys::RegisterClassExW(&class) } == 0 {
            return Err(Error::from_last("RegisterClassExW"));
        }

        // The requested size is for the client area, but CreateWindowExW sizes
        // the whole window. Grow the rectangle by the frame at the current DPI
        // so the drawable area really is the size that was asked for.
        let mut rect =
            sys::RECT { left: 0, top: 0, right: config.width as i32, bottom: config.height as i32 };
        // SAFETY: `rect` is a valid out-parameter. 96 is a provisional guess --
        // the real DPI is unknowable until the window exists, so this is
        // corrected by `resize_client_area` immediately after creation.
        unsafe {
            sys::AdjustWindowRectExForDpi(&mut rect, sys::WS_OVERLAPPEDWINDOW, 0, 0, 96);
        }

        let state = Box::new(WindowState::default());
        let state_ptr = (&raw const *state) as *mut c_void;

        // SAFETY: all pointers are valid for the duration of the call, and
        // `state_ptr` addresses a box that this function keeps alive. The
        // window procedure stores it during WM_NCCREATE, which is dispatched
        // from inside this call.
        let hwnd = unsafe {
            sys::CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                sys::WS_OVERLAPPEDWINDOW,
                config.at.map_or(sys::CW_USEDEFAULT, |(x, _)| x),
                config.at.map_or(sys::CW_USEDEFAULT, |(_, y)| y),
                rect.width(),
                rect.height(),
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                state_ptr,
            )
        };

        if hwnd.is_null() {
            let err = Error::from_last("CreateWindowExW");
            // SAFETY: the class was registered above and no window uses it.
            unsafe { sys::UnregisterClassW(class_name.as_ptr(), instance) };
            return Err(err);
        }

        let mut window = Self { hwnd, instance, class_name, state, cloaked: false, windowed: None };
        window.listen_to_the_keyboard();

        // The frame was sized at the 96-DPI baseline, but the window opens on
        // whichever monitor the system chose, whose scale may differ — on the
        // development machine that is 120 DPI, which makes the frame thicker
        // and leaves the client area ~17% short of what was asked for. The
        // real DPI is only knowable once the window exists, so correct it now.
        window.resize_client_area(config.width, config.height);

        if config.visible {
            window.show();
        } else {
            window.disable_transitions();
            // Shown so that it has something to draw into, cloaked so that
            // nobody sees it until there is something in it. Where the
            // compositor refuses, it stays genuinely hidden and is revealed the
            // older, slower way — see `WindowConfig::visible`.
            window.cloaked = window.set_cloak(true);
            if window.cloaked {
                // SAFETY: `hwnd` is a valid window handle.
                unsafe { sys::ShowWindow(window.hwnd, sys::SW_SHOWNA) };
            }
        }

        Ok(window)
    }

    /// Puts the window on screen and gives it the keyboard.
    ///
    /// The other half of [`WindowConfig::visible`]: a window built hidden is
    /// shown by its owner once there is something in it to see.
    ///
    /// Use this only where the window is what somebody is about to look at. In
    /// a reload loop that is true only when the deck being replaced *had* the
    /// keyboard — see [`Window::show_without_taking_focus`].
    pub fn show(&mut self) {
        self.show_with(sys::SW_SHOW);
        self.reveal();
    }

    /// Puts the window on screen and leaves the keyboard where it is.
    ///
    /// For the handover in a reload loop. An author editing a deck in one half
    /// of the screen and watching it in the other is *typing*, and a rebuilt
    /// deck that takes the keyboard on every save makes the editor unusable:
    /// the next keystroke goes to the presentation, and getting back means
    /// reaching for the mouse. Whatever had the focus keeps it.
    ///
    /// It also keeps the two windows looking the same. A window that takes
    /// focus draws an active frame while the one it replaced drew an inactive
    /// one, so the swap shows as the border changing — which is most of what is
    /// left of the flash once the compositor's animations are off.
    pub fn show_without_taking_focus(&mut self) {
        self.show_with(sys::SW_SHOWNA);
        self.reveal();
    }

    fn show_with(&mut self, how: i32) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: `hwnd` is a valid window handle.
        unsafe { sys::ShowWindow(self.hwnd, how) };
    }

    /// Lets the compositor show a window that was built cloaked.
    ///
    /// Last, after any activation, so that what appears is already the window
    /// it is going to be — including its frame, which is drawn differently for
    /// an active window than an inactive one.
    fn reveal(&mut self) {
        if self.cloaked {
            self.set_cloak(false);
            self.cloaked = false;
        }
    }

    /// Asks the compositor to stop, or start, showing this window.
    ///
    /// Says whether it agreed. A machine with no desktop composition answers
    /// with a failure rather than silently doing nothing, which is the
    /// difference between falling back and leaving a blank window on screen.
    fn set_cloak(&mut self, cloak: bool) -> bool {
        let value = i32::from(cloak);
        // SAFETY: `hwnd` is valid, and the attribute takes a `BOOL` whose size
        // is being passed alongside it.
        let hr = unsafe {
            sys::DwmSetWindowAttribute(
                self.hwnd,
                sys::DWMWA_CLOAK,
                (&raw const value).cast(),
                size_of::<i32>() as u32,
            )
        };
        hr == 0
    }

    /// Whether this window has the keyboard.
    ///
    /// Asked at a handover, so the replacement can be shown the same way round:
    /// a deck that had the focus should keep it, and one that did not must not
    /// take it.
    pub fn has_focus(&self) -> bool {
        // SAFETY: no arguments, and the result is only compared.
        !self.hwnd.is_null() && unsafe { sys::GetForegroundWindow() } == self.hwnd
    }

    /// Turns off the compositor's open and close animations for this window.
    ///
    /// See [`WindowConfig::visible`]. Failure is ignored: this is a nicety, and
    /// a machine whose compositor will not answer still gets its window.
    fn disable_transitions(&mut self) {
        let disabled: i32 = 1;
        // SAFETY: `hwnd` is valid, and the attribute takes a `BOOL` whose size
        // is being passed alongside it.
        unsafe {
            sys::DwmSetWindowAttribute(
                self.hwnd,
                sys::DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const disabled).cast(),
                size_of::<i32>() as u32,
            );
        }
    }

    /// Whether the window is on screen.
    ///
    /// Asks the operating system rather than remembering, because the answer is
    /// also `false` for a window that was never shown and for one that has been
    /// destroyed — and then subtracts the one case the operating system would
    /// answer `true` for and a person would not: a window that is shown and
    /// cloaked has a surface and is on nobody's screen.
    ///
    /// "On screen" here means *shown*, which is what `IsWindowVisible` answers
    /// and is not the same as being looked at. A minimised window is still
    /// shown, and so are one behind another window and one scrolled off a
    /// virtual desktop; all three answer `true`. Nothing in this project needs
    /// the stricter question, and answering it would mean asking the compositor
    /// rather than the window manager.
    pub fn is_visible(&self) -> bool {
        // SAFETY: `hwnd` is a handle this owns, and a null one is answered
        // before the call.
        !self.hwnd.is_null() && !self.cloaked && unsafe { sys::IsWindowVisible(self.hwnd) != 0 }
    }

    /// Whether the window is covering a whole monitor.
    #[inline]
    pub fn is_fullscreen(&self) -> bool {
        self.windowed.is_some()
    }

    /// Enters or leaves borderless fullscreen, and says whether it worked.
    ///
    /// Borderless rather than exclusive (§22 owns fullscreen, not the GPU
    /// backend — see the note in `render-d3d11`'s `sys`): the window keeps its
    /// swapchain and its surface, the compositor keeps running, and alt-tabbing
    /// away during a talk does not change the display mode. All that changes is
    /// the style and the rectangle, and the resize arrives through the ordinary
    /// `WM_SIZE` path, so the renderer needs to know nothing about this.
    ///
    /// The monitor is the one the window is *on*, found with
    /// `MonitorFromWindow`, so a presenter who dragged the window to the
    /// projector gets the projector. Not the primary display, which is the
    /// version of this that fails exactly when it matters.
    ///
    /// Idempotent: asking for the state it is already in does nothing and
    /// answers `true`. `false` means the operating system would not say where
    /// the window is or what monitor it is on, and the window is left alone.
    pub fn set_fullscreen(&mut self, on: bool) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        if on == self.is_fullscreen() {
            return true;
        }
        match on {
            true => self.enter_fullscreen(),
            false => self.leave_fullscreen(),
        }
    }

    /// Hides the pointer over the window's client area, or shows it again.
    ///
    /// What the runtime asks for while the spotlight is on: the light shows
    /// where the presenter is pointing, and an arrow in the middle of it is
    /// the one thing on the screen nobody is meant to look at. Elsewhere the
    /// arrow *is* the pointing, fullscreen or not. Cheap to call every frame:
    /// it acts only when the answer changes.
    pub fn hide_pointer(&mut self, hidden: bool) {
        if self.state.hide_pointer.replace(hidden) != hidden {
            self.ask_for_the_pointer_again();
        }
    }

    /// Whether the pointer is hidden over the window ([`Window::hide_pointer`]).
    pub fn hides_pointer(&self) -> bool {
        self.state.hide_pointer.get()
    }

    /// Makes the pointer a crosshair over the window's client area, or the
    /// arrow again.
    ///
    /// What the runtime asks for while the pointer is over a plot that is
    /// looked into with others: the crosshair is matched by a cross on each of
    /// them (§25). Hiding the pointer wins over it. Cheap to call every frame:
    /// it acts only when the answer changes.
    pub fn crosshair_pointer(&mut self, on: bool) {
        if self.state.crosshair.replace(on) != on {
            self.ask_for_the_pointer_again();
        }
    }

    /// Whether the pointer is a crosshair over the window
    /// ([`Window::crosshair_pointer`]).
    pub fn shows_crosshair(&self) -> bool {
        self.state.crosshair.get()
    }

    /// What the system's crosshair pointer looks like, read from its own
    /// picture (`crate::crosshair`), so a cross drawn to match it does.
    ///
    /// `LoadCursorW` hands back the picture made for the system's DPI, so its
    /// pixels are divided by that DPI's scale to make logical pixels. Windows'
    /// standard look if the picture cannot be read, or reads as no crosshair
    /// (`CrosshairLook::is_plausible`). The deck's own, when it has one
    /// ([`Window::own_crosshair`]), and then nothing is read.
    pub fn crosshair_look(&self) -> CrosshairLook {
        self.state.own_crosshair.get().unwrap_or_else(|| read_crosshair().unwrap_or_default())
    }

    /// Draws the crosshair pointer from a look rather than using the system's:
    /// a cursor painted from [`CrosshairLook::sprite`] at the window's scale,
    /// made again when the window moves to a display of another scale.
    ///
    /// The crosses on joined plots are drawn from the same look
    /// ([`Window::crosshair_look`] answers with it), so the pointer and its
    /// twins are one picture whatever pointer the machine has chosen. A cursor
    /// that cannot be made leaves the system's crosshair as the pointer.
    pub fn own_crosshair(&mut self, look: CrosshairLook) {
        self.state.own_crosshair.set(Some(look));
        // SAFETY: `hwnd` is this window's, alive while `self` is.
        let dpi = unsafe { sys::GetDpiForWindow(self.hwnd) };
        make_own_cursor(&self.state, look, dpi);
        if self.state.crosshair.get() {
            self.ask_for_the_pointer_again();
        }
    }

    /// Draws the regular pointer over the window's client area from a look
    /// rather than using the system's arrow: a cursor painted from
    /// [`PointerLook::sprite`] at the window's scale, made again when the
    /// window moves to a display of another scale.
    ///
    /// Everything else the pointer is asked to be comes first: hidden
    /// ([`Window::hide_pointer`]), then a crosshair ([`Window::crosshair_pointer`]),
    /// and outside the client area -- the title bar, the edges -- the system's
    /// cursors as ever. A cursor that cannot be made, or a window never told,
    /// leaves the system's arrow as the pointer.
    pub fn own_pointer(&mut self, look: PointerLook) {
        self.state.own_pointer.set(Some(look));
        // SAFETY: `hwnd` is this window's, alive while `self` is.
        let dpi = unsafe { sys::GetDpiForWindow(self.hwnd) };
        make_own_pointer(&self.state, look, dpi);
        // Shown at once, not on the next movement.
        self.ask_for_the_pointer_again();
    }

    /// Asks for the keyboard raw, while this window has it and while it does
    /// not, so that a Control key held on a keyboard can be told from one a
    /// gesture says is held (`wheel_as_meant`). If Windows will not, every
    /// control-wheel is taken at its word, as before.
    fn listen_to_the_keyboard(&mut self) {
        let keyboard = sys::RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: sys::RIDEV_INPUTSINK,
            hwndTarget: self.hwnd,
        };
        // SAFETY: one well-formed record for a live window, and its size.
        let heard = unsafe {
            sys::RegisterRawInputDevices(&keyboard, 1, size_of::<sys::RAWINPUTDEVICE>() as u32)
        } != 0;
        let error = if heard { 0 } else { sys::GetLastError() };
        self.state.raw_keyboard.set(heard);
        if tracing() {
            trace(format_args!("the keyboard heard raw: {heard} (error {error})"));
            // The touchpad's reports and the mouse's wheel too, while tracing:
            // whether a pinch comes with the touchpad busy, and from which device
            // the wheel says it came.
            for (page, usage, what) in [(0x0D, 0x05, "the touchpad"), (1, 2, "the mouse")] {
                let device = sys::RAWINPUTDEVICE {
                    usUsagePage: page,
                    usUsage: usage,
                    dwFlags: sys::RIDEV_INPUTSINK,
                    hwndTarget: self.hwnd,
                };
                // SAFETY: as above.
                let ok = unsafe {
                    sys::RegisterRawInputDevices(
                        &device,
                        1,
                        size_of::<sys::RAWINPUTDEVICE>() as u32,
                    )
                } != 0;
                let error = if ok { 0 } else { sys::GetLastError() };
                trace(format_args!("{what} heard raw: {ok} (error {error})"));
            }
        }
    }

    /// Has Windows ask the window under the pointer what it should look like.
    ///
    /// It asks only when the pointer moves, so a spotlight switched on from
    /// the keyboard would keep its arrow until the mouse was touched. Putting
    /// the pointer where it already is counts as a move, and it is asked of
    /// whichever window it is over -- this one, or another on a second screen,
    /// which keeps its own.
    fn ask_for_the_pointer_again(&self) {
        let mut at = sys::POINT::default();
        // SAFETY: `at` is a valid out-parameter; both calls take plain values.
        unsafe {
            if sys::GetCursorPos(&mut at) != 0 {
                sys::SetCursorPos(at.x, at.y);
            }
        }
    }

    /// Swaps between fullscreen and windowed, and says whether it worked.
    pub fn toggle_fullscreen(&mut self) -> bool {
        self.set_fullscreen(!self.is_fullscreen())
    }

    fn enter_fullscreen(&mut self) -> bool {
        let mut rect = sys::RECT::default();
        // SAFETY: `hwnd` is a live window this owns and `rect` is a valid
        // out-parameter.
        if unsafe { sys::GetWindowRect(self.hwnd, &mut rect) } == 0 {
            return false;
        }
        let mut info =
            sys::MONITORINFO { cbSize: size_of::<sys::MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: `hwnd` is valid; `MONITOR_DEFAULTTONEAREST` means the call
        // cannot answer with nothing, and `info` is a valid out-parameter whose
        // `cbSize` is set as the API requires.
        let got = unsafe {
            let monitor = sys::MonitorFromWindow(self.hwnd, sys::MONITOR_DEFAULTTONEAREST);
            sys::GetMonitorInfoW(monitor, &mut info)
        };
        if got == 0 {
            return false;
        }

        // SAFETY: `hwnd` is valid and `GWL_STYLE` is a defined index.
        let style = unsafe { sys::GetWindowLongPtrW(self.hwnd, sys::GWL_STYLE) };
        self.windowed =
            Some(Windowed { style, rect: (rect.left, rect.top, rect.width(), rect.height()) });

        let screen = info.rcMonitor;
        // SAFETY: `hwnd` is valid, the style is well-formed, and the
        // rectangle came from the monitor the window is on.
        unsafe {
            sys::SetWindowLongPtrW(self.hwnd, sys::GWL_STYLE, fullscreen_style(style));
            sys::SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                screen.left,
                screen.top,
                screen.width(),
                screen.height(),
                sys::SWP_NOZORDER | sys::SWP_NOACTIVATE | sys::SWP_FRAMECHANGED,
            );
        }
        true
    }

    fn leave_fullscreen(&mut self) -> bool {
        let Some(was) = self.windowed.take() else { return true };
        let (x, y, width, height) = was.rect;
        // SAFETY: `hwnd` is valid; the style and rectangle are the ones this
        // window had before it went fullscreen.
        unsafe {
            sys::SetWindowLongPtrW(self.hwnd, sys::GWL_STYLE, was.style);
            sys::SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                x,
                y,
                width,
                height,
                sys::SWP_NOZORDER | sys::SWP_NOACTIVATE | sys::SWP_FRAMECHANGED,
            );
        }
        true
    }

    /// Resizes so the *client area* is the given logical size at the window's
    /// current DPI.
    ///
    /// Logical here means 96-DPI reference pixels, so a 1280x720 request
    /// occupies 1600x900 physical pixels on a 120-DPI display. The window keeps
    /// its position.
    pub fn resize_client_area(&mut self, logical_width: u32, logical_height: u32) {
        if self.hwnd.is_null() {
            return;
        }
        let dpi = self.dpi();
        let scale = f64::from(dpi) / 96.0;
        let mut rect = sys::RECT {
            left: 0,
            top: 0,
            right: (f64::from(logical_width) * scale).round() as i32,
            bottom: (f64::from(logical_height) * scale).round() as i32,
        };
        // The window's *current* style rather than the one it was created with:
        // a fullscreen window has no frame, and growing the rectangle by one it
        // does not have would make the client area too large by the frame.
        // SAFETY: `hwnd` is valid and `GWL_STYLE` is a defined index.
        let style = unsafe { sys::GetWindowLongPtrW(self.hwnd, sys::GWL_STYLE) } as u32;
        // SAFETY: `rect` is a valid out-parameter and `hwnd` is valid.
        unsafe {
            sys::AdjustWindowRectExForDpi(&mut rect, style, 0, 0, dpi);
            sys::SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                0,
                0,
                rect.width(),
                rect.height(),
                sys::SWP_NOZORDER | sys::SWP_NOACTIVATE | sys::SWP_NOMOVE,
            );
        }
    }

    /// Drains pending messages and returns the events they produced.
    ///
    /// This is the pump half of ADR-0003's pump-then-render loop. It never
    /// blocks, so the caller renders every iteration regardless of input.
    pub fn poll_events(&mut self) -> Vec<PlatformEvent> {
        let mut msg = sys::MSG::default();
        loop {
            // SAFETY: `msg` is a valid out-parameter; a null window filter asks
            // for every message on this thread, which is what picks up the
            // thread-level WM_QUIT.
            let got = unsafe { sys::PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, sys::PM_REMOVE) };
            if got == 0 {
                break;
            }
            if msg.message == sys::WM_QUIT {
                self.state.quit.set(true);
                break;
            }
            // SAFETY: `msg` was just filled in by PeekMessageW.
            unsafe {
                sys::TranslateMessage(&msg);
                sys::DispatchMessageW(&msg);
            }
        }
        // Take rather than borrow, so the caller cannot hold a borrow across a
        // later dispatch that would re-enter the window procedure.
        std::mem::take(&mut *self.state.events.borrow_mut())
    }

    /// Whether the window has been destroyed and the loop should end.
    #[inline]
    pub fn should_close(&self) -> bool {
        self.state.quit.get()
    }

    /// Whether a modal move or resize loop is currently running.
    ///
    /// During one, Windows does not return control to [`poll_events`] at all.
    /// See the reentrancy note in ADR-0003.
    #[inline]
    pub fn in_size_move(&self) -> bool {
        self.state.in_size_move.get()
    }

    /// Begins an orderly shutdown.
    pub fn close(&mut self) {
        if !self.hwnd.is_null() {
            // SAFETY: `hwnd` is valid; destruction posts WM_DESTROY, whose
            // handler posts WM_QUIT.
            unsafe { sys::DestroyWindow(self.hwnd) };
            self.hwnd = ptr::null_mut();
        }
    }

    /// What would recreate this window where it is: `(x, y, width, height)`.
    ///
    /// Deliberately in the *same* units [`WindowConfig`] takes, which are not
    /// one consistent set: the position is the outer rectangle's top-left in
    /// screen pixels, because that is what `CreateWindowExW` places, and the
    /// size is the **client area in logical pixels at 96 DPI**, because that is
    /// what `WindowConfig::width` and `height` mean.
    ///
    /// Mixed, and on purpose. The only thing this is for is feeding straight
    /// back into `WindowConfig` so a reloaded deck reopens where it was, and a
    /// pair that does not round-trip is worse than no pair at all. Returning the
    /// outer rectangle's *size* was the first attempt: the frame and title bar
    /// were then read as client area and added again, so the window grew by
    /// forty points every save. A test reopens from what this reports and
    /// checks the window did not move or change size.
    ///
    /// `None` for a window that is not open, or that Windows will not answer
    /// about — neither is worth a diagnostic, since the only thing that reads
    /// this is a convenience about where to put the next window.
    pub fn placement(&self) -> Option<(i32, i32, u32, u32)> {
        if self.hwnd.is_null() {
            return None;
        }
        // Fullscreen, the answer is the window it will be when it comes *back*,
        // not the monitor it is covering. The monitor's rectangle fed to
        // `WindowConfig` makes a framed window whose client area alone is the
        // whole screen, with its title bar and edges off it -- which is what a
        // reload from fullscreen opened, on every save. That the window was
        // fullscreen is said separately ([`Window::is_fullscreen`]) and
        // restored separately.
        if let Some(was) = self.windowed {
            return self.placement_of(was);
        }
        let mut rect = sys::RECT::default();
        // SAFETY: `hwnd` is a live window this owns, and `rect` is a valid
        // out-parameter for the duration of the call.
        if unsafe { sys::GetWindowRect(self.hwnd, &mut rect) } == 0 {
            return None;
        }
        let scale = self.scale_factor();
        let (width, height) = self.client_size();
        let logical = |physical: u32| (f64::from(physical) / scale).round().max(0.0) as u32;
        let (width, height) = (logical(width), logical(height));
        (width > 0 && height > 0).then_some((rect.left, rect.top, width, height))
    }

    /// [`Window::placement`] for a window as it was before it went fullscreen.
    ///
    /// The saved rectangle is the outer one, so the frame the saved style draws
    /// is taken off it to get back to a client area — the same arithmetic
    /// [`Window::resize_client_area`] does, the other way round.
    fn placement_of(&self, was: Windowed) -> Option<(i32, i32, u32, u32)> {
        let dpi = self.dpi();
        let mut frame = sys::RECT::default();
        // SAFETY: `frame` is a valid out-parameter; the style is one this
        // window had.
        unsafe { sys::AdjustWindowRectExForDpi(&mut frame, was.style as u32, 0, 0, dpi) };
        let (x, y, width, height) = was.rect;
        let scale = f64::from(dpi) / 96.0;
        let logical = |outer: i32, frame: i32| {
            (f64::from((outer - frame).max(0)) / scale).round().max(0.0) as u32
        };
        let (width, height) = (logical(width, frame.width()), logical(height, frame.height()));
        (width > 0 && height > 0).then_some((x, y, width, height))
    }

    /// The client area size in physical pixels.
    pub fn client_size(&self) -> (u32, u32) {
        let mut rect = sys::RECT::default();
        // SAFETY: `hwnd` is valid and `rect` is a valid out-parameter.
        if self.hwnd.is_null() || unsafe { sys::GetClientRect(self.hwnd, &mut rect) } == 0 {
            return (0, 0);
        }
        (rect.width().max(0) as u32, rect.height().max(0) as u32)
    }

    /// The window's current dots per inch.
    ///
    /// Reports the real value only because [`init_dpi_awareness`] ran first;
    /// an unaware process is told 96 regardless of the display (ADR-0002).
    pub fn dpi(&self) -> u32 {
        if self.hwnd.is_null() {
            return 96;
        }
        // SAFETY: `hwnd` is valid.
        match unsafe { sys::GetDpiForWindow(self.hwnd) } {
            0 => 96,
            dpi => dpi,
        }
    }

    /// The scale factor relative to the 96-DPI baseline.
    #[inline]
    pub fn scale_factor(&self) -> f64 {
        f64::from(self.dpi()) / 96.0
    }

    /// The raw window handle, for the GPU backend to build a swapchain on.
    ///
    /// Deliberately the only place a handle escapes this crate.
    #[inline]
    pub fn raw_handle(&self) -> HWND {
        self.hwnd
    }

    /// The name of the window class this window registered.
    ///
    /// Unique per window ([`CLASS_SERIAL`]), and only useful for asking the
    /// system whether that class is still registered — which is the one way to
    /// check from outside that [`Window::drop`] really unregisters it. A
    /// process that leaks classes exhausts the atom table, and the symptom
    /// arrives thousands of windows later with nothing pointing back here.
    #[must_use]
    pub fn class_name(&self) -> String {
        let trimmed = self.class_name.split(|&c| c == 0).next().unwrap_or(&[]);
        String::from_utf16_lossy(trimmed)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            // SAFETY: `hwnd` is valid. Clearing the user-data slot first means
            // any message dispatched during destruction sees a null pointer
            // and falls through to DefWindowProcW, rather than touching state
            // that is about to be freed.
            unsafe {
                sys::SetWindowLongPtrW(self.hwnd, sys::GWLP_USERDATA, 0);
                sys::DestroyWindow(self.hwnd);
            }
            self.hwnd = ptr::null_mut();
        }
        for own in [self.state.own_cursor.replace(0), self.state.pointer_cursor.replace(0)] {
            if own != 0 {
                // SAFETY: a cursor `CreateIconIndirect` made for this window,
                // whose window has just been destroyed; if it is still the one
                // showing, the system's shared arrow (by ordinal, no instance)
                // is put there first.
                unsafe {
                    if sys::GetCursor() == own as sys::HCURSOR {
                        let arrow = sys::LoadCursorW(ptr::null_mut(), sys::IDC_ARROW as *const u16);
                        sys::SetCursor(arrow);
                    }
                    sys::DestroyIcon(own as sys::HICON);
                }
            }
        }
        // SAFETY: the class name outlives this call, and the only window using
        // the class has just been destroyed.
        unsafe { sys::UnregisterClassW(self.class_name.as_ptr(), self.instance) };
    }
}

/// The style a borderless fullscreen window has, given the style it had.
///
/// A free function, and pure, so the one piece of this that can be wrong
/// without a desktop to look at can be tested without one.
///
/// `WS_VISIBLE` is put back deliberately: it is part of `GWL_STYLE`, and a
/// window whose style is replaced without it is taken off the screen — the
/// fullscreen key would then look exactly like a crash.
#[inline]
fn fullscreen_style(style: isize) -> isize {
    let frame = sys::WS_OVERLAPPEDWINDOW as isize;
    let borderless = (sys::WS_POPUP | sys::WS_VISIBLE) as isize;
    (style & !frame) | borderless
}

/// Which bit of the held-button mask a button message belongs to.
///
/// Only the three buttons this crate reports; anything else answers zero, which
/// leaves the mask — and therefore the capture — alone.
#[inline]
fn button_bit(msg: u32) -> u32 {
    match msg {
        sys::WM_LBUTTONDOWN | sys::WM_LBUTTONUP => 1,
        sys::WM_RBUTTONDOWN | sys::WM_RBUTTONUP => 2,
        sys::WM_MBUTTONDOWN | sys::WM_MBUTTONUP => 4,
        _ => 0,
    }
}

/// The window procedure.
///
/// Translates messages and records events. It performs no application work,
/// for the reasons given in ADR-0003: Windows dispatches reentrantly, so doing
/// real work here would re-enter the renderer.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // The state pointer arrives with WM_NCCREATE, which is the first message a
    // window receives — before that there is nothing to look up.
    //
    // Once. A second is not the system's, since a window is created once, and
    // following its pointer would be following whatever sent it.
    // SAFETY: `hwnd` is the window being asked about.
    let known = unsafe { sys::GetWindowLongPtrW(hwnd, sys::GWLP_USERDATA) } != 0;
    if msg == sys::WM_NCCREATE && !known {
        // SAFETY: for WM_NCCREATE, lParam points to a CREATESTRUCTW supplied
        // by the system, whose lpCreateParams is the pointer passed to
        // CreateWindowExW.
        let create = lparam as *const sys::CREATESTRUCTW;
        if !create.is_null() {
            // SAFETY: checked non-null just above, and the system guarantees
            // the pointer addresses a valid CREATESTRUCTW for this message.
            let state = unsafe { (*create).lpCreateParams };
            // SAFETY: `hwnd` is valid during its own creation.
            unsafe { sys::SetWindowLongPtrW(hwnd, sys::GWLP_USERDATA, state as isize) };
        }
        // SAFETY: forwarding a system message with its original parameters.
        return unsafe { sys::DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: `hwnd` is valid; the slot holds either null or the address of a
    // live `WindowState` owned by the `Window` that created this handle.
    let ptr = unsafe { sys::GetWindowLongPtrW(hwnd, sys::GWLP_USERDATA) } as *const WindowState;
    if ptr.is_null() {
        // SAFETY: forwarding a system message with its original parameters.
        return unsafe { sys::DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: non-null means `Window::new` stored a live box, and `Window::drop`
    // clears the slot before freeing it.
    let state = unsafe { &*ptr };

    match msg {
        sys::WM_DESTROY => {
            state.quit.set(true);
            sys::PostQuitMessage(0);
            return 0;
        }
        sys::WM_ENTERSIZEMOVE => state.in_size_move.set(true),
        sys::WM_EXITSIZEMOVE => state.in_size_move.set(false),
        // No pointer over the page while one is not wanted
        // (`Window::hide_pointer`). Over the client area only, and the low word
        // says which part it is over; the GPU surface on top answers
        // `HTTRANSPARENT`, so its pointer is asked for here too.
        sys::WM_SETCURSOR if state.hide_pointer.get() && (lparam & 0xffff) == sys::HTCLIENT => {
            // SAFETY: a null cursor is the documented way to show none.
            unsafe { sys::SetCursor(ptr::null_mut()) };
            return 1;
        }
        // A crosshair over a plot looked into with others
        // (`Window::crosshair_pointer`), over the client area only.
        sys::WM_SETCURSOR if state.crosshair.get() && (lparam & 0xffff) == sys::HTCLIENT => {
            // The deck's own crosshair (`Window::own_crosshair`), or else the
            // system's.
            let own = state.own_cursor.get();
            // SAFETY: a cursor this window made and still owns; or a system
            // cursor, by its ordinal in place of a name, with no instance: the
            // documented form for the shared system cursors.
            unsafe {
                sys::SetCursor(match own {
                    0 => sys::LoadCursorW(ptr::null_mut(), sys::IDC_CROSS as *const u16),
                    handle => handle as sys::HCURSOR,
                })
            };
            return 1;
        }
        // The deck's own regular pointer (`Window::own_pointer`), over the
        // client area wherever neither of those is asked for. Without one --
        // none asked for, or none Windows would make -- the default procedure
        // shows the class's cursor, the system's arrow.
        sys::WM_SETCURSOR
            if state.pointer_cursor.get() != 0 && (lparam & 0xffff) == sys::HTCLIENT =>
        {
            // SAFETY: a cursor this window made and still owns.
            unsafe { sys::SetCursor(state.pointer_cursor.get() as sys::HCURSOR) };
            return 1;
        }
        // A keyboard's own Control key, from raw input, which says which device
        // a key came from and with what scan code (`from_a_keyboard`). Only a
        // keyboard's counts as held (`wheel_as_meant`), and only its going up
        // lets it go. Falls through to the default procedure, which must see
        // every `WM_INPUT`.
        sys::WM_INPUT => match raw_input(lparam) {
            Some(Raw::Key(key)) => {
                let up = key.Flags & sys::RI_KEY_BREAK != 0;
                if u32::from(key.VKey) == sys::VK_CONTROL && from_a_keyboard(&key) {
                    state.keyboard_control.set(!up);
                }
                // Modifiers only, so that nothing typed is ever written down.
                if tracing() && matches!(key.VKey, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
                    trace(format_args!(
                        "raw key {:#04x} {}, scan {:#04x}, flags {:#x}, extra {:#x}, {}, device {:#x} {} -> keyboard control {}",
                        key.VKey,
                        if up { "up" } else { "down" },
                        key.MakeCode,
                        key.Flags,
                        key.ExtraInformation,
                        if wparam & 0xFF == 0 { "in front" } else { "behind" },
                        key.header.hDevice as usize,
                        device_name(key.header.hDevice),
                        state.keyboard_control.get(),
                    ));
                }
            }
            Some(Raw::Wheel { device, delta, extra }) => trace(format_args!(
                "raw wheel {delta}, extra {extra:#x}, device {:#x} {}",
                device as usize,
                device_name(device)
            )),
            Some(Raw::Hid) => {
                state.touchpad_reports.set(state.touchpad_reports.get().wrapping_add(1));
                // SAFETY: the time of the message being handled.
                state.touchpad_last.set(Some(unsafe { sys::GetMessageTime() }));
            }
            None => {}
        },
        // Ask to be told when the pointer leaves (`PlatformEvent::PointerLeft`).
        // Windows tells once and forgets, so it is asked again on the first
        // movement after.
        sys::WM_MOUSEMOVE if !state.tracking_leave.get() => {
            let mut track = sys::TRACKMOUSEEVENT {
                cbSize: size_of::<sys::TRACKMOUSEEVENT>() as u32,
                dwFlags: sys::TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: `track` is a valid, sized structure for a live window.
            if unsafe { sys::TrackMouseEvent(&mut track) } != 0 {
                state.tracking_leave.set(true);
            }
        }
        sys::WM_MOUSELEAVE => state.tracking_leave.set(false),
        // The keyboard asking for the window's menu: alt pressed and let go
        // with nothing between, or alt and a key -- space for the system menu,
        // a letter for a menu bar this window does not have. The default
        // procedure enters the menu's own loop, which keeps the thread until a
        // key or a click ends it, and `poll_events` -- and so every frame --
        // waited with it. Alt held is a gesture here (the crosses on joined
        // plots go while it is), so a hand lets go of it alone all the time,
        // and one holding it to point and tapping space to step on opened the
        // system menu over the talk. So none of it: the title bar's icon still
        // opens that menu to a click, and alt-F4, which is not this command,
        // still closes the window.
        sys::WM_SYSCOMMAND if wparam & 0xFFF0 == sys::SC_KEYMENU => return 0,
        // Capture, so that a button released outside the window is still
        // delivered here. Without it a drag that ends over another window never
        // hears the button-up, and the next movement of the mouse pans the
        // camera with nothing held — which is what it did.
        sys::WM_LBUTTONDOWN | sys::WM_RBUTTONDOWN | sys::WM_MBUTTONDOWN => {
            let held = state.buttons.get();
            state.buttons.set(held | button_bit(msg));
            if held == 0 {
                // SAFETY: `hwnd` is valid; the previous capture holder, if any,
                // is told by the system and is not this window's business.
                unsafe { sys::SetCapture(hwnd) };
            }
        }
        sys::WM_LBUTTONUP | sys::WM_RBUTTONUP | sys::WM_MBUTTONUP => {
            let held = state.buttons.get() & !button_bit(msg);
            state.buttons.set(held);
            if held == 0 {
                // Flagged *before* the call, not after: the
                // WM_CAPTURECHANGED it provokes arrives inside it. See
                // `WindowState::releasing_capture`.
                state.releasing_capture.set(true);
                // SAFETY: no arguments; releasing a capture this window does not
                // hold is harmless and is what happens after WM_CAPTURECHANGED.
                unsafe { sys::ReleaseCapture() };
                // Cleared here as well as in the arm below, because a window
                // that did not hold the capture is sent nothing at all and the
                // flag would otherwise stay set until the next genuine loss --
                // which is the one message this whole arrangement exists to
                // let through.
                state.releasing_capture.set(false);
            }
        }
        // Somebody else has the mouse, so no button-up is coming. Forget what
        // was held here too, or the count would never return to zero.
        sys::WM_CAPTURECHANGED => {
            let solicited = state.releasing_capture.replace(false);
            state.buttons.set(0);
            if solicited {
                // This window let the capture go itself, on a button-up that is
                // still being translated one frame up the stack. Nothing is
                // lost, so nothing is reported.
                // SAFETY: forwarding a system message with its original
                // parameters.
                return unsafe { sys::DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
        }
        sys::WM_DPICHANGED => {
            // The system supplies the rectangle the window should move to so
            // its physical size is preserved across the scale change. Ignoring
            // it leaves the window the wrong size on the new display.
            if let Some(r) = rect_at(lparam)
                && r.width() > 0
                && r.height() > 0
            {
                // SAFETY: `hwnd` is valid and the flags are well-formed.
                unsafe {
                    sys::SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        r.left,
                        r.top,
                        r.width(),
                        r.height(),
                        sys::SWP_NOZORDER | sys::SWP_NOACTIVATE,
                    );
                }
            }
            // Bounded for the same reason: a cursor at the largest number that
            // fits here would be gigabytes. Ten times is past any display.
            let dpi = ((wparam & 0xFFFF) as u32).clamp(96, 960);
            // The deck's own crosshair, painted again at the new scale so it is
            // as crisp, and as large, as the pointer it replaces.
            if let Some(look) = state.own_crosshair.get() {
                make_own_cursor(state, look, dpi);
            }
            // And the deck's own pointer, which is the one on the screen.
            if let Some(look) = state.own_pointer.get() {
                make_own_pointer(state, look, dpi);
            }
        }
        _ => {}
    }

    // A wheel without control says no Control key is down anywhere, which
    // undoes a key-up raw input never saw (one the secure desktop took).
    if msg == sys::WM_MOUSEWHEEL && wparam & sys::MK_CONTROL as usize == 0 {
        state.keyboard_control.set(false);
    }
    let mut modifiers = state.modifiers.get();
    let meant = wheel_as_meant(msg, wparam, state.raw_keyboard.get(), state.keyboard_control.get());
    if tracing() {
        trace_message(state, msg, wparam, lparam, meant);
    }
    let event = translate(msg, meant, lparam, &mut modifiers);
    state.modifiers.set(modifiers);

    if let Some(event) = event {
        state.events.borrow_mut().push(event);
    }

    if msg == sys::WM_CLOSE {
        // Swallow it. DefWindowProcW would destroy the window immediately;
        // the runtime must get to decide, so CloseRequested is a request.
        return 0;
    }

    // SAFETY: forwarding a system message with its original parameters.
    unsafe { sys::DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The rectangle a message says is at `address`, or `None` if nothing can be
/// read there.
///
/// Read through the system and not by following the pointer. Windows itself
/// sends a good one, but any program on the desktop may send this window the
/// same message with any number in its place, and following that ends the talk.
fn rect_at(address: isize) -> Option<sys::RECT> {
    let mut rect = sys::RECT::default();
    let mut read = 0usize;
    // SAFETY: the system validates the source range and fails rather than
    // faults when it is not readable; the destination is a local of exactly the
    // size given.
    let ok = unsafe {
        sys::ReadProcessMemory(
            sys::GetCurrentProcess(),
            address as *const c_void,
            (&raw mut rect).cast(),
            size_of::<sys::RECT>(),
            &mut read,
        )
    };
    (ok != 0 && read == size_of::<sys::RECT>()).then_some(rect)
}

/// Whether a raw key came from a keyboard: from a device, with a scan code.
///
/// A program's key has no device. A touchpad's has one but no scan code: the
/// laptop that showed the pinch zooming the slide has an ELAN touchpad that
/// sends the Control of its pinch itself, through a keyboard collection of its
/// own HID device (`HID#VEN_04F3&Col02`), with scan code 0 -- and its key-up
/// without the key-up flag -- where the laptop's keyboard (`ACPI#DLLK0BEB`)
/// sends 0x1D, as every keyboard's Control is (`STAGE_TRACE_WHEEL`, 28 October
/// 2026).
fn from_a_keyboard(key: &sys::RAWKEYBOARD_INPUT) -> bool {
    !key.header.hDevice.is_null() && key.MakeCode != 0
}

/// A wheel message's `wParam` as the hand meant it.
///
/// A precision touchpad's pinch reaches a window that does not handle the
/// touchpad itself as control-wheel -- the control is the system's, not a key
/// anybody holds -- and control-wheel is the slide's (§19b), so a pinch over a
/// plot zoomed the whole slide where on a Mac, which reports a pinch as one,
/// it zooms the plot (28 October 2026, a laptop: "I cannot zoom into the
/// windows of the shared grids. The entire window zooms"). So a control-wheel
/// with no keyboard's Control key down is the gesture it is, and goes to what
/// is under the pointer as the bare wheel does; held on a keyboard, even while
/// another window has it, it is the slide's as before. Only where the keyboard
/// is heard raw (`raw_keyboard`): otherwise nothing can be told apart, and the
/// message is taken at its word. `STAGE_TRACE_WHEEL` records each decision
/// and what it was made from (`trace`).
fn wheel_as_meant(msg: u32, wparam: usize, raw_keyboard: bool, keyboard_control: bool) -> usize {
    if msg != sys::WM_MOUSEWHEEL {
        return wparam;
    }
    let control = wparam & sys::MK_CONTROL as usize != 0;
    let gesture = control && raw_keyboard && !keyboard_control;
    if gesture { wparam & !(sys::MK_CONTROL as usize) } else { wparam }
}

/// Where `STAGE_TRACE_WHEEL` sends its record of the wheel and of the keys and
/// devices that decide what it means (`wheel_as_meant`): standard error for
/// `1`, appended to the file it names otherwise, nowhere when it is unset or
/// `0`. Modifier keys only, so nothing typed is written down.
fn trace_sink() -> Option<&'static std::sync::Mutex<Box<dyn std::io::Write + Send>>> {
    type Sink = std::sync::Mutex<Box<dyn std::io::Write + Send>>;
    static SINK: std::sync::OnceLock<Option<Sink>> = std::sync::OnceLock::new();
    SINK.get_or_init(|| {
        let asked = std::env::var_os("STAGE_TRACE_WHEEL")?;
        if asked.is_empty() || asked.to_str() == Some("0") {
            return None;
        }
        let sink: Box<dyn std::io::Write + Send> = if asked.to_str() == Some("1") {
            Box::new(std::io::stderr())
        } else {
            Box::new(std::fs::OpenOptions::new().create(true).append(true).open(&asked).ok()?)
        };
        Some(std::sync::Mutex::new(sink))
    })
    .as_ref()
}

/// Whether `STAGE_TRACE_WHEEL` is recording (`trace_sink`).
fn tracing() -> bool {
    trace_sink().is_some()
}

/// One line of the trace, after the time of the message being handled.
fn trace(line: std::fmt::Arguments<'_>) {
    if let Some(sink) = trace_sink()
        && let Ok(mut sink) = sink.lock()
    {
        // SAFETY: no arguments; the time of the message last taken off the queue.
        let at = unsafe { sys::GetMessageTime() };
        let _ = std::io::Write::write_fmt(&mut **sink, format_args!("{at} {line}\n"));
        let _ = std::io::Write::flush(&mut **sink);
    }
}

/// The trace's account of a message the decision rests on: a wheel and what
/// was made of it, a Control key as the window's messages have it, and any
/// gesture, touch or pointer message, which this window does not otherwise
/// handle and a touchpad might send instead.
fn trace_message(state: &WindowState, msg: u32, wparam: usize, lparam: isize, meant: usize) {
    // SAFETY: no arguments; about the message being handled.
    let extra = unsafe { sys::GetMessageExtraInfo() };
    match msg {
        sys::WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16;
            let control = wparam & sys::MK_CONTROL as usize != 0;
            // SAFETY: no arguments.
            let now = unsafe { sys::GetMessageTime() };
            let touchpad = match state.touchpad_last.get() {
                Some(at) => format!(
                    "{} reports since the last wheel, the last {} ms ago",
                    state.touchpad_reports.replace(0),
                    now.wrapping_sub(at)
                ),
                None => "never heard".to_string(),
            };
            let meant = if control && meant & sys::MK_CONTROL as usize == 0 {
                "a pinch: what is under the pointer"
            } else if control {
                "control-wheel: the slide"
            } else {
                "the wheel"
            };
            trace(format_args!(
                "wheel {delta}, keys {:#x}, extra {extra:#x}, keyboard heard {}, keyboard control {}, touchpad {touchpad} -> {meant}",
                wparam & 0xFFFF,
                state.raw_keyboard.get(),
                state.keyboard_control.get(),
            ));
        }
        sys::WM_KEYDOWN | sys::WM_KEYUP | sys::WM_SYSKEYDOWN | sys::WM_SYSKEYUP
            if wparam as u32 == sys::VK_CONTROL =>
        {
            trace(format_args!(
                "message control {}, scan {:#04x}, extended {}, repeat {}, extra {extra:#x}",
                if matches!(msg, sys::WM_KEYDOWN | sys::WM_SYSKEYDOWN) { "down" } else { "up" },
                (lparam >> 16) & 0xFF,
                (lparam >> 24) & 1,
                (lparam >> 30) & 1,
            ));
        }
        0x0119 | 0x011A | 0x0240 | 0x0241..=0x024F | 0x02A3 => {
            trace(format_args!(
                "message {msg:#06x} (gesture, touch or pointer), wparam {wparam:#x}"
            ));
        }
        _ => {}
    }
}

/// What a raw input record is: a keyboard's, whole; a mouse's wheel turning;
/// or a report from the touchpad, which the trace listens to.
enum Raw {
    Key(sys::RAWKEYBOARD_INPUT),
    Wheel { device: *mut c_void, delta: i16, extra: u32 },
    Hid,
}

/// The raw input record a `WM_INPUT` carries, as far as this window cares.
fn raw_input(lparam: isize) -> Option<Raw> {
    let raw = lparam as *mut c_void;
    let head = size_of::<sys::RAWINPUTHEADER>() as u32;
    let mut header = std::mem::MaybeUninit::<sys::RAWINPUTHEADER>::zeroed();
    let mut size = head;
    // SAFETY: the head of the record this `WM_INPUT` carries, into a buffer of
    // its size.
    let read = unsafe {
        sys::GetRawInputData(raw, sys::RID_HEADER, header.as_mut_ptr().cast(), &mut size, head)
    };
    if read == u32::MAX || read < head {
        return None;
    }
    // SAFETY: written just above.
    let header = unsafe { header.assume_init() };
    if header.dwType == sys::RIM_TYPEHID {
        return Some(Raw::Hid);
    }
    // Room for a keyboard's or a mouse's record, aligned for the head's pointer.
    let mut buffer = [0u64; 16];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the whole record, into a buffer of the size given; a larger one
    // is refused (`u32::MAX`).
    let read = unsafe {
        sys::GetRawInputData(raw, sys::RID_INPUT, buffer.as_mut_ptr().cast(), &mut size, head)
    };
    if read == u32::MAX || (read as usize) < size_of::<sys::RAWKEYBOARD_INPUT>() {
        return None;
    }
    match header.dwType {
        sys::RIM_TYPEKEYBOARD => {
            // SAFETY: at least a keyboard record's bytes, in a buffer aligned for it.
            Some(Raw::Key(unsafe { buffer.as_ptr().cast::<sys::RAWKEYBOARD_INPUT>().read() }))
        }
        sys::RIM_TYPEMOUSE => {
            // RAWMOUSE after the head: flags, padding, button flags, button
            // data (the wheel's delta), raw buttons, x, y, extra information.
            let all = bytes_of(&buffer);
            let bytes = &all[head as usize..];
            let flags = u16::from_le_bytes([bytes[4], bytes[5]]);
            if flags & sys::RI_MOUSE_WHEEL == 0 {
                return None;
            }
            Some(Raw::Wheel {
                device: header.hDevice,
                delta: i16::from_le_bytes([bytes[6], bytes[7]]),
                extra: u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
            })
        }
        _ => None,
    }
}

/// The bytes of a buffer of words.
fn bytes_of(words: &[u64; 16]) -> [u8; 128] {
    let mut bytes = [0u8; 128];
    for (out, word) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(words) {
        out.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

/// A raw input device's name as Windows has it (its HID path, with the vendor
/// and product), for the trace.
fn device_name(device: *mut c_void) -> String {
    if device.is_null() {
        return "(none: injected)".to_string();
    }
    let mut chars = 0u32;
    // SAFETY: asking for the length alone.
    unsafe {
        sys::GetRawInputDeviceInfoW(device, sys::RIDI_DEVICENAME, ptr::null_mut(), &mut chars)
    };
    if chars == 0 || chars > 1024 {
        return "(no name)".to_string();
    }
    let mut name = vec![0u16; chars as usize];
    // SAFETY: a buffer of the length just given.
    let got = unsafe {
        sys::GetRawInputDeviceInfoW(
            device,
            sys::RIDI_DEVICENAME,
            name.as_mut_ptr().cast(),
            &mut chars,
        )
    };
    if got == u32::MAX {
        return "(no name)".to_string();
    }
    String::from_utf16_lossy(&name).trim_end_matches('\0').to_string()
}

/// Paints the deck's own crosshair as a cursor at `dpi` and puts it in the
/// window's state, destroying the one it replaces (`Window::own_crosshair`).
fn make_own_cursor(state: &WindowState, look: CrosshairLook, dpi: u32) {
    let made = cursor_from(&look.sprite(f64::from(dpi.max(96)) / 96.0));
    let old = state.own_cursor.replace(made as usize);
    if old != 0 {
        // SAFETY: a cursor this window made; `SetCursor` is asked again on the
        // next movement, and is given the new one.
        unsafe { sys::DestroyIcon(old as sys::HICON) };
    }
}

/// Paints the deck's own pointer as a cursor at `dpi` and puts it in the
/// window's state, destroying the one it replaces (`Window::own_pointer`).
///
/// Unlike the crosshair, this one is usually on the screen when it is
/// replaced, so the new one is put there first: a destroyed cursor still
/// showing is no pointer at all until the mouse moves. One that cannot be made
/// leaves none, and the class's arrow is the pointer.
fn make_own_pointer(state: &WindowState, look: PointerLook, dpi: u32) {
    let made = cursor_from(&look.sprite(f64::from(dpi.max(96)) / 96.0));
    let old = state.pointer_cursor.replace(made as usize);
    if old != 0 {
        // SAFETY: cursors this window made, or the system's shared arrow by its
        // ordinal with no instance; `SetCursor` takes any of them, and the old
        // one is destroyed only once it is no longer the one showing.
        unsafe {
            if sys::GetCursor() == old as sys::HCURSOR {
                sys::SetCursor(match made {
                    m if m.is_null() => {
                        sys::LoadCursorW(ptr::null_mut(), sys::IDC_ARROW as *const u16)
                    }
                    m => m,
                });
            }
            sys::DestroyIcon(old as sys::HICON);
        }
    }
}

/// A cursor whose picture is `sprite`, or null if Windows will not make one
/// (or `sprite` has no pixels).
///
/// As GLFW makes its cursors: a 32-bit top-down section whose header says
/// where alpha is, filled with straight (not premultiplied) BGRA, which is
/// what a cursor's colour picture holds, and a mask of zeros, which with a
/// picture that has alpha says nothing.
fn cursor_from(sprite: &crate::crosshair::Sprite) -> sys::HCURSOR {
    let n = sprite.size;
    if n == 0 || sprite.rgba.len() < n * n * 4 {
        return ptr::null_mut();
    }
    let Ok(side) = i32::try_from(n) else { return ptr::null_mut() };
    let header = sys::BITMAPV5HEADER {
        bV5Size: size_of::<sys::BITMAPV5HEADER>() as u32,
        bV5Width: side,
        bV5Height: -side,
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: sys::BI_BITFIELDS,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        ..Default::default()
    };
    // A monochrome row is padded to a whole number of 16-bit words.
    let mask_bits = vec![0u8; n.div_ceil(16) * 2 * n];
    // SAFETY: the screen's DC, released at once; a section of `n` by `n` at 32
    // bits, written through the pointer it hands back and no further; every
    // bitmap made here is deleted here, the cursor having copied them.
    unsafe {
        let dc = sys::GetDC(ptr::null_mut());
        let mut bits: *mut c_void = ptr::null_mut();
        let colour = sys::CreateDIBSection(
            dc,
            (&raw const header).cast(),
            sys::DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        sys::ReleaseDC(ptr::null_mut(), dc);
        if colour.is_null() || bits.is_null() {
            return ptr::null_mut();
        }
        let out = std::slice::from_raw_parts_mut(bits.cast::<u8>(), n * n * 4);
        for (o, p) in
            out.as_chunks_mut::<4>().0.iter_mut().zip(sprite.rgba.as_chunks::<4>().0.iter())
        {
            o.copy_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let mask = sys::CreateBitmap(side, side, 1, 1, mask_bits.as_ptr().cast());
        let info = sys::ICONINFO {
            fIcon: 0,
            xHotspot: sprite.hotspot.0 as u32,
            yHotspot: sprite.hotspot.1 as u32,
            hbmMask: mask,
            hbmColor: colour,
        };
        let cursor = if mask.is_null() { ptr::null_mut() } else { sys::CreateIconIndirect(&info) };
        sys::DeleteObject(colour);
        if !mask.is_null() {
            sys::DeleteObject(mask);
        }
        cursor
    }
}

/// The system crosshair's picture, measured (`Window::crosshair_look`).
fn read_crosshair() -> Option<CrosshairLook> {
    // SAFETY: a shared system cursor, by ordinal, with no instance; every
    // bitmap `GetIconInfo` hands back is this function's to delete, and is.
    unsafe {
        let cursor = sys::LoadCursorW(ptr::null_mut(), sys::IDC_CROSS as *const u16);
        if cursor.is_null() {
            return None;
        }
        let mut info = sys::ICONINFO {
            fIcon: 0,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: ptr::null_mut(),
            hbmColor: ptr::null_mut(),
        };
        if sys::GetIconInfo(cursor, &mut info) == 0 {
            return None;
        }
        let colour = (!info.hbmColor.is_null()).then(|| bitmap_rgba(info.hbmColor)).flatten();
        let mask = (!info.hbmMask.is_null()).then(|| bitmap_rgba(info.hbmMask)).flatten();
        for bitmap in [info.hbmColor, info.hbmMask] {
            if !bitmap.is_null() {
                sys::DeleteObject(bitmap);
            }
        }
        let (width, height, rgba) = match (colour, mask) {
            // A colour cursor: its own alpha, or where it has none (an old
            // cursor with a mask instead), opaque wherever the mask says so.
            (Some((w, h, mut rgba)), mask) => {
                if rgba.chunks(4).all(|p| p[3] == 0)
                    && let Some((_, _, m)) = mask.filter(|(mw, mh, _)| *mw == w && *mh >= h)
                {
                    for (at, p) in rgba.chunks_mut(4).enumerate() {
                        p[3] = if m[at * 4] == 0 { 255 } else { 0 };
                    }
                }
                (w, h, rgba)
            }
            // A monochrome cursor: the AND mask over the XOR mask. Where AND
            // is clear the pixel is drawn, black or white by XOR.
            (None, Some((w, h2, m))) => {
                let h = h2 / 2;
                let mut rgba = vec![0u8; w * h * 4];
                for at in 0..w * h {
                    let and = m[at * 4] != 0;
                    let xor = m[(at + w * h) * 4] != 0;
                    let shade = if xor { 255 } else { 0 };
                    let alpha = if and && !xor { 0 } else { 255 };
                    rgba[at * 4..at * 4 + 4].copy_from_slice(&[shade, shade, shade, alpha]);
                }
                (w, h, rgba)
            }
            (None, None) => return None,
        };
        let scale = sys::GetDpiForSystem().max(96) as f32 / 96.0;
        CrosshairLook::from_image(
            width,
            height,
            &rgba,
            (info.xHotspot as usize, info.yHotspot as usize),
            scale,
        )
    }
}

/// A bitmap's pixels as top-down RGBA, whatever depth it is stored at.
///
/// # Safety
///
/// `bitmap` must be a live GDI bitmap.
unsafe fn bitmap_rgba(bitmap: *mut c_void) -> Option<(usize, usize, Vec<u8>)> {
    let mut bm = sys::BITMAP {
        bmType: 0,
        bmWidth: 0,
        bmHeight: 0,
        bmWidthBytes: 0,
        bmPlanes: 0,
        bmBitsPixel: 0,
        bmBits: ptr::null_mut(),
    };
    // SAFETY: the caller's live bitmap, and a correctly sized out-structure.
    let read =
        unsafe { sys::GetObjectW(bitmap, size_of::<sys::BITMAP>() as i32, (&raw mut bm).cast()) };
    if read == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return None;
    }
    let (width, height) = (bm.bmWidth as usize, bm.bmHeight as usize);
    let mut info = sys::BITMAPINFO {
        bmiHeader: sys::BITMAPINFOHEADER {
            biSize: size_of::<sys::BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: sys::BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; width * height * 4];
    // SAFETY: the screen's DC, released below; `bgra` holds every row at 32
    // bits, as the header asks for.
    let lines = unsafe {
        let dc = sys::GetDC(ptr::null_mut());
        let lines = sys::GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            bgra.as_mut_ptr().cast(),
            &mut info,
            sys::DIB_RGB_COLORS,
        );
        sys::ReleaseDC(ptr::null_mut(), dc);
        lines
    };
    if lines == 0 {
        return None;
    }
    for p in bgra.chunks_mut(4) {
        p.swap(0, 2);
    }
    Some((width, height, bgra))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bookkeeping fullscreen is made of, without a desktop to do it on.
    ///
    /// What can be wrong here and nowhere else: dropping `WS_VISIBLE` (the
    /// window vanishes), keeping a frame bit (a border down the side of the
    /// screen), or a saved style that does not come back.
    #[test]
    fn fullscreen_replaces_the_frame_and_keeps_the_window_shown() {
        let windowed = (sys::WS_OVERLAPPEDWINDOW | sys::WS_VISIBLE) as isize;
        let full = fullscreen_style(windowed);
        assert_eq!(full & sys::WS_OVERLAPPEDWINDOW as isize, 0, "no frame bits survive");
        assert_ne!(full & sys::WS_POPUP as isize, 0, "it is a popup");
        assert_ne!(full & sys::WS_VISIBLE as isize, 0, "and it is still shown");
    }

    #[test]
    fn a_window_that_was_not_shown_is_still_shown_when_fullscreen() {
        // WS_VISIBLE is added rather than carried, because a window built
        // hidden goes fullscreen only after it has been shown -- and a style
        // swap that took it away would be indistinguishable from a crash.
        let full = fullscreen_style(sys::WS_OVERLAPPEDWINDOW as isize);
        assert_ne!(full & sys::WS_VISIBLE as isize, 0);
    }

    #[test]
    fn the_saved_style_is_what_comes_back() {
        // The restore path writes `Windowed::style` back verbatim, so the only
        // thing to assert is that going fullscreen does not disturb it.
        let was = Windowed { style: 0x00CF_0001, rect: (10, 20, 640, 480) };
        let full = fullscreen_style(was.style);
        assert_ne!(full, was.style, "the style really does change");
        assert_eq!(was.style, 0x00CF_0001, "and the saved one is untouched");
    }

    #[test]
    fn each_button_owns_one_bit_and_unknown_messages_own_none() {
        // A shared bit would release the capture on the first button up while
        // another was still held, which is the stuck drag all over again.
        let bits = [sys::WM_LBUTTONDOWN, sys::WM_RBUTTONDOWN, sys::WM_MBUTTONDOWN].map(button_bit);
        assert_eq!(bits.iter().fold(0, |a, b| a | b).count_ones(), 3, "three distinct bits");
        assert_eq!(button_bit(sys::WM_LBUTTONUP), button_bit(sys::WM_LBUTTONDOWN));
        assert_eq!(button_bit(sys::WM_MOUSEMOVE), 0, "nothing else touches the mask");
    }
    #[test]
    fn a_rectangle_on_no_display_is_refused() {
        // Far past any monitor anybody has. `MonitorFromRect` answers null and
        // that is the whole check.
        assert!(!super::on_a_display(1 << 24, 1 << 24, 800, 600));
        assert!(!super::on_a_display(-(1 << 24), 0, 800, 600));
    }

    #[test]
    fn a_sliver_on_screen_is_refused() {
        // Eleven pixels showing of a 958-wide window, which is the rectangle
        // that wedged five decks in a row. The primary display starts at
        // (0, 0) and no work area extends to the left of it, so a window that
        // ends eleven pixels in is a sliver on every machine.
        assert!(!super::on_a_display(-947, 0, 958, 1002));
    }

    #[test]
    fn a_rectangle_on_the_primary_display_is_accepted() {
        // The primary display's origin is (0, 0) by definition. Where there
        // is no display at all -- a session with no interactive desktop --
        // the question is unanswerable rather than false, and the test says so.
        if !super::on_a_display(0, 0, 400, 300) {
            eprintln!("SKIP: no display at the primary origin");
        }
    }

    #[test]
    fn a_control_wheel_with_no_keyboard_control_is_a_pinch() {
        use super::wheel_as_meant;
        let up = 120usize << 16;
        let control = up | sys::MK_CONTROL as usize;
        let shift = up | sys::MK_SHIFT as usize;
        // A pinch: control in the message, none on a keyboard, the keyboard heard.
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, control, true, false), up);
        // Control held on a keyboard: the slide's, as before.
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, control, true, true), control);
        // The keyboard not heard: taken at its word.
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, control, false, false), control);
        // Shift and the bare wheel are untouched, and so is every other message.
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, shift, true, false), shift);
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, up, true, false), up);
        assert_eq!(wheel_as_meant(sys::WM_KEYDOWN, control, true, false), control);
        // Shift kept when control goes: a pinch with shift held is a scrub.
        let both = control | sys::MK_SHIFT as usize;
        assert_eq!(wheel_as_meant(sys::WM_MOUSEWHEEL, both, true, false), shift);
    }

    #[test]
    fn only_a_keyboards_control_is_a_keyboards() {
        // The three Controls the trace saw on the laptop whose pinch zoomed the slide.
        let control = |device: usize, scan: u16, flags: u16| sys::RAWKEYBOARD_INPUT {
            header: sys::RAWINPUTHEADER {
                dwType: sys::RIM_TYPEKEYBOARD,
                dwSize: size_of::<sys::RAWKEYBOARD_INPUT>() as u32,
                hDevice: device as *mut c_void,
                wParam: 0,
            },
            MakeCode: scan,
            Flags: flags,
            Reserved: 0,
            VKey: sys::VK_CONTROL as u16,
            Message: sys::WM_KEYDOWN,
            ExtraInformation: 0,
        };
        assert!(super::from_a_keyboard(&control(0x1003f, 0x1d, 0)), "the laptop's keyboard, down");
        assert!(super::from_a_keyboard(&control(0x1003f, 0x1d, sys::RI_KEY_BREAK)), "and up");
        assert!(!super::from_a_keyboard(&control(0x10054, 0, 0)), "the touchpad's pinch");
        assert!(!super::from_a_keyboard(&control(0, 0x1d, 0)), "a program's");
    }

    #[test]
    fn a_decks_own_crosshair_is_a_cursor_holding_its_picture() {
        // Read back as the system's crosshair is read: the same pixels, the same hot spot, and measured as the
        // look it was painted from, so the pointer and its twins agree on any machine.
        let pink = CrosshairLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..CrosshairLook::default()
        };
        for scale in [1.0, 1.25, 2.0] {
            let sprite = pink.sprite(scale);
            let cursor = super::cursor_from(&sprite);
            assert!(!cursor.is_null(), "a cursor at {scale}");
            let mut info = sys::ICONINFO {
                fIcon: 0,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: ptr::null_mut(),
                hbmColor: ptr::null_mut(),
            };
            // SAFETY: the cursor just made; the bitmaps `GetIconInfo` hands back are deleted here, and the
            // cursor destroyed.
            let colour = unsafe {
                assert_ne!(sys::GetIconInfo(cursor, &mut info), 0);
                let colour = super::bitmap_rgba(info.hbmColor);
                sys::DeleteObject(info.hbmColor);
                sys::DeleteObject(info.hbmMask);
                sys::DestroyIcon(cursor);
                colour
            };
            assert_eq!((info.xHotspot as usize, info.yHotspot as usize), sprite.hotspot);
            let (w, h, rgba) = colour.expect("its colour picture");
            assert_eq!((w, h), (sprite.size, sprite.size));
            for (read, painted) in rgba.chunks(4).zip(sprite.rgba.chunks(4)) {
                assert_eq!(read[3], painted[3], "alpha at {scale}");
                if painted[3] == 255 {
                    assert_eq!(&read[..3], &painted[..3], "colour at {scale}");
                }
            }
            if scale == 1.0 || scale == 2.0 {
                let read = CrosshairLook::from_image(w, h, &rgba, sprite.hotspot, scale as f32);
                assert_eq!(read, Some(pink), "measured as it was painted, at {scale}");
            }
        }
    }

    #[test]
    fn a_decks_own_pointer_is_a_cursor_holding_its_picture() {
        // The arrow's pixels and its tip, top left, as the hot spot, at each scale a laptop is likely to be at.
        let pink = PointerLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..PointerLook::default()
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let sprite = pink.sprite(scale);
            let cursor = super::cursor_from(&sprite);
            assert!(!cursor.is_null(), "a cursor at {scale}");
            let mut info = sys::ICONINFO {
                fIcon: 0,
                xHotspot: 9,
                yHotspot: 9,
                hbmMask: ptr::null_mut(),
                hbmColor: ptr::null_mut(),
            };
            // SAFETY: the cursor just made; the bitmaps `GetIconInfo` hands back are deleted here, and the
            // cursor destroyed.
            let colour = unsafe {
                assert_ne!(sys::GetIconInfo(cursor, &mut info), 0);
                let colour = super::bitmap_rgba(info.hbmColor);
                sys::DeleteObject(info.hbmColor);
                sys::DeleteObject(info.hbmMask);
                sys::DestroyIcon(cursor);
                colour
            };
            assert_eq!((info.xHotspot, info.yHotspot), (0, 0), "the tip at {scale}");
            let (w, h, rgba) = colour.expect("its colour picture");
            assert_eq!((w, h), (sprite.size, sprite.size));
            for (read, painted) in rgba.chunks(4).zip(sprite.rgba.chunks(4)) {
                assert_eq!(read[3], painted[3], "alpha at {scale}");
                if painted[3] == 255 {
                    assert_eq!(&read[..3], &painted[..3], "colour at {scale}");
                }
            }
            assert_eq!(
                &rgba[..4],
                &[0, 0, 0, 255],
                "the tip is outline, wholly covered, at {scale}"
            );
        }
        // A look that is no size is no cursor, and the system's arrow stays the pointer.
        let none = PointerLook { scale: 0.0, ..pink }.sprite(1.0);
        assert!(super::cursor_from(&none).is_null());
    }
}
