//! Which card a presentation runs on.
//!
//! `D3D11CreateDevice` with a null adapter and `D3D_DRIVER_TYPE_HARDWARE` takes
//! DXGI's *first* adapter. ADR-0004 recorded that as sufficient — "D3D11 handles
//! adapter selection" — and on a machine with one card it is. On a machine with
//! two it is a coin toss, and this one lost it: the discrete card and the
//! processor's integrated graphics are both present, and the implicit choice
//! took the integrated part. Every frame this backend drew, and every
//! measurement of it written down since the machine changed, was
//! the wrong card's.
//!
//! So the adapter is named rather than left to the runtime. ADR-0016 has the
//! measurement and the policy; [`preference`] is the policy, kept pure so that
//! it is testable on a machine with no GPU at all.
//!
//! ```text
//! CreateDXGIFactory1 ──> EnumAdapters1 ──> [Adapter, Adapter, ...]
//!                                                 │
//!                                            preference()
//!                                                 │
//!                                                 v
//!                        D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN)
//! ```
//!
//! Design: `docs/architecture/render-d3d11.md`

use crate::com::{ComPtr, E_POINTER, Error, IUnknown, Result, check, query_interface};
use crate::sys;
use std::ffi::c_void;
use std::fmt::{self, Display};
use std::ptr;

/// One graphics adapter, as plain data.
///
/// Deliberately not holding the COM pointer it came from. A caller wants to
/// print this, compare it, and choose between several; holding a live interface
/// would make all three awkward and would tie the list's lifetime to a device
/// that has not been created yet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Adapter {
    /// Position in DXGI's list, or `None` when this describes the adapter a
    /// device turned out to be on rather than one that was enumerated.
    pub index: Option<u32>,
    /// The adapter's name, as the driver gives it.
    pub name: String,
    /// PCI vendor identifier. See [`Adapter::vendor_name`].
    pub vendor: u32,
    /// PCI device identifier.
    pub device: u32,
    /// Bytes of memory on the card itself.
    ///
    /// Zero on an integrated part that has none of its own, which is a real
    /// answer rather than a missing one.
    pub video_memory: usize,
    /// Bytes of system memory the adapter may borrow.
    pub shared_memory: usize,
    /// How many displays are attached to this adapter.
    ///
    /// `None` when it was not asked, which is not the same as zero and is not
    /// penalised by [`preference`].
    ///
    /// Which card the panel enumerates on is **not** predictable from the kind
    /// of card it is, and this project has now guessed it wrong in both
    /// directions. The desktop's monitor is on the integrated Radeon beside a
    /// 16 GiB RX 9070 XT that drives nothing; the XPS 15's panel enumerates on
    /// the discrete RTX 4050 and its Iris Xe drives nothing. On that second
    /// machine `Win32_VideoController` says the *opposite* — Intel holding the
    /// current mode, NVIDIA off line — which is what Device Manager shows and
    /// what a person will therefore expect. DXGI is what governs a swapchain,
    /// so DXGI is what this counts, and ADR-0016's second amendment has the
    /// measurement that says DXGI is describing something real.
    pub outputs: Option<u32>,
    /// The displays it drives, one per output, in DXGI's order.
    ///
    /// Empty when the outputs were not counted as well as when there are none;
    /// `outputs` is what tells the two apart. What this is for is the question
    /// "does this card drive the display *this window* is on?", which is
    /// [`Adapter::drives`], and which counting could not answer: a VR headset
    /// on one card and the monitor on the other are both "one display".
    pub displays: Vec<Screen>,
    /// Whether DXGI says this is a software rasterizer rather than a card.
    pub software: bool,
    /// The adapter's locally unique identifier.
    ///
    /// The only field that identifies an adapter across two enumerations, and
    /// therefore the one that answers "is the device on the card we chose?".
    pub luid: [u32; 2],
    /// What the kernel says this adapter is, or `None` if it would not say.
    pub role: Option<Role>,
}

/// One display an adapter drives, as the window system also knows it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Screen {
    /// The `HMONITOR` for this display, as a number so that an [`Adapter`]
    /// stays plain data. The same value `MonitorFromWindow` answers for a
    /// window on it, which is the whole reason it is kept.
    pub monitor: usize,
    /// The device name, `\\.\DISPLAY1` and so on.
    pub name: String,
}

/// The kernel's classification of an adapter (`D3DKMT_ADAPTERTYPE`), which is
/// what `dxdiag` prints as "Hybrid Graphics GPU".
///
/// The fact that matters here: **a card that drives no display can only put
/// a frame on somebody else's screen if Windows considers the machine a
/// hybrid system** and the card its hybrid-discrete part. That is the
/// cross-adapter path a laptop's discrete GPU uses. On a machine that is not
/// hybrid -- a desktop with an integrated part and a card, say -- there is no
/// supported path from a display-less card to the screen, and what happens
/// instead is whatever the drivers improvise. On the development machine that
/// was two seconds a present and, afterwards, a card whose device creation
/// never returned.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Role {
    /// The adapter can drive a display at all.
    pub display: bool,
    /// The render-only half of a hybrid system.
    pub hybrid_discrete: bool,
    /// The displaying half of a hybrid system.
    pub hybrid_integrated: bool,
    /// A virtual display driver, seen through the adapter it borrows.
    pub indirect_display: bool,
}

impl Adapter {
    /// Whether this adapter drives the display known to the window system as
    /// `monitor`.
    ///
    /// `false` when the displays were not enumerated, so a caller who needs
    /// to distinguish "no" from "unknown" checks `outputs` first, as
    /// [`preference_for`] does.
    #[must_use]
    pub fn drives(&self, monitor: usize) -> bool {
        self.displays.iter().any(|screen| screen.monitor == monitor)
    }

    /// Whether a swapchain on this adapter has a supported path to a screen.
    ///
    /// `Some(true)` for an adapter that drives a display, and for the
    /// hybrid-discrete card of a hybrid system, whose frames the integrated
    /// part shows for it. `Some(false)` for a card that drives nothing on a
    /// machine the kernel does not call hybrid: Windows has no supported way
    /// to show its frames, and trying is the two-second present. `None` when
    /// the outputs were not counted or the kernel would not classify, in
    /// which case nothing here claims to know -- and for the *integrated*
    /// half of a hybrid system that drives nothing, which is the XPS 15's
    /// Iris Xe while the panel is switched to the RTX 4050: the machine is
    /// hybrid, the cross-adapter machinery is there, and it was measured
    /// presenting at 2 ms (ADR-0016, second amendment). Refusing it with a
    /// sentence about non-hybrid machines would be false, so it is offered,
    /// last.
    #[must_use]
    pub fn presentable(&self) -> Option<bool> {
        if self.outputs.is_some_and(|n| n > 0) {
            return Some(true);
        }
        // A software rasterizer has no outputs and is not hybrid anything, and
        // presents perfectly well: its frames are already in system memory,
        // where the compositor reads them. The rule below is about cards.
        if self.software {
            return None;
        }
        match (self.outputs, self.role) {
            (Some(0), Some(role)) if role.hybrid_discrete => Some(true),
            (Some(0), Some(role)) if role.hybrid_integrated => None,
            (Some(0), Some(_)) => Some(false),
            _ => None,
        }
    }

    /// The sentence for a presenter who named an adapter that cannot present.
    #[must_use]
    pub fn why_not_presentable(&self) -> Option<String> {
        (self.presentable() == Some(false)).then(|| {
            format!(
                "{} drives no display, and Windows does not treat this machine as a hybrid \
                 system (dxdiag: \"Hybrid Graphics GPU: Not Supported\"), so a frame drawn on it \
                 has no supported path to the screen. Plug the monitor into it, or name a card \
                 that drives a display.",
                self.name
            )
        })
    }

    /// The vendor's name, for the four that make desktop graphics hardware.
    ///
    /// PCI identifiers rather than a substring of the description, because a
    /// description is marketing text and changes: "AMD Radeon(TM) Graphics" and
    /// "AMD Radeon RX 9070 XT" are the same vendor and share nothing but three
    /// letters.
    #[must_use]
    pub fn vendor_name(&self) -> &'static str {
        match self.vendor {
            0x1002 | 0x1022 => "AMD",
            0x10de => "NVIDIA",
            0x8086 => "Intel",
            0x1414 => "Microsoft",
            _ => "unknown vendor",
        }
    }
}

impl Display for Adapter {
    /// One line, for the developer overlay and for a diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)?;
        if self.video_memory > 0 {
            let gib = self.video_memory as f64 / (1024.0 * 1024.0 * 1024.0);
            write!(f, " ({gib:.1} GiB)")?;
        } else {
            write!(f, " (shared memory)")?;
        }
        if self.software {
            write!(f, " [software]")?;
        }
        if let Some(role) = self.role {
            if role.indirect_display {
                write!(f, " [indirect display]")?;
            }
            if role.hybrid_discrete {
                write!(f, " [hybrid discrete]")?;
            }
        }
        if self.presentable() == Some(false) {
            write!(f, " [drives no display; cannot present here]")?;
        }
        Ok(())
    }
}

/// What the kernel says about the adapter with this LUID, or `None` if any of
/// the three calls declines.
///
/// Best effort, and deliberately so: the answer refines a decision that has a
/// sensible default without it, and an adapter the kernel will not describe is
/// not thereby unusable.
pub(crate) fn role_of(luid: [u32; 2]) -> Option<Role> {
    let mut open = sys::D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: luid, hAdapter: 0 };
    // SAFETY: `open` is a live, initialised structure the call fills in.
    if unsafe { sys::D3DKMTOpenAdapterFromLuid(&raw mut open) } < 0 || open.hAdapter == 0 {
        return None;
    }
    let mut flags: u32 = 0;
    let query = sys::D3DKMT_QUERYADAPTERINFO {
        hAdapter: open.hAdapter,
        Type: sys::KMTQAITYPE_ADAPTERTYPE,
        pPrivateDriverData: (&raw mut flags).cast::<c_void>(),
        PrivateDriverDataSize: size_of::<u32>() as u32,
    };
    // SAFETY: `query` is a live structure whose data pointer addresses a live
    // `u32` of exactly the size the type is documented to write.
    let asked = unsafe { sys::D3DKMTQueryAdapterInfo(&raw const query) };
    let close = sys::D3DKMT_CLOSEADAPTER { hAdapter: open.hAdapter };
    // SAFETY: the handle was opened above and is closed exactly once.
    unsafe { sys::D3DKMTCloseAdapter(&raw const close) };
    (asked >= 0).then_some(Role {
        display: flags & sys::ADAPTERTYPE_DISPLAY_SUPPORTED != 0,
        hybrid_discrete: flags & sys::ADAPTERTYPE_HYBRID_DISCRETE != 0,
        hybrid_integrated: flags & sys::ADAPTERTYPE_HYBRID_INTEGRATED != 0,
        indirect_display: flags & sys::ADAPTERTYPE_INDIRECT_DISPLAY != 0,
    })
}

/// The machine's adapters, in DXGI's own order.
///
/// `Err` when DXGI is not there at all, which is a fact about the machine and
/// the one case a caller may quietly fall back from.
pub fn adapters() -> Result<Vec<Adapter>> {
    // Enumeration is a call into the same driver a device is, and wedges with
    // it: on a machine whose driver had stopped, a test binary stuck here for
    // ever before this line existed. The probe is one thread that can be
    // abandoned; this thread never commits itself.
    if !crate::device::driver_answers(crate::device::PROBE_WITHIN) {
        return Err(Error::new(
            "IDXGIFactory1::EnumAdapters1 (the driver did not answer)",
            NOT_ANSWERING,
        ));
    }
    Ok(enumerate()?.into_iter().map(|(_, adapter)| adapter).collect())
}

/// `E_ABORT`, reported when the driver does not answer at all. The call name
/// carries the sentence; the code is here so the error is one a caller can
/// match.
pub const NOT_ANSWERING: crate::HRESULT = 0x8000_4004_u32 as crate::HRESULT;

/// [`adapters`] without the probe, for the probe itself.
pub(crate) fn adapters_unprobed() -> Result<Vec<Adapter>> {
    Ok(enumerate()?.into_iter().map(|(_, adapter)| adapter).collect())
}

/// The order to try adapters in, best first, for a window on no display in
/// particular: the ones driving a display, then by memory. Software
/// rasterizers are excluded.
///
/// [`preference_for`] is the same policy told which display the window is on,
/// and is what a swapchain is planned with; this is the form for a listing,
/// which has no window.
///
/// # The policy, and why it is this one
///
/// **The display the window is on, first of all.** A swapchain is presented
/// to the display its window is on, and the card that drives that display is
/// the one that can show the frame without it being copied to another card.
/// "Drives a display" was the first form of this rule, and it is not the same
/// rule: a VR headset plugged into the big card counts as a display, and a
/// policy that stopped at counting would put every frame of a talk shown on
/// the *other* card's monitor through the same cross-adapter path that took
/// two seconds a present here. So the window's monitor is matched against
/// each adapter's outputs by handle, and the card that owns it comes first.
///
/// **Then a display at all.** Presenting from a card that drives no display means
/// every frame crosses to the one that does, and that copy is charged per
/// pixel: two milliseconds a present on the XPS 15, and two *seconds* on the
/// desktop, where it also jammed the driver for every process on the machine
/// (ADR-0016, ADR-0020). Nothing else this rule could weigh is worth a factor
/// of that size.
///
/// **Then memory.** Between two cards that both drive a display, the one with
/// more of its own is the one with the fill rate and the room for figures — and
/// it is already the number [`crate::Device`]'s texture budget is a fraction
/// of, so choosing by it keeps the two decisions consistent instead of
/// accidentally opposed. DXGI's order breaks a remaining tie, which is why the
/// sort must be a stable one.
///
/// The header of this comment argued the reverse until 9 September 2026, and
/// argued it from a prediction — that a hybrid laptop's discrete card has no
/// outputs — which the second machine to run this contradicted outright. The
/// rule names no vendor and no class of card, and that is what lets it pick the
/// integrated part on one machine and the discrete part on the other and be
/// right both times.
///
/// A software adapter — the Microsoft Basic Render Driver — is excluded rather
/// than ranked last. It is slower than this project's own rasterizer, which at
/// least knows what it is drawing, so presenting through it would be worse than
/// the fallback a caller already has. WARP remains reachable deliberately, by
/// [`crate::Driver::Warp`], for running the tests on a machine with no GPU.
///
/// Pure, and takes the list rather than reading it, so the policy is testable
/// where there is no graphics stack at all.
#[must_use]
pub fn preference(adapters: &[Adapter]) -> Vec<usize> {
    preference_for(adapters, None)
}

/// [`preference`] for a window on the display `on`, which is the `HMONITOR`
/// the window system answers for it.
///
/// `None` is a window on no display in particular -- a listing, a headless
/// test -- and gives [`preference`]'s order. An adapter whose displays were
/// not enumerated (`outputs` is `None`) is not penalised for not being known
/// to drive `on`: nothing is known either way.
#[must_use]
pub fn preference_for(adapters: &[Adapter], on: Option<usize>) -> Vec<usize> {
    // Software rasterizers are not offered, and neither is a card Windows has
    // no supported way to present from (`Adapter::presentable`): on the
    // development machine that card was the RX 9070 XT, and choosing it was
    // the two-second present. An adapter nobody could classify is still
    // offered, ranked below the ones that drive a display.
    let mut order: Vec<usize> = (0..adapters.len())
        .filter(|&i| !adapters[i].software && adapters[i].presentable() != Some(false))
        .collect();
    // A card that drives a display comes before one that drives none, and only
    // then does memory decide. This was memory alone until 8 September 2026,
    // when the development machine's monitor turned out to be plugged into
    // the integrated Radeon rather than the RX 9070 XT: the policy chose the
    // 9070, every frame it drew had to cross to the other adapter to reach the
    // screen, and each `Present` took two seconds. A talk at half a frame per
    // second reads as frozen, and a thread killed inside one of those presents
    // jammed device creation for every process until a reboot. Rendering on
    // the adapter that owns the display is the safe default for a slide; a
    // presenter who wants the big card puts the monitor on it or says
    // `--adapter`.
    //
    // An adapter whose outputs were not counted (`None`) is not penalised: the
    // count is a diagnostic that may be missing, and a missing count is not a
    // missing display.
    //
    // `sort_by_key` is stable, so equal keys keep DXGI's order — which is the
    // tie-break, and is why this is not `sort_unstable_by_key`.
    order.sort_by_key(|&i| {
        let adapter = &adapters[i];
        // Three ranks rather than a yes or no, because "not known" is neither:
        // a card known to drive the window's display beats one whose displays
        // were never read, which in turn beats one known not to.
        let this_one = match on {
            Some(monitor) if adapter.outputs.is_some() => {
                if adapter.drives(monitor) {
                    0
                } else {
                    2
                }
            }
            _ => 1,
        };
        let drives_nothing = adapter.outputs == Some(0);
        (this_one, drives_nothing, std::cmp::Reverse(adapter.video_memory))
    });
    order
}

/// Which adapter a name or an index asks for, if any.
///
/// The override behind `--adapter`. An all-digit argument is an index into
/// DXGI's list; anything else is matched case-insensitively against the
/// adapter names, so `--adapter=9070` and `--adapter=intel` both work without
/// the presenter having to know a position.
///
/// `None` when nothing matches, which the caller reports rather than silently
/// ignoring: a presenter who named a card and got a different one has been
/// told the opposite of the truth.
#[must_use]
pub fn find(adapters: &[Adapter], wanted: &str) -> Option<usize> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    // An index first, but only when it is one. A number that is not a position
    // in this list falls through to the name match rather than failing, which
    // is what makes `--adapter 9070` work: a presenter reading a model number
    // off the box is not counting adapters.
    if let Ok(index) = wanted.parse::<usize>()
        && index < adapters.len()
    {
        return Some(index);
    }
    let wanted = wanted.to_lowercase();
    adapters.iter().position(|adapter| adapter.name.to_lowercase().contains(&wanted))
}

/// The adapters, with the live interface each was described through.
///
/// `pub(crate)` because the interface pointers are what device creation needs
/// and nothing above this crate has any use for one.
pub(crate) fn enumerate() -> Result<Vec<(ComPtr<sys::IDXGIAdapter1>, Adapter)>> {
    let mut factory: *mut c_void = ptr::null_mut();
    let iid = sys::IID_IDXGIFACTORY1;
    // SAFETY: `iid` is a live local naming `IDXGIFactory1`, and `factory` is a
    // live out-parameter the call fills or leaves null.
    let hr = unsafe { sys::CreateDXGIFactory1(&raw const iid, &raw mut factory) };
    check("CreateDXGIFactory1", hr)?;
    // SAFETY: the call succeeded, so `factory` holds a reference this takes,
    // of the type `iid` named.
    let factory = unsafe { ComPtr::<sys::IDXGIFactory1>::from_raw(factory.cast()) }
        .ok_or_else(|| Error::new("CreateDXGIFactory1", E_POINTER))?;

    let mut found = Vec::new();
    for index in 0.. {
        let mut raw: *mut sys::IDXGIAdapter1 = ptr::null_mut();
        // SAFETY: `factory` is live and owned here; `raw` is a live
        // out-parameter the call fills or leaves null.
        let hr = unsafe {
            let f = (*(*factory.as_raw()).vtable).EnumAdapters1;
            f(factory.as_raw(), index, &raw mut raw)
        };
        if hr == sys::DXGI_ERROR_NOT_FOUND {
            break;
        }
        check("IDXGIFactory1::EnumAdapters1", hr)?;
        // SAFETY: the call succeeded, so `raw` holds a reference this takes.
        let Some(adapter) = (unsafe { ComPtr::from_raw(raw) }) else {
            return Err(Error::new("IDXGIFactory1::EnumAdapters1", E_POINTER));
        };
        // An adapter that will not describe itself is left out rather than
        // ending the list. `GetDesc1` failing on one adapter -- a virtual
        // display driver half-installed, a card mid-reset -- used to discard
        // every other adapter with it, and the caller then fell through to the
        // null-adapter device as though the machine had no cards at all. The
        // skipped adapter is not a card this project could have used anyway:
        // a device created on it would fail at the next call.
        //
        // `Adapter::index` still says where DXGI listed it, so a gap in the
        // indices is visible to a reader of the list; `find` by number counts
        // positions in *this* list, which is also what `NoSuchAdapter` prints,
        // so the two agree with each other.
        let Ok(mut described) = describe(&adapter) else { continue };
        described.index = Some(index);
        described.displays = displays_of(&adapter);
        described.outputs = Some(described.displays.len() as u32);
        described.role = role_of(described.luid);
        found.push((adapter, described));
    }
    Ok(found)
}

/// Reads an adapter's description.
fn describe(adapter: &ComPtr<sys::IDXGIAdapter1>) -> Result<Adapter> {
    let mut desc = sys::DXGI_ADAPTER_DESC1::default();
    // SAFETY: `adapter` is live and owned by the caller, and `desc` is a live
    // local of exactly the size the header says the driver will write.
    let hr = unsafe {
        let f = (*(*adapter.as_raw()).vtable).GetDesc1;
        f(adapter.as_raw(), &raw mut desc)
    };
    check("IDXGIAdapter1::GetDesc1", hr)?;
    Ok(from_desc1(&desc))
}

/// A description as plain data. Split out so a test can build one.
pub(crate) fn from_desc1(desc: &sys::DXGI_ADAPTER_DESC1) -> Adapter {
    Adapter {
        index: None,
        name: utf16_name(&desc.Description),
        vendor: desc.VendorId,
        device: desc.DeviceId,
        video_memory: desc.DedicatedVideoMemory,
        shared_memory: desc.SharedSystemMemory,
        outputs: None,
        displays: Vec::new(),
        software: desc.Flags & sys::DXGI_ADAPTER_FLAG_SOFTWARE != 0,
        luid: desc.AdapterLuid,
        role: None,
    }
}

/// The displays attached, by enumerating the outputs and asking each which
/// monitor it is.
///
/// Never fails: an adapter that will not answer has, as far as anything here is
/// concerned, no outputs. An output that will not describe itself is still
/// counted -- it is a display, just one no window can be matched to -- with a
/// null monitor, which no `MonitorFromWindow` ever answers.
fn displays_of(adapter: &ComPtr<sys::IDXGIAdapter1>) -> Vec<Screen> {
    let mut found = Vec::new();
    for index in 0.. {
        let mut output: *mut sys::IDXGIOutput = ptr::null_mut();
        // SAFETY: `adapter` is live and owned by the caller; `output` is a live
        // out-parameter the call fills or leaves null.
        let hr = unsafe {
            let f = (*(*adapter.as_raw()).vtable).EnumOutputs;
            f(adapter.as_raw(), index, &raw mut output)
        };
        if hr < 0 {
            return found;
        }
        // SAFETY: the call succeeded, so `output` holds a reference this takes
        // and drops at the end of the iteration — the release the loop owes.
        let Some(output) = (unsafe { ComPtr::from_raw(output) }) else {
            found.push(Screen { monitor: 0, name: String::new() });
            continue;
        };
        let mut desc = sys::DXGI_OUTPUT_DESC::default();
        // SAFETY: `output` is live and owned here, and `desc` is a live local
        // of exactly the size the header says the driver will write.
        let hr = unsafe {
            let f = (*(*output.as_raw()).vtable).GetDesc;
            f(output.as_raw(), &raw mut desc)
        };
        found.push(if hr < 0 {
            Screen { monitor: 0, name: String::new() }
        } else {
            let end = desc.DeviceName.iter().position(|&u| u == 0).unwrap_or(32);
            Screen {
                monitor: desc.Monitor as usize,
                name: String::from_utf16_lossy(&desc.DeviceName[..end]),
            }
        });
    }
    unreachable!("the loop returns when enumeration runs out")
}

/// The adapter a live device is running on.
///
/// A fact about what was obtained rather than a claim about what was asked for,
/// which is the difference that makes it worth reading: the two disagreeing
/// would mean selection did not take.
///
/// Walks `ID3D11Device` -> `IDXGIDevice` -> `IDXGIAdapter` -> `IDXGIAdapter1`.
pub(crate) fn of_device(device: &ComPtr<sys::ID3D11Device>) -> Option<Adapter> {
    let unknown = device.as_raw().cast::<IUnknown>();
    // SAFETY: `unknown` is a live `ID3D11Device` viewed as the `IUnknown` every
    // COM interface begins with, and the identifier names `IDXGIDevice`.
    let dxgi: ComPtr<sys::IDXGIDevice> = unsafe {
        query_interface(
            "ID3D11Device::QueryInterface (IDXGIDevice)",
            unknown,
            &sys::IID_IDXGIDEVICE,
        )
    }
    .ok()?;

    let mut adapter: *mut sys::IDXGIAdapter = ptr::null_mut();
    // SAFETY: `dxgi` is live and owned here; `adapter` is a live out-parameter.
    let hr = unsafe {
        let f = (*(*dxgi.as_raw()).vtable).GetAdapter;
        f(dxgi.as_raw(), &raw mut adapter)
    };
    check("IDXGIDevice::GetAdapter", hr).ok()?;
    // SAFETY: the call succeeded, so `adapter` holds a reference this takes.
    let adapter = unsafe { ComPtr::from_raw(adapter) }?;

    // SAFETY: `adapter` is a live `IDXGIAdapter`, and the identifier names
    // `IDXGIAdapter1`, which every DXGI 1.1 adapter also is.
    let adapter: ComPtr<sys::IDXGIAdapter1> = unsafe {
        query_interface(
            "IDXGIAdapter::QueryInterface (IDXGIAdapter1)",
            adapter.as_raw().cast::<IUnknown>(),
            &sys::IID_IDXGIADAPTER1,
        )
    }
    .ok()?;
    let mut described = describe(&adapter).ok()?;
    described.displays = displays_of(&adapter);
    described.outputs = Some(described.displays.len() as u32);
    Some(described)
}

/// A NUL-terminated UTF-16 fixed array as a `String`.
fn utf16_name(units: &[u16; 128]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end]).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An adapter with just the fields the policy reads.
    fn card(name: &str, video_memory: usize, software: bool) -> Adapter {
        Adapter {
            index: None,
            name: name.to_string(),
            vendor: 0x1002,
            device: 0,
            video_memory,
            shared_memory: 0,
            outputs: None,
            displays: Vec::new(),
            software,
            luid: [0, 0],
            role: None,
        }
    }

    /// A card driving the displays named, by monitor handle.
    fn driving(name: &str, video_memory: usize, monitors: &[usize]) -> Adapter {
        Adapter {
            outputs: Some(monitors.len() as u32),
            displays: monitors
                .iter()
                .map(|&monitor| Screen { monitor, name: format!("\\\\.\\DISPLAY{monitor}") })
                .collect(),
            ..card(name, video_memory, false)
        }
    }

    const GIB: usize = 1024 * 1024 * 1024;

    #[test]
    fn the_card_driving_the_window_s_display_comes_first() {
        // The desktop with a headset on the big card: both cards drive one
        // display each, and "drives a display" cannot tell them apart. The
        // talk is on the monitor, which is display 1, on the small card.
        let big = driving("AMD Radeon RX 9070 XT", 16 * GIB, &[2]);
        let small = driving("AMD Radeon(TM) Graphics", 0, &[1]);
        let both = [big.clone(), small.clone()];
        assert_eq!(preference_for(&both, Some(1)), vec![1, 0], "the window is on the monitor");
        assert_eq!(preference_for(&both, Some(2)), vec![0, 1], "the window is on the headset");
        // A window on no display in particular, or on one nobody drives:
        // memory decides between two cards that both drive something.
        assert_eq!(preference_for(&both, None), vec![0, 1]);
        assert_eq!(preference_for(&both, Some(3)), vec![0, 1]);
        assert_eq!(preference(&both), preference_for(&both, None));
    }

    #[test]
    fn a_card_whose_displays_were_not_enumerated_is_not_assumed_to_miss_the_window() {
        // Not counted is not zero: a card with `outputs: None` is not moved
        // behind one that is known not to drive the window's display.
        let unknown = card("Something", 8 * GIB, false);
        let elsewhere = driving("Screen", 0, &[2]);
        assert_eq!(preference_for(&[unknown.clone(), elsewhere.clone()], Some(1)), vec![0, 1]);
        // And a card known to drive the window's display still beats it.
        let here = driving("Here", 0, &[1]);
        assert!(here.drives(1) && !here.drives(2) && !unknown.drives(1));
        assert_eq!(preference_for(&[unknown, here], Some(1)), vec![1, 0]);
    }

    #[test]
    fn a_display_less_card_on_a_non_hybrid_machine_is_not_offered() {
        // The development machine, classified: the 9070 XT drives no display
        // and the kernel says the machine is not hybrid, so no swapchain on it
        // can reach the screen by a supported path. It is left out, whatever
        // its memory, rather than ranked last -- last would still be chosen
        // on a machine where it was the only card, and then present at two
        // seconds a frame.
        let not_hybrid = Role { display: true, ..Role::default() };
        let blind = Adapter {
            outputs: Some(0),
            role: Some(not_hybrid),
            ..card("AMD Radeon RX 9070 XT", 16 * GIB, false)
        };
        let screen = Adapter {
            outputs: Some(1),
            role: Some(not_hybrid),
            ..card("AMD Radeon(TM) Graphics", 0, false)
        };
        assert_eq!(blind.presentable(), Some(false));
        assert_eq!(screen.presentable(), Some(true));
        assert_eq!(preference(&[blind.clone(), screen.clone()]), vec![1]);
        assert!(blind.why_not_presentable().unwrap().contains("hybrid"));
        assert_eq!(screen.why_not_presentable(), None);
    }

    #[test]
    fn a_hybrid_discrete_card_is_presentable_through_the_integrated_part() {
        // The XPS 15 as Windows classifies it: the RTX 4050 drives nothing
        // itself and presents through the Iris Xe, which is the supported
        // hybrid path and measured at 0.73 ms. It stays offered, behind the
        // adapter that drives the panel.
        let laptop = Adapter {
            outputs: Some(0),
            role: Some(Role { display: false, hybrid_discrete: true, ..Role::default() }),
            ..card("NVIDIA GeForce RTX 4050 Laptop GPU", 6 * GIB, false)
        };
        let panel = Adapter {
            outputs: Some(1),
            role: Some(Role { display: true, hybrid_integrated: true, ..Role::default() }),
            ..card("Intel(R) Iris(R) Xe Graphics", 0, false)
        };
        assert_eq!(laptop.presentable(), Some(true));
        assert_eq!(preference(&[laptop, panel]), vec![1, 0]);
    }

    #[test]
    fn the_integrated_half_of_a_hybrid_laptop_is_offered_not_refused() {
        // The XPS 15 as DXGI actually lists it (ADR-0016, second amendment):
        // the panel on the RTX 4050, the Iris Xe with no output at all. The
        // Iris Xe is the hybrid-*integrated* part and presents at 2 ms there;
        // the refusal is for a display-less card on a machine that is not
        // hybrid, and a sentence saying this laptop is not one would be false.
        let panel = Adapter {
            outputs: Some(1),
            role: Some(Role { display: true, hybrid_discrete: true, ..Role::default() }),
            ..card("NVIDIA GeForce RTX 4050 Laptop GPU", 6 * GIB, false)
        };
        let switched_off = Adapter {
            outputs: Some(0),
            role: Some(Role { display: true, hybrid_integrated: true, ..Role::default() }),
            ..card("Intel(R) Iris(R) Xe Graphics", 0, false)
        };
        assert_eq!(switched_off.presentable(), None);
        assert_eq!(switched_off.why_not_presentable(), None);
        assert_eq!(preference(&[switched_off.clone(), panel.clone()]), vec![1, 0]);
        // Named, it is obeyed: the second amendment's 2 ms path.
        assert_eq!(find(&[switched_off, panel], "intel"), Some(0));
    }

    #[test]
    fn an_unclassified_card_is_still_offered_after_the_ones_with_a_display() {
        // The kernel would not say, or the outputs were not counted: nothing
        // here claims to know, so the card stays on the list where a machine
        // with no better choice can still use it.
        let unknown = Adapter { outputs: Some(0), role: None, ..card("Something", 8 * GIB, false) };
        let screen = Adapter { outputs: Some(1), ..card("Screen", 0, false) };
        assert_eq!(unknown.presentable(), None);
        assert_eq!(preference(&[unknown, screen]), vec![1, 0]);
    }

    #[test]
    fn the_card_with_more_memory_of_its_own_is_preferred() {
        // The machine this was written on, in DXGI's order: the integrated part
        // first, which is exactly why the implicit choice was wrong.
        let found = [
            card("AMD Radeon(TM) Graphics", 2 * GIB, false),
            card("AMD Radeon RX 9070 XT", 16 * GIB, false),
        ];
        assert_eq!(preference(&found), vec![1, 0]);
    }

    #[test]
    fn the_adapter_driving_the_display_beats_a_bigger_one_that_drives_none() {
        // The development machine on 8 September 2026: a 16 GiB RX 9070 XT
        // with no monitor on it, and an integrated Radeon with the only display.
        // Choosing by memory put every frame through a cross-adapter copy at
        // two seconds a present.
        let big_and_blind =
            Adapter { outputs: Some(0), ..card("AMD Radeon RX 9070 XT", 16 * GIB, false) };
        let small_with_screen =
            Adapter { outputs: Some(1), ..card("AMD Radeon(TM) Graphics", 0, false) };
        assert_eq!(preference(&[big_and_blind.clone(), small_with_screen.clone()]), vec![1, 0]);
        // A count nobody took is not a count of zero: memory decides as before.
        let unknown = card("AMD Radeon RX 9070 XT", 16 * GIB, false);
        assert_eq!(preference(&[small_with_screen, unknown]), vec![1, 0]);
    }

    #[test]
    fn the_rule_is_about_the_display_and_not_about_the_kind_of_card() {
        // The XPS 15, 9 September 2026, and the reason this test exists beside
        // the one above: there the display was on the *integrated* card and the
        // rule picked it, which reads as "prefer integrated" until a second
        // machine says otherwise. Here the panel enumerates on the discrete
        // card -- DXGI reports one output on the RTX 4050 and none on the Iris
        // Xe, which is the opposite of what ADR-0016 originally predicted a
        // hybrid laptop would do -- and the same rule picks the discrete one.
        //
        // Both keys agree here, and that is the point: nothing in the policy
        // names a vendor, a memory threshold or a class of card.
        let discrete_with_screen = Adapter {
            outputs: Some(1),
            vendor: 0x10de,
            ..card("NVIDIA GeForce RTX 4050 Laptop GPU", 6 * GIB, false)
        };
        let integrated_blind = Adapter {
            outputs: Some(0),
            vendor: 0x8086,
            ..card("Intel(R) Iris(R) Xe Graphics", GIB / 8, false)
        };
        assert_eq!(
            preference(&[discrete_with_screen.clone(), integrated_blind.clone()]),
            vec![0, 1]
        );
        // And in DXGI's other order, so nothing rests on which came first.
        assert_eq!(preference(&[integrated_blind, discrete_with_screen]), vec![1, 0]);
    }

    #[test]
    fn a_software_adapter_is_not_offered_at_all() {
        let found = [card("Microsoft Basic Render Driver", 0, true), card("A card", 0, false)];
        assert_eq!(preference(&found), vec![1], "a software rasterizer is worse than the fallback");
    }

    #[test]
    fn dxgi_order_breaks_a_tie() {
        // Two cards the same size: nothing here knows better than DXGI does,
        // so its order stands. This is why the sort must be a stable one.
        let found = [card("first", 8 * GIB, false), card("second", 8 * GIB, false)];
        assert_eq!(preference(&found), vec![0, 1]);
    }

    #[test]
    fn one_card_is_still_chosen() {
        assert_eq!(preference(&[card("only", 0, false)]), vec![0]);
        assert!(preference(&[]).is_empty());
        assert!(
            preference(&[card("Microsoft Basic Render Driver", 0, true)]).is_empty(),
            "nothing to prefer is not the same as preferring the software one"
        );
    }

    #[test]
    fn an_override_takes_an_index_or_a_piece_of_a_name() {
        let found = [
            card("AMD Radeon(TM) Graphics", 2 * GIB, false),
            card("AMD Radeon RX 9070 XT", 16 * GIB, false),
        ];
        assert_eq!(find(&found, "1"), Some(1));
        assert_eq!(
            find(&found, "9070"),
            Some(1),
            "a model number a presenter would read off the box, not the 9070th adapter"
        );
        assert_eq!(find(&found, "rx 9070 xt"), Some(1), "case-insensitive");
        assert_eq!(find(&found, "(tm)"), Some(0));
        assert_eq!(find(&found, "  1 "), Some(1), "trimmed");
    }

    #[test]
    fn an_override_that_matches_nothing_says_so() {
        let found = [card("AMD Radeon RX 9070 XT", 16 * GIB, false)];
        assert_eq!(find(&found, "nvidia"), None);
        // Not a position in a one-adapter list, and no name holds a 3 either.
        // "7" would be found, because the model number has one in it -- which
        // is the fallthrough working, not a bug.
        assert_eq!(find(&found, "3"), None);
        assert_eq!(find(&found, "7"), Some(0), "9070 contains a 7");
        assert_eq!(find(&found, ""), None);
    }

    #[test]
    fn an_override_may_name_the_software_adapter() {
        // `preference` excludes it; naming it explicitly does not, because a
        // developer comparing backends has a reason to ask for one and being
        // refused would be the surprise.
        let found =
            [card("A card", 8 * GIB, false), card("Microsoft Basic Render Driver", 0, true)];
        assert_eq!(find(&found, "basic"), Some(1));
    }

    #[test]
    fn a_vendor_is_named_from_its_pci_identifier_not_its_description() {
        let mut adapter = card("Some Card", 0, false);
        for (id, name) in
            [(0x1002, "AMD"), (0x10de, "NVIDIA"), (0x8086, "Intel"), (0x1414, "Microsoft")]
        {
            adapter.vendor = id;
            assert_eq!(adapter.vendor_name(), name);
        }
        adapter.vendor = 0x0bad;
        assert_eq!(adapter.vendor_name(), "unknown vendor");
    }

    #[test]
    fn an_adapter_prints_as_one_line() {
        assert_eq!(
            card("AMD Radeon RX 9070 XT", 16 * GIB, false).to_string(),
            "AMD Radeon RX 9070 XT (16.0 GiB)"
        );
        assert_eq!(
            card("AMD Radeon(TM) Graphics", 0, false).to_string(),
            "AMD Radeon(TM) Graphics (shared memory)",
            "zero of its own is a real answer, not a missing one"
        );
        assert_eq!(
            card("Microsoft Basic Render Driver", 0, true).to_string(),
            "Microsoft Basic Render Driver (shared memory) [software]"
        );
    }

    #[test]
    fn a_description_becomes_plain_data() {
        let mut desc = sys::DXGI_ADAPTER_DESC1::default();
        for (i, unit) in "AMD Radeon RX 9070 XT".encode_utf16().enumerate() {
            desc.Description[i] = unit;
        }
        desc.VendorId = 0x1002;
        desc.DedicatedVideoMemory = 16 * GIB;
        desc.Flags = sys::DXGI_ADAPTER_FLAG_SOFTWARE;
        desc.AdapterLuid = [7, 9];

        let adapter = from_desc1(&desc);
        assert_eq!(adapter.name, "AMD Radeon RX 9070 XT", "stops at the NUL, not at 128 units");
        assert_eq!(adapter.vendor_name(), "AMD");
        assert_eq!(adapter.video_memory, 16 * GIB);
        assert!(adapter.software);
        assert_eq!(adapter.luid, [7, 9]);
        assert_eq!(adapter.index, None, "an index is the enumeration's to assign");
    }

    #[test]
    fn a_description_that_fills_the_field_is_not_truncated_by_a_missing_nul() {
        let desc =
            sys::DXGI_ADAPTER_DESC1 { Description: [b'x' as u16; 128], ..Default::default() };
        assert_eq!(from_desc1(&desc).name.len(), 128, "no NUL means the whole field");
    }
}
