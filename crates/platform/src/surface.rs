//! Putting a finished frame on the screen.
//!
//! The narrowest possible presentation path: the renderer fills a buffer of
//! pixels, and this hands that buffer to the window. It is a *blit*, not a
//! renderer — nothing here draws, transforms, blends or knows what a glyph is.
//!
//! # Why GDI, and why this is not the GPU backend
//!
//! §1 forbids building on someone else's rendering engine, and this does not:
//! `StretchDIBits` copies a block of memory to a window. That is an operating
//! system facility of the same kind as `CreateWindowExW`, which §1 explicitly
//! permits. Every pixel it copies was produced by this project's own
//! rasteriser.
//!
//! It exists so the frame loop (§30) can be built, measured and used now,
//! against the software renderer that already verifies the whole pipeline. The
//! D3D11 backend will replace the *rasteriser and the present*, not the loop
//! around them. Keeping the seam this thin is what makes that a substitution
//! rather than a rewrite.
//!
//! It is not fast enough to be the shipping answer at 4K, and it is not
//! supposed to be. `docs/architecture/rendering.md` records the measurements.
//!
//! # Pixel format
//!
//! GDI's 32-bit `BI_RGB` bitmap is `0xAARRGGBB` in a little-endian word, which
//! is **B, G, R, A** in memory order. The project's canvases are RGBA. The
//! swap has to happen somewhere, and doing it here keeps the byte order a
//! detail of the platform rather than a constraint on the renderer.

use std::ffi::c_void;

use crate::error::{Error, Result};
use crate::sys;

/// A window's presentable pixel buffer.
///
/// Owns a BGRA buffer sized to the window's client area. Write into
/// [`Surface::pixels_mut`], then call [`Surface::present`].
pub struct Surface {
    hwnd: sys::HWND,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

/// Bytes per pixel in the presented buffer.
const BPP: usize = 4;

impl Surface {
    /// Creates a surface for a window, sized to its client area.
    pub fn new(hwnd: sys::HWND, width: u32, height: u32) -> Self {
        let mut surface = Surface { hwnd, pixels: Vec::new(), width: 0, height: 0 };
        surface.resize(width, height);
        surface
    }

    /// Resizes the buffer, if the size actually changed.
    ///
    /// Cheap to call every frame: a resize that is not one does nothing, which
    /// is what lets the caller simply pass the current client size rather than
    /// tracking whether a `Resized` event has been seen.
    ///
    /// A zero dimension — a minimised window reports one — leaves an empty
    /// buffer rather than panicking, and [`Surface::present`] then does
    /// nothing.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        let needed = (width as usize) * (height as usize) * BPP;
        self.pixels.clear();
        self.pixels.resize(needed, 0);
    }

    /// The buffer's dimensions in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The pixel buffer, as BGRA rows running top-down.
    ///
    /// Four bytes a pixel, blue first — the order a Windows DIB wants, and the
    /// reason [`Surface::write_rgba`] exists to swizzle. A renderer that can
    /// produce this order writes here directly and saves both that pass and the
    /// buffer it reads from: two full walks of two million pixels on the way to
    /// every frame.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// The pixel buffer.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Fills the buffer from RGBA pixels, swapping to the byte order GDI wants.
    ///
    /// Ignores a source of the wrong length rather than presenting a torn or
    /// partially stale frame; §34 prefers a diagnostic to a crash, and the
    /// caller is told by the `false` return.
    pub fn write_rgba(&mut self, rgba: &[u8]) -> bool {
        if rgba.len() != self.pixels.len() {
            return false;
        }
        for (out, src) in
            self.pixels.as_chunks_mut::<BPP>().0.iter_mut().zip(rgba.as_chunks::<BPP>().0.iter())
        {
            out[0] = src[2];
            out[1] = src[1];
            out[2] = src[0];
            out[3] = src[3];
        }
        true
    }

    /// Copies the buffer to the window.
    ///
    /// Stretches to the client area if it no longer matches the buffer, which
    /// happens for the frames between a resize and the next render. A
    /// momentarily stretched frame is better than a blank one or a torn one.
    ///
    /// `StretchDIBits` answers with the number of scan lines it copied, and
    /// **zero is success**: a destination rectangle entirely outside the
    /// clipping region copies no lines and has failed at nothing. Only
    /// [`sys::GDI_ERROR`] is a failure, and it is the one thing reported here.
    pub fn present(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 || self.pixels.is_empty() {
            return Ok(());
        }

        let header = sys::BITMAPINFOHEADER {
            biSize: size_of::<sys::BITMAPINFOHEADER>() as u32,
            biWidth: self.width as i32,
            // Negative: rows run top-down, as every rasteriser here stores them.
            biHeight: -(self.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: sys::BI_RGB,
            ..Default::default()
        };
        let info = sys::BITMAPINFO { bmiHeader: header, bmiColors: [0; 3] };

        // SAFETY: `hwnd` was valid when the surface was created and the window
        // outlives it by construction; a destroyed window yields a null DC,
        // which is checked. The bitmap header describes exactly the buffer
        // passed alongside it: `width * height * 4` bytes, 32bpp, uncompressed.
        unsafe {
            let dc = sys::GetDC(self.hwnd);
            if dc.is_null() {
                return Err(Error::from_last("GetDC"));
            }
            let (client_width, client_height) = self.client_size();
            let result = sys::StretchDIBits(
                dc,
                0,
                0,
                client_width,
                client_height,
                0,
                0,
                self.width as i32,
                self.height as i32,
                self.pixels.as_ptr() as *const c_void,
                &info,
                sys::DIB_RGB_COLORS,
                sys::SRCCOPY,
            );
            let failed = result == sys::GDI_ERROR;
            let error = if failed { Some(Error::from_last("StretchDIBits")) } else { None };
            sys::ReleaseDC(self.hwnd, dc);
            match error {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    /// The window's current client size, falling back to the buffer's own.
    ///
    /// Safe, and takes nothing: it asks `self.hwnd`, which is the only window
    /// this surface ever presents to. It used to take the device context and
    /// be `unsafe fn`, on the reasoning that passing the DC kept the call
    /// inside the block that held it and so the two could not disagree about
    /// which window was being asked — but the argument was never read, and an
    /// `unsafe fn` whose `# Safety` section states no obligation teaches a
    /// reader to skip the ones that do.
    fn client_size(&self) -> (i32, i32) {
        let mut rect = sys::RECT::default();
        // SAFETY: `hwnd` is a valid window handle and `rect` is a live
        // out-parameter of the right type.
        let ok = unsafe { sys::GetClientRect(self.hwnd, &mut rect) } != 0;
        if !ok {
            return (self.width as i32, self.height as i32);
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 { (self.width as i32, self.height as i32) } else { (w, h) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A surface with no window, for testing everything except the blit.
    fn detached(width: u32, height: u32) -> Surface {
        Surface::new(std::ptr::null_mut(), width, height)
    }

    #[test]
    fn a_new_surface_is_sized_and_cleared() {
        let surface = detached(4, 3);
        assert_eq!(surface.size(), (4, 3));
        assert_eq!(surface.pixels().len(), 4 * 3 * 4);
        assert!(surface.pixels().iter().all(|&b| b == 0));
    }

    #[test]
    fn rgba_becomes_bgra() {
        // The one thing that is easy to get wrong and invisible in a unit test
        // of anything else: red and blue swap, alpha and green do not.
        let mut surface = detached(1, 1);
        assert!(surface.write_rgba(&[10, 20, 30, 40]));
        assert_eq!(surface.pixels(), &[30, 20, 10, 40]);
    }

    #[test]
    fn a_source_of_the_wrong_size_is_refused_rather_than_half_copied() {
        let mut surface = detached(2, 2);
        assert!(!surface.write_rgba(&[1, 2, 3, 4]));
        assert!(surface.pixels().iter().all(|&b| b == 0), "nothing should have been written");
    }

    #[test]
    fn resizing_to_the_same_size_keeps_the_contents() {
        let mut surface = detached(2, 1);
        assert!(surface.write_rgba(&[1, 2, 3, 4, 5, 6, 7, 8]));
        let before = surface.pixels().to_vec();
        surface.resize(2, 1);
        assert_eq!(surface.pixels(), &before[..], "a no-op resize must not clear the frame");
    }

    #[test]
    fn resizing_reallocates_and_clears() {
        let mut surface = detached(2, 1);
        assert!(surface.write_rgba(&[9; 8]));
        surface.resize(3, 2);
        assert_eq!(surface.size(), (3, 2));
        assert_eq!(surface.pixels().len(), 3 * 2 * 4);
        assert!(surface.pixels().iter().all(|&b| b == 0));
    }

    #[test]
    fn a_minimised_window_leaves_an_empty_buffer_rather_than_panicking() {
        let mut surface = detached(4, 4);
        surface.resize(0, 0);
        assert!(surface.pixels().is_empty());
        // And presenting it is a no-op rather than a call with a null buffer.
        assert!(surface.present().is_ok());
    }
}
