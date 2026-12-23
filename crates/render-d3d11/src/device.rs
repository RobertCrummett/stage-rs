//! Creating a device, and proving the vtables are right.
//!
//! A device, the adapter it runs on, an offscreen render target, the pipeline
//! state a fill needs, the upload cache, and a way to get pixels back to the
//! CPU. [`crate::execute`] is what drives it; [`crate::adapter`] is what
//! chooses the card it drives.
//!
//! Design: `docs/architecture/render-d3d11.md`

use crate::adapter::{self, Adapter};
use crate::com::{ComPtr, E_INVALIDARG, E_POINTER, Error, Result, check};
use crate::pipeline::{Pipeline, Vertex};
use crate::sys;
use stage_core::{Contour, FillRule};
use stage_render::TextureId;
use std::collections::HashMap;
use std::fmt::{self, Display};
use std::ptr;

/// Why a device could not be had.
///
/// Two genuinely different things, and **conflating them hid a real defect
/// once**. A deliberately mis-transcribed vtable was caught by the self-test
/// exactly as designed, and the test suite reported five passes: the harness
/// could not tell "this machine has no GPU" from "this crate's vtable is
/// wrong", so it skipped. A skip prints nothing an eye catches.
///
/// The same split as `stage_testkit::figure`: an absent *environment*
/// is a skip, and an absent *thing that should be there* is a failure.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DeviceError {
    /// D3D11 could not create a device at all: no adapter, no runtime, a
    /// Windows too old, a container without the graphics stack.
    ///
    /// A fact about the machine, and the **only** reason a caller may skip.
    Unavailable(Error),
    /// A device was created and then failed its vtable self-test.
    ///
    /// Never an environment problem. It means the transcription in
    /// [`crate::sys`] does not match the driver's table, and every call through
    /// it is landing on the wrong function. A caller must **not** treat this as
    /// a reason to skip, retry, or fall back to another driver — the other
    /// driver has the same table.
    Vtable {
        /// What the device said at creation.
        expected: u32,
        /// What calling through the transcribed slot returned.
        reported: u32,
    },
    /// The driver did not answer a device creation within a bounded wait.
    ///
    /// Not a refusal -- a silence. A jammed display driver blocks device
    /// creation for every process until a reboot, and a thread that asked is
    /// never coming back; this is what a *bounded* caller gets instead of
    /// joining it. See [`driver_answers`].
    NotAnswering {
        /// How long was waited.
        within: std::time::Duration,
    },
    /// A named adapter has no supported path to the screen on this machine.
    ///
    /// Refused before a swapchain is made, because making one is not an
    /// error -- it is a swapchain whose every present takes two seconds and
    /// whose device, once its process ends, may never be created again until
    /// a reboot. See [`Adapter::presentable`].
    NotPresentable {
        /// The whole sentence, from [`Adapter::why_not_presentable`].
        why: String,
    },
    /// A caller named an adapter this machine does not have.
    ///
    /// A third thing again, and worth keeping separate from the two above: the
    /// graphics stack is fine and this crate is fine, and what is wrong is the
    /// request. Presenting on a different card than the one that was asked for
    /// would be answering a question with a lie, so this is an error — and
    /// falling back to the software renderer, which is what a caller does with
    /// it, is the honest outcome.
    NoSuchAdapter {
        /// What was asked for.
        wanted: String,
        /// What the machine has, in DXGI's order.
        available: Vec<String>,
    },
}

impl Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(error) => write!(f, "no D3D11 device: {error}"),
            Self::NotAnswering { within } => {
                write!(f, "the Direct3D driver did not answer within {} s", within.as_secs())
            }
            Self::NotPresentable { why } => f.write_str(why),
            Self::NoSuchAdapter { wanted, available } => {
                write!(f, "no adapter matches {wanted:?}. This machine has: ")?;
                if available.is_empty() {
                    return write!(f, "none");
                }
                for (index, name) in available.iter().enumerate() {
                    if index > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{index} {name}")?;
                }
                Ok(())
            }
            Self::Vtable { expected, reported } => write!(
                f,
                "vtable self-test failed: D3D11CreateDevice granted feature level {expected:#06x} \
                 but ID3D11Device::GetFeatureLevel returned {reported:#06x}. That is not a driver \
                 fault -- it means a slot in ID3D11DeviceVtbl is missing, extra or out of order \
                 above slot 38, so the call landed on a different function. See \
                 docs/architecture/render-d3d11.md."
            ),
        }
    }
}

impl std::error::Error for DeviceError {}

/// A device result.
pub type DeviceResult<T> = std::result::Result<T, DeviceError>;

/// Which rasterizer a device is running on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Driver {
    /// The display adapter.
    Hardware,
    /// Microsoft's software rasterizer, when there is no usable GPU.
    ///
    /// Still D3D11, and still exercises every line of this crate — which is why
    /// a machine without a GPU tests the plumbing rather than skipping it. It
    /// is not a *renderer* the project would ship on: it would be slower than
    /// this project's own rasterizer, which at least knows what it is drawing.
    Warp,
}

/// A D3D11 device and its immediate context.
pub struct Device {
    device: ComPtr<sys::ID3D11Device>,
    context: ComPtr<sys::ID3D11DeviceContext>,
    feature_level: u32,
    driver: Driver,
    /// The adapter this device turned out to be on.
    ///
    /// Read back off the device rather than remembered from the request, so it
    /// is evidence rather than a claim — the two disagreeing is exactly the
    /// failure this crate now guards against. `None` when the device does not
    /// expose DXGI at all, which a software rasterizer legitimately may.
    adapter: Option<Adapter>,
    /// Built on first use rather than at creation, so that a caller who only
    /// wants to know whether a GPU exists does not pay for shader compilation.
    pipeline: Option<Pipeline>,
    /// Uploaded image levels. See [`Uploads`].
    uploads: Uploads,
    /// Fills queued but not yet submitted. See [`Device::flush`].
    pending: Vec<Vertex>,
    /// What to do with each range of [`Device::pending`].
    queued: Vec<Queued>,
    /// The last stroke's stamps, kept so that the next is written over them
    /// rather than allocated afresh: `crate::execute` takes them for a list
    /// and puts them back. See `stage_core::stroke::Stamps`.
    pub(crate) stamps: stage_core::stroke::Stamps,
    /// Large shapes drawn before, kept to be drawn again without being made
    /// again: see `crate::tessellations`. Taken by `crate::execute` like
    /// [`Device::stamps`].
    pub(crate) tessellations: crate::tessellations::Tessellations,
    /// One dynamic vertex buffer, reused. See [`Device::flush`].
    buffer: Option<ComPtr<sys::ID3D11Buffer>>,
    /// How many vertices [`Device::buffer`] can hold.
    capacity: usize,
    /// How many vertices at the front of [`Device::buffer`] the frame has
    /// written so far. The next run goes after them: see [`Device::make_room`].
    written: usize,
    /// How many vertices the frame has written in all, in this buffer and in
    /// any it outgrew: what a buffer has to hold for the next frame to fit.
    frame_vertices: usize,
    /// Buffers the frame has outgrown, kept until it is handed over, because
    /// draws already queued read them.
    outgrown: Vec<ComPtr<sys::ID3D11Buffer>>,
    /// Whether [`Device::buffer`] has not been written yet.
    fresh: bool,
    /// How many times [`Device::buffer`]'s storage has been discarded.
    discards: usize,
    /// Spare targets for opacity layers, kept between frames.
    ///
    /// A full-size multisampled texture is expensive enough that making one per
    /// layer per frame would cost more than the layer does.
    ///
    /// **All of one size**, and that size is whatever the last layer was asked
    /// for. The pool used to keep the first four targets it was ever given and
    /// never look at their size again, so once a window had been four sizes
    /// every layer after that was a fresh allocation — one full-window
    /// multisampled target *per frame* under a drag-resize, which hands the
    /// window a new size each frame. Measured at 180 MB of graphics memory
    /// per sixty resizes, climbing without a plateau. See [`LAYER_POOL`].
    layers: Vec<RenderTarget>,
    /// Why the adapter was left to D3D11, when it was.
    ///
    /// `None` when a card was chosen here, by policy or by name. `Some` means
    /// the null-adapter path — DXGI's first, which ADR-0016 records as the
    /// wrong card on this machine — was the only one left, and says why. A
    /// caller prints it, because a fallback nobody can see is the defect
    /// ADR-0016 exists to stop coming back.
    implicit: Option<String>,
    /// Whether the adapter drives the display the swapchain's window is on.
    ///
    /// `None` for a device with no swapchain, or one whose window was on no
    /// display, or an adapter whose displays could not be read. `Some(false)`
    /// is the one worth saying out loud: every present is then copied to the
    /// card that does drive it, which is the configuration that cost two
    /// seconds a frame on the development machine. The policy chooses so that
    /// this is `Some(true)` whenever it can be; `--adapter` can make it
    /// `Some(false)`, and the overlay says so.
    drives_the_window: Option<bool>,
    /// Which clip is currently written into the depth buffer, if any.
    ///
    /// The *identity* rather than the geometry: a plan borrows a `&Path`, and
    /// comparing paths for equality on every command would be the wrong kind of
    /// expensive. Two commands under the same `ClipId` are under the same clip
    /// by construction.
    ///
    /// **Paired with the target it was written into**, which is not a detail. A
    /// `ClipId` is unique within one recording and not between recordings, and
    /// the depth buffer belongs to a target — so remembering the id alone means
    /// that drawing scene B into a fresh target, where B's first clip happens
    /// to have the same id as A's last, skips laying the clip down and reads
    /// whatever the new depth buffer happened to contain.
    ///
    /// This is the same shape of mistake as the upload cache keyed on
    /// `ResourceId`, and it was found the same way: by a test that finally put
    /// two things through one device in an order that collided.
    ///
    /// A clip is a rectangle laid into depth at zero, with everything outside
    /// it at one; a draw under it tests `EQUAL` against the zero its shader
    /// emits. `None` means the depth buffer says nothing and nothing tests it.
    clip: Option<(u64, stage_render::ClipId)>,
    /// Test-only: answer every request for a layer target with a failure.
    ///
    /// A layer is refused when the card will not make another full-size
    /// multisampled texture, and no test can arrange for a card to be out of
    /// memory. Without a seam, what `execute` does about a refusal is code
    /// that runs only when something has already gone wrong -- the kind that
    /// was wrong for months without anybody being able to see it.
    #[cfg(test)]
    refuse_layers: bool,
}

/// One queued fill: where its two passes live in the pending vertices.
struct Queued {
    stencil: (u32, u32),
    cover: (u32, u32),
    /// How the stencil pass counts; see [`Coverage`].
    rule: Coverage,
    /// Whether the stencil pass tests the depth a clip was written into.
    ///
    /// The *stencil* pass rather than the cover pass, so that no winding
    /// accumulates outside the clip in the first place. Winding that did would
    /// survive a cover pass that zeroed only what it painted, and leak into the
    /// next path.
    clipped: bool,
}

/// Where one fill's vertices are in the pending ones: its stencil fan, then
/// its cover quad.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Written {
    /// The first vertex.
    pub start: usize,
    /// How many of them, from `start`, are the stencil fan.
    pub stencil: usize,
    /// One past the last vertex, which ends the cover quad.
    pub end: usize,
}

/// How a queued fill's stencil pass decides what is inside.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Coverage {
    /// A path under a fill rule: winding, or parity.
    Path(FillRule),
    /// A union of convex pieces, which is what a stroke is. See
    /// [`Pipeline::begin_union`] for why this is not `Path(NonZero)`.
    Union,
}

/// The feature levels this project asks for, best first.
///
/// ADR-0004 targets 11_0; 11_1 is accepted where offered because it is strictly
/// more and costs nothing to take.
const LEVELS: [u32; 2] = [sys::D3D_FEATURE_LEVEL_11_1, sys::D3D_FEATURE_LEVEL_11_0];

/// Which adapters to try, decided before any device is made.
///
/// Pure data, so the decision is testable on a machine with no graphics stack
/// — which is where the decision about a broken graphics stack most needs
/// testing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Plan {
    /// Positions in the enumerated list to try, best first. Empty means go
    /// straight to the implicit choice.
    pub order: Vec<usize>,
    /// The enumeration failure that left the implicit choice as the only one,
    /// when there was one.
    pub implicit: Option<Error>,
}

/// Decides which adapters to try from what enumeration returned.
///
/// The four cases, and why each answers as it does:
///
/// - Enumerated, named: the named one, or [`DeviceError::NoSuchAdapter`]
///   listing what there is.
/// - Enumerated, unnamed: [`adapter::preference_for`]'s order for a window on
///   the display `on`, which is [`adapter::preference`]'s when there is none.
/// - **Not enumerated, named**: the enumeration error, as
///   [`DeviceError::Unavailable`]. Reporting "no adapter matches; this machine
///   has: none" here — which is what an empty default list produced — blames
///   the request for a fault in the machine.
/// - Not enumerated, unnamed: nothing to try, and the error kept as the reason
///   the implicit choice is about to be made, so that it is *said*.
pub(crate) fn plan(
    enumerated: std::result::Result<&[Adapter], &Error>,
    wanted: Option<&str>,
    on: Option<usize>,
) -> DeviceResult<Plan> {
    match (enumerated, wanted) {
        (Ok(listed), Some(wanted)) => {
            let index =
                adapter::find(listed, wanted).ok_or_else(|| DeviceError::NoSuchAdapter {
                    wanted: wanted.to_string(),
                    available: listed.iter().map(ToString::to_string).collect(),
                })?;
            Ok(Plan { order: vec![index], implicit: None })
        }
        (Ok(listed), None) => {
            Ok(Plan { order: adapter::preference_for(listed, on), implicit: None })
        }
        (Err(error), Some(_)) => Err(DeviceError::Unavailable(error.clone())),
        (Err(error), None) => Ok(Plan { order: Vec::new(), implicit: Some(error.clone()) }),
    }
}

/// The adapters as plain data, or none when enumeration failed.
fn described(enumerated: &Result<Vec<(ComPtr<sys::IDXGIAdapter1>, Adapter)>>) -> Vec<Adapter> {
    enumerated
        .as_ref()
        .map(|found| found.iter().map(|(_, described)| described.clone()).collect())
        .unwrap_or_default()
}

/// One sentence saying why the adapter is being left to D3D11.
///
/// Four cases, not three. Enumeration failed; or it worked and nothing it
/// listed would make a device, in which case `first` is what the best of them
/// said; or it worked and listed nothing at all; or — the case this used to get
/// wrong — **it listed adapters and the policy excluded every one of them**.
/// That last one is a real configuration rather than a hypothetical: a
/// display-less card on a machine Windows does not call hybrid is refused by
/// [`adapter::preference_for`] (ADR-0016), and a machine holding only such
/// cards arrives here with a non-empty list and an empty order. "No adapter was
/// enumerated" is then simply false, and false in the direction that sends
/// somebody looking at their drivers rather than at their cables.
///
/// `listed` is what enumeration found and `tried` how many of them the plan
/// actually reached, so the sentence can name each excluded card and say what
/// excluded it.
fn implicit_reason(
    enumeration: Option<&Error>,
    first: Option<&DeviceError>,
    listed: &[Adapter],
    tried: usize,
) -> String {
    match (enumeration, first) {
        (Some(error), _) => format!("adapter enumeration failed: {error}"),
        (None, Some(error)) => format!("no enumerated adapter would make a device: {error}"),
        (None, None) if listed.is_empty() => "no adapter was enumerated".to_string(),
        // Adapters were listed and none was tried, so the policy took them all
        // out. Each one's reason, because "excluded" on its own is not
        // something anybody can act on.
        (None, None) if tried == 0 => {
            let why: Vec<String> = listed
                .iter()
                .map(|adapter| match adapter.why_not_presentable() {
                    Some(reason) => reason,
                    None if adapter.software => format!(
                        "{adapter} is a software rasterizer, which is slower than this project's \
                         own and is never chosen automatically"
                    ),
                    None => format!("{adapter} was excluded by the adapter policy"),
                })
                .collect();
            format!(
                "every adapter this machine lists was excluded by the adapter policy: {}",
                why.join("; ")
            )
        }
        // Adapters were tried and not one of them even produced an error.
        // `on_best_adapter`'s loop records the first failure, so this is not
        // reachable through it; the arm is written out rather than folded into
        // the one above so that a future caller cannot be handed a sentence
        // that is quietly wrong.
        (None, None) => "no enumerated adapter would make a device".to_string(),
    }
}

/// How long the driver gets to answer before it is declared silent.
///
/// The same ten seconds `stage_runtime::guard::CREATE_WITHIN` gives a
/// presentation's device, for the same reason: a cold start can take a second
/// or two, and anything past ten is not slowness.
pub const PROBE_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether the display driver answers at all, decided once per process.
///
/// Creates and drops a device -- and lists the adapters first, since that is a
/// different call into the same driver -- on a thread of its own, and waits
/// `within` for the thread to report. The *outcome* of the creation does not
/// matter here, only that the driver came back: a machine with no adapter
/// answers "no" promptly, and its callers should hear that error rather than
/// this one.
///
/// A thread that never reports is left where it is. In a test binary that is
/// a one-thread husk after the tests finish, which the process handle still
/// signals through, so `cargo test` moves on. That is the whole trade: one
/// husk per binary on a machine whose driver has already stopped, against a
/// test runner nobody can end.
///
/// Cached, so a suite of forty tests asks once.
pub fn driver_answers(within: std::time::Duration) -> bool {
    use std::sync::OnceLock;
    static ANSWERED: OnceLock<bool> = OnceLock::new();
    *ANSWERED.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("stage-gpu-probe".into()).spawn(move || {
            let _ = adapter::adapters_unprobed();
            let _ = Device::create_unprobed();
            let _ = tx.send(());
        });
        spawned.is_ok() && rx.recv_timeout(within).is_ok()
    })
}

impl Device {
    /// Creates a device on the best adapter, falling back to WARP.
    ///
    /// "Best" is [`adapter::preference`], which is a policy with a measurement
    /// behind it (ADR-0016) rather than whichever card DXGI happens to list
    /// first. On a machine with one card the two are the same; on this one they
    /// were not, and the difference was the whole GPU backend running on the
    /// processor's integrated graphics.
    ///
    /// The WARP fallback is deliberate rather than defensive: a machine with no
    /// usable GPU -- a remote session, a VM, a headless runner -- should still
    /// be able to *run the tests* that check this crate's COM transcription,
    /// which is what most of it is. Which one was obtained is
    /// [`Device::driver`], so a caller that must not silently present through a
    /// software rasterizer can ask.
    pub fn new() -> DeviceResult<Self> {
        // Asked of a thread that can be abandoned, before this thread commits
        // itself to a call it could never return from. A presentation goes
        // through `stage_runtime::guard` and never reaches here; this is the
        // door the tests and the headless verbs use, and it must not be able
        // to wedge a test runner on a machine whose driver has stopped.
        if !driver_answers(PROBE_WITHIN) {
            return Err(DeviceError::NotAnswering { within: PROBE_WITHIN });
        }
        Self::create_unprobed()
    }

    /// [`Device::new`] without the probe, for the probe itself and for callers
    /// already on a thread they are prepared to abandon.
    pub(crate) fn create_unprobed() -> DeviceResult<Self> {
        match Self::with_driver_unprobed(Driver::Hardware) {
            Ok(device) => Ok(device),
            // A failed self-test is **not** a reason to try WARP: WARP's vtable
            // is the same table, so the fallback would fail identically and the
            // caller would be handed the second error, about the wrong driver,
            // for a problem in this crate.
            Err(error @ DeviceError::Vtable { .. }) => Err(error),
            // Nor is a request for a card the machine does not have: WARP is
            // not what was asked for either, and would answer wrongly.
            Err(error @ DeviceError::NoSuchAdapter { .. }) => Err(error),
            Err(hardware) => Self::with_driver_unprobed(Driver::Warp).map_err(|warp| match warp {
                // Except these, which are still about the request.
                vtable @ DeviceError::Vtable { .. } => vtable,
                named @ DeviceError::NoSuchAdapter { .. } => named,
                // Never produced below this level -- the probe answers before
                // either driver is tried -- but a silence, if one arrived,
                // would be the thing to report.
                silent @ DeviceError::NotAnswering { .. } => silent,
                unpresentable @ DeviceError::NotPresentable { .. } => unpresentable,
                DeviceError::Unavailable(_) => hardware,
            }),
        }
    }

    /// Creates a device on a named adapter: an index, or part of a name.
    ///
    /// The override behind `--adapter`, for the two cases the policy cannot
    /// know about -- a developer comparing what two cards draw, and a machine
    /// where the automatic choice is wrong for a reason outside this crate.
    ///
    /// No WARP fallback and no falling through to another card. A caller who
    /// named one gets that one, or an error saying what the machine has.
    pub fn with_adapter(wanted: &str) -> DeviceResult<Self> {
        if !driver_answers(PROBE_WITHIN) {
            return Err(DeviceError::NotAnswering { within: PROBE_WITHIN });
        }
        Self::with_adapter_unprobed(wanted)
    }

    /// [`Device::with_adapter`] without the probe; see [`Device::create_unprobed`].
    pub(crate) fn with_adapter_unprobed(wanted: &str) -> DeviceResult<Self> {
        let found = adapter::enumerate().map_err(DeviceError::Unavailable)?;
        let listed: Vec<Adapter> = found.iter().map(|(_, a)| a.clone()).collect();
        let index = adapter::find(&listed, wanted).ok_or_else(|| DeviceError::NoSuchAdapter {
            wanted: wanted.to_string(),
            available: listed.iter().map(ToString::to_string).collect(),
        })?;
        Self::create(found[index].0.as_raw().cast(), sys::D3D_DRIVER_TYPE_UNKNOWN, Driver::Hardware)
    }

    /// Creates a device on a named driver, with no fallback.
    ///
    /// [`Driver::Hardware`] selects by [`adapter::preference`] and tries each
    /// adapter in turn, because "the driver would not make a device on this
    /// card" is a thing that happens -- a card being reset, a virtual adapter
    /// that enumerates but will not render -- and the next card down is a
    /// better answer than a failure. If DXGI cannot be reached at all, or no
    /// adapter it lists will have us, this falls back to the implicit selection
    /// that was the only thing here before: worse, but never worse than
    /// nothing.
    pub fn with_driver(driver: Driver) -> DeviceResult<Self> {
        // WARP is a software rasterizer and needs no driver, but it is reached
        // through the same DXGI factory a jammed driver takes down with it --
        // the `agreement` tests hung here for an hour before this line -- so
        // it asks the same question first.
        if !driver_answers(PROBE_WITHIN) {
            return Err(DeviceError::NotAnswering { within: PROBE_WITHIN });
        }
        Self::with_driver_unprobed(driver)
    }

    /// [`Device::with_driver`] without the probe; see [`Device::create_unprobed`].
    pub(crate) fn with_driver_unprobed(driver: Driver) -> DeviceResult<Self> {
        match driver {
            Driver::Warp => Self::create(ptr::null_mut(), sys::D3D_DRIVER_TYPE_WARP, driver),
            Driver::Hardware => Self::on_best_adapter(),
        }
    }

    /// Tries the adapters in preference order, then the implicit choice.
    fn on_best_adapter() -> DeviceResult<Self> {
        let enumerated = adapter::enumerate();
        let listed = described(&enumerated);
        let plan = plan(enumerated.as_ref().map(|_| listed.as_slice()), None, None)?;
        let found = enumerated.unwrap_or_default();

        let mut first: Option<DeviceError> = None;
        let tried = plan.order.len();
        for index in plan.order {
            let raw = found[index].0.as_raw().cast();
            match Self::create(raw, sys::D3D_DRIVER_TYPE_UNKNOWN, Driver::Hardware) {
                Ok(device) => return Ok(device),
                // This crate's fault, and identical on every adapter.
                // Trying the next card would report a second failure for
                // the first cause.
                Err(error @ DeviceError::Vtable { .. }) => return Err(error),
                Err(error) => first.get_or_insert(error),
            };
        }
        // Either DXGI is not there, or nothing it listed would make a device.
        // A null adapter with a driver type is what D3D11 does on its own, and
        // it is allowed to succeed where the enumeration got nowhere.
        let reason = implicit_reason(plan.implicit.as_ref(), first.as_ref(), &listed, tried);
        let mut device =
            Self::create(ptr::null_mut(), sys::D3D_DRIVER_TYPE_HARDWARE, Driver::Hardware)
                .map_err(|implicit| first.unwrap_or(implicit))?;
        device.implicit = Some(reason);
        Ok(device)
    }

    /// Creates a device on an adapter, or on a driver type when it is null.
    ///
    /// The two are mutually exclusive, which is not a style preference:
    /// `D3D11CreateDevice` returns `E_INVALIDARG` when both are given, so an
    /// adapter must be paired with [`sys::D3D_DRIVER_TYPE_UNKNOWN`].
    fn create(
        adapter: *mut std::ffi::c_void,
        driver_type: u32,
        driver: Driver,
    ) -> DeviceResult<Self> {
        debug_assert_eq!(
            adapter.is_null(),
            driver_type != sys::D3D_DRIVER_TYPE_UNKNOWN,
            "an adapter and a driver type are mutually exclusive"
        );
        let mut device: *mut sys::ID3D11Device = ptr::null_mut();
        let mut context: *mut sys::ID3D11DeviceContext = ptr::null_mut();
        let mut level: u32 = 0;

        // SAFETY: the out-parameters are live locals; `adapter` is null or a
        // live `IDXGIAdapter1` the caller owns across the call, paired with the
        // driver type the assertion above requires; `Software` is null; the
        // feature-level array and its length agree.
        let hr = unsafe {
            sys::D3D11CreateDevice(
                adapter,
                driver_type,
                ptr::null_mut(),
                // BGRA support costs nothing and is what a window wants; see
                // `stage_platform::surface` on byte order.
                sys::D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                LEVELS.as_ptr(),
                LEVELS.len() as u32,
                sys::D3D11_SDK_VERSION,
                &raw mut device,
                &raw mut level,
                &raw mut context,
            )
        };
        check("D3D11CreateDevice", hr).map_err(DeviceError::Unavailable)?;

        // SAFETY: `D3D11CreateDevice` returned success, so both out-parameters
        // hold references this now owns.
        let device = unsafe { ComPtr::from_raw(device) }.ok_or_else(|| {
            DeviceError::Unavailable(Error::new("D3D11CreateDevice (device)", E_POINTER))
        })?;
        // SAFETY: as above.
        let context = unsafe { ComPtr::from_raw(context) }.ok_or_else(|| {
            DeviceError::Unavailable(Error::new("D3D11CreateDevice (context)", E_POINTER))
        })?;

        Self::assemble(device, context, level, driver)
    }

    /// Builds the struct around a device and its context, and proves the table.
    ///
    /// One place rather than two. The second copy of this used to be inside
    /// [`Device::with_swapchain`], and a field added to `Device` had to be
    /// added to both -- which is the kind of duplication that stays correct
    /// only as long as somebody is looking.
    fn assemble(
        device: ComPtr<sys::ID3D11Device>,
        context: ComPtr<sys::ID3D11DeviceContext>,
        feature_level: u32,
        driver: Driver,
    ) -> DeviceResult<Self> {
        // Read off the device rather than carried in from the request, so that
        // `Device::adapter` is evidence about what was obtained.
        let adapter = adapter::of_device(&device);
        let mut device = Self {
            device,
            context,
            feature_level,
            driver,
            adapter,
            pipeline: None,
            uploads: Uploads::new(DEFAULT_UPLOAD_BUDGET),
            pending: Vec::new(),
            queued: Vec::new(),
            stamps: stage_core::stroke::Stamps::new(),
            tessellations: crate::tessellations::Tessellations::new(),
            buffer: None,
            capacity: 0,
            written: 0,
            frame_vertices: 0,
            outgrown: Vec::new(),
            fresh: false,
            discards: 0,
            layers: Vec::new(),
            implicit: None,
            drives_the_window: None,
            clip: None,
            #[cfg(test)]
            refuse_layers: false,
        };
        device.self_test()?;
        device.size_the_texture_budget();
        Ok(device)
    }

    /// Creates a device and a swapchain together, for [`crate::Presenter`].
    ///
    /// Selects the adapter the same way [`Device::new`] does, and for the same
    /// reason: this is the path a talk actually presents through, so it is the
    /// one where running on the weaker of two cards costs something. `wanted`
    /// is the `--adapter` override, or `None` for the policy.
    ///
    /// Hardware only, with no WARP fallback. WARP exists here so a machine
    /// without a GPU can still *run the tests*; presenting a talk through a
    /// software rasterizer slower than this project's own would be worse than
    /// presenting through the software renderer, which is what a caller falls
    /// back to when this fails.
    pub(crate) fn with_swapchain(
        desc: &sys::DXGI_SWAP_CHAIN_DESC,
        wanted: Option<&str>,
    ) -> DeviceResult<(Self, ComPtr<sys::IDXGISwapChain>)> {
        // The decision is made by `plan` before anything is created, so that
        // an enumeration that failed is *seen* rather than swallowed. This
        // used to be `enumerate().unwrap_or_default()`, which turned "DXGI
        // could not describe an adapter" into an empty list: `--adapter
        // nvidia` then answered "this machine has: none", and the unnamed path
        // fell through to the null adapter without a word — the ADR-0016
        // defect, back, and invisible.
        let enumerated = adapter::enumerate();
        let listed = described(&enumerated);
        // The display the window is on is part of the decision: the card that
        // drives it shows the frame without copying it anywhere. Null when
        // the window is on no display, in which case nothing is assumed.
        //
        // SAFETY: `OutputWindow` is a window handle the caller guarantees for
        // the swapchain's life, and the system validates it on every use; the
        // call reads nothing else.
        let monitor = unsafe {
            stage_platform::sys::MonitorFromWindow(
                desc.OutputWindow.cast(),
                stage_platform::sys::MONITOR_DEFAULTTONULL,
            )
        };
        let on = (!monitor.is_null()).then_some(monitor as usize);
        let plan = plan(enumerated.as_ref().map(|_| listed.as_slice()), wanted, on)?;
        let found = enumerated.unwrap_or_default();

        // A card somebody named that Windows cannot present from is refused
        // here, with the sentence saying why, rather than obeyed: obeying it
        // is the two-second present, and `--adapter` exists to choose between
        // cards that work, not to switch off the check that found this.
        if wanted.is_some()
            && let Some(&index) = plan.order.first()
            && let Some(why) = listed.get(index).and_then(adapter::Adapter::why_not_presentable)
        {
            return Err(DeviceError::NotPresentable { why });
        }

        // Whether what was made drives the window's display, read off the
        // device rather than remembered from the plan, for the same reason
        // `Device::adapter` is: what was obtained is the fact, not what was
        // asked for.
        let on_screen = |made: (Self, ComPtr<sys::IDXGISwapChain>)| {
            let (mut device, swapchain) = made;
            device.drives_the_window = match (on, device.adapter()) {
                (Some(monitor), Some(adapter)) if adapter.outputs.is_some() => {
                    Some(adapter.drives(monitor))
                }
                _ => None,
            };
            (device, swapchain)
        };

        let mut first: Option<DeviceError> = None;
        let tried = plan.order.len();
        for index in plan.order {
            let raw = found[index].0.as_raw().cast();
            match Self::create_with_swapchain(raw, sys::D3D_DRIVER_TYPE_UNKNOWN, desc) {
                Ok(made) => return Ok(on_screen(made)),
                Err(error @ DeviceError::Vtable { .. }) => return Err(error),
                Err(error) => first.get_or_insert(error),
            };
        }
        if wanted.is_some() {
            // A named adapter that would not make a swapchain is a failure
            // about that adapter. Quietly presenting on another one is the
            // thing `--adapter` exists to prevent.
            return Err(first.expect("a named adapter was tried and did not succeed"));
        }
        // As `Device::on_best_adapter`: the implicit choice is allowed to
        // succeed where enumeration got nowhere -- and is recorded as
        // implicit, so whoever reports which card a talk is on can say that
        // nobody here chose it.
        let reason = implicit_reason(plan.implicit.as_ref(), first.as_ref(), &listed, tried);
        let (mut device, swapchain) = on_screen(
            Self::create_with_swapchain(ptr::null_mut(), sys::D3D_DRIVER_TYPE_HARDWARE, desc)
                .map_err(|implicit| first.unwrap_or(implicit))?,
        );
        device.implicit = Some(reason);
        Ok((device, swapchain))
    }

    /// Whether the adapter drives the display the swapchain's window is on.
    ///
    /// `None` when there is no swapchain, the window is on no display, or the
    /// adapter's displays could not be read. `Some(false)` means every
    /// present is copied to the card that does drive it -- what `--adapter`
    /// naming the other card buys, and what a caller reporting which card a
    /// talk is on should say.
    #[must_use]
    pub fn drives_the_window(&self) -> Option<bool> {
        self.drives_the_window
    }

    /// Why the adapter was left to D3D11, if it was.
    ///
    /// `None` is the normal answer and means a card was chosen here — by
    /// [`adapter::preference`] or by name. `Some` is a sentence saying why it
    /// could not be: enumeration failed, or nothing enumerated would make a
    /// device. A caller reporting which card a talk is on should append it,
    /// because an implicit choice is the one ADR-0016 found to be wrong.
    #[must_use]
    pub fn implicit_choice(&self) -> Option<&str> {
        self.implicit.as_deref()
    }

    /// One `D3D11CreateDeviceAndSwapChain`, on an adapter or a driver type.
    fn create_with_swapchain(
        adapter: *mut std::ffi::c_void,
        driver_type: u32,
        desc: &sys::DXGI_SWAP_CHAIN_DESC,
    ) -> DeviceResult<(Self, ComPtr<sys::IDXGISwapChain>)> {
        debug_assert_eq!(
            adapter.is_null(),
            driver_type != sys::D3D_DRIVER_TYPE_UNKNOWN,
            "an adapter and a driver type are mutually exclusive"
        );
        let mut device: *mut sys::ID3D11Device = ptr::null_mut();
        let mut context: *mut sys::ID3D11DeviceContext = ptr::null_mut();
        let mut swapchain: *mut sys::IDXGISwapChain = ptr::null_mut();
        let mut level: u32 = 0;

        // SAFETY: every out-parameter is a live local; `pAdapter` is null or a
        // live `IDXGIAdapter1` the caller owns across the call, paired with the
        // driver type the assertion above requires; `Software` is null; the
        // feature-level array and its length agree; `desc` outlives the call
        // and names a window the caller has guaranteed.
        let hr = unsafe {
            sys::D3D11CreateDeviceAndSwapChain(
                adapter,
                driver_type,
                ptr::null_mut(),
                sys::D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                LEVELS.as_ptr(),
                LEVELS.len() as u32,
                sys::D3D11_SDK_VERSION,
                desc,
                &raw mut swapchain,
                &raw mut device,
                &raw mut level,
                &raw mut context,
            )
        };
        check("D3D11CreateDeviceAndSwapChain", hr).map_err(DeviceError::Unavailable)?;

        let taken = |what: &'static str| DeviceError::Unavailable(Error::new(what, E_POINTER));
        // SAFETY: the call succeeded, so each out-parameter holds a reference
        // this now owns.
        let device = unsafe { ComPtr::from_raw(device) }
            .ok_or_else(|| taken("D3D11CreateDeviceAndSwapChain (device)"))?;
        // SAFETY: as above.
        let context = unsafe { ComPtr::from_raw(context) }
            .ok_or_else(|| taken("D3D11CreateDeviceAndSwapChain (context)"))?;
        // SAFETY: as above.
        let swapchain = unsafe { ComPtr::from_raw(swapchain) }
            .ok_or_else(|| taken("D3D11CreateDeviceAndSwapChain (swapchain)"))?;

        Ok((Self::assemble(device, context, level, Driver::Hardware)?, swapchain))
    }

    /// Averages a multisampled target down into a single-sample texture.
    ///
    /// The same resolve [`Device::read_back`] performs, exposed so a swapchain
    /// can be its destination. A target with one sample is copied instead,
    /// which is what a device offering no multisampling leaves.
    ///
    /// # Safety
    ///
    /// `destination` must be a live single-sample `ID3D11Texture2D` of the same
    /// size and format as `target`.
    pub(crate) fn resolve_into(
        &mut self,
        target: &RenderTarget,
        destination: *mut sys::ID3D11Texture2D,
    ) -> Result<()> {
        let context = self.context.as_raw();
        // SAFETY: the context and the target are live and owned here, and the
        // caller guarantees the destination matches. Resolve and copy each
        // require what the other cannot take, which is what the branch is.
        unsafe {
            let vtable = &*(*context).vtable;
            let source = sys::ID3D11Texture2D::as_resource(target.texture.as_raw());
            let destination = sys::ID3D11Texture2D::as_resource(destination);
            if target.samples() > 1 {
                (vtable.ResolveSubresource)(
                    context,
                    destination,
                    0,
                    source,
                    0,
                    sys::DXGI_FORMAT_R8G8B8A8_UNORM,
                );
            } else {
                (vtable.CopyResource)(context, destination, source);
            }
        }
        Ok(())
    }

    /// Calls a method with a known answer, before anything else is trusted.
    ///
    /// ADR-0004 asks for this. `GetFeatureLevel` is slot 38 of 43 and is a good
    /// canary *because* it is deep: a vtable that is short, or misordered
    /// anywhere above it, hands back the wrong function — and the wrong
    /// function returning a plausible-looking integer is exactly the failure
    /// this is here to turn into one second of work instead of one week.
    fn self_test(&self) -> DeviceResult<()> {
        let reported = self.query_feature_level();
        if reported == self.feature_level && LEVELS.contains(&reported) {
            return Ok(());
        }
        Err(DeviceError::Vtable { expected: self.feature_level, reported })
    }

    /// Asks the device what feature level it is running at.
    fn query_feature_level(&self) -> u32 {
        let raw = self.device.as_raw();
        // SAFETY: `raw` is a live `ID3D11Device` this owns, and
        // `GetFeatureLevel` is transcribed at its header position in
        // `ID3D11DeviceVtbl`. It takes no arguments beyond the object and
        // cannot fail.
        unsafe {
            let f = (*(*raw).vtable).GetFeatureLevel;
            f(raw)
        }
    }

    /// The feature level `D3D11CreateDevice` granted.
    pub fn feature_level(&self) -> u32 {
        self.feature_level
    }

    /// Which rasterizer this device is running on.
    pub fn driver(&self) -> Driver {
        self.driver
    }

    /// The large shapes kept from earlier frames to be drawn again.
    pub fn tessellations(&self) -> &crate::tessellations::Tessellations {
        &self.tessellations
    }

    /// How many bytes of uploaded image levels are held.
    pub fn uploaded_bytes(&self) -> usize {
        self.uploads.bytes
    }

    /// The adapter this device is running on.
    ///
    /// Read off the device at creation, so it says what was *obtained* rather
    /// than what was asked for. `None` when the device does not expose DXGI at
    /// all, which a software rasterizer legitimately may.
    ///
    /// This is what the developer overlay reports. On a machine with two cards
    /// "which renderer drew the frame" is only half the question.
    #[must_use]
    pub fn adapter(&self) -> Option<&Adapter> {
        self.adapter.as_ref()
    }

    /// Lets at most `frames` presented frames wait for the display.
    ///
    /// DXGI's default is three, which lets a loop that redraws on every
    /// movement of the mouse run three frames ahead of what is on screen: the
    /// cross a joined plot draws at the pointer's place (§25) then trails the
    /// pointer by those frames as well as the compositor's. A presentation
    /// draws a frame because something changed, not to keep a pipeline full,
    /// so it asks for one: `Present` then waits until the frame before has
    /// gone out, and the pointer is read again only after that. Measured on
    /// the development machine (59 Hz, two linked maps, a pointer moving the
    /// whole time), from reading the pointer to the frame reaching the screen:
    /// a median of 66 to 81 ms at three, 32 ms at one.
    pub fn queue_at_most(&self, frames: u32) -> Result<()> {
        let dxgi = self.dxgi_device1()?;
        // SAFETY: `dxgi` is live and owned here; the call takes a plain value.
        let hr =
            unsafe { ((*(*dxgi.as_raw()).vtable).SetMaximumFrameLatency)(dxgi.as_raw(), frames) };
        check("IDXGIDevice1::SetMaximumFrameLatency", hr)
    }

    /// How many presented frames may wait for the display: what the driver
    /// says, rather than what was asked.
    pub fn queued_at_most(&self) -> Result<u32> {
        let dxgi = self.dxgi_device1()?;
        let mut frames = 0u32;
        // SAFETY: `dxgi` is live and owned here; `frames` is a live
        // out-parameter.
        let hr = unsafe {
            ((*(*dxgi.as_raw()).vtable).GetMaximumFrameLatency)(dxgi.as_raw(), &raw mut frames)
        };
        check("IDXGIDevice1::GetMaximumFrameLatency", hr)?;
        Ok(frames)
    }

    /// The device as DXGI 1.1 sees it, which is where frame latency is set.
    fn dxgi_device1(&self) -> Result<ComPtr<sys::IDXGIDevice1>> {
        // SAFETY: the device is live and owned here, viewed as the `IUnknown`
        // every COM interface begins with; the identifier names
        // `IDXGIDevice1`, which every D3D11 device on DXGI 1.1 is.
        unsafe {
            crate::com::query_interface(
                "ID3D11Device::QueryInterface (IDXGIDevice1)",
                self.device.as_raw().cast::<crate::com::IUnknown>(),
                &sys::IID_IDXGIDEVICE1,
            )
        }
    }

    /// What the adapter says it has, in bytes of memory of its own.
    ///
    /// `None` when the device does not expose DXGI at all. `Some(0)` is a real
    /// answer and a common one on integrated parts, which have no memory of
    /// their own and borrow the system's -- hence [`Device::texture_budget_for`]
    /// having a floor rather than trusting this number on its own.
    #[must_use]
    pub fn video_memory(&self) -> Option<usize> {
        self.adapter.as_ref().map(|adapter| adapter.video_memory)
    }

    /// How many bytes of uploaded figures a card with this much memory may hold.
    ///
    /// A quarter of what the adapter says is its own, never less than
    /// [`DEFAULT_UPLOAD_BUDGET`].
    ///
    /// # Why this is not a constant any more
    ///
    /// It was 256 MiB for everybody, and that number turned out to be a
    /// **cliff** rather than a limit. The two reference decks need 206 and 302
    /// MiB. The first fits and the budget costs it nothing; the second is 18%
    /// over, so the cache evicts one figure to make room for the next and the
    /// following frame re-uploads everything it just discarded — three to four
    /// times the GPU frame time, none of it drawing, and nothing anywhere
    /// saying so. Raising the constant would only move the cliff to whichever
    /// deck came next.
    ///
    /// A quarter, because the card is holding other things at the same time,
    /// and they are not small. A render target at eight samples is colour and
    /// depth-stencil at eight bytes a sample plus a resolved copy: 140 MB at
    /// 1080p, 560 MB at 4K ([`RenderTarget::bytes`] is the arithmetic). The
    /// window's is one; the layer pool holds up to [`LAYER_POOL`] more of the
    /// same size, so a deck whose groups nest four deep on a 4K panel has the
    /// card holding **2.8 GB of targets** before a single figure is uploaded.
    /// Then there is a swapchain, and the desktop compositor and everything
    /// else the presenter has open on the same card.
    ///
    /// The fraction does **not** subtract the pool, and it should be said why
    /// rather than left to be discovered: the budget is sized when the device
    /// is made, before any window exists, and the pool's cost depends on the
    /// window's size and the deck's nesting, neither of which is known then.
    /// Subtracting a guessed worst case would be a guess wearing arithmetic.
    /// So the quarter is the margin, and the honest statement of what it
    /// covers is: a 1080p window with its pool full, on an 8 GB card, with
    /// room to spare; a 4K window with its pool full on a 6 GB card, not.
    /// What that looks like is driver paging rather than an error, which the
    /// thrashing detector cannot see, and is the reason the pool is emptied
    /// the moment a window changes size ([`Device::release_layers`]) instead
    /// of on the next layer.
    ///
    /// Staying well inside the card is the point — a budget that let the
    /// working set exceed real memory would hand the thrashing to the driver
    /// instead of doing it here, which is worse because it is invisible.
    ///
    /// The floor matters as much as the fraction. An integrated part commonly
    /// reports 0 or 128 MiB dedicated and borrows the system's memory for the
    /// rest; a quarter of that would be *smaller* than the constant this
    /// replaces, which is the one outcome the change must not have.
    #[must_use]
    pub fn texture_budget_for(video_memory: Option<usize>) -> usize {
        video_memory.unwrap_or(0).saturating_div(4).max(DEFAULT_UPLOAD_BUDGET)
    }

    /// Sizes the texture budget from the card, once the device exists.
    ///
    /// After `self_test` and before anything is uploaded, so there is nothing
    /// to evict and no window in which a figure could be admitted against the
    /// wrong number. Asking the adapter needs a live device, which is why this
    /// is not simply the value the struct is built with.
    fn size_the_texture_budget(&mut self) {
        self.uploads.budget = Self::texture_budget_for(self.video_memory());
    }

    /// A target to draw an opacity layer into, from the pool or newly made.
    ///
    /// Owned by the caller for as long as the layer is open, which is what
    /// keeps this borrow-checkable: a pool the device held *and* handed out
    /// references to could not coexist with `&mut self` on every draw. Give it
    /// back with [`Device::return_layer`].
    ///
    /// Cleared to transparent, not to a page colour. That is the whole reason
    /// the backend had to become premultiplied first: straight-alpha
    /// source-over onto an empty backdrop is wrong, and wrong in the quiet way
    /// that pulls colours toward black along the layer's edges.
    pub fn take_layer(
        &mut self,
        current: &RenderTarget,
        width: u32,
        height: u32,
    ) -> Result<RenderTarget> {
        // **Whatever is queued belongs to the parent.** Fills are batched into
        // one vertex buffer and submitted at the next `flush`; opening a layer
        // without flushing first sends the parent's backdrop into the layer
        // instead, where it is then composited at the group's opacity. It looks
        // like a blending bug and is not.
        self.flush(current)?;
        #[cfg(test)]
        if self.refuse_layers {
            return Err(Error::new("Device::take_layer (refused for a test)", E_INVALIDARG));
        }
        // A target of another size is of no use to this frame or, since the
        // window has evidently changed size, to any frame after it. Dropping
        // them *before* allocating is what bounds the pool: whatever is made
        // below joins a pool that holds only its own size, so the pool is
        // never more than `LAYER_POOL` targets of the current size.
        self.release_layers_unlike(width, height);
        let layer = match self.layers.pop() {
            Some(held) => held,
            None => self.render_target(width, height)?,
        };
        self.clear(&layer, [0.0, 0.0, 0.0, 0.0]);
        // The depth buffer carries clips, and a clip written for the parent
        // means nothing here. `set_clip` compares against `self.clip` to decide
        // whether to rewrite it, so that has to be forgotten too or the first
        // clipped draw inside the layer would skip laying itself down.
        self.clip = None;
        Ok(layer)
    }

    /// Test-only: makes [`Device::take_layer`] fail, or stop failing.
    #[cfg(test)]
    pub(crate) fn refuse_layers(&mut self, refuse: bool) {
        self.refuse_layers = refuse;
    }

    /// Gives a layer target back to the pool.
    ///
    /// The returned target's size is the pool's size from now on: anything
    /// held at another size is dropped first, so a stale target is never kept
    /// in preference to a live one. That order matters — a pool that was full
    /// of stale sizes used to drop the *returned* layer, keep the four it
    /// could not use, and allocate again next frame.
    pub fn return_layer(&mut self, layer: RenderTarget) {
        self.release_layers_unlike(layer.width, layer.height);
        // A handful is plenty: layers nest to the depth of a deck's groups, not
        // to the number of them, and each is a full-size multisampled texture.
        if self.layers.len() < LAYER_POOL {
            self.layers.push(layer);
        }
    }

    /// Drops every pooled layer target, whatever its size.
    ///
    /// For the moment the window is known to have changed size: the pool
    /// would evict on the next layer anyway, but a deck that never opens
    /// another would otherwise hold the old size's targets — up to
    /// [`LAYER_POOL`] full-window multisampled textures — for the rest of the
    /// talk.
    pub fn release_layers(&mut self) {
        self.layers.clear();
    }

    /// Drops the pooled layer targets that are not `width` by `height`.
    fn release_layers_unlike(&mut self, width: u32, height: u32) {
        self.layers.retain(|held| held.width == width && held.height == height);
    }

    /// How many layer targets the pool is holding.
    ///
    /// Bounded by [`LAYER_POOL`], and all of one size; a test that cycles a
    /// window through many sizes asserts exactly that. Also what a resource
    /// report would show beside the upload cache, since these are the other
    /// thing this device holds in graphics memory.
    #[must_use]
    pub fn pooled_layers(&self) -> usize {
        self.layers.len()
    }

    /// Bytes of graphics memory the pooled layer targets take, by arithmetic.
    ///
    /// Arithmetic rather than a driver query, because no D3D11 call reports
    /// what a texture actually occupies; [`RenderTarget::bytes`] has the sum.
    #[must_use]
    pub fn pooled_layer_bytes(&self) -> usize {
        self.layers.iter().map(RenderTarget::bytes).sum()
    }

    /// Draws a finished layer onto `target` at `opacity`.
    ///
    /// The layer is resolved first and then drawn as one textured quad, which
    /// is exactly what compositing a subtree *as a unit* means: the edges
    /// inside it are already settled, and what lands on the parent is a
    /// finished picture with an alpha channel.
    ///
    /// `ps_image` multiplies a premultiplied texel by the vertex alpha, which
    /// is the correct compositing operation for this without a second shader.
    pub fn composite_layer(
        &mut self,
        target: &RenderTarget,
        layer: &RenderTarget,
        opacity: f32,
    ) -> Result<()> {
        self.flush(layer)?;
        self.resolve_into(layer, layer.resolved.as_raw())?;

        // Back to the parent, and the parent's clip is no longer in the depth
        // buffer -- the layer was drawn with its own. Forgetting it here makes
        // the next clipped draw rewrite it.
        self.clip = None;

        let view = self.layer_view(layer)?;
        self.draw_quad(
            target,
            view,
            Patch::whole(layer.width, layer.height),
            stage_core::Transform::IDENTITY,
            opacity,
            false,
        )
    }

    /// A shader view of a layer's resolved pixels, made once per target.
    ///
    /// The view lives **on the target**, in [`RenderTarget::layer_view`], and
    /// so dies with it. It used to live in a map on the device keyed by the
    /// resolved texture's address, which is wrong in both directions at once:
    /// the map never shrank, so every layer target ever made stayed alive
    /// through its view after the pool had dropped it, and an address is
    /// reused, so a new target could be handed a view of a texture that was
    /// not its own. `RenderTarget::identity` records the same lesson for
    /// clips; this is the same mistake found a second time.
    fn layer_view(&mut self, layer: &RenderTarget) -> Result<*mut sys::ID3D11ShaderResourceView> {
        self.build_pipeline()?;
        if let Some(view) = layer.layer_view.get() {
            return Ok(view.as_raw());
        }
        let view = self.shader_view(&layer.resolved)?;
        // `get_or_init` rather than `set`: the cell was empty a moment ago and
        // a target is not `Sync`, so this initialises it, and the alternative
        // would leave a raw pointer to a view that `set` had refused and
        // dropped.
        Ok(layer.layer_view.get_or_init(|| view).as_raw())
    }

    /// The pipeline, built if it has not been yet.
    fn build_pipeline(&mut self) -> Result<()> {
        if self.pipeline.is_none() {
            // SAFETY: the device is live and owned here, and the pipeline is
            // stored beside it so it can only be bound to that device.
            self.pipeline = Some(unsafe { Pipeline::new(self.device.as_raw()) }?);
        }
        Ok(())
    }

    /// A view a shader can sample `texture` through: its own format, its one
    /// level.
    fn shader_view(
        &self,
        texture: &ComPtr<sys::ID3D11Texture2D>,
    ) -> Result<ComPtr<sys::ID3D11ShaderResourceView>> {
        let mut view: *mut sys::ID3D11ShaderResourceView = ptr::null_mut();
        let device = self.device.as_raw();
        // SAFETY: `device` and the texture are live and owned here; a null
        // descriptor asks for the resource's own format and its one level.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateShaderResourceView;
            f(
                device,
                sys::ID3D11Texture2D::as_resource(texture.as_raw()),
                ptr::null(),
                &raw mut view,
            )
        };
        check("ID3D11Device::CreateShaderResourceView", hr)?;
        // SAFETY: the call succeeded, so `view` holds a reference this takes.
        unsafe { ComPtr::from_raw(view) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateShaderResourceView", E_POINTER))
    }

    /// Somewhere to keep a frame of `target`'s size ([`Device::keep`]).
    pub fn kept_for(&self, target: &RenderTarget) -> Result<Kept> {
        let texture = self.texture(
            &sys::D3D11_TEXTURE2D_DESC {
                Width: target.width,
                Height: target.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: sys::DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: sys::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: sys::D3D11_USAGE_DEFAULT,
                BindFlags: sys::D3D11_BIND_SHADER_RESOURCE,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            },
            "kept frame",
        )?;
        let view = self.shader_view(&texture)?;
        Ok(Kept { texture, view, width: target.width, height: target.height })
    }

    /// Keeps what has been drawn into `target` so far, in `kept`, for a later
    /// frame to begin from ([`Device::resume`]).
    ///
    /// The samples averaged down, as the present averages them. Kept apart
    /// from the target's own resolve, which [`Device::read_back`] writes, so
    /// reading a frame back does not change what a later frame begins from.
    pub fn keep(&mut self, target: &RenderTarget, kept: &Kept) -> Result<()> {
        if kept.size() != target.size() {
            return Err(Error::new("Device::keep (a kept frame of another size)", E_INVALIDARG));
        }
        self.flush(target)?;
        self.resolve_into(target, kept.texture.as_raw())
    }

    /// Begins a frame on `target` from what [`Device::keep`] put in `kept`, in
    /// place of a clear and the draws that made it.
    ///
    /// The target is cleared to nothing and the kept frame drawn over it, one
    /// texel to a pixel, so every sample of a pixel is the kept pixel, and a
    /// pixel nothing else is drawn over resolves to exactly what was kept.
    /// Where something is drawn over part of a pixel, its samples meet the
    /// kept pixel rather than the samples that made it: the settling an
    /// opacity layer has, inside the multisample bound.
    pub fn resume(&mut self, target: &RenderTarget, kept: &Kept) -> Result<()> {
        if kept.size() != target.size() {
            return Err(Error::new("Device::resume (a kept frame of another size)", E_INVALIDARG));
        }
        self.flush(target)?;
        self.build_pipeline()?;
        self.clear(target, [0.0; 4]);
        // The depth buffer may still hold a clip drawn after the frame was
        // kept; forgetting it makes the next clipped draw lay its own down,
        // as entering a layer does.
        self.clip = None;
        self.draw_quad(
            target,
            kept.view.as_raw(),
            Patch::whole(target.width, target.height),
            stage_core::Transform::IDENTITY,
            1.0,
            false,
        )
    }

    /// How many uploads have been evicted to stay inside the budget.
    ///
    /// The number that says whether the working set fits. A few is a deck
    /// moving through figures it will not come back to; a count that climbs
    /// with every frame is the cliff above, and the frame time is three times
    /// what it should be. See [`Device::uploads`] for what to read it against.
    #[must_use]
    pub fn evictions(&self) -> usize {
        self.uploads.evicted
    }

    /// How many times the vertex buffer's storage has been thrown away.
    ///
    /// Once a frame, and more only for a frame past [`MOST_VERTICES`]: the runs
    /// of fills between clips are written one after another, never over each
    /// other (see [`Device::make_room`]).
    #[must_use]
    pub fn vertex_discards(&self) -> usize {
        self.discards
    }

    /// How many uploads have been made, evicted ones included.
    #[must_use]
    pub fn uploads(&self) -> usize {
        self.uploads.made
    }

    /// How many uploads were dropped because their texture was replaced.
    ///
    /// A film's last frame, a live image's last state. Not an eviction and not
    /// counted as one: nothing was pushed out, something simply stopped being
    /// what the deck draws.
    #[must_use]
    pub fn retirements(&self) -> usize {
        self.uploads.retired
    }

    /// How many uploads were written into the storage of the texture they
    /// replaced, rather than into a texture made for them.
    ///
    /// A film's pictures after its second. See [`Device::image_view`].
    #[must_use]
    pub fn refills(&self) -> usize {
        self.uploads.refilled
    }

    /// The byte budget for uploaded image levels.
    #[must_use]
    pub fn upload_budget(&self) -> usize {
        self.uploads.budget
    }

    /// Sets the byte budget for uploaded image levels, evicting to fit.
    ///
    /// Exists so a test can drive eviction with a budget it can exceed in a
    /// millisecond. A presentation has no reason to change it, and the default
    /// is [`DEFAULT_UPLOAD_BUDGET`].
    pub fn set_upload_budget(&mut self, bytes: usize) {
        self.uploads.budget = bytes;
        self.uploads.evict_to_fit();
    }

    /// Creates a texture that can be rendered into.
    ///
    /// `RGBA8` to match this project's canvases, so that comparing a GPU frame
    /// against a software one is a memory comparison and not a format
    /// conversion with its own rounding.
    pub fn render_target(&self, width: u32, height: u32) -> Result<RenderTarget> {
        // Multisampled, because a hard-edged rasterizer cannot agree with a
        // renderer that computes exact area coverage. See `RenderTarget`.
        self.render_target_with(width, height, self.best_sample_count())
    }

    /// [`Device::render_target`] with a sample count of the caller's: one, for
    /// a frame that comes out the same without multisampling
    /// ([`crate::needs_multisampling`]).
    pub fn render_target_with(
        &self,
        width: u32,
        height: u32,
        samples: u32,
    ) -> Result<RenderTarget> {
        let samples = samples.max(1);
        let sample_desc = sys::DXGI_SAMPLE_DESC { Count: samples, Quality: 0 };
        let desc = sys::D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: sys::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: sample_desc,
            Usage: sys::D3D11_USAGE_DEFAULT,
            BindFlags: sys::D3D11_BIND_RENDER_TARGET,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let texture = self.texture(&desc, "render target")?;

        // Where the samples are averaged down to pixels. Only needed when there
        // is more than one sample, but always created: a target that sometimes
        // has one and sometimes does not is two code paths in every caller.
        // Also a shader resource, because compositing an opacity layer means
        // sampling one of these as a texture. A target that is never a layer
        // pays nothing for the extra bind flag.
        let resolved = self.texture(
            &sys::D3D11_TEXTURE2D_DESC {
                SampleDesc: sys::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BindFlags: sys::D3D11_BIND_RENDER_TARGET | sys::D3D11_BIND_SHADER_RESOURCE,
                ..desc
            },
            "resolve target",
        )?;

        let mut view: *mut sys::ID3D11RenderTargetView = ptr::null_mut();
        let raw = self.device.as_raw();
        // SAFETY: `raw` and the texture are live and owned here; a null view
        // descriptor asks for the resource's own format and mip 0, which is
        // what a single-level texture has.
        let hr = unsafe {
            let f = (*(*raw).vtable).CreateRenderTargetView;
            f(raw, sys::ID3D11Texture2D::as_resource(texture.as_raw()), ptr::null(), &raw mut view)
        };
        check("ID3D11Device::CreateRenderTargetView", hr)?;
        // SAFETY: the call succeeded, so `view` holds a reference this takes.
        let view = unsafe { ComPtr::from_raw(view) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateRenderTargetView", E_POINTER))?;

        // The stencil half of this is what fills a general path; see
        // `Pipeline`. The depth half is never used -- z-order is draw order
        // (§12) -- and comes along because the formats that carry a stencil
        // carry depth with it.
        let stencil_desc = sys::D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: sys::DXGI_FORMAT_D24_UNORM_S8_UINT,
            // The same count as the colour target, which D3D11 requires: the
            // winding is accumulated per *sample*, which is what makes the
            // resolve produce coverage rather than a hard edge.
            SampleDesc: sample_desc,
            Usage: sys::D3D11_USAGE_DEFAULT,
            BindFlags: sys::D3D11_BIND_DEPTH_STENCIL,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let stencil_texture = self.texture(&stencil_desc, "stencil buffer")?;
        let mut stencil: *mut sys::ID3D11DepthStencilView = ptr::null_mut();
        // SAFETY: `raw` and the texture are live and owned here; a null view
        // descriptor asks for the resource's own format and mip 0.
        let hr = unsafe {
            let f = (*(*raw).vtable).CreateDepthStencilView;
            f(
                raw,
                sys::ID3D11Texture2D::as_resource(stencil_texture.as_raw()),
                ptr::null(),
                &raw mut stencil,
            )
        };
        check("ID3D11Device::CreateDepthStencilView", hr)?;
        // SAFETY: the call succeeded, so `stencil` holds a reference this takes.
        let stencil = unsafe { ComPtr::from_raw(stencil) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateDepthStencilView", E_POINTER))?;

        Ok(RenderTarget {
            texture,
            view,
            stencil,
            _stencil_texture: stencil_texture,
            resolved,
            layer_view: std::cell::OnceCell::new(),
            samples,
            width,
            height,
            identity: NEXT_TARGET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }

    /// The most samples per pixel this device offers, for both formats a target
    /// needs.
    ///
    /// Both, because D3D11 requires the colour and depth-stencil surfaces of
    /// one target to agree, and a device may support a count for one and not
    /// the other. Falls back to 1 -- no antialiasing -- rather than failing,
    /// which is what `Executed` then reports honestly rather than drawing
    /// hard-edged and calling it done.
    fn best_sample_count(&self) -> u32 {
        sys::SAMPLE_COUNTS
            .into_iter()
            .find(|&count| {
                self.supports_samples(sys::DXGI_FORMAT_R8G8B8A8_UNORM, count)
                    && self.supports_samples(sys::DXGI_FORMAT_D24_UNORM_S8_UINT, count)
            })
            .unwrap_or(1)
    }

    /// Whether a format supports a sample count at any quality level.
    fn supports_samples(&self, format: u32, count: u32) -> bool {
        let raw = self.device.as_raw();
        let mut levels = 0u32;
        // SAFETY: `raw` is a live device and `levels` is a live local for the
        // out-parameter.
        let hr = unsafe {
            let f = (*(*raw).vtable).CheckMultisampleQualityLevels;
            f(raw, format, count, &raw mut levels)
        };
        hr >= 0 && levels > 0
    }

    /// Creates a texture the CPU can read, sized to match a render target.
    fn staging(&self, width: u32, height: u32) -> Result<ComPtr<sys::ID3D11Texture2D>> {
        let desc = sys::D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: sys::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: sys::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: sys::D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: sys::D3D11_CPU_ACCESS_READ,
            MiscFlags: 0,
        };
        self.texture(&desc, "staging texture")
    }

    fn texture(
        &self,
        desc: &sys::D3D11_TEXTURE2D_DESC,
        what: &'static str,
    ) -> Result<ComPtr<sys::ID3D11Texture2D>> {
        let mut texture: *mut sys::ID3D11Texture2D = ptr::null_mut();
        let raw = self.device.as_raw();
        // SAFETY: `raw` is a live device; `desc` is a live local of the layout
        // the header describes (asserted in `sys`'s tests); null initial data
        // means an uninitialised texture, which is what both callers want.
        let hr = unsafe {
            let f = (*(*raw).vtable).CreateTexture2D;
            f(raw, desc, ptr::null(), &raw mut texture)
        };
        check("ID3D11Device::CreateTexture2D", hr)?;
        let _ = what;
        // SAFETY: the call succeeded, so `texture` holds a reference this takes.
        unsafe { ComPtr::from_raw(texture) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateTexture2D", E_POINTER))
    }

    /// Fills a render target with one colour.
    ///
    /// Straight-line RGBA, not premultiplied and not gamma-encoded: the value
    /// goes to the target's format as given.
    pub fn clear(&mut self, target: &RenderTarget, color: [f32; 4]) {
        let raw = self.context.as_raw();
        let mut views = [target.view.as_raw()];
        let viewport = target.viewport();
        // SAFETY: `raw` is this device's immediate context, and every pointer
        // below is a live local or an interface this owns. `&mut self` is what
        // makes it sound to drive the context at all: D3D11 allows a context to
        // move between threads but not to be used from two at once.
        unsafe {
            let vtable = &*(*raw).vtable;
            (vtable.OMSetRenderTargets)(raw, 1, views.as_mut_ptr(), target.stencil.as_raw());
            (vtable.RSSetViewports)(raw, 1, &raw const viewport);
            (vtable.ClearRenderTargetView)(raw, target.view.as_raw(), &raw const color);
            // The cover pass zeroes the stencil behind itself, so this is only
            // ever needed once per target. Doing it here rather than per fill
            // means a fill costs two draws and no clear.
            (vtable.ClearDepthStencilView)(
                raw,
                target.stencil.as_raw(),
                sys::D3D11_CLEAR_STENCIL,
                1.0,
                0,
            );
        }
    }

    /// Fills a path, given its contours already flattened into device pixels.
    ///
    /// Two passes: winding into the stencil, then the bounding box through it.
    /// [`Pipeline`] has why, and why one cover state serves both fill rules.
    ///
    /// A contour of fewer than three points encloses no area and is skipped, as
    /// is a call with no contours -- a caller building geometry in a loop should
    /// not be panicked at for an empty slide.
    pub fn fill(
        &mut self,
        target: &RenderTarget,
        contours: &[Contour],
        rule: FillRule,
        color: [f32; 4],
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        self.queue(target, contours, Coverage::Path(rule), color, clip).map(drop)
    }

    /// Fills the *union* of a set of convex polygons.
    ///
    /// What a stroke is once `stage_core::stroke::stroke_contours` has turned
    /// it into stamps, and the only thing this should be handed: every contour
    /// must be convex. The picture is the one [`Device::fill`] draws under the
    /// non-zero rule, except where 256 stamps overlap -- which is the whole
    /// reason this exists. See [`Pipeline::begin_union`].
    pub fn fill_union(
        &mut self,
        target: &RenderTarget,
        stamps: &[Contour],
        color: [f32; 4],
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        self.queue(target, stamps, Coverage::Union, color, clip).map(drop)
    }

    /// The shared half of [`Device::fill`] and [`Device::fill_union`], saying
    /// where in the pending vertices the fill went, if anywhere.
    ///
    /// Nothing is queued for contours that enclose nothing, or lie wholly off
    /// the target.
    pub(crate) fn queue(
        &mut self,
        target: &RenderTarget,
        contours: &[Contour],
        rule: Coverage,
        color: [f32; 4],
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<Option<Written>> {
        let size = target.size();
        // A contour of fewer than three points encloses nothing and gets no
        // fan; every other one gets a triangle per point after its second.
        let stencil_vertices: usize =
            contours.iter().map(|contour| contour.points.len().saturating_sub(2) * 3).sum();
        if stencil_vertices == 0 {
            return Ok(None);
        }
        // The cover quad, on whole pixels so it cannot leave a sliver of the
        // path unpainted. Clamped to the target, since geometry off the edge is
        // ordinary rather than exceptional.
        let Some([x0, y0, x1, y1]) = device_bounds(contours, size) else { return Ok(None) };
        self.clip_for(target, clip)?;

        // Written straight into the frame's pending vertices, which keep their
        // allocation from frame to frame. They used to be built in a vector of
        // their own per fill and copied across, and for a stroke of a long
        // line -- forty thousand stamps, five megabytes of vertices -- that
        // vector was fresh memory every frame: 20 to 45 ms of the GPU worker's
        // time on the survey talk's slide 23, most of a zoom frame, against 5
        // for the same vertices written here.
        let base = self.pending.len();
        self.pending.reserve(stencil_vertices + 6);
        // A fan from each contour's own first point. The fan may fold back on
        // itself for a non-convex contour, and that is not a problem but the
        // point of the scheme: the folds cancel in the winding count.
        let vertex = |p: &[f64; 2]| Vertex::at(p[0] as f32, p[1] as f32, size, color);
        for contour in contours {
            let points = &contour.points;
            if points.len() < 3 {
                continue;
            }
            let first = vertex(&points[0]);
            for pair in points[1..].windows(2) {
                self.pending.extend_from_slice(&[first, vertex(&pair[0]), vertex(&pair[1])]);
            }
        }
        let stencil_end = self.pending.len();
        let corner = |x, y| Vertex::at(x, y, size, color);
        self.pending.extend_from_slice(&[
            corner(x0, y0),
            corner(x1, y0),
            corner(x0, y1),
            corner(x1, y0),
            corner(x1, y1),
            corner(x0, y1),
        ]);
        let written = Written { start: base, stencil: stencil_end - base, end: self.pending.len() };
        self.push_queued(written, rule, clip.is_some());
        Ok(Some(written))
    }

    /// What [`Device::queue`] wrote, as it wrote it: the stencil fan, then the
    /// cover quad.
    ///
    /// Valid until the next flush, which empties the pending vertices.
    pub(crate) fn written(&self, written: Written) -> &[Vertex] {
        &self.pending[written.start..written.end]
    }

    /// Queues a fill whose vertices were built by [`Device::queue`] before --
    /// for this size of target, in an earlier frame -- as if they had been
    /// built again: the first `stencil` of them the stencil fan, the rest the
    /// cover quad.
    ///
    /// What `crate::tessellations` hands back for a shape that has not
    /// changed.
    pub(crate) fn queue_built(
        &mut self,
        target: &RenderTarget,
        vertices: &[Vertex],
        stencil: usize,
        rule: Coverage,
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        self.clip_for(target, clip)?;
        let start = self.pending.len();
        self.pending.extend_from_slice(vertices);
        let written = Written { start, stencil, end: self.pending.len() };
        self.push_queued(written, rule, clip.is_some());
        Ok(())
    }

    /// Makes `clip` the one in force for what is queued next.
    ///
    /// Queued rather than drawn. Every fill used to create its own immutable
    /// vertex buffer, which on a real slide is a hundred and thirty
    /// allocations a frame before a single triangle is rasterised. See
    /// [`Device::flush`].
    /// A clip is laid into the depth buffer and read by the stencil pass, so a
    /// fill under one cannot share a batch with fills under a different one --
    /// or none. Flushing first keeps each batch under a single clip, which is
    /// nearly free because clipped commands are rare.
    fn clip_for(
        &mut self,
        target: &RenderTarget,
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        if clip.map(|plan| (target.identity(), plan.id)) != self.clip {
            self.flush(target)?;
            self.set_clip(target, clip)?;
        }
        Ok(())
    }

    /// Queues the two passes of a fill whose vertices are pending.
    fn push_queued(&mut self, written: Written, rule: Coverage, clipped: bool) {
        let stencil_end = written.start + written.stencil;
        self.queued.push(Queued {
            stencil: (written.start as u32, stencil_end as u32),
            cover: (stencil_end as u32, written.end as u32),
            rule,
            clipped,
        });
    }

    /// Submits everything queued, in the order it was queued.
    ///
    /// One buffer for the whole run rather than one per fill: the vertices are
    /// written into a **dynamic** buffer, which is the shape a frame loop wants
    /// and which the per-fill immutable buffers were never meant to be. The
    /// draw calls are unchanged — a fill is still a stencil pass and a cover
    /// pass — because those cannot be merged without knowing which paths
    /// overlap.
    ///
    /// Called at the end of a frame, and *before an image*, because an image is
    /// drawn immediately and z-order is draw order (§12): a run of fills held
    /// back past an image would surface above it. And at every change of clip,
    /// so a frame is several runs -- seven on a slide of two linked plots --
    /// each written after the last rather than over it: see
    /// [`Device::make_room`].
    pub fn flush(&mut self, target: &RenderTarget) -> Result<()> {
        if self.queued.is_empty() {
            return Ok(());
        }
        let start = self.make_room(self.pending.len())?;
        self.write_pending(start)?;

        let context = self.context.as_raw();
        let Some(buffer) = self.buffer.as_ref() else { return Ok(()) };
        let pipeline = self.pipeline.as_ref().expect("built by `make_room`");
        let mut views = [target.view.as_raw()];
        let viewport = target.viewport();
        let mut buffers = [buffer.as_raw()];
        let strides = [size_of::<Vertex>() as u32];
        // The run's ranges count from its own first vertex.
        let offsets = [(start * size_of::<Vertex>()) as u32];

        // SAFETY: `context` is this device's own, held `&mut` so it is not in
        // use elsewhere; the pipeline and buffer were made on this device;
        // every array is a live local; each draw range is inside the buffer,
        // which `make_room` made room in for `pending` from `start`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetRenderTargets)(context, 1, views.as_mut_ptr(), target.stencil.as_raw());
            (vtable.RSSetViewports)(context, 1, &raw const viewport);
            pipeline.bind(context);
            (vtable.IASetVertexBuffers)(
                context,
                0,
                1,
                buffers.as_mut_ptr(),
                strides.as_ptr(),
                offsets.as_ptr(),
            );
            for fill in &self.queued {
                match fill.rule {
                    Coverage::Path(rule) => pipeline.begin_stencil(context, rule, fill.clipped),
                    Coverage::Union => pipeline.begin_union(context, fill.clipped),
                }
                (vtable.Draw)(context, fill.stencil.1 - fill.stencil.0, fill.stencil.0);
                pipeline.begin_cover(context);
                (vtable.Draw)(context, fill.cover.1 - fill.cover.0, fill.cover.0);
            }
        }

        self.pending.clear();
        self.queued.clear();
        Ok(())
    }

    /// Writes a clip chain into the depth buffer, or takes one away.
    ///
    /// Depth zero is "inside" and one is "outside": a later draw tests `EQUAL`
    /// against the zero its shader emits, so it passes only inside. `None`
    /// clears nothing, because an unclipped draw does not test depth at all.
    ///
    /// **The depth buffer is multisampled along with everything else**, which
    /// is the whole reason to use it rather than a scissor rectangle: the clip
    /// edge is resolved at the same eight samples as the geometry, so a clip at
    /// a fractional coordinate is antialiased instead of cut square.
    ///
    /// # Two ways in
    ///
    /// A chain that is one rectangle -- nearly all of them -- is one quad:
    /// depth cleared to one, the rectangle drawn at zero.
    ///
    /// Anything else is laid down a clip at a time, the other way up: depth
    /// cleared to **zero**, and for each clip in the chain its winding goes
    /// into the stencil and a quad over the whole target writes one wherever
    /// the stencil stayed zero. What is still zero at the end is inside every
    /// clip. That is their intersection, for any number of clips of any shape
    /// at any angle, and nothing ever computed it as geometry.
    ///
    /// The second way replaced a narrower one that handled "one path, and
    /// rectangles around it" by trimming the path's cover quad to the
    /// rectangles' *device bounds* -- which is the rectangle only while nothing
    /// is rotated, and let ink through the corners of the bounding box when
    /// something was. And it refused two paths, or two rectangles at different
    /// angles, outright; a refused clip is a frame that is not presented.
    fn set_clip(
        &mut self,
        target: &RenderTarget,
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        self.clip = clip.map(|plan| (target.identity(), plan.id));
        // Lifting a clip clears nothing. An unclipped draw uses a state with
        // the depth test *off*, so what the depth buffer still holds cannot
        // reach it — and a full-screen clear to prove a point nobody asks is
        // work for nothing. Setting a clip does clear, because the previous
        // clip's zeros would otherwise let its area through as well: two clips
        // in sequence would draw through their union.
        let Some(region) = clip else { return Ok(()) };

        self.build_pipeline()?;
        let size = target.size();
        let at = |x: f32, y: f32| Vertex::at(x, y, size, [0.0; 4]);

        // What to draw, worked out before anything is bound: the vertices, and
        // for the general case which ranges of them are each clip's winding
        // fan. `passes` empty means the one-quad case.
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut passes: Vec<(u32, u32, FillRule)> = Vec::new();
        let inside_at_clear = match region.rect {
            Some(rect) => {
                // The clip's four device corners, which are a rotated quad
                // whenever the camera is not upright. Drawn as two triangles in
                // the order the corners come back, so the quad is right at any
                // orientation rather than only at the axis-aligned one an
                // (x0, y0)-(x1, y1) pair can express.
                let corner = |p: stage_core::Point| at(p.x.to_pt() as f32, p.y.to_pt() as f32);
                let [a, b, c, d] = rect.corners();
                vertices.extend_from_slice(&[
                    corner(a),
                    corner(b),
                    corner(c),
                    corner(a),
                    corner(c),
                    corner(d),
                ]);
                false
            }
            None => {
                for shape in region.shapes() {
                    let contours = shape
                        .path
                        .flatten(shape.transform, stage_render::raster::DEFAULT_TOLERANCE);
                    let start = vertices.len() as u32;
                    for contour in &contours {
                        let points = &contour.points;
                        if points.len() < 3 {
                            continue;
                        }
                        for pair in points[1..].windows(2) {
                            vertices.push(at(points[0][0] as f32, points[0][1] as f32));
                            vertices.push(at(pair[0][0] as f32, pair[0][1] as f32));
                            vertices.push(at(pair[1][0] as f32, pair[1][1] as f32));
                        }
                    }
                    // A clip with nothing inside it still gets its pass: an
                    // empty fan leaves the stencil at zero everywhere, the
                    // exclusion then covers the whole target, and the chain
                    // admits nothing -- which is what an empty clip means.
                    passes.push((start, vertices.len() as u32, shape.fill_rule));
                }
                // And the quad every exclusion draws, over the whole target.
                let (w, h) = (size.0 as f32, size.1 as f32);
                vertices.extend_from_slice(&[
                    at(0.0, 0.0),
                    at(w, 0.0),
                    at(0.0, h),
                    at(w, 0.0),
                    at(w, h),
                    at(0.0, h),
                ]);
                true
            }
        };
        let whole = vertices.len() as u32 - 6;
        let buffer = self.vertex_buffer(&vertices)?;

        let context = self.context.as_raw();
        let pipeline = self.pipeline.as_ref().expect("just built");
        let mut views = [target.view.as_raw()];
        let viewport = target.viewport();
        // The shader emits depth zero and has no way to be told otherwise, so
        // the "outside" value comes from the viewport: a depth range of one to
        // one maps everything drawn through it to one.
        let outside = sys::D3D11_VIEWPORT { MinDepth: 1.0, MaxDepth: 1.0, ..viewport };
        let mut buffers = [buffer.as_raw()];
        let strides = [size_of::<Vertex>() as u32];
        let offsets = [0u32];
        // SAFETY: `context` is this device's own, held `&mut`; the pipeline,
        // the buffer and the target's views were made on this device and are
        // live; every array is a live local; each draw range is inside
        // `vertices`, which is what the buffer holds.
        unsafe {
            let vtable = &*(*context).vtable;
            // Stencil too, not only depth: a path clip runs a winding pass
            // through the same buffer a fill does, and starting on somebody
            // else's leftovers would cut the clip to a shape nobody asked for.
            (vtable.ClearDepthStencilView)(
                context,
                target.stencil.as_raw(),
                sys::D3D11_CLEAR_DEPTH | sys::D3D11_CLEAR_STENCIL,
                if inside_at_clear { 0.0 } else { 1.0 },
                0,
            );
            (vtable.OMSetRenderTargets)(context, 1, views.as_mut_ptr(), target.stencil.as_raw());
            (vtable.RSSetViewports)(context, 1, &raw const viewport);
            pipeline.bind(context);
            (vtable.IASetVertexBuffers)(
                context,
                0,
                1,
                buffers.as_mut_ptr(),
                strides.as_ptr(),
                offsets.as_ptr(),
            );
            if passes.is_empty() {
                pipeline.begin_clip(context);
                (vtable.Draw)(context, 6, whole);
            }
            for &(start, end, rule) in &passes {
                // Winding first, then "outside" wherever it left nothing.
                if end > start {
                    pipeline.begin_stencil(context, rule, false);
                    (vtable.Draw)(context, end - start, start);
                }
                pipeline.begin_clip_exclude(context);
                (vtable.RSSetViewports)(context, 1, &raw const outside);
                (vtable.Draw)(context, 6, whole);
                (vtable.RSSetViewports)(context, 1, &raw const viewport);
                // **Wiped, not covered.** The exclusion draws where the
                // stencil is zero and so leaves the winding exactly where it
                // was; left there, it would be the first thing the next clip's
                // pass -- or the next fill's cover -- found.
                (vtable.ClearDepthStencilView)(
                    context,
                    target.stencil.as_raw(),
                    sys::D3D11_CLEAR_STENCIL,
                    1.0,
                    0,
                );
            }
        }
        Ok(())
    }

    /// Finds room in the dynamic vertex buffer for a run of `vertices`, and
    /// says which vertex it starts at.
    ///
    /// **After the runs before it, never over them.** Their draws are queued,
    /// not done, and may not have read their vertices yet. Every run used to be
    /// written from the start with `WRITE_DISCARD`, which asks the driver to
    /// put fresh storage under the buffer each time -- as many times a frame as
    /// the frame has runs, with the earlier runs' draws still waiting in the
    /// same command buffer. The AMD driver this project presents on got that
    /// wrong: a discard handed back storage those draws had not read yet, and
    /// on a slide of linked plots the words in the first run were drawn from
    /// the lines' vertices -- a title cut to "Model D", an axis label to "Al",
    /// on whichever frames the GPU was still behind a present. Seen after
    /// every rebuild under `stage watch` and never in a test, which waits for
    /// the GPU before each frame (26 October 2026).
    ///
    /// So a run is appended with `WRITE_NO_OVERWRITE`, a promise not to touch
    /// what came before, and the storage is thrown away once a frame, once the
    /// frame has been handed over and nothing waiting to be submitted reads it
    /// ([`Device::frame_submitted`]).
    ///
    /// A frame that does not fit moves to a buffer big enough for all of it, so
    /// the next one does, and keeps the one it outgrew until it is handed over.
    /// The buffer survives frames: that is the whole point of it being dynamic.
    /// A frame past [`MOST_VERTICES`] starts the buffer over instead, after
    /// submitting what is queued, so that what reads the old storage is work
    /// the driver already has.
    fn make_room(&mut self, vertices: usize) -> Result<usize> {
        self.build_pipeline()?;
        if self.buffer.is_some() && self.written + vertices <= self.capacity {
            return Ok(self.written);
        }
        let frame = self.frame_vertices + vertices;
        if self.buffer.is_some() && vertices <= self.capacity && frame > MOST_VERTICES {
            let context = self.context.as_raw();
            // SAFETY: `context` is this device's own, held `&mut`.
            unsafe { ((*(*context).vtable).Flush)(context) };
            self.written = 0;
            return Ok(0);
        }
        let capacity = frame.min(MOST_VERTICES).max(vertices).next_power_of_two().max(1024);
        let desc = sys::D3D11_BUFFER_DESC {
            ByteWidth: (capacity * size_of::<Vertex>()) as u32,
            Usage: sys::D3D11_USAGE_DYNAMIC,
            BindFlags: sys::D3D11_BIND_VERTEX_BUFFER,
            CPUAccessFlags: sys::D3D11_CPU_ACCESS_WRITE,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut buffer: *mut sys::ID3D11Buffer = ptr::null_mut();
        let device = self.device.as_raw();
        // SAFETY: `device` is live and `desc` is a live local; a dynamic buffer
        // takes no initial data.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateBuffer;
            f(device, &raw const desc, ptr::null(), &raw mut buffer)
        };
        check("ID3D11Device::CreateBuffer (dynamic)", hr)?;
        // SAFETY: the call succeeded, so `buffer` holds a reference this takes.
        let buffer = unsafe { ComPtr::from_raw(buffer) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateBuffer (dynamic)", E_POINTER))?;
        if let Some(outgrown) = self.buffer.replace(buffer) {
            self.outgrown.push(outgrown);
        }
        self.capacity = capacity;
        self.written = 0;
        self.fresh = true;
        Ok(0)
    }

    /// Copies the pending vertices into the dynamic buffer from vertex `start`.
    ///
    /// A run at the start discards what is there, so the driver hands back
    /// fresh storage rather than waiting for the last frame's draws to finish
    /// reading the old; a run after others promises to leave theirs alone.
    /// Which one is [`Device::make_room`]'s to say.
    fn write_pending(&mut self, start: usize) -> Result<()> {
        let Some(buffer) = self.buffer.as_ref() else { return Ok(()) };
        let context = self.context.as_raw();
        let mut mapped =
            sys::D3D11_MAPPED_SUBRESOURCE { pData: ptr::null_mut(), RowPitch: 0, DepthPitch: 0 };
        let how = match start {
            0 => sys::D3D11_MAP_WRITE_DISCARD,
            _ => sys::D3D11_MAP_WRITE_NO_OVERWRITE,
        };
        // SAFETY: `buffer` is a live dynamic buffer created with
        // `CPU_ACCESS_WRITE`; subresource 0 is its only one; `mapped` is a live
        // local for the driver to fill in.
        let hr = unsafe {
            let f = (*(*context).vtable).Map;
            f(context, buffer.as_raw().cast::<sys::ID3D11Resource>(), 0, how, 0, &raw mut mapped)
        };
        check("ID3D11DeviceContext::Map (vertices)", hr)?;
        if start == 0 && !self.fresh {
            self.discards += 1;
        }
        self.fresh = false;
        if !mapped.pData.is_null() {
            // SAFETY: the mapping covers the buffer, in which `make_room` made
            // room for `pending.len()` vertices from `start`.
            unsafe {
                ptr::copy_nonoverlapping(
                    self.pending.as_ptr(),
                    mapped.pData.cast::<Vertex>().add(start),
                    self.pending.len(),
                );
            }
        }
        // SAFETY: the buffer was just mapped and nothing else has unmapped it.
        unsafe {
            let f = (*(*context).vtable).Unmap;
            f(context, buffer.as_raw().cast::<sys::ID3D11Resource>(), 0);
        }
        self.written = start + self.pending.len();
        self.frame_vertices += self.pending.len();
        Ok(())
    }

    /// Forgets which clip is in the depth buffer, so the next clipped draw
    /// lays its own down.
    ///
    /// A `ClipId` means something only in the list that numbered it: every
    /// `RenderList` counts its clips from nought, and a frame is several lists
    /// drawn into one target -- the slide, then each overlay. Remembering the
    /// clip by its number from one list to the next took an overlay's first
    /// clip for the slide's last one whenever their numbers agreed, and cut the
    /// overlay by the slide's clip (`tests/recordings.rs`). So each list starts
    /// with nothing remembered, as a frame and a layer already did.
    pub(crate) fn forget_clip(&mut self) {
        self.clip = None;
    }

    /// Says the frame drawn so far has been handed to the driver, so the next
    /// run of fills may start the vertex buffer over.
    ///
    /// After a present, and in a read-back once it has submitted. A discard
    /// then puts fresh storage under draws that are only in submitted work,
    /// which is the case the driver gets right: see [`Device::make_room`] for
    /// the case it did not.
    pub(crate) fn frame_submitted(&mut self) {
        self.written = 0;
        self.frame_vertices = 0;
        self.outgrown.clear();
    }

    /// Draws one region of a texture into the target.
    ///
    /// `source` is in the texture's *source pixels* and `place` maps those to
    /// device pixels — the same two things the software renderer takes.
    ///
    /// # Matching the software renderer
    ///
    /// The level is chosen by [`stage_render::Texture::level_for_transform`],
    /// which is the software renderer's own rule, and that level is uploaded on
    /// its own so nothing on the GPU picks a different one. The pixels go up
    /// **premultiplied**, exactly as stored, because that is what may be
    /// interpolated. What is left to differ is the precision of the bilinear
    /// weights, which the agreement tests measure rather than assume.
    pub fn draw_image(
        &mut self,
        target: &RenderTarget,
        texture: &stage_render::Texture,
        source: stage_core::Rect,
        place: stage_core::Transform,
        opacity: f32,
        clip: Option<stage_render::ClipPlan<'_>>,
    ) -> Result<()> {
        // Anything queued must land first: z-order is draw order (§12), and a
        // run of fills held back past this image would surface above it.
        self.flush(target)?;
        if clip.map(|plan| (target.identity(), plan.id)) != self.clip {
            self.set_clip(target, clip)?;
        }
        let clipped = clip.is_some();

        let level = texture.level_for_transform(place);

        // Texture coordinates are normalised over the *source* size rather than
        // the level's: a capped texture has a level 0 smaller than the source,
        // and normalising by the level would shift the image.
        let (source_w, source_h) = texture.source_size();
        let whole = stage_core::Rect::from_origin_size(
            stage_core::Point::ZERO,
            stage_core::Size::new(
                stage_core::Abs::pt(f64::from(source_w.max(1))),
                stage_core::Abs::pt(f64::from(source_h.max(1))),
            ),
        );

        let view =
            self.image_view(texture, Slot::Level(level), texture.level_premultiplied(level))?;
        self.draw_quad(target, view, Patch { quad: source, over: whole }, place, opacity, clipped)?;

        // A detail window is a sharper patch over part of the source, loaded as
        // a viewer zooms in (ADR-0014). The software renderer chooses between it
        // and the level *per sample point*, on a half-open rectangle in source
        // coordinates; drawing that same rectangle as a second quad on top is
        // the same choice, made per fragment instead.
        //
        // Both quads, not one: outside the window the level is still what is
        // wanted, and the window rarely covers the whole figure.
        let Some(region) = texture.detail_region() else { return Ok(()) };
        let Some(pixels) = texture.detail_premultiplied(level) else { return Ok(()) };
        let patch = source.intersect(region);
        if patch.max.x <= patch.min.x || patch.max.y <= patch.min.y {
            return Ok(());
        }
        let view = self.image_view(texture, Slot::Detail(texture.detail_age()), pixels)?;
        self.draw_quad(target, view, Patch { quad: patch, over: region }, place, opacity, clipped)
    }

    /// One textured quad: `quad` of the source, drawn where `place` puts it.
    ///
    /// See [`Patch`] for what the two rectangles mean.
    ///
    /// `over` is the part of the source the texture's `0..1` spans — the whole
    /// source for a mip level, the window's own rectangle for a detail window.
    /// Separating it from `quad` is what lets a patch be drawn from a texture
    /// that holds only the patch.
    fn draw_quad(
        &mut self,
        target: &RenderTarget,
        view: *mut sys::ID3D11ShaderResourceView,
        patch: Patch,
        place: stage_core::Transform,
        opacity: f32,
        clipped: bool,
    ) -> Result<()> {
        let Patch { quad, over } = patch;
        let (u0, v0) = (over.min.x.to_pt(), over.min.y.to_pt());
        let (uw, vh) = (
            (over.max.x.to_pt() - u0).max(f64::MIN_POSITIVE),
            (over.max.y.to_pt() - v0).max(f64::MIN_POSITIVE),
        );
        let size = target.size();
        let corner = |x: f64, y: f64| {
            let point =
                place.apply(stage_core::Point::new(stage_core::Abs::pt(x), stage_core::Abs::pt(y)));
            Vertex::textured(
                point.x.to_pt() as f32,
                point.y.to_pt() as f32,
                size,
                [1.0, 1.0, 1.0, opacity],
                [((x - u0) / uw) as f32, ((y - v0) / vh) as f32],
            )
        };
        let (x0, y0) = (quad.min.x.to_pt(), quad.min.y.to_pt());
        let (x1, y1) = (quad.max.x.to_pt(), quad.max.y.to_pt());
        let vertices = [
            corner(x0, y0),
            corner(x1, y0),
            corner(x0, y1),
            corner(x1, y0),
            corner(x1, y1),
            corner(x0, y1),
        ];

        let buffer = self.vertex_buffer(&vertices)?;
        let context = self.context.as_raw();
        let pipeline = self.pipeline.as_ref().expect("built by `image_view`");
        let mut views = [target.view.as_raw()];
        let viewport = target.viewport();
        let mut buffers = [buffer.as_raw()];
        let strides = [size_of::<Vertex>() as u32];
        let offsets = [0u32];

        // SAFETY: `context` is this device's own, held `&mut`; the pipeline and
        // the view were built on this device; every array is a live local
        // outliving the calls that read it. No stencil pass: the quad is a
        // rectangle, so there is nothing to work out about what is inside it.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetRenderTargets)(context, 1, views.as_mut_ptr(), target.stencil.as_raw());
            (vtable.RSSetViewports)(context, 1, &raw const viewport);
            pipeline.bind(context);
            pipeline.begin_cover_without_stencil(context, clipped);
            pipeline.bind_image(context, view);
            (vtable.IASetVertexBuffers)(
                context,
                0,
                1,
                buffers.as_mut_ptr(),
                strides.as_ptr(),
                offsets.as_ptr(),
            );
            (vtable.Draw)(context, vertices.len() as u32, 0);
        }
        Ok(())
    }

    /// A view of one level of a texture, uploading it if it is not held.
    ///
    /// Keyed on [`stage_render::TextureId`] and the level. The obvious key was
    /// `(ResourceId, level)` and it was **wrong**: a `ResourceId` is unique
    /// within one deck and not between decks, so that cache served one deck's
    /// figure for another's. It cost a title slide, and no isolated test could
    /// see it because they all use a single deck.
    ///
    /// A `TextureId` is minted per texture and unique for the life of the
    /// process, so this is sound by construction rather than by an argument
    /// about which addresses can be reused.
    fn image_view(
        &mut self,
        texture: &stage_render::Texture,
        slot: Slot,
        pixels: (u32, u32, &[u8]),
    ) -> Result<*mut sys::ID3D11ShaderResourceView> {
        let key = (texture.uid(), slot);
        if let Some(view) = self.uploads.get(key) {
            return Ok(view);
        }
        // About to hold pixels for this texture, so whatever is held for the
        // ones it replaced is held for nothing. Before the upload rather than
        // after, so the dead frame's bytes are not counted against the budget
        // the new one is admitted under.
        self.uploads.retire_predecessors(texture.lineage(), texture.uid());
        // A texture that took another's place is a film's next picture, or a
        // live image's next state, and there will be another after it. Its
        // pixels go into the storage an earlier one was in, when that is the
        // same shape (see `SPARES` for which): making a texture for every
        // picture of a 4K film cost
        // 4 to 22 ms of the worker a picture (`CreateTexture2D` with 33 MB),
        // the frame loop waiting on it, and a writable texture refilled in
        // place is a copy into memory the driver already has.
        let (width, height, _) = pixels;
        if let Some(spare) = self.uploads.take_spare(texture.lineage(), slot, (width, height)) {
            match self.refill(&spare, pixels) {
                Ok(()) => {
                    self.uploads.refilled += 1;
                    return Ok(self.uploads.insert(key, spare));
                }
                // The spare is dropped and a texture made for these pixels:
                // a refill that failed costs the saving, not the picture.
                Err(_) => drop(spare),
            }
        }
        // The first picture of a run is made unchangeable, as a figure is,
        // because nothing says yet that it will be replaced; the second and
        // third are made writable, so that the ones after can be written into
        // them in turn.
        let replaceable = texture.lineage() != texture.uid();
        self.upload(key, texture.lineage(), pixels, replaceable)
    }

    /// Writes a picture into a writable texture made for one of its size.
    ///
    /// Discarding what was there: a draw already submitted that reads it keeps
    /// the old pixels, because the driver hands back fresh memory for a
    /// discarding map of a texture still in use.
    fn refill(
        &mut self,
        upload: &Upload,
        (width, height, pixels): (u32, u32, &[u8]),
    ) -> Result<()> {
        let (pitch, needed) = upload_extent(width, height)
            .ok_or_else(|| Error::new("Device::refill (image too large)", E_INVALIDARG))?;
        if pixels.len() < needed || upload.size != (width, height) || !upload.writable {
            return Err(Error::new("Device::refill (not this texture's shape)", E_INVALIDARG));
        }
        let context = self.context.as_raw();
        let resource = sys::ID3D11Texture2D::as_resource(upload.texture.as_raw());
        let mut mapped =
            sys::D3D11_MAPPED_SUBRESOURCE { pData: ptr::null_mut(), RowPitch: 0, DepthPitch: 0 };
        // SAFETY: `context` is this device's own, held `&mut`; the texture was
        // made on this device with `D3D11_USAGE_DYNAMIC` and CPU write access,
        // one level, so subresource 0 may be mapped for a discarding write.
        let hr = unsafe {
            ((*(*context).vtable).Map)(
                context,
                resource,
                0,
                sys::D3D11_MAP_WRITE_DISCARD,
                0,
                &raw mut mapped,
            )
        };
        check("ID3D11DeviceContext::Map (image)", hr)?;
        let rows = pitch as usize;
        let stride = mapped.RowPitch as usize;
        if !mapped.pData.is_null() && stride >= rows {
            // SAFETY: a mapped texture of `height` rows is `height * RowPitch`
            // writable bytes until `Unmap`, and nothing else touches them
            // until then.
            let into = unsafe {
                std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), stride * height as usize)
            };
            copy_rows(&pixels[..needed], rows, into, stride);
        }
        // SAFETY: balances the `Map` above, on the same subresource.
        unsafe { ((*(*context).vtable).Unmap)(context, resource, 0) };
        if mapped.pData.is_null() || stride < rows {
            return Err(Error::new("ID3D11DeviceContext::Map (image)", E_POINTER));
        }
        Ok(())
    }

    /// The rest of [`Device::image_view`], once the cache has missed and there
    /// is no texture to refill.
    ///
    /// `writable` makes a texture the next picture of a film can be written
    /// into ([`Device::refill`]); otherwise it is unchangeable, which is what
    /// a figure is.
    ///
    /// Refuses a pixel buffer shorter than the picture it claims to be, with
    /// `E_INVALIDARG`. See [`upload_extent`].
    fn upload(
        &mut self,
        key: (TextureId, Slot),
        lineage: TextureId,
        (width, height, pixels): (u32, u32, &[u8]),
        writable: bool,
    ) -> Result<*mut sys::ID3D11ShaderResourceView> {
        // The driver is about to be handed `pixels.as_ptr()` and a row pitch,
        // and it reads `height` rows of `pitch` bytes from there without ever
        // being told how long the slice is. Everything that reaches here today
        // produces the right length, and the cost of that being wrong once is
        // reading past the end of a `Vec` -- so it is checked rather than
        // trusted, in arithmetic that cannot itself overflow into agreement.
        let (pitch, needed) = upload_extent(width, height)
            .ok_or_else(|| Error::new("Device::upload (image too large)", E_INVALIDARG))?;
        if pixels.len() < needed {
            return Err(Error::new("Device::upload (short pixel buffer)", E_INVALIDARG));
        }

        self.build_pipeline()?;
        let desc = sys::D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: sys::DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: sys::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if writable { sys::D3D11_USAGE_DYNAMIC } else { sys::D3D11_USAGE_IMMUTABLE },
            BindFlags: sys::D3D11_BIND_SHADER_RESOURCE,
            CPUAccessFlags: if writable { sys::D3D11_CPU_ACCESS_WRITE } else { 0 },
            MiscFlags: 0,
        };
        let data = sys::D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast::<std::ffi::c_void>(),
            // The pitch checked above, not `width * 4` computed again: the
            // point of the check is that the driver is given the same number
            // the slice was measured against.
            SysMemPitch: pitch,
            SysMemSlicePitch: 0,
        };
        let mut uploaded: *mut sys::ID3D11Texture2D = ptr::null_mut();
        let device = self.device.as_raw();
        // SAFETY: `device` is live; `desc` and `data` are live locals, and
        // `pixels` outlives the call and holds `width * height * 4` bytes,
        // which is what the descriptor and pitch describe.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateTexture2D;
            f(device, &raw const desc, &raw const data, &raw mut uploaded)
        };
        check("ID3D11Device::CreateTexture2D (image)", hr)?;
        // SAFETY: the call succeeded, so `uploaded` holds a reference.
        let uploaded = unsafe { ComPtr::from_raw(uploaded) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateTexture2D (image)", E_POINTER))?;

        let mut view: *mut sys::ID3D11ShaderResourceView = ptr::null_mut();
        // SAFETY: `device` and the texture are live and owned here; a null
        // descriptor asks for the resource's own format and all its levels,
        // of which there is one.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateShaderResourceView;
            f(
                device,
                sys::ID3D11Texture2D::as_resource(uploaded.as_raw()),
                ptr::null(),
                &raw mut view,
            )
        };
        check("ID3D11Device::CreateShaderResourceView", hr)?;
        // SAFETY: the call succeeded, so `view` holds a reference this takes.
        let view = unsafe { ComPtr::from_raw(view) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateShaderResourceView", E_POINTER))?;

        Ok(self.uploads.insert(
            key,
            Upload {
                view,
                texture: uploaded,
                bytes: needed,
                lineage,
                slot: key.1,
                size: (width, height),
                writable,
            },
        ))
    }

    /// Uploads vertices into an immutable buffer.
    fn vertex_buffer(&self, vertices: &[Vertex]) -> Result<ComPtr<sys::ID3D11Buffer>> {
        let desc = sys::D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of_val(vertices) as u32,
            Usage: sys::D3D11_USAGE_IMMUTABLE,
            BindFlags: sys::D3D11_BIND_VERTEX_BUFFER,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let data = sys::D3D11_SUBRESOURCE_DATA {
            pSysMem: vertices.as_ptr().cast::<std::ffi::c_void>(),
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut buffer: *mut sys::ID3D11Buffer = ptr::null_mut();
        let device = self.device.as_raw();
        // SAFETY: `device` is live; `desc` and `data` are live locals whose
        // contents describe `vertices`, which outlives the call.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateBuffer;
            f(device, &raw const desc, &raw const data, &raw mut buffer)
        };
        check("ID3D11Device::CreateBuffer", hr)?;
        // SAFETY: the call succeeded, so `buffer` holds a reference this takes.
        unsafe { ComPtr::from_raw(buffer) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateBuffer", E_POINTER))
    }

    /// Copies a render target back to the CPU as tightly packed RGBA rows.
    ///
    /// This exists for tests and for ADR-0004's validation strategy — one
    /// `RenderList`, both backends, diff the pixels — rather than for
    /// presenting, which never reads a frame back.
    pub fn read_back(&mut self, target: &RenderTarget) -> Result<Vec<u8>> {
        // Anything queued has to land before it can be read. A caller that had
        // to remember would eventually not, and the symptom would be a frame
        // missing its last run of fills.
        self.flush(target)?;
        let staging = self.staging(target.width, target.height)?;
        let context = self.context.as_raw();

        // A multisampled surface cannot be copied to a staging texture, and
        // averaging it down is the whole point besides: the resolve is what
        // turns per-sample coverage into an antialiased pixel.
        let source = if target.samples > 1 { &target.resolved } else { &target.texture };
        // SAFETY: every resource is live and owned here. The resolve's two
        // surfaces have identical descriptors but for the sample count, and the
        // copy's differ only in usage and CPU access, which is what each call
        // requires. `Flush` is not needed before `Map`, which synchronises on
        // its own, but costs nothing and makes the ordering explicit.
        unsafe {
            let vtable = &*(*context).vtable;
            if target.samples > 1 {
                (vtable.ResolveSubresource)(
                    context,
                    sys::ID3D11Texture2D::as_resource(target.resolved.as_raw()),
                    0,
                    sys::ID3D11Texture2D::as_resource(target.texture.as_raw()),
                    0,
                    sys::DXGI_FORMAT_R8G8B8A8_UNORM,
                );
            }
            (vtable.CopyResource)(
                context,
                sys::ID3D11Texture2D::as_resource(staging.as_raw()),
                sys::ID3D11Texture2D::as_resource(source.as_raw()),
            );
            (vtable.Flush)(context);
        }
        self.frame_submitted();

        let mut mapped =
            sys::D3D11_MAPPED_SUBRESOURCE { pData: ptr::null_mut(), RowPitch: 0, DepthPitch: 0 };
        // SAFETY: `staging` is a live staging texture created with
        // `CPU_ACCESS_READ`, subresource 0 is its only one, and `mapped` is a
        // live local for the driver to fill in.
        let hr = unsafe {
            let f = (*(*context).vtable).Map;
            f(
                context,
                sys::ID3D11Texture2D::as_resource(staging.as_raw()),
                0,
                sys::D3D11_MAP_READ,
                0,
                &raw mut mapped,
            )
        };
        check("ID3D11DeviceContext::Map", hr)?;

        let width = target.width as usize;
        let height = target.height as usize;
        let mut pixels = vec![0u8; width * height * 4];
        if mapped.pData.is_null() {
            unmap(context, &staging);
            return Err(Error::new("ID3D11DeviceContext::Map", E_POINTER));
        }
        // The driver picks its own row alignment, so `RowPitch` is **not**
        // width times four. Copying the whole mapped block as one slice is the
        // classic way to get a sheared image out of this.
        for y in 0..height {
            let source_offset = y * mapped.RowPitch as usize;
            // SAFETY: the mapping covers `RowPitch * height` bytes, so this row
            // is inside it, and `width * 4` is at most one row of it. The
            // destination row is inside a `Vec` sized for exactly this.
            unsafe {
                let source = mapped.pData.cast::<u8>().add(source_offset);
                ptr::copy_nonoverlapping(source, pixels.as_mut_ptr().add(y * width * 4), width * 4);
            }
        }

        unmap(context, &staging);
        Ok(pixels)
    }
}

/// The whole-pixel box covering every contour, clamped to the target.
///
/// `None` when there is nothing on screen to cover. Whole pixels because a
/// cover quad stopping mid-pixel would leave a sliver of the path unpainted,
/// and the box is only ever a bound -- painting a pixel the path does not reach
/// costs nothing, because the stencil says it is outside.
fn device_bounds(contours: &[Contour], size: (u32, u32)) -> Option<[f32; 4]> {
    let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
    let (mut x1, mut y1) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in contours.iter().flat_map(|c| &c.points) {
        x0 = x0.min(point[0]);
        y0 = y0.min(point[1]);
        x1 = x1.max(point[0]);
        y1 = y1.max(point[1]);
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let x0 = x0.floor().clamp(0.0, width);
    let y0 = y0.floor().clamp(0.0, height);
    let x1 = x1.ceil().clamp(0.0, width);
    let y1 = y1.ceil().clamp(0.0, height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32])
}

/// Releases a mapping.
fn unmap(context: *mut sys::ID3D11DeviceContext, texture: &ComPtr<sys::ID3D11Texture2D>) {
    // SAFETY: `context` is a live immediate context and `texture` is the live,
    // currently-mapped staging texture the caller just mapped.
    unsafe {
        let f = (*(*context).vtable).Unmap;
        f(context, sys::ID3D11Texture2D::as_resource(texture.as_raw()), 0);
    }
}

/// How many bytes of uploaded image levels a device holds by default.
///
/// The figures on one slide several times over, so stepping back and forth
/// across neighbouring slides re-uploads nothing. Smaller than the CPU-side
/// budget in ADR-0014, because this holds one chosen level of each texture
/// rather than a whole mip chain.
const DEFAULT_UPLOAD_BUDGET: usize = 256 * 1024 * 1024;

/// How many replaced textures of a film are kept, and must be, before the
/// oldest is written into.
///
/// Two, so that a picture goes into the texture of the picture *before* the
/// one it replaces, never into the one just replaced: that one may still be
/// being drawn, and a discarding `Map` of a texture the GPU has not finished
/// with waits for it. Refilling the texture just replaced held the GPU worker
/// 14 ms a picture in `Map` on the radon talk's 4K film, on this machine's
/// integrated card; going round two, the `Map` took 12 microseconds. A 4K
/// film then holds two textures, 66 MB, counted in the budget, and the spare
/// is the first thing evicted from it.
const SPARES: usize = 2;

/// One uploaded texture level and the view of it.
struct Upload {
    view: ComPtr<sys::ID3D11ShaderResourceView>,
    /// What the view is of: kept so that a writable one can be refilled, and
    /// so the view stays valid (a view does keep its resource alive).
    texture: ComPtr<sys::ID3D11Texture2D>,
    bytes: usize,
    /// Which run of replacements the texture belongs to; see
    /// [`Uploads::retire_predecessors`].
    lineage: TextureId,
    /// Which of the texture's pixels it holds, and their size: what a later
    /// texture of the same lineage must match to be written into it.
    slot: Slot,
    size: (u32, u32),
    /// Whether it was made to be written into again ([`Device::refill`]).
    writable: bool,
}

/// Uploaded image levels, bounded by bytes and evicted least-recently-used.
///
/// Bounded rather than a free-for-all, because a long deck's figures are more
/// than a card wants to hold and an unbounded cache in a presentation that runs
/// for an hour is a leak with a different name. Least-recently-used because a
/// presenter moves between neighbouring slides, so what was drawn least
/// recently is what is furthest from where they are.
/// Which of a texture's pixels an upload holds.
///
/// A texture is not one image: it is a mip chain, and possibly a detail window
/// over part of it. Both are uploaded separately and both are cached, so the
/// key has to say which — a bare level number cannot.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Slot {
    /// A mip level.
    Level(usize),
    /// The detail window, at the age it had when it was uploaded.
    ///
    /// The age rather than nothing, because a detail window is replaced *in
    /// place* as a viewer zooms: the texture keeps its identity and the pixels
    /// change under it. Keying on identity alone would serve the window from
    /// the previous zoom for the rest of the talk.
    Detail(u32),
}

/// A stopwatch on the GPU's own clock.
///
/// # Why this exists rather than an `Instant` around the draw
///
/// Nothing on the CPU knows when the GPU finished. Two ways of asking were
/// tried and both are wrong, which is the whole reason this type is here:
///
/// - [`Device::flush`] is the *batch* flush. It drains queued fills into one
///   draw call and does not wait, so a clock stopped after it measures how long
///   the CPU took to *describe* the frame.
/// - [`Device::read_back`] does wait, and costs about 8.7 ms doing it on a
///   1920x1080 eight-sample target — larger than what is being measured, and
///   noisy enough to swamp it. An experiment built on it reported that one
///   deck's figures cost minus sixteen milliseconds.
///
/// A timestamp query is the GPU writing down its own clock as it passes a point
/// in the command stream. It adds no synchronisation and moves no pixels, and
/// the number is what the GPU did rather than what the CPU waited for.
///
/// # The disjoint query is not optional
///
/// A GPU changes clock rate while working. `TIMESTAMP_DISJOINT` brackets the
/// window and reports both the tick rate to divide by *and* whether the rate
/// changed inside it. If it did, every timestamp in that window is meaningless
/// and [`Device::read_timing`] answers `None` — which callers must treat as
/// "measure again", never as zero.
pub struct Timer {
    disjoint: ComPtr<sys::ID3D11Query>,
    start: ComPtr<sys::ID3D11Query>,
    end: ComPtr<sys::ID3D11Query>,
}

/// How long a GPU timestamp query gets to answer before the measurement is
/// abandoned.
///
/// One second, against a window that is one frame long: anything past it is not
/// a busy GPU, it is a device that is not going to answer. The consequence of
/// the bound being hit is a `None` from [`Device::read_timing`], which its
/// callers already treat as "measure again".
pub const TIMING_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

impl Device {
    /// Makes a stopwatch. See [`Timer`].
    pub fn timer(&mut self) -> Result<Timer> {
        Ok(Timer {
            disjoint: self.query(sys::D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            start: self.query(sys::D3D11_QUERY_TIMESTAMP)?,
            end: self.query(sys::D3D11_QUERY_TIMESTAMP)?,
        })
    }

    /// One query of a kind.
    fn query(&mut self, kind: u32) -> Result<ComPtr<sys::ID3D11Query>> {
        let desc = sys::D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 };
        let mut query: *mut sys::ID3D11Query = ptr::null_mut();
        let device = self.device.as_raw();
        // SAFETY: `device` is live and owned here; `desc` is a live local, and
        // `query` is a live out-parameter the call fills or leaves null.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateQuery;
            f(device, &raw const desc, &raw mut query)
        };
        check("ID3D11Device::CreateQuery", hr)?;
        // SAFETY: the call succeeded, so `query` holds a reference this takes.
        unsafe { ComPtr::from_raw(query) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateQuery", E_POINTER))
    }

    /// Marks the start of a timed window.
    ///
    /// The disjoint query is *begun* and the first timestamp is *ended*, which
    /// looks asymmetric and is correct: a timestamp query has no duration, so
    /// it is an end-only query that records the clock where it sits.
    pub fn begin_timing(&mut self, timer: &Timer) {
        let context = self.context.as_raw();
        // SAFETY: `context` is this device's own, held `&mut`; both queries were
        // created on this device and are alive for the call.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.Begin)(context, sys::ID3D11Query::as_asynchronous(timer.disjoint.as_raw()));
            (vtable.End)(context, sys::ID3D11Query::as_asynchronous(timer.start.as_raw()));
        }
    }

    /// Marks the end of a timed window.
    pub fn end_timing(&mut self, timer: &Timer) {
        let context = self.context.as_raw();
        // SAFETY: as `begin_timing`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.End)(context, sys::ID3D11Query::as_asynchronous(timer.end.as_raw()));
            (vtable.End)(context, sys::ID3D11Query::as_asynchronous(timer.disjoint.as_raw()));
        }
    }

    /// How long the GPU spent between the two marks, in milliseconds.
    ///
    /// `None` when the GPU changed clock rate inside the window, which makes
    /// the timestamps meaningless, **or** when a query did not answer inside
    /// [`TIMING_WITHIN`]. Both are "measure again", not zero.
    ///
    /// Blocks until the GPU reaches the queries. `GetData` answers `S_FALSE`
    /// until then — a success code, not an error, which is why this loops on it
    /// rather than treating it as a failure.
    pub fn read_timing(&mut self, timer: &Timer) -> Result<Option<f64>> {
        let Some(disjoint) =
            self.await_query::<sys::D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(&timer.disjoint)?
        else {
            return Ok(None);
        };
        if disjoint.Disjoint != 0 || disjoint.Frequency == 0 {
            return Ok(None);
        }
        let (Some(start), Some(end)) =
            (self.await_query::<u64>(&timer.start)?, self.await_query::<u64>(&timer.end)?)
        else {
            return Ok(None);
        };
        let ticks = end.saturating_sub(start);
        Ok(Some(ticks as f64 * 1000.0 / disjoint.Frequency as f64))
    }

    /// How long the GPU spent between the two marks, if it has got there;
    /// `None` without waiting when it has not.
    ///
    /// For a measurement taken every frame of a presentation, which must not
    /// make the frame wait for the card: [`Device::read_timing`] spins until
    /// the answer comes, and asked straight after a frame it stalls the
    /// pipeline it is measuring. `Some(None)` is a window the clock changed
    /// rate in -- an answer, and not a time.
    pub fn poll_timing(&mut self, timer: &Timer) -> Result<Option<Option<f64>>> {
        let Some(disjoint) =
            self.poll_query::<sys::D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(&timer.disjoint)?
        else {
            return Ok(None);
        };
        let (Some(start), Some(end)) =
            (self.poll_query::<u64>(&timer.start)?, self.poll_query::<u64>(&timer.end)?)
        else {
            return Ok(None);
        };
        if disjoint.Disjoint != 0 || disjoint.Frequency == 0 {
            return Ok(Some(None));
        }
        let ticks = end.saturating_sub(start);
        Ok(Some(Some(ticks as f64 * 1000.0 / disjoint.Frequency as f64)))
    }

    /// One query's answer if it has one, without flushing or waiting.
    fn poll_query<T: Copy + Default>(
        &mut self,
        query: &ComPtr<sys::ID3D11Query>,
    ) -> Result<Option<T>> {
        let context = self.context.as_raw();
        let mut out = T::default();
        // SAFETY: as `await_query`: the context is this device's own, held
        // `&mut`; the query was created on it; `out` is a live local of the
        // size passed.
        let hr = unsafe {
            let f = (*(*context).vtable).GetData;
            f(
                context,
                sys::ID3D11Query::as_asynchronous(query.as_raw()),
                (&raw mut out).cast::<core::ffi::c_void>(),
                u32::try_from(size_of::<T>()).unwrap_or(u32::MAX),
                sys::D3D11_ASYNC_GETDATA_DONOTFLUSH,
            )
        };
        check("ID3D11DeviceContext::GetData", hr)?;
        Ok((hr == 0).then_some(out))
    }

    /// Spins until one query has an answer, then returns it.
    ///
    /// `None` when [`TIMING_WITHIN`] passes without one. A query a device never
    /// answers — a reset mid-frame, a driver that has stopped — would otherwise
    /// spin this thread for the life of the process, and only tests call it:
    /// the rule here is that a test binary must not wedge the runner, which is
    /// the same rule `driver_answers` is built around.
    fn await_query<T: Copy + Default>(
        &mut self,
        query: &ComPtr<sys::ID3D11Query>,
    ) -> Result<Option<T>> {
        let context = self.context.as_raw();
        let mut out = T::default();
        let deadline = std::time::Instant::now() + TIMING_WITHIN;
        loop {
            // SAFETY: `context` is this device's own, held `&mut`; `query` was
            // created on this device; `out` is a live local of exactly the size
            // passed, which is what the query's data size must be.
            let hr = unsafe {
                let f = (*(*context).vtable).GetData;
                f(
                    context,
                    sys::ID3D11Query::as_asynchronous(query.as_raw()),
                    (&raw mut out).cast::<core::ffi::c_void>(),
                    u32::try_from(size_of::<T>()).unwrap_or(u32::MAX),
                    0,
                )
            };
            check("ID3D11DeviceContext::GetData", hr)?;
            // S_OK means the answer is in `out`; S_FALSE means the GPU has not
            // reached the query yet. Both are success, so the sign test in
            // `check` passes either way and the code itself is the signal.
            if hr == 0 {
                return Ok(Some(out));
            }
            if std::time::Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::yield_now();
        }
    }
}

/// The row pitch and total byte count of an RGBA image, or `None` if either
/// overflows.
///
/// Pure, and separate from [`Device::upload`], because that is the one place in
/// this crate where a **length is not passed at all**: the driver receives a
/// pointer and a pitch and reads `height` rows from there on its own authority.
/// Everything that reaches it today produces a slice of exactly this size, and
/// the cost of that ceasing to be true once is a read past the end of a `Vec`
/// inside somebody else's code, so the arithmetic is done here, checked, and
/// testable on a machine with no GPU in it.
///
/// The pitch comes back as well as the total so that the caller hands the
/// driver the same number the slice was measured against, rather than computing
/// `width * 4` a second time beside the check.
fn upload_extent(width: u32, height: u32) -> Option<(u32, usize)> {
    let pitch = width.checked_mul(4)?;
    let needed = (pitch as usize).checked_mul(height as usize)?;
    Some((pitch, needed))
}

/// Copies rows of `across` bytes, packed one after another in `from`, into
/// `into` at `pitch` bytes apart -- on several cores when there are megabytes
/// of them.
///
/// For a film's picture going into the texture its last one was in. On this
/// machine's integrated card, with a MATLAB pool keeping memory busy, one
/// thread copied a 4K picture's 33 MB in 38 ms, which is longer than a picture
/// of a thirty-a-second film lasts; the bandwidth a copy is given grows with
/// the cores asking for it, as the colour conversion's eight already showed.
fn copy_rows(from: &[u8], across: usize, into: &mut [u8], pitch: usize) {
    let copy = |from: &[u8], into: &mut [u8]| {
        for (row, target) in from.chunks_exact(across).zip(into.chunks_mut(pitch)) {
            target[..across].copy_from_slice(row);
        }
    };
    let height = from.len() / across.max(1);
    let threads = if from.len() < 4 << 20 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(8)
    };
    if threads <= 1 || height < threads {
        copy(from, into);
        return;
    }
    let each = height.div_ceil(threads);
    std::thread::scope(|scope| {
        for (band, target) in from.chunks(each * across).zip(into.chunks_mut(each * pitch)) {
            let copy = &copy;
            scope.spawn(move || copy(band, target));
        }
    });
}

/// Which part of a texture goes where, both in source pixels.
///
/// The two are the same rectangle for a whole mip level and are not for a
/// detail window, which holds only a patch of the source: `over` is what its
/// `0..1` spans, `quad` is the part of that actually being drawn.
#[derive(Clone, Copy)]
struct Patch {
    /// The rectangle of the source to cover.
    quad: stage_core::Rect,
    /// The part of the source the texture's `0..1` spans.
    over: stage_core::Rect,
}

impl Patch {
    /// The whole of a `width` by `height` texture, one texel to a unit: what
    /// drawing a finished layer or frame over a target is.
    fn whole(width: u32, height: u32) -> Self {
        let whole = stage_core::Rect::from_origin_size(
            stage_core::Point::ZERO,
            stage_core::Size::new(
                stage_core::Abs::pt(f64::from(width)),
                stage_core::Abs::pt(f64::from(height)),
            ),
        );
        Self { quad: whole, over: whole }
    }
}

/// A finished frame held apart from the target it was drawn into, for later
/// frames to begin from ([`Device::keep`], [`Device::resume`]).
///
/// What the crosses on joined plots are drawn over (§25): the pointer moves,
/// nothing under the crosses changes, and drawing the slide again for every
/// movement is what made a cross trail the pointer on a slide of a hundred
/// thousand points. One sample per pixel, so it costs what a back buffer
/// does rather than what a multisampled target does.
pub struct Kept {
    texture: ComPtr<sys::ID3D11Texture2D>,
    view: ComPtr<sys::ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

impl Kept {
    /// The size it was made for, in pixels.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

struct Uploads {
    entries: HashMap<(TextureId, Slot), Upload>,
    /// Which key was used when, most recent last.
    order: Vec<(TextureId, Slot)>,
    bytes: usize,
    budget: usize,
    /// How many uploads have been thrown away to stay inside the budget.
    evicted: usize,
    /// How many have been made. `evicted` is only meaningful beside this.
    made: usize,
    /// How many were dropped because the texture they held was replaced.
    ///
    /// Kept apart from `evicted` on purpose. An eviction says the working set
    /// did not fit; a retirement says a film moved on a frame. Counting the
    /// second as the first is what made a deck with one video in it report
    /// that its figures did not fit.
    retired: usize,
    /// Writable uploads whose texture was replaced, kept for a later texture
    /// of the same lineage to be written into rather than made: the storage a
    /// film's earlier pictures were in, waiting for its next ones, oldest
    /// first.
    ///
    /// Counted in `bytes`, because they are held, and the first thing to go
    /// when the budget is exceeded, because they are only a saving. At most
    /// [`SPARES`] of each lineage and slot, and none of a slot the lineage's
    /// newest retirement did not draw.
    spares: Vec<Upload>,
    /// How many uploads went into a spare rather than a texture of their own.
    refilled: usize,
}

impl Uploads {
    fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            bytes: 0,
            budget,
            evicted: 0,
            made: 0,
            retired: 0,
            spares: Vec::new(),
            refilled: 0,
        }
    }

    /// Drops every upload of a texture that `current` has taken the place of.
    ///
    /// `lineage` is what the replaced textures and `current` have in common
    /// (`stage_render::Texture::lineage`). Without this the cache knew only
    /// identities, each new frame of a film was a stranger to it, and the old
    /// frames stayed until the byte budget pushed them out: about a second of
    /// 1080p filled the default budget with pixels nobody would draw again,
    /// evicted the figures on the neighbouring slides to make room for more of
    /// them, and from then on every upload was matched by an eviction -- which
    /// is exactly what [`Device::evictions`] is read as the sign of a deck
    /// that does not fit.
    fn retire_predecessors(&mut self, lineage: TextureId, current: TextureId) {
        let dead = |key: &(TextureId, Slot), upload: &Upload| {
            upload.lineage == lineage && key.0 != current
        };
        if !self.entries.iter().any(|(key, upload)| dead(key, upload)) {
            return;
        }
        let keys: Vec<(TextureId, Slot)> = self
            .entries
            .iter()
            .filter(|(key, upload)| dead(key, upload))
            .map(|(key, _)| *key)
            .collect();
        // Spares of this lineage for a slot it no longer draws -- a level the
        // camera has moved off -- were not wanted, and will not be.
        let mut freed = 0usize;
        self.spares.retain(|spare| {
            let stale = spare.lineage == lineage && !keys.iter().any(|key| key.1 == spare.slot);
            if stale {
                freed += spare.bytes;
            }
            !stale
        });
        let mut dropped = 0usize;
        for key in &keys {
            let Some(upload) = self.entries.remove(key) else { continue };
            dropped += 1;
            if upload.writable {
                self.spares.push(upload);
            } else {
                freed += upload.bytes;
            }
        }
        // The newest of each slot, oldest first: see `SPARES`.
        for key in &keys {
            while self.spares.iter().filter(|s| s.lineage == lineage && s.slot == key.1).count()
                > SPARES
            {
                let Some(oldest) =
                    self.spares.iter().position(|s| s.lineage == lineage && s.slot == key.1)
                else {
                    break;
                };
                freed += self.spares.remove(oldest).bytes;
            }
        }
        self.bytes -= freed;
        self.retired += dropped;
        let entries = &self.entries;
        self.order.retain(|key| entries.contains_key(key));
    }

    /// The oldest spare of `lineage` holding `slot` at `size`, taken out to be
    /// refilled -- once there are [`SPARES`] of them, so that it is not the one
    /// just replaced.
    ///
    /// `None` while there are fewer, so that the caller makes another.
    ///
    /// Its bytes leave the count with it; [`Uploads::insert`] counts them
    /// again under the key it is refilled for.
    fn take_spare(&mut self, lineage: TextureId, slot: Slot, size: (u32, u32)) -> Option<Upload> {
        let fits =
            |spare: &Upload| spare.lineage == lineage && spare.slot == slot && spare.size == size;
        if self.spares.iter().filter(|spare| fits(spare)).count() < SPARES {
            return None;
        }
        let at = self.spares.iter().position(fits)?;
        let spare = self.spares.remove(at);
        self.bytes -= spare.bytes;
        Some(spare)
    }

    /// The view for a key, marking it as used.
    fn get(&mut self, key: (TextureId, Slot)) -> Option<*mut sys::ID3D11ShaderResourceView> {
        let view = self.entries.get(&key)?.view.as_raw();
        self.touch(key);
        Some(view)
    }

    /// Stores an upload, evicting the least recently used until it fits.
    fn insert(
        &mut self,
        key: (TextureId, Slot),
        upload: Upload,
    ) -> *mut sys::ID3D11ShaderResourceView {
        let view = upload.view.as_raw();
        self.made += 1;
        self.bytes += upload.bytes;
        if let Some(previous) = self.entries.insert(key, upload) {
            self.bytes -= previous.bytes;
        }
        self.touch(key);
        self.evict_to_fit();
        view
    }

    /// Drops least-recently-used entries until the budget is met.
    ///
    /// Never evicts the most recent: it is last in `order`, so a single image
    /// larger than the whole budget is held rather than thrashed. Drawing it is
    /// better than drawing nothing.
    fn evict_to_fit(&mut self) {
        // Spares first: holding one saves a copy, holding a figure saves a
        // decode.
        while self.bytes > self.budget && !self.spares.is_empty() {
            self.bytes -= self.spares.remove(0).bytes;
        }
        while self.bytes > self.budget && self.order.len() > 1 {
            let oldest = self.order.remove(0);
            if let Some(dropped) = self.entries.remove(&oldest) {
                self.bytes -= dropped.bytes;
                self.evicted += 1;
            }
        }
    }

    fn touch(&mut self, key: (TextureId, Slot)) {
        if let Some(at) = self.order.iter().position(|held| *held == key) {
            self.order.remove(at);
        }
        self.order.push(key);
    }
}

/// A texture that can be drawn into, the view that names it as a target, the
/// stencil buffer a general path fill needs, and the surface it resolves to.
///
/// # Why it is multisampled
///
/// The software renderer computes **exact** coverage: a pixel an edge crosses
/// halfway is drawn at half strength. A GPU rasterizer without multisampling
/// decides in or out per pixel and produces a hard edge, which is not a
/// slightly worse picture but a different one — and which no tolerance could
/// honestly excuse, since a diagonal edge would be wrong by the full colour
/// range along its whole length.
///
/// With `n` samples the edge pixel takes one of `n + 1` values instead of a
/// continuum, so the two renderers agree to about `1/n` rather than exactly.
/// That is the residual the agreement tests bound and report.
pub struct RenderTarget {
    texture: ComPtr<sys::ID3D11Texture2D>,
    view: ComPtr<sys::ID3D11RenderTargetView>,
    stencil: ComPtr<sys::ID3D11DepthStencilView>,
    /// Held only so the view stays valid. A depth-stencil view does keep its
    /// resource alive, so this is belt and braces -- and it is the field a
    /// reader would otherwise wonder about the absence of.
    _stencil_texture: ComPtr<sys::ID3D11Texture2D>,
    /// Single-sample, and what [`Device::read_back`] actually copies from.
    resolved: ComPtr<sys::ID3D11Texture2D>,
    /// A shader view of `resolved`, made the first time this target is
    /// composited as an opacity layer and never for a target that is not one.
    ///
    /// Here rather than in a map on the device so that it cannot outlive the
    /// texture it views: a view holds a reference to its resource, and a map
    /// that never shrank kept every layer target ever made alive through it.
    /// `OnceCell` because compositing borrows the target immutably, and a
    /// target is used from one thread, which is all `OnceCell` asks.
    layer_view: std::cell::OnceCell<ComPtr<sys::ID3D11ShaderResourceView>>,
    samples: u32,
    width: u32,
    height: u32,
    /// See [`RenderTarget::identity`].
    identity: u64,
}

/// How many spare layer targets [`Device::return_layer`] keeps.
///
/// Layers nest to the depth of a deck's groups, not to the number of them, so
/// the pool needs to hold the deepest nesting a frame reaches and no more.
/// Four is deeper than any deck in this repository nests, and each one is a
/// full-window multisampled target — 140 MB at 1080p and eight samples — so
/// the number is kept small on purpose and is the multiplier in
/// [`Device::texture_budget_for`]'s account of what the card is holding.
pub const LAYER_POOL: usize = 4;

/// How many vertices the dynamic vertex buffer grows to hold, at most.
///
/// Enough for a whole frame of any slide drawn so far: the survey talk's two
/// linked plots of flight lines are about 430,000 vertices. Two million are
/// 64 MB.
/// A frame past it starts the buffer over rather than growing without bound;
/// see [`Device::make_room`].
pub const MOST_VERTICES: usize = 1 << 21;

/// Hands out a fresh [`RenderTarget::identity`] for each target made.
static NEXT_TARGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl RenderTarget {
    /// The target's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// What distinguishes this target from every other one, ever.
    ///
    /// A counter, not an address. The address of the depth-stencil view was the
    /// obvious answer and is **wrong for the same reason `ResourceId` was wrong
    /// as an upload key**: a target dropped before the next is created frees its
    /// view, and the allocator is free to hand the same address back. The clip
    /// remembered against the old target then matches the new one, `set_clip`
    /// is skipped, and the draw reads a depth buffer nobody has written.
    ///
    /// That is not hypothetical -- it is what the parity census did, creating
    /// one target per capability, and it produced a clip cutting to a shape
    /// from the scene before.
    pub(crate) fn identity(&self) -> u64 {
        self.identity
    }

    /// Samples per pixel. One means this device offered no multisampling, and
    /// that edges will be hard.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Bytes of graphics memory this target occupies, by arithmetic.
    ///
    /// Colour and depth-stencil at four bytes a sample each, plus the
    /// single-sample resolved copy: `w * h * (8 * samples + 4)`. At 1920x1080
    /// and eight samples that is 140 MB, which is the number the texture
    /// budget's margin is reasoned against. Arithmetic rather than a query,
    /// because D3D11 has no call that reports what a texture actually takes,
    /// and a driver may pad it — so this is a floor, and a close one.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let pixels = self.width as usize * self.height as usize;
        pixels * (8 * self.samples as usize + 4)
    }

    /// The whole target as a viewport.
    fn viewport(&self) -> sys::D3D11_VIEWPORT {
        sys::D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.width as f32,
            Height: self.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An adapter with just the fields the plan reads.
    fn card(name: &str, video_memory: usize) -> Adapter {
        Adapter {
            index: None,
            name: name.to_string(),
            vendor: 0x10de,
            device: 0,
            video_memory,
            shared_memory: 0,
            outputs: None,
            displays: Vec::new(),
            software: false,
            luid: [0, 0],
            role: None,
        }
    }

    const GIB: usize = 1024 * 1024 * 1024;
    /// What `CreateDXGIFactory1` says when DXGI is not there.
    const NO_DXGI: Error = Error { call: "CreateDXGIFactory1", code: -0x7785_FFFC };

    #[test]
    fn a_named_adapter_is_the_only_one_tried() {
        let found = [card("Intel Iris Xe", 0), card("NVIDIA RTX 4050", 6 * GIB)];
        let plan = plan(Ok(&found), Some("intel"), None).expect("named and present");
        assert_eq!(plan, Plan { order: vec![0], implicit: None });
    }

    #[test]
    fn an_unnamed_request_takes_the_policy_order() {
        let found = [card("Intel Iris Xe", 0), card("NVIDIA RTX 4050", 6 * GIB)];
        let plan = plan(Ok(&found), None, None).expect("unnamed");
        assert_eq!(plan, Plan { order: vec![1, 0], implicit: None }, "most memory first");
    }

    #[test]
    fn a_name_that_matches_nothing_lists_what_there_is() {
        let found = [card("NVIDIA RTX 4050", 6 * GIB)];
        let error = plan(Ok(&found), Some("amd"), None).expect_err("no such card");
        match error {
            DeviceError::NoSuchAdapter { wanted, available } => {
                assert_eq!(wanted, "amd");
                assert_eq!(available, vec!["NVIDIA RTX 4050 (6.0 GiB)"]);
            }
            other => panic!("expected NoSuchAdapter, got {other}"),
        }
    }

    #[test]
    fn a_failed_enumeration_with_a_named_adapter_reports_the_enumeration() {
        // The case `unwrap_or_default` got wrong: with the list defaulted to
        // empty, `--adapter nvidia` was told "this machine has: none", which
        // blames the request for a fault in the machine.
        let error = plan(Err(&NO_DXGI), Some("nvidia"), None).expect_err("cannot be found");
        assert_eq!(error, DeviceError::Unavailable(NO_DXGI));
        let message = error.to_string();
        assert!(message.contains("CreateDXGIFactory1"), "names the failing call: {message}");
        assert!(!message.contains("none"), "does not claim the machine is empty: {message}");
    }

    #[test]
    fn a_failed_enumeration_without_a_name_falls_back_and_keeps_the_reason() {
        let plan = plan(Err(&NO_DXGI), None, None).expect("the implicit choice is allowed");
        assert!(plan.order.is_empty(), "nothing to try before the implicit choice");
        assert_eq!(plan.implicit, Some(NO_DXGI), "and the reason travels with it");
    }

    /// An adapter the kernel classified as a display-less card on a machine it
    /// does not call hybrid, which is the one the policy refuses.
    fn display_less(name: &str) -> Adapter {
        Adapter {
            index: None,
            name: name.to_string(),
            vendor: 0x1002,
            device: 0,
            video_memory: 16 * 1024 * 1024 * 1024,
            shared_memory: 0,
            outputs: Some(0),
            displays: Vec::new(),
            software: false,
            luid: [0, 0],
            role: Some(crate::adapter::Role::default()),
        }
    }

    #[test]
    fn the_implicit_reason_says_which_of_the_two_things_happened() {
        let enumeration = implicit_reason(Some(&NO_DXGI), None, &[], 0);
        assert_eq!(
            enumeration,
            "adapter enumeration failed: CreateDXGIFactory1 failed (HRESULT 0x887A0004)"
        );
        let refused = DeviceError::Unavailable(Error::new("D3D11CreateDevice", -0x7785_FFFC));
        let nothing_would = implicit_reason(None, Some(&refused), &[], 1);
        assert!(nothing_would.starts_with("no enumerated adapter would make a device: no D3D11"));
        // Enumeration failing is the more fundamental of the two and is what
        // is reported when both are known.
        assert!(
            implicit_reason(Some(&NO_DXGI), Some(&refused), &[], 0).starts_with("adapter enum")
        );
        assert_eq!(implicit_reason(None, None, &[], 0), "no adapter was enumerated");
    }

    #[test]
    fn adapters_excluded_by_the_policy_are_not_called_missing() {
        // The fourth case. DXGI listed two cards, `preference_for` refused both
        // -- one for driving no display on a machine Windows does not call
        // hybrid, one for being a software rasterizer -- and the plan's order
        // came out empty. Saying "no adapter was enumerated" here is false, and
        // false in the direction that sends somebody looking at their cables.
        let blind = display_less("AMD Radeon RX 9070 XT");
        let basic = Adapter { software: true, ..display_less("Microsoft Basic Render Driver") };
        let listed = [blind.clone(), basic];
        assert!(
            adapter::preference_for(&listed, None).is_empty(),
            "the premise: the policy takes both out"
        );

        let reason = implicit_reason(None, None, &listed, 0);
        assert!(reason.starts_with("every adapter this machine lists was excluded"), "{reason}");
        assert!(reason.contains("RX 9070 XT"), "it names the card: {reason}");
        assert!(
            reason.contains(&blind.why_not_presentable().expect("a display-less card has a why")),
            "and gives that card's own reason: {reason}"
        );
        assert!(reason.contains("software rasterizer"), "and the other's: {reason}");
        assert!(!reason.contains("no adapter was enumerated"), "{reason}");
    }

    #[test]
    fn an_image_that_cannot_be_measured_is_refused_rather_than_uploaded() {
        // `Device::upload` hands the driver a pointer and a pitch and no
        // length; these are the numbers it checks the slice against, and they
        // have to fail rather than wrap.
        assert_eq!(upload_extent(4, 3), Some((16, 48)));
        assert_eq!(upload_extent(0, 0), Some((0, 0)), "an empty image is measurable");
        assert_eq!(upload_extent(1, 0), Some((4, 0)));
        // A width past a quarter of `u32::MAX` overflows the pitch, and a
        // plausible-looking pair overflows the total on a 32-bit `usize`
        // without ever overflowing either factor.
        assert_eq!(upload_extent(u32::MAX / 2, 1), None, "the pitch overflows");
        assert_eq!(upload_extent(u32::MAX, u32::MAX), None);
        // And the pitch that comes back is the one the total was computed
        // from, which is the whole reason both are returned together.
        let (pitch, needed) = upload_extent(1920, 1080).expect("a projector-sized frame");
        assert_eq!(pitch as usize * 1080, needed);
    }

    #[test]
    fn rows_copied_across_cores_land_where_one_core_puts_them() {
        // A 4K picture goes into a mapped texture in bands, one per core; the
        // driver's pitch is wider than a row, and the padding is not ours to
        // write. Large enough to be split, with a row count no core count
        // divides.
        let (across, pitch, height) = (4004usize, 4096usize, 1103usize);
        let from: Vec<u8> = (0..across * height).map(|n| (n * 7 % 251) as u8).collect();
        let mut into = vec![0xAAu8; pitch * height];
        copy_rows(&from, across, &mut into, pitch);
        for (row, (target, source)) in into.chunks(pitch).zip(from.chunks(across)).enumerate() {
            assert_eq!(&target[..across], source, "row {row}");
            assert!(target[across..].iter().all(|&b| b == 0xAA), "row {row}'s padding was written");
        }
    }

    #[test]
    fn a_target_costs_what_the_budget_comment_says() {
        // The arithmetic `texture_budget_for` reasons against, held to its
        // own numbers: 1920 * 1080 * (8 * 8 + 4) bytes is 141 MB.
        let pixels = 1920usize * 1080;
        assert_eq!(pixels * (8 * 8 + 4), 141_004_800);
        assert_eq!(3840usize * 2160 * (8 * 8 + 4), 564_019_200, "and 564 MB at 4K");
        // A constant, so checked at compile time: the budget's arithmetic
        // multiplies by this, and a larger pool would need the comment redone.
        const {
            assert!(LAYER_POOL <= 4, "the pool is small on purpose; see the budget");
        }
    }
}
