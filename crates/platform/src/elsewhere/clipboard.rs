//! Putting a line of text where an editor can paste it, elsewhere than Windows.
//!
//! A Mac has a program for exactly this, `pbcopy`, and handing it the text on
//! its standard input is the whole job: no shell reads the text, so nothing in
//! it is a command. Anywhere else this says no, rather than guess which of the
//! several clipboard programs a desktop has.

use std::io::Write;

use crate::error::{Error, Result};
use crate::window::Window;

/// Puts text on the clipboard.
///
/// `owner` is for Windows, which records who made the claim; nothing here
/// needs it.
///
/// # Errors
///
/// When the clipboard program cannot be run or fails, and always on a system
/// other than a Mac.
pub fn put(text: &str, _owner: Option<&Window>) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err(Error {
            call: "a clipboard, which this build of stage cannot reach on this system",
            code: 0,
        });
    }
    let failed = |error: &std::io::Error| Error {
        call: "pbcopy",
        code: error.raw_os_error().map_or(0, i32::cast_unsigned),
    };
    let mut child = std::process::Command::new("pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| failed(&error))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(text.as_bytes()).map_err(|error| failed(&error))?;
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            Err(Error { call: "pbcopy", code: status.code().map_or(0, i32::cast_unsigned) })
        }
        Err(error) => Err(failed(&error)),
    }
}
