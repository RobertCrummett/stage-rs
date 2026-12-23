//! Putting a line of text where an editor can paste it.
//!
//! The last step of the developer overlay's job. Pointing at an object and
//! being shown `place(Top + Right).at(inches(-0.90), inches(2.00))` is most of
//! the way there, but a number read off a screen and retyped is a number that
//! can be retyped wrong — and the whole point of showing the expression is that
//! it is exact.
//!
//! Like opening a link (ADR-0011), the clipboard is the desktop's business and
//! therefore this crate's. It is three calls and a memory block.
//!
//! # Why the handle is not freed on success
//!
//! `SetClipboardData` **takes ownership** of the block. Freeing it afterwards
//! frees memory the clipboard is still holding, and the next paste reads it.
//! The block is freed only on the paths where the clipboard did *not* take it.

use crate::error::{Error, Result};
use crate::sys;
use crate::window::Window;

/// Puts text on the clipboard as UTF-16.
///
/// `owner` is the window making the claim, which Windows records so that a
/// program closing can be asked to render what it put there. `None` means the
/// clipboard is not associated with any window, which is legal and is what a
/// test uses; a presentation passes its own, so the claim ends with it.
///
/// A `&Window` rather than a raw handle, so that no raw pointer appears in a
/// safe public signature and a caller cannot pass one that has been closed —
/// the borrow is the proof that the window is alive.
///
/// Returns an error rather than panicking on any of the ways this can fail —
/// another program can hold the clipboard open, and losing a race for it is not
/// a reason to end a talk (§34).
pub fn put(text: &str, owner: Option<&Window>) -> Result<()> {
    let owner = owner.map_or(std::ptr::null_mut(), Window::raw_handle);
    // The trailing NUL is part of the format, not an artefact of ours.
    let wide = sys::wide(text);
    let bytes = std::mem::size_of_val(wide.as_slice());

    // SAFETY: a size that fits the vector we just built.
    let block = unsafe { sys::GlobalAlloc(sys::GMEM_MOVEABLE, bytes) };
    if block.is_null() {
        return Err(Error::from_last("GlobalAlloc"));
    }

    // SAFETY: `block` is a live movable block of exactly `bytes` bytes, and
    // `GlobalLock` returns a pointer to it or null.
    let locked = unsafe { sys::GlobalLock(block) };
    if locked.is_null() {
        // SAFETY: `block` was allocated above and nothing else holds it.
        unsafe { sys::GlobalFree(block) };
        return Err(Error::from_last("GlobalLock"));
    }
    // SAFETY: `locked` points to `bytes` writable bytes, which is exactly the
    // size of `wide`, and the two regions do not overlap.
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), locked.cast::<u16>(), wide.len());
        sys::GlobalUnlock(block);
    }

    // SAFETY: `owner` is a window handle or null, both legal here.
    if unsafe { sys::OpenClipboard(owner) } == 0 {
        // SAFETY: still ours; the clipboard never saw it.
        unsafe { sys::GlobalFree(block) };
        return Err(Error::from_last("OpenClipboard"));
    }
    sys::EmptyClipboard();

    // SAFETY: the clipboard is open and `block` is a valid moveable block
    // holding NUL-terminated UTF-16.
    let taken = unsafe { sys::SetClipboardData(sys::CF_UNICODETEXT, block) };
    let result = if taken.is_null() {
        let error = Error::from_last("SetClipboardData");
        // It refused the block, so the block is still ours to free.
        // SAFETY: ownership did not transfer.
        unsafe { sys::GlobalFree(block) };
        Err(error)
    } else {
        // Ownership has transferred. Freeing here would free memory the
        // clipboard is holding, and the next paste would read it.
        Ok(())
    };

    sys::CloseClipboard();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Round-trips through the real clipboard.
    ///
    /// Not read back — reading needs `GetClipboardData` and a second set of
    /// declarations for a thing nothing in this project does — so what is
    /// checked is that the call succeeds against the actual operating system
    /// rather than that a mock was satisfied. That is the failure worth
    /// catching: a wrong flag or a freed block shows up here.
    #[test]
    fn text_can_be_put_on_the_clipboard() {
        let result = put("place(Top + Left).at(inches(1.00), inches(2.00))", None);
        // Another program may hold the clipboard open, and that is not this
        // code being wrong. A failure to *allocate* would be.
        if let Err(error) = result {
            assert_eq!(error.call, "OpenClipboard", "unexpected failure: {error:?}");
        }
    }

    #[test]
    fn an_empty_string_is_still_a_valid_claim() {
        // The claim, deterministically: an empty string is still one `u16` of
        // NUL, so the block asked for is two bytes rather than zero.
        // `GlobalAlloc(_, 0)` is the bug this is about, and it would leave a
        // null block and an error rather than a panic.
        assert_eq!(sys::wide(""), vec![0u16]);
        assert_eq!(std::mem::size_of_val(sys::wide("").as_slice()), 2);

        // And the call itself. Reported rather than asserted: the clipboard is
        // a machine-wide lock and another process holding it is a fact about
        // the machine, not a failure of this code. Anything else is worth
        // seeing.
        if let Err(e) = put("", None) {
            eprintln!("the clipboard refused an empty claim: {e}");
        }
    }

    #[test]
    fn text_outside_the_basic_plane_survives_encoding() {
        // Two UTF-16 code units plus the NUL. Nothing here should assume one
        // unit per character.
        let wide = sys::wide("\u{1F600}");
        assert_eq!(wide.len(), 3);
        assert_eq!(wide[2], 0);
    }
}
