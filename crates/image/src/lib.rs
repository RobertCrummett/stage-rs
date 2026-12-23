//! Hand-written DEFLATE, PNG and JPEG codecs.
//!
//! JPEG reads sequential and **progressive** files; PNG reads every colour type
//! and bit depth but not Adam7 interlacing, and writes 8-bit RGBA. Nothing here
//! is a binding to anything (ADR-0001).
//!
//! Required by the figures a deck places with `image(..)` and by `<image>`
//! elements inside SVG, which may carry a base64 raster payload (ADR-0007).
//!
//! Design: `docs/architecture/imagery.md`

#![forbid(unsafe_code)]

pub mod deflate;
pub mod inflate;
pub mod jpeg;
pub mod png;

/// Why an image could not be decoded.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DecodeError {
    /// The bytes match no format this crate recognises.
    UnknownFormat,
    /// PNG decoding failed.
    Png(png::DecodeError),
    /// JPEG decoding failed.
    Jpeg(jpeg::Error),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownFormat => f.write_str("unrecognised image format"),
            Self::Png(e) => write!(f, "{e}"),
            Self::Jpeg(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Decodes an image, choosing the format from its leading bytes.
///
/// Sniffing rather than trusting the file extension: `PieChart1.SVG` in the
/// reference deck already shows that extensions are unreliable, and an asset
/// re-exported to a different format under its old name would otherwise fail
/// with a confusing error rather than simply working.
pub fn decode(data: &[u8]) -> Result<Image, DecodeError> {
    const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.starts_with(PNG_SIGNATURE) {
        return png::decode(data).map_err(DecodeError::Png);
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        return jpeg::decode(data).map_err(DecodeError::Jpeg);
    }
    Err(DecodeError::UnknownFormat)
}

/// What a file says about itself, before any pixel is decoded.
///
/// Laying a figure out needs its aspect ratio and its resolution, and nothing
/// else. Reading only that is the difference between a deck opening in a
/// second and a deck opening in a minute: see [`probe`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Info {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixels per inch, where the file says. See [`Image::dpi`].
    pub dpi: Option<f64>,
}

/// Reads an image's dimensions and resolution without decoding it.
///
/// The same sniffing [`decode`] does, and the same answers for `width`,
/// `height` and `dpi` — but it stops at the header rather than inflating a
/// hundred megapixels to learn two integers.
///
/// A file this can read is not necessarily one [`decode`] can: an interlaced
/// PNG and an arithmetic-coded JPEG both have a perfectly good header. That is
/// the right split. Layout gets the aspect ratio it asked for, and the decoder
/// reports the real problem when the pixels are actually wanted.
pub fn probe(data: &[u8]) -> Result<Info, DecodeError> {
    const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.starts_with(PNG_SIGNATURE) {
        return png::probe(data).map_err(DecodeError::Png);
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        return jpeg::probe(data).map_err(DecodeError::Jpeg);
    }
    Err(DecodeError::UnknownFormat)
}

/// A decoded image: 8-bit RGBA, non-premultiplied, row-major.
#[derive(Clone, PartialEq, Debug)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
    /// Pixels per inch, where the file says.
    ///
    /// A figure written with no width has a size of its own, and this is what
    /// it is: a 3104-pixel histogram exported at 600 dpi is five inches across
    /// and wants to be drawn five inches across. Without this the only
    /// available reading is one pixel to the point, which makes the same
    /// figure forty-three inches wide.
    ///
    /// `None` where the file does not say, which is not the same as 72: the
    /// caller decides what to assume, and can say so in a diagnostic.
    pub dpi: Option<f64>,
}

impl Image {
    /// Reads one pixel as RGBA, or `None` if out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        Some([self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]])
    }
}

/// The Adler-32 checksum a zlib stream carries.
///
/// One copy, at the root, because both directions need it: the compressor
/// writes it and the decompressor verifies it. There were briefly three, which
/// is three places for the same modulus to be typed wrong.
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the most bytes that can be summed before the 32-bit accumulators
    // could overflow.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    (b << 16) | a
}
