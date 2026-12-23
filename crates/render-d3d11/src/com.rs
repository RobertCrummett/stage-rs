//! The COM calling convention, by hand.
//!
//! A COM object is a pointer to a pointer to a table of function pointers, and
//! calling a method is indexing that table and passing the object back in as
//! the first argument. There is nothing else to it, which is why ADR-0001's ban
//! on binding crates costs so little here.
//!
//! ```text
//! ComPtr<ID3D11Device>
//!         |
//!         v
//!    ID3D11Device { vtable } ──> ID3D11DeviceVtbl { QueryInterface, AddRef,
//!                                                   Release, CreateBuffer, ... }
//! ```
//!
//! Design: `docs/architecture/render-d3d11.md`

// Vtable slots keep the names the SDK headers give them, so that a
// transcription can be checked by reading down the header beside it.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::fmt::{self, Display};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};

/// A COM status code.
///
/// Negative is failure; zero and positive are success, and a few successes are
/// not zero (`S_FALSE` is 1), which is why the test is on the sign rather than
/// on equality with zero.
pub type HRESULT = i32;

/// An interface identifier.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GUID {
    /// First four bytes.
    pub data1: u32,
    /// Next two.
    pub data2: u16,
    /// Next two.
    pub data3: u16,
    /// Last eight, already in byte order.
    pub data4: [u8; 8],
}

/// The root of every COM interface.
#[repr(C)]
pub struct IUnknown {
    /// The method table.
    pub vtable: *const IUnknownVtbl,
}

/// `IUnknown`'s three slots, which begin the vtable of *every* COM interface.
///
/// That universality is what lets [`ComPtr`] release anything: whatever the
/// interface, the first three entries are these.
#[repr(C)]
pub struct IUnknownVtbl {
    /// Asks the object for a different interface onto itself.
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    /// Takes a reference.
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// Gives one back, destroying the object at zero.
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
}

/// A type that is a COM interface pointer target.
///
/// # Safety
///
/// The implementor must be `#[repr(C)]` with a vtable pointer as its **first
/// and only** field, and that vtable must begin with [`IUnknownVtbl`]'s three
/// slots in that order. Both hold for every COM interface by definition; the
/// trait exists to state that [`ComPtr`] relies on it.
pub unsafe trait Interface {}

// SAFETY: `IUnknown` is `#[repr(C)]` with a single vtable pointer field, and
// that vtable is `IUnknownVtbl` itself.
unsafe impl Interface for IUnknown {}

/// An owning COM interface pointer.
///
/// Releases on drop. Deliberately **not** `Clone`: every `AddRef` in this crate
/// would be paired with a `Release` somewhere far away, and the whole reason to
/// have a smart pointer is to not have to look. Where a second reference is
/// genuinely needed, take a borrow.
pub struct ComPtr<T: Interface> {
    ptr: NonNull<T>,
    /// `T` is owned in the sense that dropping this releases it.
    owns: PhantomData<T>,
}

impl<T: Interface> ComPtr<T> {
    /// Takes ownership of a raw interface pointer.
    ///
    /// `None` for null, which is what a failed `Create*` leaves behind and what
    /// makes forgetting to check an `HRESULT` a `None` rather than a crash.
    ///
    /// # Safety
    ///
    /// `ptr` must be null or a valid interface pointer of type `T` whose
    /// reference this call is taking over. It must not be released elsewhere.
    pub unsafe fn from_raw(ptr: *mut T) -> Option<Self> {
        NonNull::new(ptr).map(|ptr| Self { ptr, owns: PhantomData })
    }

    /// The raw pointer, for passing back to an API. Still owned by this.
    pub fn as_raw(&self) -> *mut T {
        self.ptr.as_ptr()
    }

    /// The object viewed as `IUnknown`, which every interface begins with.
    pub fn as_unknown(&self) -> *mut IUnknown {
        self.ptr.as_ptr().cast::<IUnknown>()
    }
}

/// Asks an object for another of its interfaces.
///
/// The one COM operation this crate needed that is not a `Create*`: an
/// `ID3D11Device` is also an `IDXGIDevice`, and that is how you reach the
/// adapter it is running on. `E_NOINTERFACE` comes back as `Err` like any other
/// failure rather than as a panic, because "this device does not expose DXGI"
/// is a thing a software rasterizer can legitimately say.
///
/// # Safety
///
/// `from` must be a live interface pointer, and `iid` must be the interface
/// identifier for `U` — nothing checks that correspondence, and getting it
/// wrong hands back a pointer that will be called through the wrong vtable.
pub unsafe fn query_interface<U: Interface>(
    call: &'static str,
    from: *mut IUnknown,
    iid: &GUID,
) -> Result<ComPtr<U>> {
    let mut out: *mut c_void = ptr::null_mut();
    // SAFETY: the caller promises `from` is live; `iid` and `out` are live
    // locals, and `QueryInterface` is the first slot of every COM vtable.
    let hr = unsafe {
        let f = (*(*from).vtable).QueryInterface;
        f(from, ptr::from_ref(iid), &raw mut out)
    };
    check(call, hr)?;
    // SAFETY: the call succeeded, so `out` holds a reference this takes over,
    // of the type `iid` named.
    unsafe { ComPtr::from_raw(out.cast::<U>()) }.ok_or_else(|| Error::new(call, E_POINTER))
}

impl<T: Interface> Drop for ComPtr<T> {
    fn drop(&mut self) {
        let unknown = self.as_unknown();
        // SAFETY: `Interface`'s contract says `T` begins with a vtable pointer
        // whose table begins with `IUnknown`'s three slots, so this cast and
        // this call are the ones the object was built to answer. The pointer is
        // valid because `from_raw` took a live reference and nothing else has
        // released it.
        unsafe {
            let release = (*(*unknown).vtable).Release;
            release(unknown);
        }
    }
}

// SAFETY: a D3D11 device and its immediate context may be used from another
// thread than the one that created them; what is not allowed is using one from
// two threads *at once*, which `&mut` already prevents. `Sync` is deliberately
// not implemented for that reason.
unsafe impl<T: Interface> Send for ComPtr<T> {}

/// A COM call failed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error {
    /// The API or method that failed, for example `"D3D11CreateDevice"`.
    pub call: &'static str,
    /// The `HRESULT` it returned.
    pub code: HRESULT,
}

impl Error {
    /// An error for a named call, whatever it returned.
    pub fn new(call: &'static str, code: HRESULT) -> Self {
        Self { call, code }
    }

    /// Whether this error means the device is gone rather than that a call
    /// was wrong.
    ///
    /// The distinction a frame loop has to make. `E_INVALIDARG` from `Present`
    /// is this crate's fault and there is nothing to do but report it; a
    /// device that a driver update, a timeout-and-reset or a hybrid laptop's
    /// power management took away is a fact about the machine, every call on
    /// it will fail from now on, and **a talk must not end because of it**.
    /// The right response is a renderer that needs no device, which this
    /// project has, and this is the question that decides it.
    ///
    /// Three codes, because a driver reports the same event three ways
    /// depending on where it was caught: `DXGI_ERROR_DEVICE_REMOVED` after the
    /// fact, `DXGI_ERROR_DEVICE_RESET` when the driver did it deliberately,
    /// and `DXGI_ERROR_DEVICE_HUNG` on the way there.
    #[must_use]
    pub fn is_device_lost(&self) -> bool {
        is_device_lost(self.code)
    }
}

/// Whether an `HRESULT` says the device is gone. See [`Error::is_device_lost`].
///
/// Pure, so a runtime that has already turned the error into its own type can
/// still ask the question of the code it kept.
#[must_use]
pub fn is_device_lost(code: HRESULT) -> bool {
    matches!(
        code,
        crate::sys::DXGI_ERROR_DEVICE_REMOVED
            | crate::sys::DXGI_ERROR_DEVICE_RESET
            | crate::sys::DXGI_ERROR_DEVICE_HUNG
    )
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Hexadecimal because that is the only form a D3D error is searchable
        // in: `0x887A0004` finds `DXGI_ERROR_UNSUPPORTED`, and -2005270524
        // finds nothing.
        write!(f, "{} failed (HRESULT {:#010X})", self.call, self.code as u32)
    }
}

impl std::error::Error for Error {}

/// A result from a COM call.
pub type Result<T> = std::result::Result<T, Error>;

/// Turns an `HRESULT` into a `Result`, naming the call that produced it.
pub fn check(call: &'static str, code: HRESULT) -> Result<()> {
    if code < 0 { Err(Error::new(call, code)) } else { Ok(()) }
}

/// The error a call reports when it succeeded but left a null pointer.
///
/// `E_POINTER`. Should never happen; a driver that does it would otherwise give
/// a null dereference somewhere later with nothing to say why.
pub const E_POINTER: HRESULT = -0x7FFF_BFFD; // 0x80004003

/// The error this crate reports when it refuses to make a call itself.
///
/// `E_INVALIDARG`, the same code a D3D11 entry point answers with for an
/// argument it will not accept — so a caller that only looks at the `HRESULT`
/// cannot tell a check made here from one made by the driver, which is right:
/// the arguments really were invalid either way. The call name in the [`Error`]
/// is what says which.
pub const E_INVALIDARG: HRESULT = -0x7FF8_FFA9; // 0x80070057

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_is_by_sign_rather_than_by_zero() {
        // S_FALSE is a success and is not zero. Testing `!= 0` for failure is
        // the classic way to get this wrong.
        assert!(check("x", 0).is_ok(), "S_OK");
        assert!(check("x", 1).is_ok(), "S_FALSE is a success");
        assert!(check("x", -2_005_270_524).is_err());
    }

    #[test]
    fn the_named_error_codes_are_the_ones_the_headers_print() {
        // A wrong constant here is a wrong code in a diagnostic nobody can
        // then search for, and nothing else would notice.
        assert_eq!(E_POINTER as u32, 0x8000_4003);
        assert_eq!(E_INVALIDARG as u32, 0x8007_0057);
    }

    #[test]
    fn an_error_prints_a_code_somebody_can_search_for() {
        let error = Error::new("D3D11CreateDevice", -2_005_270_524);
        assert_eq!(error.to_string(), "D3D11CreateDevice failed (HRESULT 0x887A0004)");
    }

    #[test]
    fn a_lost_device_is_told_apart_from_a_wrong_call() {
        // The three codes a driver reports the one event by.
        for code in [0x887A_0005u32, 0x887A_0006, 0x887A_0007] {
            let error = Error::new("IDXGISwapChain::Present", code as HRESULT);
            assert!(error.is_device_lost(), "{error}");
        }
        // And the ones that are not: a bad argument, an unsupported format,
        // a generic failure, `DXGI_ERROR_NOT_FOUND`, and success itself. A
        // frame loop that fell back to software on any of these would hide
        // this crate's own bugs behind a renderer that does not have them.
        for code in [-0x7FF8_FFA9i32, -0x7785_FFFC, -0x7FFF_BFFB, -0x7785_FFFE, 0, 1] {
            let error = Error::new("x", code);
            assert!(!error.is_device_lost(), "{error} is not a lost device");
        }
        assert!(is_device_lost(-0x7785_FFFB), "the pure form agrees");
    }

    #[test]
    fn a_null_interface_pointer_is_none_rather_than_a_crash() {
        // SAFETY: null is explicitly allowed by `from_raw`, and the resulting
        // `None` owns nothing to release.
        let ptr = unsafe { ComPtr::<IUnknown>::from_raw(std::ptr::null_mut()) };
        assert!(ptr.is_none());
    }
}
