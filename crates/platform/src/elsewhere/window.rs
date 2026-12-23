//! The window, on a system it has not been written for yet.
//!
//! Windows' `window.rs` is Win32 from top to bottom; this is the same names
//! and signatures, so that everything above this crate builds unchanged, and
//! [`Window::new`] refuses. A [`Window`] therefore cannot exist here, and the
//! type says so: it holds an [`Infallible`], so every method on it is
//! unreachable by construction rather than by promise, and none of them has to
//! pretend to do anything.
//!
//! What a deck does without a window -- `check`, `render`, `pdf`, `record`,
//! `package` -- never asks for one, and works. `present` asks and is told why
//! not, in a sentence (§34).

use std::convert::Infallible;

use crate::error::{Error, Result};
use crate::event::PlatformEvent;

/// What stands for a window's handle where no window can be made.
///
/// Only a [`Window`] gives one, and there is none: the field is private and
/// nothing here makes one. Not itself uninhabited, because code shared with
/// Windows passes a handle straight on, and an uninhabited argument would make
/// every such line a warning that the rest of it cannot run.
#[derive(Clone, Copy, Debug)]
pub struct Handle(());

/// What [`Window::new`] says here, as the platform error's call.
pub const NO_WINDOW: &str =
    "a presentation window, which this build of stage cannot open on this system";

/// Does nothing: scaling is the window's business, and there is none.
pub fn init_dpi_awareness() -> bool {
    false
}

/// How to make a window: the same fields as on Windows.
#[derive(Clone, Debug)]
pub struct WindowConfig {
    /// The title bar text.
    pub title: String,
    /// The desired client area width in logical pixels.
    pub width: u32,
    /// The desired client area height in logical pixels.
    pub height: u32,
    /// Where to put the window's top-left corner, in screen pixels.
    pub at: Option<(i32, i32)>,
    /// Whether to put it on screen immediately.
    pub visible: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self { title: "stage".into(), width: 1280, height: 720, at: None, visible: true }
    }
}

/// A window, which cannot be made here.
#[derive(Debug)]
pub struct Window {
    never: Infallible,
}

/// A surface for a GPU to present into, which cannot be made either.
#[derive(Debug)]
pub struct GpuSurface {
    never: Infallible,
    /// Not `Send`, as the real one is not, so that code which moves one between
    /// threads fails to build here as well.
    _here: std::marker::PhantomData<*const ()>,
}

impl GpuSurface {
    /// Unreachable: there is no surface.
    pub fn raw_handle(&self) -> Handle {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn is_open(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn resize(&self, _width: u32, _height: u32) {
        match self.never {}
    }

    /// Unreachable: there is no surface.
    pub fn destroy(&mut self) {
        match self.never {}
    }
}

/// There are no displays to name.
#[must_use]
pub fn primary_display() -> Option<usize> {
    None
}

/// Whether a rectangle is on a display: never, where there are none to put it on.
pub fn on_a_display(_x: i32, _y: i32, _width: u32, _height: u32) -> bool {
    false
}

impl Window {
    /// Refuses, saying why.
    ///
    /// # Errors
    ///
    /// Always: no window can be opened by this build on this system.
    pub fn new(_config: &WindowConfig) -> Result<Self> {
        Err(Error { call: NO_WINDOW, code: 0 })
    }

    /// Unreachable: there is no window.
    pub fn gpu_surface(&self) -> Result<GpuSurface> {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn show(&mut self) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn show_without_taking_focus(&mut self) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn has_focus(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn is_visible(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn is_fullscreen(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn set_fullscreen(&mut self, _on: bool) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn hide_pointer(&mut self, _hidden: bool) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn hides_pointer(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn crosshair_pointer(&mut self, _on: bool) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn shows_crosshair(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn crosshair_look(&self) -> crate::CrosshairLook {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn own_crosshair(&mut self, _look: crate::CrosshairLook) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn own_pointer(&mut self, _look: crate::PointerLook) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn toggle_fullscreen(&mut self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn resize_client_area(&mut self, _logical_width: u32, _logical_height: u32) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn poll_events(&mut self) -> Vec<PlatformEvent> {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn should_close(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn in_size_move(&self) -> bool {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn close(&mut self) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn placement(&self) -> Option<(i32, i32, u32, u32)> {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn client_size(&self) -> (u32, u32) {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn dpi(&self) -> u32 {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn scale_factor(&self) -> f64 {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn raw_handle(&self) -> Handle {
        match self.never {}
    }

    /// Unreachable: there is no window.
    pub fn class_name(&self) -> String {
        match self.never {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_refused_with_a_sentence() {
        let refused = Window::new(&WindowConfig::default()).expect_err("no window here");
        assert!(refused.to_string().contains("cannot open on this system"), "{refused}");
    }
}
