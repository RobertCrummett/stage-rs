//! The terminal's title, on a system where this crate does not touch it.
//!
//! On Windows the watcher shows its state in the console's title and puts the
//! original back afterwards. A terminal elsewhere can be given a title but not
//! asked for one, so the original could not be put back; this is the same
//! names and signatures, and leaves the title alone.

/// The terminal's title: not asked for here.
pub fn title() -> Option<String> {
    None
}

/// Sets the terminal's title: not done here.
pub fn set_title(_text: &str) -> bool {
    false
}

/// Borrows the terminal's title for the length of a run: here, borrows nothing.
#[derive(Debug)]
pub struct Title;

impl Title {
    /// Remembers nothing, and arranges nothing.
    pub fn take() -> Self {
        Self
    }

    /// Shows nothing.
    pub fn set(&self, _text: &str) {}
}
