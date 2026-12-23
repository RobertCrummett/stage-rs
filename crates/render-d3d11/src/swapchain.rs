//! Presenting to a window.
//!
//! The one part of this backend that cannot be tested headlessly, which is why
//! it came last: a swapchain needs an `HWND`, an `HWND` needs a window class
//! and a message pump, and none of that belongs inside a unit test. Everything
//! underneath it — the device, the vtables, the fills, the images, the
//! agreement with the software renderer — was proved without one.
//!
//! What *is* testable here is everything up to the flip: a window can be
//! created hidden, a swapchain made on it, a frame drawn and resolved into the
//! back buffer, and those pixels read back and checked. Only the flip itself is
//! taken on trust, and a flip that fails returns an `HRESULT` rather than
//! lying.
//!
//! Design: `docs/architecture/render-d3d11.md`

use crate::com::{ComPtr, E_POINTER, Error, Result, check};
use crate::device::{Device, DeviceError, DeviceResult, Kept, RenderTarget, Timer};
use crate::sys;
use std::ffi::c_void;
use std::ptr;

/// A window's handle as a value that can cross to another thread.
///
/// `stage_platform::Window` is deliberately not `Send`: it owns a message
/// queue that belongs to the thread that made it. Its *handle* is an integer
/// the system validates on every use, and that is all a swapchain needs. See
/// [`Presenter::for_detached`] for why holding one past the window's life is
/// a failure and not a fault.
#[derive(Clone, Copy, Debug)]
pub struct DetachedWindow(usize);

impl DetachedWindow {
    /// The handle of a live window.
    #[must_use]
    pub fn of(window: &stage_platform::Window) -> Self {
        Self(window.raw_handle() as usize)
    }

    /// The handle of a child surface made for a swapchain
    /// (`stage_platform::Window::gpu_surface`), which is where a presentation
    /// puts one: a surface the frame loop can destroy without destroying the
    /// window, should the driver behind it stop answering.
    #[must_use]
    pub fn of_surface(surface: &stage_platform::GpuSurface) -> Self {
        Self(surface.raw_handle() as usize)
    }
}

/// A device that presents to a window.
///
/// Owns the swapchain rather than the other way round, because the device is
/// the longer-lived thing: a window can be resized, and eventually closed and
/// reopened, without the textures and shaders being rebuilt.
pub struct Presenter {
    device: Device,
    swapchain: ComPtr<sys::IDXGISwapChain>,
    /// The offscreen target frames are drawn into and resolved from.
    ///
    /// Separate from the back buffer because this backend renders multisampled
    /// and the flip model requires a single-sample back buffer. The resolve is
    /// where those meet, and it is the same resolve `Device::read_back` uses.
    target: RenderTarget,
    width: u32,
    height: u32,
    /// See [`Presenter::association_error`].
    association: Option<Error>,
    /// See [`Presenter::latency_error`].
    latency: Option<Error>,
    /// The frame [`Presenter::keep`] kept, if one is kept at this size.
    kept: Option<Kept>,
    /// The card's own clock on each frame, when asked for
    /// ([`Presenter::time_frames`]).
    stopwatch: Option<Stopwatch>,
    /// A single-sample target of the same size, for a frame that does not
    /// need multisampling: see [`Surface`]. Made the first time one is drawn.
    plain: Option<RenderTarget>,
    /// Which of the two the frame being drawn is in.
    surface: Surface,
    /// The colour [`Presenter::clear`] asked for, not yet laid down: a frame
    /// is cleared in whichever target it turns out to be drawn in.
    pending: Option<[f32; 4]>,
}

/// Where the frame being drawn is.
///
/// **Multisampled only when something in it needs to be.** A frame begins in
/// neither, and a list that comes out the same either way
/// ([`crate::needs_multisampling`]) -- a film filling the screen -- is drawn
/// into the plain target and copied to the back buffer. The first list that
/// does need samples moves the frame across: the multisampled target is
/// cleared, what the plain one holds is drawn into it as one opaque quad,
/// and the frame carries on there, exactly as it would have begun. So a
/// slide of words costs what it did, and a film costs one pass where it cost
/// eight samples a pixel, their clear and their resolve.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surface {
    /// Nothing drawn yet.
    Neither,
    /// In [`Presenter::plain`].
    Plain,
    /// In [`Presenter::target`].
    Multisampled,
}

/// Which present the display showed last, and when: `GetFrameStatistics`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The present, counted as [`Presenter::presents`] counts them.
    pub present: u32,
    /// The vertical blank it went up at, counted by the display.
    pub refresh: u32,
    /// The vertical blank the figures were sampled at.
    pub sampled: u32,
    /// `QueryPerformanceCounter` at that sampling.
    pub counter: i64,
}

/// GPU timestamps around every frame, read back a few frames later so that
/// reading them never makes a frame wait for the card.
struct Stopwatch {
    timers: Vec<Timer>,
    /// The timer of the frame being drawn, once something has been drawn.
    open: Option<usize>,
    /// Frames ended and not yet answered, oldest first.
    waiting: std::collections::VecDeque<usize>,
    /// The next timer to use.
    next: usize,
    /// The last answer.
    last: Option<f64>,
}

/// How many frames' timestamps may be in flight at once: more than the
/// frames a swapchain lets wait, so that a timer is never reused before it
/// has answered.
const STOPWATCH_FRAMES: usize = 4;

/// Tells DXGI to leave Alt+Enter alone on `hwnd`.
///
/// `D3D11CreateDeviceAndSwapChain` makes a window association with the
/// default flags on the way out, and the default is that DXGI watches the
/// window's messages and answers Alt+Enter with exclusive fullscreen. That is
/// a mode switch the runtime did not ask for, on a swapchain that on a hybrid
/// laptop belongs to a card with no outputs -- the classic way for a talk to
/// end up on a black screen. Fullscreen is the runtime's (§22), so the
/// association is remade here with [`sys::DXGI_MWA_NO_ALT_ENTER`].
///
/// The factory is reached through the swapchain's `GetParent`, which is the
/// factory that made it: the one whose association is in force. Asking a
/// *new* factory would associate nothing.
///
/// # Safety
///
/// `hwnd` must be the live window the swapchain was created on.
unsafe fn disown_alt_enter(
    swapchain: &ComPtr<sys::IDXGISwapChain>,
    hwnd: *mut c_void,
) -> Result<()> {
    let raw = swapchain.as_raw();
    let mut factory: *mut c_void = ptr::null_mut();
    // A local for the same reason `back_buffer` has one: a pointer to a
    // `const` points at a temporary.
    let iid = sys::IID_IDXGIFACTORY;
    // SAFETY: `raw` is a live swapchain the caller owns; `iid` names the
    // DXGI 1.0 factory, which every swapchain's parent is; `factory` is a live
    // out-parameter the call fills or leaves null.
    let hr = unsafe {
        let f = (*(*raw).vtable).GetParent;
        f(raw, &raw const iid, &raw mut factory)
    };
    check("IDXGISwapChain::GetParent (IDXGIFactory)", hr)?;
    // SAFETY: the call succeeded, so `factory` holds a reference this takes,
    // of the type `iid` named.
    let factory = unsafe { ComPtr::<sys::IDXGIFactory>::from_raw(factory.cast()) }
        .ok_or_else(|| Error::new("IDXGISwapChain::GetParent (IDXGIFactory)", E_POINTER))?;
    let raw = factory.as_raw();
    // SAFETY: `raw` is the live factory just obtained, and the caller
    // guarantees the window.
    let hr = unsafe {
        let f = (*(*raw).vtable).MakeWindowAssociation;
        f(raw, hwnd, sys::DXGI_MWA_NO_ALT_ENTER)
    };
    check("IDXGIFactory::MakeWindowAssociation", hr)
}

impl Presenter {
    /// Creates a device and a swapchain on a window.
    ///
    /// Safe, and carries the same contract `stage_platform::Surface::new` has
    /// carried all along: **the window must outlive the presenter**. Taking a
    /// `&Window` rather than a raw handle is as far as the type system reaches
    /// here — binding the lifetime instead was tried and is wrong, because a
    /// frame loop needs `&mut window` to poll events while the swapchain lives,
    /// so a shared borrow held for the presenter's life makes the loop
    /// impossible to write.
    ///
    /// What keeps it true in practice is declaration order: a window declared
    /// before a renderer is dropped after it.
    pub fn for_window(
        window: &stage_platform::Window,
        width: u32,
        height: u32,
        adapter: Option<&str>,
    ) -> DeviceResult<Self> {
        // The door the tests use, so it asks first whether the driver answers
        // at all -- on a thread that can be abandoned -- rather than commit
        // this thread to a call that may never return. A presentation does not
        // come through here: `stage_runtime::guard` creates its presenter on
        // the worker it is prepared to walk away from.
        if !crate::device::driver_answers(crate::device::PROBE_WITHIN) {
            return Err(DeviceError::NotAnswering { within: crate::device::PROBE_WITHIN });
        }
        // SAFETY: `window` is a live `Window`; the contract above is what
        // carries its handle past the end of this borrow, and is the same one
        // `Surface` relies on.
        unsafe { Self::new(window.raw_handle(), width, height, adapter) }
    }

    /// Creates a device and a swapchain for a window whose handle has been
    /// carried to another thread.
    ///
    /// The safe door for a renderer running on its own thread
    /// (`stage_runtime::guard`), which cannot hold a `&Window` -- a window is
    /// not `Send` -- and whose crate forbids `unsafe`. What makes this sound
    /// without the borrow is what happens when the contract on
    /// [`Presenter::new`] is broken: a DXGI call on a destroyed window fails
    /// with an error rather than touching freed memory, because the window
    /// handle is an index the system validates, not a pointer this code
    /// dereferences. A presenter that outlives its window can therefore only
    /// *fail*, and a caller on another thread gets that failure as a reply.
    pub fn for_detached(
        window: DetachedWindow,
        width: u32,
        height: u32,
        adapter: Option<&str>,
    ) -> DeviceResult<Self> {
        // SAFETY: see above -- the handle is validated by every call that takes
        // it, so the only consequence of the window being gone is an error.
        unsafe { Self::new(window.0 as *mut c_void, width, height, adapter) }
    }

    /// Creates a device and a swapchain on a raw window handle.
    ///
    /// Tries the flip model first and falls back to the older blt model, so a
    /// machine that predates flip presents rather than refusing. Which one was
    /// obtained is not reported, because nothing above here can act on it:
    /// ADR-0004 wants flip for tear-free vsync, and blt still presents.
    ///
    /// `adapter` is the `--adapter` override; `None` takes the card
    /// [`crate::adapter::preference`] chooses, which is the one a presentation
    /// should be on.
    ///
    /// # Safety
    ///
    /// `hwnd` must be a valid window handle that outlives the returned
    /// `Presenter`.
    pub unsafe fn new(
        hwnd: *mut c_void,
        width: u32,
        height: u32,
        adapter: Option<&str>,
    ) -> DeviceResult<Self> {
        for effect in [sys::DXGI_SWAP_EFFECT_FLIP_DISCARD, sys::DXGI_SWAP_EFFECT_DISCARD] {
            // SAFETY: the caller guarantees the window handle.
            match unsafe { Self::with_effect(hwnd, width, height, effect, adapter) } {
                Ok(presenter) => return Ok(presenter),
                // A vtable fault is this crate's, and trying a different swap
                // effect cannot help; reporting the second failure would name
                // the wrong cause.
                Err(error @ DeviceError::Vtable { .. }) => return Err(error),
                // Nor can a different swap effect conjure up a card the machine
                // does not have.
                Err(error @ DeviceError::NoSuchAdapter { .. }) => return Err(error),
                Err(error) if effect == sys::DXGI_SWAP_EFFECT_DISCARD => return Err(error),
                Err(_) => {}
            }
        }
        unreachable!("the loop returns on its last iteration either way")
    }

    /// Creates a device and a swapchain with one particular swap effect.
    ///
    /// [`Presenter::new`] is what a presentation uses; this is for an
    /// experiment that needs to compare the flip and blt models on one machine
    /// (`examples/present_probe.rs`), which is how a driver that wedges in one
    /// of them and not the other gets found.
    ///
    /// # Safety
    ///
    /// As [`Presenter::new`].
    pub unsafe fn with_effect(
        hwnd: *mut c_void,
        width: u32,
        height: u32,
        effect: u32,
        adapter: Option<&str>,
    ) -> DeviceResult<Self> {
        let desc = sys::DXGI_SWAP_CHAIN_DESC {
            BufferDesc: sys::DXGI_MODE_DESC {
                Width: width.max(1),
                Height: height.max(1),
                // Zeroes leave the refresh rate to the output, which is what a
                // windowed swapchain wants: naming one here is how an
                // application ends up asking a 144 Hz display for 60.
                RefreshRate: sys::DXGI_RATIONAL { Numerator: 0, Denominator: 1 },
                Format: sys::DXGI_FORMAT_R8G8B8A8_UNORM,
                ScanlineOrdering: 0,
                Scaling: 0,
            },
            // One sample on the back buffer. The frame is drawn multisampled
            // into `target` and resolved into this; the flip model requires it,
            // and it is the right shape regardless.
            SampleDesc: sys::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: sys::DXGI_USAGE_RENDER_TARGET_OUTPUT,
            // Two, which the flip model requires and the blt model is happy
            // with.
            BufferCount: 2,
            OutputWindow: hwnd,
            Windowed: 1,
            SwapEffect: effect,
            Flags: 0,
        };

        let (device, swapchain) = Device::with_swapchain(&desc, adapter)?;
        // SAFETY: `hwnd` is the window the swapchain was just made on, which
        // the caller guarantees is live.
        let association = unsafe { disown_alt_enter(&swapchain, hwnd) }.err();
        // One frame waiting for the display, not DXGI's three: see
        // `Device::queue_at_most`. A refusal leaves the default, which still
        // presents, and is kept to be asked about rather than failing a talk.
        let latency = device.queue_at_most(1).err();
        let target =
            device.render_target(width.max(1), height.max(1)).map_err(DeviceError::Unavailable)?;
        Ok(Self {
            device,
            swapchain,
            target,
            width: width.max(1),
            height: height.max(1),
            association,
            latency,
            kept: None,
            stopwatch: None,
            plain: None,
            surface: Surface::Neither,
            pending: None,
        })
    }

    /// Whether the frame drawn so far is in the multisampled target -- false
    /// for one drawn without it, which is what a film filling the screen is.
    #[must_use]
    pub fn multisampled(&self) -> bool {
        self.surface == Surface::Multisampled
    }

    /// Moves the frame into the multisampled target, if it is not there yet.
    fn multisample(&mut self) -> Result<()> {
        match self.surface {
            Surface::Multisampled => {}
            Surface::Neither => {
                self.device.clear(&self.target, self.pending.take().unwrap_or([0.0; 4]));
            }
            Surface::Plain => {
                // Cleared to nothing and the plain frame drawn over it as one
                // quad, as an opacity layer is composited: every sample of a
                // pixel is then the plain pixel, so it resolves to exactly
                // that.
                self.device.clear(&self.target, [0.0; 4]);
                if let Some(plain) = &self.plain {
                    self.device.composite_layer(&self.target, plain, 1.0)?;
                }
            }
        }
        self.surface = Surface::Multisampled;
        Ok(())
    }

    /// The plain target, made at this size if it is not, and the frame begun
    /// in it if it has not been.
    fn plain(&mut self) -> Result<&RenderTarget> {
        if self.plain.as_ref().is_none_or(|plain| plain.size() != self.target.size()) {
            let (width, height) = self.target.size();
            self.plain = Some(self.device.render_target_with(width, height, 1)?);
        }
        let plain = self.plain.as_ref().expect("made above");
        if self.surface == Surface::Neither {
            self.device.clear(plain, self.pending.take().unwrap_or([0.0; 4]));
            self.surface = Surface::Plain;
        }
        Ok(plain)
    }

    /// Where the frame is, for whatever has to read it now: the plain target
    /// if it was drawn there, otherwise the multisampled one, cleared if
    /// nothing was drawn.
    fn finished(&mut self) -> Result<&RenderTarget> {
        if self.surface == Surface::Neither {
            self.multisample()?;
        }
        Ok(match (&self.surface, &self.plain) {
            (Surface::Plain, Some(plain)) => plain,
            _ => &self.target,
        })
    }

    /// Times every frame on the card from now on, from its first draw to the
    /// end of its resolve: [`Presenter::frame_time`]. For a measurement --
    /// a presentation that is not being measured asks the card nothing.
    pub fn time_frames(&mut self) -> Result<()> {
        if self.stopwatch.is_some() {
            return Ok(());
        }
        let timers =
            (0..STOPWATCH_FRAMES).map(|_| self.device.timer()).collect::<Result<Vec<_>>>()?;
        self.stopwatch = Some(Stopwatch {
            timers,
            open: None,
            waiting: std::collections::VecDeque::new(),
            next: 0,
            last: None,
        });
        Ok(())
    }

    /// How long the card spent on the most recent frame it has answered for,
    /// in milliseconds, when [`Presenter::time_frames`] asked it to keep
    /// count. A frame or two behind the one just presented.
    #[must_use]
    pub fn frame_time(&self) -> Option<f64> {
        self.stopwatch.as_ref().and_then(|watch| watch.last)
    }

    /// Starts timing a frame at its first draw, when frames are timed.
    fn open_frame(&mut self) {
        let Some(watch) = &mut self.stopwatch else { return };
        if watch.open.is_some() || watch.waiting.len() >= watch.timers.len() {
            return;
        }
        let at = watch.next;
        watch.next = (watch.next + 1) % watch.timers.len();
        self.device.begin_timing(&watch.timers[at]);
        watch.open = Some(at);
    }

    /// Ends the frame's timing, and takes whatever earlier frames have
    /// answered.
    fn close_frame(&mut self) {
        let Some(watch) = &mut self.stopwatch else { return };
        if let Some(at) = watch.open.take() {
            self.device.end_timing(&watch.timers[at]);
            watch.waiting.push_back(at);
        }
        while let Some(&oldest) = watch.waiting.front() {
            match self.device.poll_timing(&watch.timers[oldest]) {
                Ok(None) => break,
                Ok(Some(ms)) => {
                    watch.last = ms.or(watch.last);
                    watch.waiting.pop_front();
                }
                Err(_) => {
                    watch.waiting.pop_front();
                }
            }
        }
    }

    /// Which present the display showed most recently, and at which vertical
    /// blank -- `None` before the first, or when the display cannot say (a
    /// window moved between displays, a mode change).
    #[must_use]
    pub fn shown(&self) -> Option<Shown> {
        let raw = self.swapchain.as_raw();
        let mut stats = sys::DXGI_FRAME_STATISTICS::default();
        // SAFETY: `raw` is a live swapchain this owns; `stats` is a live local
        // of the layout the header gives (held by `sys`'s tests).
        let hr = unsafe {
            let f = (*(*raw).vtable).GetFrameStatistics;
            f(raw, &raw mut stats)
        };
        (hr >= 0 && stats.PresentCount != 0).then_some(Shown {
            present: stats.PresentCount,
            refresh: stats.PresentRefreshCount,
            sampled: stats.SyncRefreshCount,
            counter: stats.SyncQPCTime,
        })
    }

    /// How many times this swapchain has presented, as [`Shown::present`]
    /// counts them.
    #[must_use]
    pub fn presents(&self) -> Option<u32> {
        let raw = self.swapchain.as_raw();
        let mut count = 0u32;
        // SAFETY: `raw` is a live swapchain this owns; `count` is a live local.
        let hr = unsafe {
            let f = (*(*raw).vtable).GetLastPresentCount;
            f(raw, &raw mut count)
        };
        (hr >= 0).then_some(count)
    }

    /// Why DXGI is still watching the window for Alt+Enter, if it is.
    ///
    /// `None` is the answer on every machine this has run on, and is what the
    /// window test asserts. `Some` means the factory could not be reached or
    /// refused the association: the swapchain presents regardless, and the
    /// runtime's own fullscreen still works, but Alt+Enter would also reach
    /// DXGI -- which on a hybrid laptop is the thing being prevented.
    #[must_use]
    pub fn association_error(&self) -> Option<&Error> {
        self.association.as_ref()
    }

    /// Why more than one frame may still wait for the display, if it may.
    ///
    /// `None` on every machine this has run on, which the window test asserts.
    /// `Some` means the device would not take the limit: the swapchain presents
    /// regardless, with DXGI's default of three, and the cross a joined plot
    /// draws at the pointer's place trails the pointer by that much more.
    #[must_use]
    pub fn latency_error(&self) -> Option<&Error> {
        self.latency.as_ref()
    }

    /// The device, for recording and drawing into [`Presenter::target`].
    pub fn device_mut(&mut self) -> &mut Device {
        &mut self.device
    }

    /// The device, borrowed. For asking it what it is holding.
    #[must_use]
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The offscreen target a frame is drawn into.
    pub fn target(&self) -> &RenderTarget {
        &self.target
    }

    /// The current back-buffer size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Fills the offscreen target with one colour.
    ///
    /// The device and the target are two fields of this struct, so these
    /// forward rather than making a caller borrow both — which it could not do,
    /// since it would be borrowing the whole `Presenter` twice. Inside a method
    /// the borrow checker sees the fields as disjoint, which is the whole
    /// reason these exist.
    pub fn clear(&mut self, colour: [f32; 4]) {
        self.open_frame();
        // Laid down when the frame's first list says which target it is in.
        self.surface = Surface::Neither;
        self.pending = Some(colour);
    }

    /// Copies the offscreen target back to the CPU as tightly packed RGBA.
    ///
    /// For tests and comparison, not for presenting: [`Presenter::present`]
    /// never reads a frame back.
    pub fn read_back(&mut self) -> Result<Vec<u8>> {
        // Where the frame is, which is not necessarily the multisampled
        // target; `Device::read_back` resolves or copies as the target needs.
        // Taken out and put back so that the device and the target are not
        // borrowed together.
        self.finished()?;
        let plain = self.surface == Surface::Plain;
        match (plain, &self.plain) {
            (true, Some(target)) => self.device.read_back(target),
            _ => self.device.read_back(&self.target),
        }
    }

    /// Executes a recorded list into the offscreen target.
    pub fn execute(
        &mut self,
        list: &stage_render::RenderList<'_>,
        frame: &stage_render::scene_render::Frame<'_>,
    ) -> Result<crate::Executed> {
        self.open_frame();
        let plain = self.surface != Surface::Multisampled
            && !crate::needs_multisampling(list, frame, self.target.size());
        if plain && self.plain().is_ok() {
            let target = self.plain.as_ref().expect("made by `plain`");
            return crate::execute(&mut self.device, target, list, frame);
        }
        self.multisample()?;
        crate::execute(&mut self.device, &self.target, list, frame)
    }

    /// Keeps the frame drawn so far, for a later frame to begin from
    /// ([`Presenter::resume`]) instead of drawing it all again.
    ///
    /// Made the first time and kept while the size holds; see
    /// [`crate::device::Kept`] for what it is for.
    pub fn keep(&mut self) -> Result<()> {
        let kept = match self.kept.take() {
            Some(kept) if kept.size() == self.target.size() => kept,
            _ => self.device.kept_for(&self.target)?,
        };
        self.finished()?;
        let done = match (self.surface, &self.plain) {
            (Surface::Plain, Some(plain)) => self.device.keep(plain, &kept),
            _ => self.device.keep(&self.target, &kept),
        };
        // Held only once it holds this frame: a keep that failed half way
        // must not leave a later frame beginning from whatever was there.
        if done.is_ok() {
            self.kept = Some(kept);
        }
        done
    }

    /// Begins a frame from what [`Presenter::keep`] kept, in place of a clear
    /// and the draws that made it; `false`, having done nothing, when nothing
    /// is kept at this size.
    pub fn resume(&mut self) -> Result<bool> {
        if self.kept.is_none() {
            return Ok(false);
        }
        self.open_frame();
        let Some(kept) = &self.kept else { return Ok(false) };
        // The kept frame is the clear, and what is drawn over it -- crosses,
        // the light -- has edges: the multisampled target.
        self.device.resume(&self.target, kept)?;
        self.surface = Surface::Multisampled;
        self.pending = None;
        Ok(true)
    }

    /// Resolves the frame into the back buffer and flips it to the window.
    ///
    /// `vsync` waits for the next vertical blank, which is what §30's "smooth
    /// camera movement" actually requires — a frame presented mid-scan tears
    /// however fast it was drawn.
    pub fn present(&mut self, vsync: bool) -> Result<()> {
        self.present_after(u32::from(vsync))
    }

    /// [`Presenter::present`], shown no sooner than `refreshes` vertical
    /// blanks after the frame before it went up: nought for at once, one for
    /// the next, up to four.
    ///
    /// What keeps a film's pictures on a regular beat when a frame takes
    /// longer than a refresh to draw: asked for two, every picture stays up
    /// for two refreshes however long within that it took, where asked for
    /// one each goes up at whichever blank follows its drawing -- one, two or
    /// three refreshes after the last, as the work happened to fall.
    pub fn present_after(&mut self, refreshes: u32) -> Result<()> {
        let back = self.back_buffer()?;
        self.finished()?;
        // Resolved from the multisampled target, or copied from the plain one
        // -- `resolve_into` does whichever the target needs. Anything queued
        // lands first, for the same reason `Device::read_back` flushes: a
        // caller that had to remember would eventually not.
        //
        // The frame stays where it is: read back after the present, it is
        // this frame, and a next one not cleared first is drawn over it.
        match (self.surface, &self.plain) {
            (Surface::Plain, Some(plain)) => {
                self.device.flush(plain)?;
                self.device.resolve_into(plain, back.as_raw())?;
            }
            _ => {
                self.device.flush(&self.target)?;
                self.device.resolve_into(&self.target, back.as_raw())?;
            }
        }
        self.close_frame();

        let raw = self.swapchain.as_raw();
        // SAFETY: `raw` is a live swapchain this owns. The sync interval is
        // between nought (at once) and four, which is DXGI's range.
        let hr = unsafe {
            let f = (*(*raw).vtable).Present;
            f(raw, refreshes.min(4), 0)
        };
        // The frame is the driver's now, so the next one can start the vertex
        // buffer over: see `Device::make_room`.
        self.device.frame_submitted();
        check("IDXGISwapChain::Present", hr)
    }

    /// Resizes the back buffers and the offscreen target.
    ///
    /// Cheap to call every frame with the window's current size: a resize that
    /// is not one does nothing, which is what lets a caller pass the client
    /// size rather than tracking whether a resize event has been seen. That is
    /// the same shape `stage_platform::Surface::resize` has, deliberately.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        if width == self.width && height == self.height {
            return Ok(());
        }
        // The new target *first*, while the old one and the old back buffers
        // still agree with each other. Two things can fail here and the order
        // decides what state a failure leaves behind: resizing the buffers and
        // then failing to make a target left the swapchain at the new size and
        // the target at the old, and the next present resolved one into the
        // other -- `ResolveSubresource` returns nothing for a size mismatch,
        // so the symptom was a window that stopped changing. This way a
        // failure at either step leaves both exactly as they were, and
        // `size()` keeps saying so, which is what makes the frame loop try
        // again next frame rather than believe the resize took.
        let target = self.device.render_target(width, height)?;
        // Every reference to a back buffer must be gone before this call, or it
        // fails with `DXGI_ERROR_INVALID_CALL`. Nothing holds one: the buffer
        // is fetched per present and dropped at the end of it.
        let raw = self.swapchain.as_raw();
        // SAFETY: `raw` is a live swapchain this owns; zeroes for count, format
        // and flags mean "keep what you had".
        let hr = unsafe {
            let f = (*(*raw).vtable).ResizeBuffers;
            f(raw, 0, width, height, 0, 0)
        };
        check("IDXGISwapChain::ResizeBuffers", hr)?;

        self.target = target;
        self.plain = None;
        self.surface = Surface::Neither;
        self.width = width;
        self.height = height;
        // The pool's spare layers are the old size and will not be asked for
        // again. Dropped now rather than on the next layer, because a deck
        // that opens no more layers would otherwise carry them for the rest
        // of the talk; see `Device::release_layers`.
        self.device.release_layers();
        // And a kept frame of the old size is of no use to a frame of this one.
        self.kept = None;
        Ok(())
    }

    /// The back buffer, as a texture.
    ///
    /// Fetched per present rather than held. Holding one would be faster by a
    /// call and would make [`Presenter::resize`] fail, because `ResizeBuffers`
    /// requires every reference to be released first.
    fn back_buffer(&self) -> Result<ComPtr<sys::ID3D11Texture2D>> {
        let raw = self.swapchain.as_raw();
        let mut buffer: *mut c_void = ptr::null_mut();
        // A local, because a `const` is a value rather than a place: taking a
        // pointer to one points at a temporary that is gone by the call.
        let iid = sys::IID_ID3D11TEXTURE2D;
        // SAFETY: `raw` is a live swapchain this owns; buffer zero is the one
        // every swap effect has; the interface id is `ID3D11Texture2D`'s, which
        // is what a D3D11 back buffer supports.
        let hr = unsafe {
            let f = (*(*raw).vtable).GetBuffer;
            f(raw, 0, &raw const iid, &raw mut buffer)
        };
        check("IDXGISwapChain::GetBuffer", hr)?;
        // SAFETY: the call succeeded, so `buffer` holds a reference this takes,
        // and it asked for `ID3D11Texture2D` specifically.
        unsafe { ComPtr::from_raw(buffer.cast::<sys::ID3D11Texture2D>()) }
            .ok_or_else(|| Error::new("IDXGISwapChain::GetBuffer", E_POINTER))
    }
}
