//! Opening a link in whatever the reader uses.
//!
//! §13 requires that a presentation's hyperlinks work. Following one means
//! handing a URL to the desktop, which is the operating system's business and
//! therefore this crate's (ADR-0011).
//!
//! # What is refused, and why
//!
//! Only `http`, `https` and `mailto`. `ShellExecuteW` will happily run a
//! `file:` URL, a UNC path or anything with a registered handler, so a
//! presentation opened from an untrusted source could otherwise launch a
//! program the moment someone clicks a word. A presentation is a document, and
//! documents do not get to start processes.
//!
//! That is a deliberate restriction rather than an oversight: it is listed here
//! so that widening it is a decision someone makes on purpose.

use crate::error::{Error, Result};
#[cfg(windows)]
use crate::sys;

/// The schemes a presentation may open.
///
/// `stage_core::link` has the same list for the exporter and for `check`. This
/// crate depends on nothing, so it keeps its own, and the runtime's tests hold
/// the two together.
const ALLOWED: [&str; 3] = ["http://", "https://", "mailto:"];

/// Whether a URL is one this will open.
pub fn is_openable(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ALLOWED.iter().any(|scheme| lower.starts_with(scheme))
}

/// Opens a URL in the reader's default handler.
///
/// Returns an error for a scheme that is not allowed, so a caller can say why
/// nothing happened rather than leaving a click that does nothing (§34).
///
/// And for one that is not written as an address: the caller encodes it
/// (`stage_core::link::encoded`). The shell puts what it is given on a
/// browser's command line, where a quotation mark ends the address and starts
/// an argument.
pub fn open(url: &str) -> Result<()> {
    if !is_openable(url) || !is_one_word(url.trim()) {
        return Err(Error { call: "open", code: 0 });
    }
    launch(url.trim())
}

/// Whether nothing in a URL could end it early on a command line.
fn is_one_word(url: &str) -> bool {
    url.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'"')
}

/// Hands the URL to the shell.
#[cfg(windows)]
fn launch(url: &str) -> Result<()> {
    let wide = sys::wide(url);
    let operation = sys::wide("open");
    // SAFETY: both strings are NUL-terminated and live across the call; the
    // remaining pointers are documented as optional and null is legal for them.
    let result = unsafe {
        sys::ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            sys::SW_SHOWNORMAL,
        )
    };
    if (result as usize) > sys::SHELL_EXECUTE_MIN_SUCCESS {
        Ok(())
    } else {
        Err(Error::from_last("ShellExecuteW"))
    }
}

/// Hands the URL to the desktop's own opener, as one argument and nothing
/// else: no shell reads it, so nothing in it is a command. The scheme has been
/// checked, as it is on Windows.
#[cfg(not(windows))]
fn launch(url: &str) -> Result<()> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let code = |code: Option<i32>| code.map_or(0, i32::cast_unsigned);
    match std::process::Command::new(opener).arg(url).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error { call: opener, code: code(status.code()) }),
        Err(error) => Err(Error { call: opener, code: code(error.raw_os_error()) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schemes_a_presentation_may_open() {
        assert!(is_openable("https://doi.org/10.1109/TIT.2006.871582"));
        assert!(is_openable("http://example.com"));
        assert!(is_openable("mailto:someone@example.com"));
        assert!(is_openable("  HTTPS://Example.com  "), "case and spacing should not matter");
    }

    #[test]
    fn anything_that_could_start_a_program_is_refused() {
        // A presentation is a document. `ShellExecuteW` would run every one of
        // these given the chance.
        for url in [
            "file:///C:/Windows/System32/cmd.exe",
            r"C:\Windows\System32\cmd.exe",
            r"\\server\share\thing.exe",
            "cmd.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "",
            "   ",
        ] {
            assert!(!is_openable(url), "{url} should be refused");
        }
    }

    #[test]
    fn an_address_that_could_carry_an_argument_is_refused() {
        // Refused before anything is launched, so this opens no browser.
        for url in ["https://a.org/\" --flag", "https://a.org/a b", "https://a.org/a\nb"] {
            assert!(!is_one_word(url), "{url:?}");
            assert!(open(url).is_err(), "{url:?}");
        }
        assert!(is_one_word("https://a.org/x?y=(1)&z=%20'#f"));
    }

    #[test]
    fn a_refused_url_is_an_error_rather_than_a_silent_no_op() {
        assert!(open("file:///C:/Windows/System32/cmd.exe").is_err());
    }
}
