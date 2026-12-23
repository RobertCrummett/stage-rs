//! A window's pixel buffer, where there is no window (see `window.rs` here).
//!
//! The same signatures as Windows' `surface.rs`. A surface is made from a
//! window's handle, and no handle can exist on this system, so neither can a
//! surface: [`Surface::new`] cannot be reached.

use std::convert::Infallible;

use crate::error::Result;
use crate::window::Handle;

/// A window's presentable pixel buffer, which cannot be made here.
#[derive(Debug)]
pub struct Surface {
    never: Infallible,
}

impl Surface {
    /// Unreachable: a handle comes only from a window, and none can be made.
    pub fn new(_handle: Handle, _width: u32, _height: u32) -> Self {
        unreachable!("a surface needs a window, and this build cannot make one on this system")
    }

    /// Unreachable: there is no surface.
    pub fn resize(&mut self, _width: u32, _height: u32) {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn size(&self) -> (u32, u32) {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn pixels(&self) -> &[u8] {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn write_rgba(&mut self, _rgba: &[u8]) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn present(&self) -> Result<()> {
        match self.never {}
    }
}
