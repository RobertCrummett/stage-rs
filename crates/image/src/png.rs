//! PNG, both directions.
//!
//! Written by hand under ADR-0001. The encoder exists because the golden-image
//! harness cannot store a reference without it; the decoder is the half the
//! decks actually need, and both are here — this module described the decoder
//! as still to come for a good while after it arrived.
//!
//! # Compression
//!
//! Compressed with `deflate`, using fixed Huffman codes and a Paeth row
//! filter. The two together take a golden reference of a mostly-black slide
//! from half a megabyte to a few kilobytes.
//!
//! The filter matters as much as the entropy coding for this kind of content:
//! Paeth predicts each byte from its neighbours, so a run of identical pixels
//! becomes a run of zeros before DEFLATE ever sees it.
//!
//! TODO(P2): dynamic Huffman codes, and choosing the filter per row rather
//! than using Paeth throughout. Both are worth perhaps a further tenth, which
//! is why neither is here yet.
//!
//! Decoding, by contrast, covers all five colour types, every legal bit depth,
//! `tRNS` transparency and all five row filters. The one exception is **Adam7
//! interlacing**, which is rejected with [`DecodeError::Interlaced`] rather
//! than mis-read: it is a different pass structure over the same pixels, no
//! figure this project has met uses it, and saying so is better than saying
//! "complete" and being wrong at the one file that does.
//!
//! # What bounds a decode
//!
//! A figure arrives from somewhere else, so the decoder is written against a
//! file built to hurt it (§34). Dimensions are bounded by [`MAX_PIXELS`], and
//! the memory they imply — which is a different and much larger number — by
//! [`MAX_BYTES`], checked before a byte of `IDAT` is inflated. Inflation itself
//! is bounded by the size the header says the rows should come to. Every other
//! read is either bounds-checked or saturates.

use crate::inflate;
use crate::{Image, Info};
use std::fmt;

/// Encodes 8-bit RGBA pixels as a PNG.
///
/// `pixels` must be `width * height * 4` bytes in row-major order, with
/// non-premultiplied alpha — the layout PNG itself specifies.
///
/// Returns `None` if the buffer length does not match the dimensions, or if
/// either dimension is zero, rather than writing a file nothing can read (§34).
///
/// A zero dimension used to produce a structurally valid PNG that this crate's
/// own decoder refuses — `IHDR` says a width and a height are greater than
/// zero, and [`decode`] enforces it. Writing a file and being unable to read it
/// back is worse than refusing: the refusal is at the call site, where the
/// caller still knows what it was trying to save.
pub fn encode_rgba8(width: u32, height: u32, pixels: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if pixels.len() != expected {
        return None;
    }

    // Each row is prefixed with its filter type. Paeth predicts a byte from
    // the ones left, above and above-left, so a field of one colour becomes a
    // field of zeros and compresses to almost nothing.
    let mut raw = Vec::with_capacity(expected + height as usize);
    let stride = width as usize * 4;
    let mut previous = vec![0u8; stride];
    for row in pixels.chunks_exact(stride) {
        raw.push(4); // Paeth
        for i in 0..stride {
            // The bytes Paeth predicts from: four back is the same channel
            // of the pixel to the left, since every pixel is four bytes.
            let left = if i >= 4 { row[i - 4] } else { 0 };
            let above = previous[i];
            let above_left = if i >= 4 { previous[i - 4] } else { 0 };
            raw.push(row[i].wrapping_sub(paeth(left, above, above_left)));
        }
        previous.copy_from_slice(row);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // colour type: truecolour with alpha
    ihdr.push(0); // compression: deflate
    ihdr.push(0); // filter method
    ihdr.push(0); // no interlace
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &crate::deflate::zlib(&raw));
    write_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// Puts PNG's row filters on samples that are not going into a PNG.
///
/// A PDF's `FlateDecode` takes the same filters (`/Predictor 15`), and without
/// them a photograph hardly compresses. Each row is given whichever filter
/// leaves the smallest differences, which is the PNG specification's own
/// suggestion: flat artwork wants none and a photograph wants Paeth.
///
/// `stride` is the bytes in a row and `step` the bytes in a pixel. A last row
/// that is not whole is dropped.
pub fn filter_rows(samples: &[u8], stride: usize, step: usize) -> Vec<u8> {
    if stride == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(samples.len() + samples.len() / stride);
    let zeros = vec![0u8; stride];
    let mut previous: &[u8] = &zeros;
    let mut tried = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for row in samples.chunks_exact(stride) {
        let mut least = u64::MAX;
        let mut chosen = 0u8;
        for filter in [0u8, 1, 2, 4] {
            for i in 0..stride {
                let (left, corner) =
                    if i >= step { (row[i - step], previous[i - step]) } else { (0, 0) };
                let guess = match filter {
                    1 => left,
                    2 => previous[i],
                    4 => paeth(left, previous[i], corner),
                    _ => 0,
                };
                tried[i] = row[i].wrapping_sub(guess);
            }
            let cost = tried.iter().map(|b| u64::from(b.cast_signed().unsigned_abs())).sum();
            if cost < least {
                least = cost;
                chosen = filter;
                std::mem::swap(&mut tried, &mut best);
            }
        }
        out.push(chosen);
        out.extend_from_slice(&best);
        previous = row;
    }
    out
}

/// Exposes the stored-block writer to the inflate tests.
///
/// The encoder itself compresses now, so a *stored* stream is no longer
/// something this crate produces. The decoder must still read one — they are
/// legal, and other encoders emit them for incompressible data — so the writer
/// stays, as a test fixture rather than as production code.
#[cfg(test)]
pub(crate) fn zlib_stored_for_test(data: &[u8]) -> Vec<u8> {
    zlib_stored(data)
}

/// Wraps data in a zlib stream using only stored DEFLATE blocks.
#[cfg(test)]
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    // CMF: deflate, 32K window. FLG chosen so CMF*256 + FLG is a multiple of 31.
    let mut out = vec![0x78, 0x01];

    if data.is_empty() {
        // An empty stream still needs one final, empty block.
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        // A stored block's length field is 16 bits, so long data is split.
        for (i, chunk) in data.chunks(0xFFFF).enumerate() {
            let is_last = (i + 1) * 0xFFFF >= data.len();
            out.push(u8::from(is_last));
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }

    out.extend_from_slice(&crate::adler32(data).to_be_bytes());
    out
}

/// Writes a length-prefixed, CRC-suffixed PNG chunk.
fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// The CRC-32 used by PNG chunks.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            // The reflected form of the standard polynomial 0x04C11DB7.
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// Why a PNG could not be decoded.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DecodeError {
    /// The file did not start with the PNG signature.
    NotAPng,
    /// A chunk claimed a length that runs past the end of the file.
    TruncatedChunk,
    /// A chunk's CRC did not match its contents.
    BadCrc(&'static str),
    /// The header was missing or malformed.
    BadHeader,
    /// The bit depth is not legal for this colour type.
    UnsupportedDepth(u8, u8),
    /// The colour type is not one of the five PNG defines.
    UnsupportedColorType(u8),
    /// Adam7 interlacing is not implemented.
    Interlaced,
    /// A palette entry was referenced that the palette does not contain.
    BadPaletteIndex,
    /// The palette was missing for an indexed image.
    MissingPalette,
    /// The image dimensions are zero or implausibly large.
    BadDimensions(u32, u32),
    /// The header asks for more memory than any real figure needs.
    ImageTooLarge,
    /// Decompression failed.
    Inflate(inflate::Error),
    /// The decompressed data was the wrong size for the stated dimensions.
    WrongDataLength,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAPng => f.write_str("not a PNG file"),
            Self::TruncatedChunk => f.write_str("chunk runs past the end of the file"),
            Self::BadCrc(kind) => write!(f, "{kind} chunk failed its CRC check"),
            Self::BadHeader => f.write_str("missing or malformed IHDR"),
            Self::UnsupportedDepth(d, c) => {
                write!(f, "bit depth {d} is not legal for colour type {c}")
            }
            Self::UnsupportedColorType(c) => write!(f, "unknown colour type {c}"),
            Self::Interlaced => f.write_str("Adam7 interlacing is not supported"),
            Self::BadPaletteIndex => f.write_str("palette index out of range"),
            Self::MissingPalette => f.write_str("indexed image has no PLTE chunk"),
            Self::BadDimensions(w, h) => write!(f, "implausible dimensions {w}x{h}"),
            Self::ImageTooLarge => {
                f.write_str("it would take more than a gigabyte of memory; save it smaller, a slide shows a few thousand pixels across")
            }
            Self::Inflate(e) => write!(f, "decompression failed: {e}"),
            Self::WrongDataLength => f.write_str("pixel data does not match the dimensions"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl From<inflate::Error> for DecodeError {
    fn from(e: inflate::Error) -> Self {
        Self::Inflate(e)
    }
}

/// The largest image this decoder will produce, in pixels.
///
/// `Sponsors.png` in the reference decks is 13333x7500, i.e. 100 megapixels, so
/// the cap has to be generous. It exists to bound a malformed header, not to
/// second-guess the assets.
const MAX_PIXELS: u64 = 512 * 1024 * 1024;

/// The most memory a decode may commit, in bytes: the unfiltered rows and the
/// RGBA handed back, together.
///
/// Those two are everything a decode holds, which was not always so. The rows
/// used to be inflated into one buffer and unfiltered into a *second* of the
/// same size, so the real peak was this budget plus another copy of the rows --
/// about 1.7 GB against a stated one, for the largest file it would admit. The
/// rows are unfiltered where they lie now, and the number means what it says.
///
/// A count of pixels is not a bound on memory, and the gap between them is
/// nearly a hundredfold. A sample may be sixteen bits and a pixel four of them,
/// so one row of `w` pixels can be eight bytes each while the output is four --
/// and the *height* is a separate 32-bit number. Thirteen bytes of `IHDR`
/// saying 512Mi by 1 at 16-bit RGBA passes the pixel limit exactly and asks for
/// ten gigabytes, from a file with a few kilobytes of `IDAT` in it.
///
/// A gigabyte is what the JPEG side is bounded by, for the same reason and with
/// the same number; the largest figure this project has measured is a
/// 100-megapixel RGB PNG, which needs about seven hundred megabytes to decode.
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// Reads a PNG's dimensions and resolution without decoding its pixels.
///
/// Everything this answers lives in `IHDR` and `pHYs`, both of which precede
/// the first `IDAT`. So the walk stops there and no zlib stream is ever
/// inflated — which is the whole point: laying a figure out needs its aspect
/// ratio, not its pixels, and paying a hundred megapixels of inflate for two
/// integers is how a deck came to take fifty seconds to open.
pub fn probe(data: &[u8]) -> Result<Info, DecodeError> {
    if data.len() < 8 || data[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err(DecodeError::NotAPng);
    }
    let mut pos = 8;
    let mut header: Option<Header> = None;
    let mut dpi: Option<f64> = None;
    while pos + 8 <= data.len() {
        let length = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
        let body_start = pos + 8;
        let body_end = body_start.checked_add(length).ok_or(DecodeError::TruncatedChunk)?;
        if body_end + 4 > data.len() {
            return Err(DecodeError::TruncatedChunk);
        }
        let body = &data[body_start..body_end];
        match &kind {
            b"IHDR" => {
                verify_crc(&kind, body, data, body_end, "IHDR")?;
                header = Some(Header::parse(body)?);
            }
            b"pHYs" if body.len() >= 9 && body[8] == 1 => {
                let per_metre = u32::from_be_bytes(body[..4].try_into().unwrap());
                if per_metre > 0 {
                    dpi = Some(f64::from(per_metre) * 0.0254);
                }
            }
            // `pHYs` is required to come before `IDAT`, so by here everything
            // this function wants has either been seen or is not in the file.
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        pos = body_end + 4;
    }
    let header = header.ok_or(DecodeError::BadHeader)?;
    Ok(Info { width: header.width, height: header.height, dpi })
}

/// Decodes a PNG into 8-bit RGBA.
///
/// Handles all five colour types at bit depths 1, 2, 4, 8 and 16, plus `tRNS`
/// transparency. Adam7 interlacing is rejected with a diagnostic rather than
/// silently mis-decoded; no asset in the reference decks uses it.
pub fn decode(data: &[u8]) -> Result<Image, DecodeError> {
    if data.len() < 8 || data[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err(DecodeError::NotAPng);
    }

    let mut pos = 8;
    let mut header: Option<Header> = None;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut transparency: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut dpi: Option<f64> = None;

    while pos + 8 <= data.len() {
        let length = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
        let body_start = pos + 8;
        let body_end = body_start.checked_add(length).ok_or(DecodeError::TruncatedChunk)?;
        if body_end + 4 > data.len() {
            return Err(DecodeError::TruncatedChunk);
        }
        let body = &data[body_start..body_end];

        match &kind {
            b"IHDR" => {
                // The CRC is checked on the chunks that matter. A corrupt IHDR
                // would otherwise be interpreted as absurd dimensions.
                verify_crc(&kind, body, data, body_end, "IHDR")?;
                header = Some(Header::parse(body)?);
            }
            b"PLTE" => {
                palette = body.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect();
            }
            b"tRNS" => transparency = body.to_vec(),
            // `pHYs` gives pixels per unit along each axis. Unit 1 is the
            // metre; unit 0 means the numbers are only an aspect ratio and say
            // nothing about physical size, so it is ignored rather than
            // guessed at.
            b"pHYs" if body.len() >= 9 && body[8] == 1 => {
                let per_metre = u32::from_be_bytes(body[..4].try_into().unwrap());
                if per_metre > 0 {
                    dpi = Some(f64::from(per_metre) * 0.0254);
                }
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos = body_end + 4;
    }

    let header = header.ok_or(DecodeError::BadHeader)?;
    if header.interlace != 0 {
        return Err(DecodeError::Interlaced);
    }

    let channels = header.channels();
    let bits_per_pixel = u32::from(header.depth) * channels;
    let stride = ((u64::from(header.width) * u64::from(bits_per_pixel)).div_ceil(8)) as usize;
    // Filtering operates on whole bytes, at a distance of one pixel or one byte.
    let filter_step = (bits_per_pixel as usize).div_ceil(8).max(1);
    let expected = stride
        .checked_add(1)
        .and_then(|row| row.checked_mul(header.height as usize))
        .ok_or(DecodeError::BadDimensions(header.width, header.height))?;

    // Sized first and allocated afterwards, as the JPEG side does: the
    // unfiltered rows, and the RGBA handed back, are both fixed by the header
    // and neither is a count of pixels. See `MAX_BYTES`.
    let committed = (expected as u64)
        .checked_add(u64::from(header.width) * u64::from(header.height) * 4)
        .ok_or(DecodeError::ImageTooLarge)?;
    if committed > MAX_BYTES {
        return Err(DecodeError::ImageTooLarge);
    }

    let raw = inflate::zlib_decompress(&idat, expected.saturating_add(64))?;
    if raw.len() < expected {
        return Err(DecodeError::WrongDataLength);
    }

    // Undo the per-row filters where the rows lie: each row is its filter byte
    // and then `stride` bytes, and a filter reads only the row above and the
    // bytes of its own row already undone. A second buffer to unfilter *into*
    // is a whole extra copy of the image that `MAX_BYTES` never counted.
    let mut raw = raw;
    let row = stride + 1;
    for y in 0..header.height as usize {
        let (above, here) = raw.split_at_mut(y * row);
        let prev_row: &[u8] = if y == 0 { &[] } else { &above[(y - 1) * row + 1..] };
        let filter = here[0];
        unfilter(filter, &mut here[1..row], prev_row, filter_step)?;
    }

    let pixels = to_rgba(&header, &raw, stride, &palette, &transparency)?;
    Ok(Image { width: header.width, height: header.height, pixels, dpi })
}

/// The contents of an IHDR chunk.
struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    interlace: u8,
}

impl Header {
    fn parse(body: &[u8]) -> Result<Self, DecodeError> {
        if body.len() < 13 {
            return Err(DecodeError::BadHeader);
        }
        let width = u32::from_be_bytes(body[0..4].try_into().unwrap());
        let height = u32::from_be_bytes(body[4..8].try_into().unwrap());
        let depth = body[8];
        let color_type = body[9];
        let interlace = body[12];

        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err(DecodeError::BadDimensions(width, height));
        }
        let legal = match color_type {
            0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
            3 => matches!(depth, 1 | 2 | 4 | 8),
            2 | 4 | 6 => matches!(depth, 8 | 16),
            other => return Err(DecodeError::UnsupportedColorType(other)),
        };
        if !legal {
            return Err(DecodeError::UnsupportedDepth(depth, color_type));
        }
        Ok(Self { width, height, depth, color_type, interlace })
    }

    /// Samples per pixel.
    fn channels(&self) -> u32 {
        match self.color_type {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }
}

/// Verifies a chunk's CRC.
fn verify_crc(
    kind: &[u8; 4],
    body: &[u8],
    data: &[u8],
    body_end: usize,
    name: &'static str,
) -> Result<(), DecodeError> {
    let stored = u32::from_be_bytes(data[body_end..body_end + 4].try_into().unwrap());
    let mut input = Vec::with_capacity(4 + body.len());
    input.extend_from_slice(kind);
    input.extend_from_slice(body);
    if crc32(&input) != stored {
        return Err(DecodeError::BadCrc(name));
    }
    Ok(())
}

/// Reverses one row's filter.
///
/// Every predictor references the byte one pixel to the left and the byte
/// directly above; `step` is the distance to "one pixel to the left" in bytes,
/// which for sub-byte depths is one.
///
/// In place: `dst` holds the filtered bytes on the way in and the samples on
/// the way out. That is sound because every predictor looks only *backwards*
/// along the row -- at bytes this loop has already replaced -- and at the row
/// above, which was finished before this one began.
fn unfilter(filter: u8, dst: &mut [u8], prev: &[u8], step: usize) -> Result<(), DecodeError> {
    for i in 0..dst.len() {
        let raw = dst[i];
        let a = if i >= step { dst[i - step] } else { 0 };
        let b = if prev.is_empty() { 0 } else { prev[i] };
        let c = if i >= step && !prev.is_empty() { prev[i - step] } else { 0 };
        dst[i] = match filter {
            0 => raw,
            1 => raw.wrapping_add(a),
            2 => raw.wrapping_add(b),
            3 => raw.wrapping_add(((u16::from(a) + u16::from(b)) / 2) as u8),
            4 => raw.wrapping_add(paeth(a, b, c)),
            // An unknown filter type means the stream is corrupt; guessing
            // would produce a plausible-looking but wrong image.
            _ => return Err(DecodeError::WrongDataLength),
        };
    }
    Ok(())
}

/// The Paeth predictor: whichever of left, above or upper-left is closest to
/// their linear estimate.
///
/// Used by the encoder to *apply* the filter and by the decoder to undo it. The
/// two must agree exactly or every row after the first is wrong, so they share
/// one function rather than two that look the same.
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let pa = (p - i16::from(a)).abs();
    let pb = (p - i16::from(b)).abs();
    let pc = (p - i16::from(c)).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Expands unfiltered samples into 8-bit RGBA.
///
/// `lines` is the rows as they were inflated, each still led by the byte that
/// named its filter, with the filtering undone.
fn to_rgba(
    header: &Header,
    lines: &[u8],
    stride: usize,
    palette: &[[u8; 3]],
    transparency: &[u8],
) -> Result<Vec<u8>, DecodeError> {
    let (w, h) = (header.width as usize, header.height as usize);
    let mut out = vec![0u8; w * h * 4];
    let channels = header.channels() as usize;
    let depth = header.depth as usize;

    // Scales a sample of the source depth onto 0..=255.
    let max = ((1u32 << depth.min(16)) - 1) as f32;
    let scale = |v: u32| -> u8 {
        if depth == 8 { v as u8 } else { ((v as f32 / max) * 255.0).round() as u8 }
    };

    for y in 0..h {
        let row = &lines[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..w {
            let mut sample = [0u32; 4];
            for (c, slot) in sample.iter_mut().enumerate().take(channels) {
                *slot = read_sample(row, (x * channels + c) as u32, depth);
            }

            let rgba = match header.color_type {
                0 => {
                    let g = scale(sample[0]);
                    let alpha = if transparency.len() >= 2 {
                        let key = u32::from(u16::from_be_bytes([transparency[0], transparency[1]]));
                        if sample[0] == key { 0 } else { 255 }
                    } else {
                        255
                    };
                    [g, g, g, alpha]
                }
                2 => {
                    let opaque = if transparency.len() >= 6 {
                        let key = [
                            u32::from(u16::from_be_bytes([transparency[0], transparency[1]])),
                            u32::from(u16::from_be_bytes([transparency[2], transparency[3]])),
                            u32::from(u16::from_be_bytes([transparency[4], transparency[5]])),
                        ];
                        sample[..3] != key
                    } else {
                        true
                    };
                    [
                        scale(sample[0]),
                        scale(sample[1]),
                        scale(sample[2]),
                        if opaque { 255 } else { 0 },
                    ]
                }
                3 => {
                    let index = sample[0] as usize;
                    let entry = palette.get(index).ok_or(if palette.is_empty() {
                        DecodeError::MissingPalette
                    } else {
                        DecodeError::BadPaletteIndex
                    })?;
                    let alpha = transparency.get(index).copied().unwrap_or(255);
                    [entry[0], entry[1], entry[2], alpha]
                }
                4 => {
                    let g = scale(sample[0]);
                    [g, g, g, scale(sample[1])]
                }
                _ => [scale(sample[0]), scale(sample[1]), scale(sample[2]), scale(sample[3])],
            };

            let i = (y * w + x) * 4;
            out[i..i + 4].copy_from_slice(&rgba);
        }
    }
    Ok(out)
}

/// Reads the `index`-th sample of the given bit depth from a row.
fn read_sample(row: &[u8], index: u32, depth: usize) -> u32 {
    match depth {
        8 => u32::from(row.get(index as usize).copied().unwrap_or(0)),
        16 => {
            let i = index as usize * 2;
            let hi = row.get(i).copied().unwrap_or(0);
            let lo = row.get(i + 1).copied().unwrap_or(0);
            u32::from(u16::from_be_bytes([hi, lo]))
        }
        // Sub-byte depths pack several samples per byte, most significant first.
        _ => {
            let per_byte = (8 / depth) as u32;
            let byte = row.get((index / per_byte) as usize).copied().unwrap_or(0);
            let slot = index % per_byte;
            let shift = 8 - depth * (slot as usize + 1);
            (u32::from(byte) >> shift) & ((1 << depth) - 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        rgba.iter().copied().cycle().take((width * height * 4) as usize).collect()
    }

    #[test]
    fn an_idat_padded_after_its_zlib_stream_still_decodes() {
        // PNG concatenates every IDAT before inflating, and nothing forbids
        // bytes after the zlib stream inside that concatenation. Reading the
        // Adler-32 from the last four bytes of the buffer finds padding there
        // and throws away a perfectly good image.
        let mut out = Vec::new();
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        write_chunk(&mut out, b"IHDR", &ihdr);
        // Filter 0 (None), then one RGBA pixel.
        let mut idat = crate::deflate::zlib(&[0u8, 10, 20, 30, 255]);
        idat.extend_from_slice(b"padding after the stream");
        write_chunk(&mut out, b"IDAT", &idat);
        write_chunk(&mut out, b"IEND", &[]);

        let image = decode(&out).expect("padding after the stream is not corruption");
        assert_eq!(image.pixels, [10, 20, 30, 255]);
    }

    #[test]
    fn crc32_matches_the_known_vector() {
        // The standard check value for "123456789".
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn adler32_matches_the_known_vector() {
        // The value given in RFC 1950's own example discussion.
        assert_eq!(crate::adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(crate::adler32(b""), 1);
    }

    #[test]
    fn zlib_header_satisfies_the_check_constraint() {
        let stream = zlib_stored(b"hello");
        // RFC 1950: (CMF << 8 | FLG) must be a multiple of 31, or decoders
        // reject the stream outright.
        let header = (u16::from(stream[0]) << 8) | u16::from(stream[1]);
        assert_eq!(header % 31, 0);
        assert_eq!(stream[0] & 0x0F, 8, "compression method must be deflate");
    }

    #[test]
    fn stored_block_length_and_complement_agree() {
        let stream = zlib_stored(b"abcd");
        let len = u16::from_le_bytes([stream[3], stream[4]]);
        let nlen = u16::from_le_bytes([stream[5], stream[6]]);
        assert_eq!(len, 4);
        assert_eq!(nlen, !len, "NLEN must be the ones-complement of LEN");
        assert_eq!(stream[2] & 1, 1, "single block must be marked final");
        assert_eq!(stream[2] >> 1 & 0b11, 0, "block type must be stored");
    }

    #[test]
    fn long_data_is_split_across_blocks_with_one_final() {
        // A stored block caps at 65535 bytes, so this must produce three.
        let data = vec![0xABu8; 0xFFFF * 2 + 10];
        let stream = zlib_stored(&data);
        let mut pos = 2;
        let mut blocks = 0;
        let mut finals = 0;
        loop {
            let header = stream[pos];
            if header & 1 != 0 {
                finals += 1;
            }
            let len = u16::from_le_bytes([stream[pos + 1], stream[pos + 2]]) as usize;
            blocks += 1;
            pos += 5 + len;
            if header & 1 != 0 {
                break;
            }
        }
        assert_eq!(blocks, 3);
        assert_eq!(finals, 1, "exactly one block may be marked final");
        assert_eq!(pos, stream.len() - 4, "adler32 must follow the last block");
    }

    #[test]
    fn png_has_the_right_signature_and_chunks() {
        let png = encode_rgba8(2, 2, &solid(2, 2, [255, 0, 0, 255])).expect("encodes");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
    }

    #[test]
    fn ihdr_records_the_dimensions_and_format() {
        let png = encode_rgba8(7, 3, &solid(7, 3, [1, 2, 3, 4])).expect("encodes");
        let ihdr = &png[16..29];
        assert_eq!(u32::from_be_bytes(ihdr[0..4].try_into().unwrap()), 7);
        assert_eq!(u32::from_be_bytes(ihdr[4..8].try_into().unwrap()), 3);
        assert_eq!(ihdr[8], 8, "bit depth");
        assert_eq!(ihdr[9], 6, "RGBA colour type");
        assert_eq!(ihdr[12], 0, "must not be interlaced");
    }

    #[test]
    fn mismatched_buffer_length_is_rejected() {
        // Writing a corrupt file would be worse than refusing (§34).
        assert_eq!(encode_rgba8(4, 4, &[0; 10]), None);
        assert_eq!(encode_rgba8(4, 4, &[]), None);
    }

    #[test]
    fn a_zero_dimension_is_refused_rather_than_written_unreadable() {
        // This used to assert that a 0x0 image "still produces a valid
        // container" — and it does produce a container, which this crate's own
        // decoder then refuses, because `IHDR` requires both dimensions to be
        // greater than zero. A file that cannot be read back is not a valid
        // one, whatever its chunk structure.
        assert_eq!(encode_rgba8(0, 0, &[]), None);
        assert_eq!(encode_rgba8(0, 4, &[]), None);
        assert_eq!(encode_rgba8(4, 0, &[]), None);
    }

    #[test]
    fn a_header_that_asks_for_gigabytes_is_refused_before_inflating() {
        // 512Mi by 1 passes the pixel limit exactly, and at 16-bit RGBA its
        // single row is four gibibytes. The `IDAT` is a few bytes: the whole
        // demand comes out of thirteen bytes of header.
        let mut out = Vec::new();
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&(512u32 * 1024 * 1024).to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[16, 6, 0, 0, 0]);
        write_chunk(&mut out, b"IHDR", &ihdr);
        write_chunk(&mut out, b"IDAT", &crate::deflate::zlib(&[0u8; 16]));
        write_chunk(&mut out, b"IEND", &[]);
        assert_eq!(decode(&out).unwrap_err(), DecodeError::ImageTooLarge);

        // And a figure the size of the largest this project has measured --
        // 13333x7500, RGB, about seven hundred megabytes to decode -- is still
        // inside the budget. Checked on the header alone; nothing this big is
        // committed here.
        let stride = 13333u64 * 3;
        assert!((stride + 1) * 7500 + 13333 * 7500 * 4 <= MAX_BYTES);
    }

    #[test]
    fn encode_decode_round_trips_exactly() {
        // Every pixel distinct, so a transposition or off-by-one row offset
        // shows up rather than being masked by uniform colour.
        let (w, h) = (23u32, 17u32);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                pixels.extend_from_slice(&[
                    (x * 11) as u8,
                    (y * 13) as u8,
                    (x * y) as u8,
                    (255 - (x + y) as u8),
                ]);
            }
        }
        let png = encode_rgba8(w, h, &pixels).expect("encodes");
        let image = decode(&png).expect("decodes");
        assert_eq!((image.width, image.height), (w, h));
        assert_eq!(image.pixels, pixels);
    }

    #[test]
    fn decoder_rejects_non_png_input() {
        assert_eq!(decode(b"not a png at all").unwrap_err(), DecodeError::NotAPng);
        assert_eq!(decode(&[]).unwrap_err(), DecodeError::NotAPng);
    }

    #[test]
    fn decoder_rejects_a_corrupt_header() {
        // §34: a malformed asset must produce a diagnostic, not a crash or a
        // wild allocation from absurd dimensions.
        let png = encode_rgba8(4, 4, &solid(4, 4, [1, 2, 3, 4])).expect("encodes");
        let mut broken = png.clone();
        broken[16] = 0xFF; // corrupt the width
        assert!(matches!(
            decode(&broken).unwrap_err(),
            DecodeError::BadCrc("IHDR") | DecodeError::BadDimensions(..)
        ));

        // Truncation must not panic either.
        for cut in [8, 20, 33, png.len() - 1] {
            assert!(decode(&png[..cut]).is_err(), "truncation at {cut} should fail");
        }
    }

    #[test]
    fn filtered_samples_come_back() {
        // Three rows of grey: a ramp, the same ramp, and noise.
        let samples: Vec<u8> =
            [10, 20, 30, 40, 10, 20, 30, 40, 200, 3, 90, 7].map(|v: u8| v).to_vec();
        let filtered = filter_rows(&samples, 4, 1);
        assert_eq!(filtered.len(), 3 * 5);
        assert_eq!(&filtered[5..10], &[2, 0, 0, 0, 0], "a repeated row is nothing at all");
        let mut previous = vec![0u8; 4];
        let mut back = Vec::new();
        for row in filtered.as_chunks::<5>().0 {
            let mut here = row[1..].to_vec();
            unfilter(row[0], &mut here, &previous, 1).expect("a filter this file knows");
            back.extend_from_slice(&here);
            previous = here;
        }
        assert_eq!(back, samples);
    }

    #[test]
    fn paeth_matches_the_specification() {
        // The predictor picks whichever neighbour is closest to a + b - c.
        assert_eq!(paeth(0, 0, 0), 0);
        assert_eq!(paeth(10, 20, 15), 15); // p = 15, equidistant -> c loses to ties
        assert_eq!(paeth(200, 10, 5), 200);
        assert_eq!(paeth(10, 200, 5), 200);
    }

    #[test]
    fn sub_byte_samples_unpack_most_significant_first() {
        // Four 2-bit samples in one byte: 0b11_10_01_00.
        let row = [0b1110_0100u8];
        assert_eq!(read_sample(&row, 0, 2), 0b11);
        assert_eq!(read_sample(&row, 1, 2), 0b10);
        assert_eq!(read_sample(&row, 2, 2), 0b01);
        assert_eq!(read_sample(&row, 3, 2), 0b00);
        // 16-bit samples are big-endian.
        assert_eq!(read_sample(&[0x12, 0x34], 0, 16), 0x1234);
    }

    #[test]
    fn filtered_rows_survive_a_round_trip() {
        // Rows are Paeth-filtered, so what is in the file are differences
        // rather than pixels. The claim worth testing is that the encoder's
        // predictor and the decoder's unfilterer agree — one that disagrees
        // renders as a diagonal smear rather than as an error.
        //
        // This replaced a test that read the stored-block header directly,
        // which stopped meaning anything once the data was compressed.
        let pixels: Vec<u8> = (0..4 * 5 * 4).map(|i| (i * 7 % 251) as u8).collect();
        let png = encode_rgba8(4, 5, &pixels).expect("encodes");
        let decoded = decode(&png).expect("decodes");
        assert_eq!(decoded.width, 4);
        assert_eq!(decoded.height, 5);
        assert_eq!(decoded.pixels, pixels, "the filter did not round trip");
    }

    #[test]
    fn a_flat_image_compresses_to_a_fraction_of_its_pixels() {
        // The reason the encoder compresses at all: a golden reference of a
        // mostly-black slide cost half a megabyte as stored blocks.
        let pixels = solid(200, 200, [0, 0, 0, 255]);
        let png = encode_rgba8(200, 200, &pixels).expect("encodes");
        assert!(
            png.len() < pixels.len() / 50,
            "{} bytes for {} of pixels",
            png.len(),
            pixels.len()
        );
        assert_eq!(decode(&png).expect("decodes").pixels, pixels);
    }
}
