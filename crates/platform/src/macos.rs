//! What a Mac needs beneath its window and surface: the Objective-C runtime,
//! declared by hand, and the mapping from a Mac's keys to `event`'s.
//!
//! The window and the surface themselves are `window.rs` and `surface.rs` in
//! this directory, selected in place of Windows' modules by `lib.rs`, so that
//! everything above this crate names one `Window` whichever system it is on.

pub mod keys;
pub mod objc;
