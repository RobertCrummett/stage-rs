//! Platform errors.
//!
//! AGENTS.md §34 requires useful diagnostics rather than crashes. A failed
//! window creation must say *which* call failed and what the system reported,
//! because the alternative — a bare `None` — leaves nothing to act on.

#[cfg(windows)]
use crate::sys;
use std::fmt::{self, Display};

/// A platform call failed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error {
    /// The API that failed, for example `"CreateWindowExW"`.
    pub call: &'static str,
    /// The value of `GetLastError` immediately afterwards.
    pub code: u32,
}

impl Error {
    /// Captures the current thread's last error for a named call.
    ///
    /// Must be called immediately after the failing API, before anything else
    /// can overwrite the thread-local error value.
    pub fn from_last(call: &'static str) -> Self {
        #[cfg(windows)]
        let code = sys::GetLastError();
        // `errno`, which is what a system call elsewhere leaves behind.
        #[cfg(not(windows))]
        let code = std::io::Error::last_os_error().raw_os_error().map_or(0, i32::cast_unsigned);
        Self { call, code }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A `GetLastError` value is small and is what the decimal tables list.
        // A code with the top bit set is not one of those: it is an `HRESULT`
        // that the runtime's GPU backend carried across in the same field, and
        // an `HRESULT` is only searchable in hexadecimal -- `0x887A0005` finds
        // `DXGI_ERROR_DEVICE_REMOVED`, and 2289696773 finds nothing. The
        // failure code range is the one thing the two worlds do not share, so
        // it is what decides the form.
        if self.code >= 0x8000_0000 {
            write!(f, "{} failed (HRESULT {:#010X})", self.call, self.code)
        } else {
            write!(f, "{} failed (os error {})", self.call, self.code)
        }
    }
}

impl std::error::Error for Error {}

/// A platform result.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_names_the_failing_call() {
        let e = Error { call: "CreateWindowExW", code: 1407 };
        assert_eq!(e.to_string(), "CreateWindowExW failed (os error 1407)");
    }

    #[test]
    fn a_failure_hresult_prints_in_hexadecimal() {
        // What the GPU backend hands across: the searchable form, not the
        // decimal one a presenter cannot look up.
        let e = Error { call: "IDXGISwapChain::Present", code: 0x887A_0005 };
        assert_eq!(e.to_string(), "IDXGISwapChain::Present failed (HRESULT 0x887A0005)");
        // The boundary is the sign bit: just below it is still an os error.
        let e = Error { call: "x", code: 0x7FFF_FFFF };
        assert_eq!(e.to_string(), "x failed (os error 2147483647)");
    }

    #[test]
    fn error_is_a_standard_error() {
        fn assert_error<E: std::error::Error>(_: &E) {}
        assert_error(&Error { call: "x", code: 0 });
    }
}
