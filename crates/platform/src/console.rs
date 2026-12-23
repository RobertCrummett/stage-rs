//! The title of the terminal a tool is running in.
//!
//! # Why a presentation runtime writes terminal titles
//!
//! `stage watch` rebuilds a deck whenever its source changes, and the
//! interesting thing about that loop is what happens when it *fails*. The
//! window keeps showing the last build that worked — which is the right
//! behaviour, and is also indistinguishable from a build that is still running,
//! from a rebuild that produced no visible change, and from a save that never
//! reached the disk.
//!
//! The terminal is usually behind the presentation, or in another tab, and its
//! title is the one part of it that stays visible: a tab strip, a taskbar
//! button, a window list. So that is where the loop's state goes. Nothing is
//! read back and nothing depends on it; it is a status light.
//!
//! # What this is careful about
//!
//! - **It puts the old title back.** A tool that renamed somebody's terminal
//!   permanently would be a tool people stop running.
//! - **Including on Ctrl-C**, which is how a watch loop actually ends. Nothing
//!   in Rust runs on the way out of a `CTRL_C_EVENT`, so the restoration is
//!   registered with the console itself. The handler returns *not handled*, so
//!   Ctrl-C still stops the process — swallowing it to be tidy would be much
//!   worse than a stale title.
//! - **It is optional.** A process with no console — one started from a
//!   launcher, or with its output redirected into a pipe — has no title, and
//!   every call here is a no-op that reports nothing. This is a convenience,
//!   and a convenience that produced diagnostics would be a nuisance.

use crate::sys;
use std::sync::OnceLock;

/// The title to put back, remembered by [`Title::take`] for the Ctrl-C handler.
///
/// A `static` because a console control handler is a bare `extern "system" fn`
/// and cannot capture anything. Written once, by the first `Title` in the
/// process; a second one restores through its own `Drop` as usual.
static ORIGINAL: OnceLock<Vec<u16>> = OnceLock::new();

/// Reads the terminal's title, if there is a terminal and it will say.
///
/// `None` where the process has no console, which is the normal case for a
/// windowed program and is not an error.
pub fn title() -> Option<String> {
    // The documented maximum is 64 KiB of characters; this asks for a
    // kilobyte, which is more title than any terminal shows.
    let mut buffer = [0u16; 1024];
    // What comes back is the length of the *title*, which may be longer than
    // what was copied of it.
    // SAFETY: `buffer` is a valid, writable array of the length being passed.
    let read = unsafe { sys::GetConsoleTitleW(buffer.as_mut_ptr(), buffer.len() as u32) };
    (read > 0).then(|| String::from_utf16_lossy(&buffer[..(read as usize).min(buffer.len())]))
}

/// Sets the terminal's title, and says whether the terminal accepted it.
///
/// The return value is there for a test. Nothing in the watch loop looks at
/// it: a terminal that will not be renamed — a pipe, a launcher, a profile
/// configured to keep its own title — is not something the loop can do
/// anything about, and is not worth a line of output on every rebuild.
pub fn set_title(text: &str) -> bool {
    let wide = sys::wide(text);
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that outlives the call.
    unsafe { sys::SetConsoleTitleW(wide.as_ptr()) != 0 }
}

/// Borrows the terminal's title for the length of a run.
///
/// Put the state of a long-running loop in it with [`Title::set`]; the original
/// comes back when this is dropped, and when the process is interrupted.
///
/// ```no_run
/// let title = stage_platform::console::Title::take();
/// title.set("building - talk.rs");
/// ```
pub struct Title {
    /// What was there before, or `None` if there was no console to ask.
    original: Option<String>,
}

impl Title {
    /// Remembers the current title and arranges for it to come back.
    ///
    /// Registering the interrupt handler is done once per process, and only
    /// when there was a title to restore: a handler that put back a title
    /// nobody had would be writing over whatever the terminal chose for itself.
    pub fn take() -> Self {
        let original = title();
        if let Some(text) = &original {
            let first = ORIGINAL.set(sys::wide(text)).is_ok();
            if first {
                // SAFETY: `restore` is a valid handler with the required
                // signature, and lives for the length of the process.
                unsafe { sys::SetConsoleCtrlHandler(Some(restore), 1) };
            }
        }
        Self { original }
    }

    /// Shows some state in the title.
    ///
    /// Does nothing where there is no console, so a caller never has to ask.
    pub fn set(&self, text: &str) {
        if self.original.is_some() {
            set_title(text);
        }
    }
}

impl Drop for Title {
    fn drop(&mut self) {
        if let Some(text) = &self.original {
            set_title(text);
        }
    }
}

/// Puts the original title back when the console interrupts the process.
///
/// Returns `0` — *not handled* — so the default action still happens and Ctrl-C
/// still stops the loop. This runs on a thread of the console's making, which
/// is why it touches nothing but a `OnceLock` that was written before any of
/// this could be reached.
unsafe extern "system" fn restore(_event: u32) -> i32 {
    if let Some(original) = ORIGINAL.get() {
        // SAFETY: `original` is a NUL-terminated UTF-16 buffer owned by a
        // `static`, so it is valid for the whole of the process's life.
        unsafe { sys::SetConsoleTitleW(original.as_ptr()) };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Setting a title and putting it back leaves the terminal as it was.
    ///
    /// Runs against the real console the test harness was started from, which
    /// is the only place the answer means anything — and is why it restores
    /// before asserting anything that could fail. A test that renamed the
    /// developer's terminal and then panicked would be a poor trade.
    ///
    /// One test rather than two, although it makes two claims: there is one
    /// console per process and the harness runs tests in parallel, so a second
    /// test that set a title would race this one for it.
    #[test]
    fn a_title_is_set_and_put_back() {
        let Some(before) = title() else {
            // No console: the harness's output is going somewhere with no
            // terminal attached. Nothing to test, and nothing wrong.
            return;
        };
        let taken = Title::take();
        taken.set("stage console test");
        let during = title();
        // Outside ASCII as well, since the `*W` entry points take UTF-16 and a
        // deck's name is the author's to choose: `présentation.rs` is an
        // ordinary file name.
        taken.set("stage — présentation.rs");
        let accented = title();
        drop(taken);
        let after = title();

        assert_eq!(during.as_deref(), Some("stage console test"), "the title did not take");
        assert_eq!(accented.as_deref(), Some("stage — présentation.rs"), "not UTF-16 clean");
        assert_eq!(after, Some(before), "the original title did not come back");
    }
}
