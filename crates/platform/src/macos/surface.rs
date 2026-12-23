//! Putting a finished frame on a Mac's screen.
//!
//! The same narrow path as Windows' `surface.rs`: the renderer fills a buffer,
//! and this hands the buffer to the window. Here the buffer becomes a
//! `CGImage` and the image becomes the contents of the content view's layer,
//! which the window server composites -- a copy of memory, as `StretchDIBits`
//! is, with nothing drawn and nothing transformed on the way.
//!
//! # Synchronous, on purpose
//!
//! The obvious AppKit way -- mark the view as needing display, draw in
//! `drawRect:` -- draws on the next turn of the run loop, which is after this
//! frame has been returned from and the next one begun. Setting the layer's
//! contents inside an explicit transaction commits it here, with the
//! animation AppKit would otherwise put on a change of contents turned off.
//!
//! # Pixel format
//!
//! The buffer is B, G, R and a byte that means nothing, as on Windows, because
//! that is what the renderer writes for a window (`write_bgra8_into`). Core
//! Graphics reads exactly that as 32-bit little-endian pixels whose first
//! component is skipped, so nothing is swapped. The image is tagged sRGB, the
//! space every figure and colour in a deck is authored in, so a wide-gamut
//! screen shows the colours a Windows screen does rather than more saturated
//! ones.

use std::sync::OnceLock;

use crate::error::{Error, Result};
use crate::macos::objc::{self, CFTypeRef, Id, Pool, YES, send};
use crate::window::Handle;

/// Bytes per pixel in the presented buffer.
const BPP: usize = 4;

/// A window's presentable pixel buffer.
pub struct Surface {
    view: Id,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

/// sRGB, made once.
pub(crate) fn srgb() -> CFTypeRef {
    static SPACE: OnceLock<usize> = OnceLock::new();
    // SAFETY: a documented constructor given its documented constant; the
    // space is kept for the life of the process.
    *SPACE.get_or_init(|| unsafe {
        objc::CGColorSpaceCreateWithName(objc::kCGColorSpaceSRGB) as usize
    }) as CFTypeRef
}

impl Surface {
    /// Creates a surface for a window, sized to its content in pixels.
    pub fn new(handle: Handle, width: u32, height: u32) -> Self {
        let mut surface = Surface { view: handle.0, pixels: Vec::new(), width: 0, height: 0 };
        surface.resize(width, height);
        surface
    }

    /// Resizes the buffer, if the size actually changed. A zero dimension
    /// leaves it empty, and [`Surface::present`] then does nothing.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        self.pixels.clear();
        self.pixels.resize((width as usize) * (height as usize) * BPP, 0);
    }

    /// The buffer's dimensions in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The pixel buffer, as BGRA rows running top-down.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// The pixel buffer.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Fills the buffer from RGBA pixels, swapping to the order presented.
    ///
    /// Ignores a source of the wrong length, and says so with `false`.
    pub fn write_rgba(&mut self, rgba: &[u8]) -> bool {
        if rgba.len() != self.pixels.len() {
            return false;
        }
        for (out, src) in
            self.pixels.as_chunks_mut::<BPP>().0.iter_mut().zip(rgba.as_chunks::<BPP>().0)
        {
            out[0] = src[2];
            out[1] = src[1];
            out[2] = src[0];
            out[3] = src[3];
        }
        true
    }

    /// Shows the buffer in the window, now.
    ///
    /// The layer stretches the image to the view if the two no longer match,
    /// for the frames between a resize and the next render, as on Windows.
    ///
    /// # Errors
    ///
    /// When Core Graphics will not make an image of the buffer.
    pub fn present(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 || self.pixels.is_empty() {
            return Ok(());
        }
        let _pool = Pool::new();
        // SAFETY: Core Foundation and Core Graphics constructors given a
        // buffer, its length and a row length that describe it; every object
        // made here is released here, and the layer keeps its own reference to
        // the image. The data is copied, so the buffer may change at once.
        unsafe {
            let length = isize::try_from(self.pixels.len()).unwrap_or(isize::MAX);
            let data = objc::CFDataCreate(std::ptr::null(), self.pixels.as_ptr(), length);
            if data.is_null() {
                return Err(Error { call: "CFDataCreate", code: 0 });
            }
            let provider = objc::CGDataProviderCreateWithCFData(data);
            let image = objc::CGImageCreate(
                self.width as usize,
                self.height as usize,
                8,
                32,
                self.width as usize * BPP,
                srgb(),
                objc::kCGBitmapByteOrder32Little | objc::kCGImageAlphaNoneSkipFirst,
                provider,
                std::ptr::null(),
                false,
                objc::kCGRenderingIntentDefault,
            );
            let shown = if image.is_null() {
                false
            } else {
                let layer = send!(Id; self.view, b"layer\0");
                let transaction = objc::class(b"CATransaction\0");
                send!((); transaction, b"begin\0");
                send!((); transaction, b"setDisableActions:\0", YES => objc::Bool);
                send!((); layer, b"setContents:\0", image.cast_mut() => Id);
                send!((); transaction, b"commit\0");
                objc::CFRelease(image);
                true
            };
            if !provider.is_null() {
                objc::CFRelease(provider);
            }
            objc::CFRelease(data);
            if shown { Ok(()) } else { Err(Error { call: "CGImageCreate", code: 0 }) }
        }
    }

    /// The pixels the layer is showing, as B, G, R, unused rows -- what the
    /// window server was last handed. For tests, which cannot look at the
    /// screen.
    pub fn shown(&self) -> Option<(u32, u32, Vec<u8>)> {
        let _pool = Pool::new();
        // SAFETY: the layer's contents are the image `present` set, or nil;
        // its data provider's bytes are copied and released here.
        unsafe {
            let layer = send!(Id; self.view, b"layer\0");
            let image = send!(Id; layer, b"contents\0") as CFTypeRef;
            if image.is_null() {
                return None;
            }
            let (width, height) = (objc::CGImageGetWidth(image), objc::CGImageGetHeight(image));
            let row = objc::CGImageGetBytesPerRow(image);
            let data = objc::CGDataProviderCopyData(objc::CGImageGetDataProvider(image));
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(
                objc::CFDataGetBytePtr(data),
                usize::try_from(objc::CFDataGetLength(data)).unwrap_or(0),
            );
            let mut pixels = Vec::with_capacity(width * height * BPP);
            for y in 0..height {
                if let Some(line) = bytes.get(y * row..y * row + width * BPP) {
                    pixels.extend_from_slice(line);
                }
            }
            objc::CFRelease(data);
            if pixels.len() != width * height * BPP {
                return None;
            }
            Some((u32::try_from(width).ok()?, u32::try_from(height).ok()?, pixels))
        }
    }
}
