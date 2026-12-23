//! The title of the terminal a tool is running in, on a Mac or Linux.
//!
//! Windows' `console.rs` says why `stage watch` puts its state there, and what
//! it is careful about; the same promises hold here, kept the terminal's way.
//!
//! - **The title is an escape sequence** written to the terminal (`OSC 2`),
//!   which every terminal a Mac or Linux user is likely to have understands.
//! - **The old title comes back** through the terminal's own title stack,
//!   saved when a [`Title`] is taken and restored when it is dropped
//!   (`CSI 22;0 t` and `CSI 23;0 t`). A terminal without the stack is given
//!   an empty title first, which it shows as its own default -- the nearest
//!   thing to putting back what it never let anybody read.
//! - **Including on Ctrl-C**, which ends a watch loop without unwinding: the
//!   restoring bytes are written from the signal handler (`write` is
//!   async-signal-safe), and then the signal does what it would have done,
//!   through whatever handler was there before.
//! - **It is optional**: with no terminal on standard error -- a launcher, a
//!   pipe -- nothing is written and nothing is said.

use std::io::{IsTerminal, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Saves the title on the terminal's stack.
const SAVE: &[u8] = b"\x1b[22;0t";
/// Blanks the title, then restores the saved one where there is a stack.
const RESTORE: &[u8] = b"\x1b]2;\x07\x1b[23;0t";

// `<signal.h>`, the same on a Mac and on Linux.
const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
const DEFAULT: usize = 0;
const IGNORE: usize = 1;
const ENDINGS: [i32; 3] = [SIGINT, SIGTERM, SIGHUP];

unsafe extern "C" {
    fn write(fd: i32, bytes: *const std::ffi::c_void, count: usize) -> isize;
    fn signal(signal: i32, handler: usize) -> usize;
    fn raise(signal: i32) -> i32;
}

/// Whether a [`Title`] is borrowed now, for the handler.
static BORROWED: AtomicBool = AtomicBool::new(false);
/// The handler each ending had before this one, to pass the signal on to.
static PREVIOUS: [AtomicUsize; 3] = [const { AtomicUsize::new(DEFAULT) }; 3];

/// Puts the title back, then lets the signal do what it would have.
extern "C" fn restore_then_pass_on(received: i32) {
    if BORROWED.load(Ordering::Acquire) {
        // SAFETY: `write` is async-signal-safe; the bytes are a static.
        unsafe { write(2, RESTORE.as_ptr().cast(), RESTORE.len()) };
    }
    pass_on(received);
}

/// Hands a signal to the handler that was there before, or to its default.
fn pass_on(received: i32) {
    let slot = ENDINGS.iter().position(|&ending| ending == received);
    let previous = slot.map_or(DEFAULT, |n| PREVIOUS[n].load(Ordering::Acquire));
    if previous > IGNORE {
        // SAFETY: a handler `signal` returned, so of this signature.
        let handler: extern "C" fn(i32) = unsafe { std::mem::transmute(previous) };
        handler(received);
    } else {
        // SAFETY: async-signal-safe; the default action is what the signal
        // was going to do.
        unsafe {
            signal(received, DEFAULT);
            raise(received);
        }
    }
}

/// Installs the handler once, keeping what was there to pass on to, and
/// leaving alone a signal this process was started ignoring.
fn watch_for_endings() {
    static WATCHING: OnceLock<()> = OnceLock::new();
    WATCHING.get_or_init(|| {
        for (n, ending) in ENDINGS.into_iter().enumerate() {
            // SAFETY: a handler of the right signature; the previous one is
            // kept, and restored outright if it was "ignore".
            unsafe {
                let previous = signal(ending, restore_then_pass_on as extern "C" fn(i32) as usize);
                if previous == IGNORE {
                    signal(ending, IGNORE);
                } else {
                    PREVIOUS[n].store(previous, Ordering::Release);
                }
            }
        }
    });
}

/// The text as a title can carry it: no control characters, which would end
/// the sequence early or start another.
fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Writes to the terminal on standard error, if there is one.
fn to_terminal(bytes: &[u8]) -> bool {
    let mut stderr = std::io::stderr();
    stderr.is_terminal() && stderr.write_all(bytes).and_then(|()| stderr.flush()).is_ok()
}

/// The terminal's title: a terminal does not say, so never.
pub fn title() -> Option<String> {
    None
}

/// Sets the terminal's title, if there is a terminal.
pub fn set_title(text: &str) -> bool {
    to_terminal(format!("\x1b]2;{}\x07", printable(text)).as_bytes())
}

/// Borrows the terminal's title for the length of a run.
#[derive(Debug)]
pub struct Title {
    borrowed: bool,
}

impl Title {
    /// Saves the current title and arranges for it to come back.
    pub fn take() -> Self {
        let borrowed = to_terminal(SAVE);
        if borrowed {
            BORROWED.store(true, Ordering::Release);
            watch_for_endings();
        }
        Self { borrowed }
    }

    /// Shows some state in the title. Does nothing with no terminal.
    pub fn set(&self, text: &str) {
        if self.borrowed {
            set_title(text);
        }
    }
}

impl Drop for Title {
    fn drop(&mut self) {
        if self.borrowed {
            BORROWED.store(false, Ordering::Release);
            to_terminal(RESTORE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_cannot_end_its_own_sequence() {
        assert_eq!(printable("building \u{7}talk.rs\u{1b}]0;"), "building talk.rs]0;");
        assert_eq!(printable("watching - talk.rs"), "watching - talk.rs");
    }

    #[test]
    fn without_a_terminal_nothing_is_borrowed() {
        // Under the test harness standard error is captured, not a terminal.
        if !std::io::stderr().is_terminal() {
            let borrowed = Title::take();
            borrowed.set("never shown");
            assert!(!borrowed.borrowed);
            assert_eq!(title(), None);
        }
    }
}
