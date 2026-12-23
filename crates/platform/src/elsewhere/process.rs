//! Process groups for live programs, on a system with none written yet.
//!
//! On Windows a live program is put in a job object, so that it ends when the
//! presentation does, however the presentation ends. This is the same names and
//! signatures, and [`group`] says no. The runtime treats that as it treats a
//! machine that refuses a job object: the program runs, and the presenter is
//! told what will not be cleaned up (§34).

use std::convert::Infallible;

use crate::error::{Error, Result};

/// A group of processes ended together, which cannot be made here.
#[derive(Debug)]
pub struct Group {
    never: Infallible,
}

impl Group {
    /// Refuses.
    ///
    /// # Errors
    ///
    /// Always, here.
    pub fn new() -> Result<Self> {
        Err(Error {
            call: "a process group, which this build of stage has no way to make on this system",
            code: 0,
        })
    }

    /// Unreachable: there is no group.
    ///
    /// # Errors
    ///
    /// Never returns.
    pub fn adopt(&self, _process: &std::process::Child) -> std::result::Result<(), String> {
        match self.never {}
    }

    /// Unreachable: there is no group.
    pub fn terminate(&self) {
        match self.never {}
    }
}

/// A process group for a live program, or the reason there is none: here,
/// always the reason.
///
/// # Errors
///
/// Always, here.
pub fn group() -> std::result::Result<Group, String> {
    Group::new().map_err(|error| {
        format!(
            "{error}; a live program started by the deck may outlive it if the deck ends abruptly"
        )
    })
}
