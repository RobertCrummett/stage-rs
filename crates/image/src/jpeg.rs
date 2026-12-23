//! JPEG decoding (ITU-T T.81): baseline and progressive, Huffman-coded.
//!
//! Hand-written under ADR-0001. Required by both `#image(...)` and by SVG:
//! `TernaryArrow.svg` embeds a baseline JPEG as a base64 data URI (ADR-0007),
//! so SVG support cannot land without this.
//!
//! # Scope
//!
//! **Sequential DCT** (`SOF0`, `SOF1`) and **progressive DCT** (`SOF2`), both
//! with Huffman coding, 8-bit samples, one or three components, sampling
//! factors up to 4. Arithmetic coding and the lossless and hierarchical modes
//! are rejected with a diagnostic; nothing anybody exports uses them.
//!
//! Three components are YCbCr unless the file says they are RGB, which it can
//! in two ways and which some exporters do: see [`stored_as_rgb`]. Four
//! components -- CMYK, and Adobe's YCCK -- are refused with a diagnostic.
//!
//! Progressive was a diagnostic for a long time, on the grounds that nearly
//! every exporter writes baseline. That stopped being true: the first two
//! photographs a deck author downloaded for a talk were both progressive, and
//! both failed. Progressive is now the default for most web-facing encoders,
//! so a decoder without it refuses the pictures people actually have.
//!
//! # Structure
//!
//! ```text
//! markers        DQT, DHT, SOF, DRI, SOS
//!   |
//! entropy        Huffman decode -> DC difference + AC run/size pairs
//!   |            (progressive: into a coefficient store, scan after scan)
//! dequantize     multiply by the quantization table, undo the zigzag
//!   |
//! IDCT           8x8 inverse discrete cosine transform
//!   |
//! upsample       chroma planes back to full resolution
//!   |
//! colour         YCbCr -> RGB
//! ```
//!
//! # How progressive differs, and where it is kept
//!
//! A sequential scan finishes each block as it is read. A progressive file
//! makes several passes over the whole image: a scan carries the DC
//! coefficients, then a band of AC coefficients (`Ss..=Se`), each possibly with
//! its low bits withheld (`Al`) and supplied later by a *refinement* scan
//! (`Ah`). Nothing can be drawn until the last scan, so the coefficients of
//! every block of every component are kept — a [`Coefficients`] store per
//! component — and dequantized and transformed once, at the end.
//!
//! The two paths share the marker loop, the tables, the frame geometry, the
//! planes and everything from the IDCT down. What is progressive-only is
//! [`decode_progressive_scan`] and the four block procedures under it, which
//! follow T.81 Annex G — and, where the standard's prose is ambiguous about the
//! refinement of AC coefficients, the same reading libjpeg takes, since that is
//! what every file in the wild was written to be read by.

use crate::{Image, Info};
use std::fmt;

/// Why a JPEG could not be decoded.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The file does not begin with a start-of-image marker.
    NotAJpeg,
    /// The data ended mid-structure.
    UnexpectedEnd,
    /// A marker segment declared an impossible length.
    BadSegment,
    /// A scan header that asks for something no scan can be.
    BadScan,
    /// Arithmetic coding, which is not implemented.
    ArithmeticCoding,
    /// A start-of-frame this decoder does not handle.
    UnsupportedFrame(u8),
    /// Sample precision other than 8 bits.
    UnsupportedPrecision(u8),
    /// A component count this decoder does not handle.
    UnsupportedComponents(usize),
    /// A table index outside the legal range.
    BadTableIndex,
    /// A table was referenced before being defined.
    MissingTable,
    /// A Huffman table assigns more codes than its lengths can hold.
    OverSubscribedTable,
    /// The entropy stream contained a code not in its table.
    BadHuffmanCode,
    /// The frame header was missing or nonsensical.
    BadFrame,
    /// Sampling factors this decoder does not handle.
    UnsupportedSampling(u8, u8),
    /// Dimensions are zero or implausibly large.
    BadDimensions(u16, u16),
    /// A magnitude category outside the 0..=16 a coefficient may carry.
    BadCoefficientSize(u8),
    /// The frame's component planes would need more memory than any real image.
    ImageTooLarge,
    /// The scan claims more blocks than its own bits could possibly code.
    ScanTooShort,
    /// A scan header named a component the frame never declared.
    UnknownScanComponent(u8),
    /// The file's scans together visit far more blocks than the frame holds.
    TooManyScans,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAJpeg => f.write_str("not a JPEG file"),
            Self::UnexpectedEnd => f.write_str("data ended unexpectedly"),
            Self::BadSegment => f.write_str("malformed marker segment"),
            Self::BadScan => f.write_str("malformed scan header"),
            Self::ArithmeticCoding => f.write_str("arithmetic-coded JPEG is not supported"),
            Self::UnsupportedFrame(m) => write!(f, "unsupported frame type SOF{}", m & 0x0F),
            Self::UnsupportedPrecision(p) => write!(f, "unsupported sample precision {p}"),
            Self::UnsupportedComponents(n) => write!(f, "unsupported component count {n}"),
            Self::BadTableIndex => f.write_str("table index out of range"),
            Self::MissingTable => f.write_str("a referenced table was never defined"),
            Self::OverSubscribedTable => {
                f.write_str("a huffman table lists more codes than its lengths can hold")
            }
            Self::BadHuffmanCode => f.write_str("invalid huffman code in the entropy stream"),
            Self::BadFrame => f.write_str("missing or malformed frame header"),
            Self::UnsupportedSampling(h, v) => write!(f, "unsupported sampling factors {h}x{v}"),
            Self::BadDimensions(w, h) => write!(f, "implausible dimensions {w}x{h}"),
            Self::BadCoefficientSize(n) => {
                write!(f, "coefficient magnitude category {n} is outside 0..=16")
            }
            Self::ImageTooLarge => {
                f.write_str("it would take more than a gigabyte of memory; save it smaller, a slide shows a few thousand pixels across")
            }
            Self::ScanTooShort => {
                f.write_str("the scan is too short to code the blocks the frame declares")
            }
            Self::UnknownScanComponent(id) => {
                write!(f, "a scan names component {id}, which the frame never declared")
            }
            Self::TooManyScans => {
                f.write_str("the file's scans visit far more blocks than the frame contains")
            }
        }
    }
}

impl std::error::Error for Error {}

/// The order in which coefficients are stored within a block.
///
/// The DCT concentrates energy at low frequencies, which sit in the top-left of
/// the 8x8 block, so JPEG stores coefficients along diagonals to group the
/// zeros at the end where run-length coding can eat them cheaply.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The largest image this decoder will produce, in pixels.
const MAX_PIXELS: u64 = 512 * 1024 * 1024;

/// The most memory a decode may commit, in bytes, planes and coefficients and
/// the RGBA it hands back together.
///
/// A budget rather than a count of pixels, because the two diverge: a
/// progressive file keeps two bytes a coefficient beside one a sample, so a
/// 48-megapixel phone photograph -- 288 MB of coefficients, 144 of planes,
/// 192 of output -- needs more than the pixel limit read as bytes allowed,
/// and was refused as "too large" while the same picture saved baseline
/// decoded. A gigabyte is bounded, which is what a hostile header is checked
/// against, and is what a machine presenting a talk has.
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// How many times over the whole frame every scan in a file may add up to.
///
/// A scan is bounded by the frame's own block grid, and a *sequential* scan is
/// bounded again by its own length (a block costs at least two bits). A
/// progressive AC scan has neither bound in practice: an end-of-band run codes
/// thousands of empty blocks in two bytes, legitimately, so nothing in a
/// twenty-kilobyte file stops it declaring two hundred scans over an 8192-square
/// frame and spending seconds walking a grid that holds nothing. The cost is
/// linear in the *file*, which is the shape of an amplification bug.
///
/// So the scans are bounded together instead. A real progressive file makes
/// perhaps eight or ten passes -- libjpeg's default script is ten for three
/// components -- and thirty-two is far above that and far below anything that
/// costs a presenter a pause.
const MAX_PASSES_OVER_THE_FRAME: u64 = 32;

/// A canonical Huffman table, in the form T.81 describes.
#[derive(Clone, Default)]
struct Huffman {
    /// Largest code of each length, or -1 when no codes have that length.
    max_code: [i32; 17],
    /// Smallest code of each length.
    min_code: [i32; 17],
    /// Index into `values` of the first symbol of each length.
    val_ptr: [usize; 17],
    values: Vec<u8>,
}

impl Huffman {
    /// Builds a table from the counts-per-length and symbol list a DHT carries.
    ///
    /// The counts have to describe a tree that exists. Kraft's inequality is the
    /// test: each extra bit of length doubles the codes available, and each code
    /// assigned at that length spends one. A DHT listing, say, four one-bit codes
    /// spends more than the two that exist, and the canonical construction below
    /// then hands out codes that overlap — so two different symbols decode from
    /// the same bits and the picture is read out of step with no diagnostic. The
    /// inflate side has had this check since it was written; this side had the
    /// same hole and not the check.
    ///
    /// An *incomplete* tree, where codes are left over, is allowed. Encoders
    /// really do emit one for an alphabet they never use, and unused codes are
    /// caught where they are decoded rather than here.
    fn new(counts: &[u8; 16], values: Vec<u8>) -> Result<Self, Error> {
        let mut left = 1i32;
        for &count in counts {
            left <<= 1;
            left -= i32::from(count);
            if left < 0 {
                return Err(Error::OverSubscribedTable);
            }
        }

        let mut table = Self { values, ..Default::default() };
        let mut code = 0i32;
        let mut index = 0usize;
        for length in 1..=16 {
            let count = usize::from(counts[length - 1]);
            table.val_ptr[length] = index;
            table.min_code[length] = code;
            if count == 0 {
                // No codes of this length; mark it so decoding skips past.
                table.max_code[length] = -1;
            } else {
                code += count as i32;
                table.max_code[length] = code - 1;
                index += count;
            }
            code <<= 1;
        }
        Ok(table)
    }

    /// Decodes one symbol.
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u8, Error> {
        let mut code = 0i32;
        for length in 1..=16 {
            code = (code << 1) | i32::from(reader.bit()?);
            if self.max_code[length] >= code && code >= self.min_code[length] {
                let offset = self.val_ptr[length] + (code - self.min_code[length]) as usize;
                return self.values.get(offset).copied().ok_or(Error::BadHuffmanCode);
            }
        }
        Err(Error::BadHuffmanCode)
    }
}

/// Reads the entropy-coded stream a bit at a time, most significant first.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buffer: u32,
    count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, buffer: 0, count: 0 }
    }

    /// Reads one bit, handling byte stuffing.
    fn bit(&mut self) -> Result<u8, Error> {
        if self.count == 0 {
            let byte = *self.data.get(self.pos).ok_or(Error::UnexpectedEnd)?;
            self.pos += 1;
            if byte == 0xFF {
                // 0xFF is the marker prefix, so a literal 0xFF in the entropy
                // stream is stuffed as FF 00. Anything else is a real marker
                // and the scan has ended.
                match self.data.get(self.pos) {
                    Some(0x00) => self.pos += 1,
                    _ => return Err(Error::UnexpectedEnd),
                }
            }
            self.buffer = u32::from(byte);
            self.count = 8;
        }
        self.count -= 1;
        Ok(((self.buffer >> self.count) & 1) as u8)
    }

    /// Reads `n` bits as an unsigned value.
    fn receive(&mut self, n: u8) -> Result<i32, Error> {
        let mut value = 0i32;
        for _ in 0..n {
            value = (value << 1) | i32::from(self.bit()?);
        }
        Ok(value)
    }

    /// Sign-extends a received value, per T.81's EXTEND procedure.
    ///
    /// JPEG stores a coefficient as a magnitude category plus that many bits.
    /// Values in the lower half of the range are negative, and this recovers
    /// the sign without a separate bit.
    fn receive_extend(&mut self, n: u8) -> Result<i32, Error> {
        if n == 0 {
            return Ok(0);
        }
        // `n` is a symbol read straight out of a Huffman table, and nothing in
        // the file format stops a hostile DHT from listing 200 as a DC
        // magnitude category. Sixteen is the largest legal one; anything more
        // would shift an `i32` past its width, which is a panic in a checked
        // build and nonsense in a released one.
        if n > 16 {
            return Err(Error::BadCoefficientSize(n));
        }
        let value = self.receive(n)?;
        Ok(if value < (1 << (n - 1)) { value - (1 << n) + 1 } else { value })
    }

    /// Discards partial bits and skips a restart marker.
    fn restart(&mut self) {
        self.count = 0;
        // Restart markers are byte-aligned FFD0..FFD7.
        while self.pos + 1 < self.data.len() {
            if self.data[self.pos] == 0xFF && (0xD0..=0xD7).contains(&self.data[self.pos + 1]) {
                self.pos += 2;
                return;
            }
            self.pos += 1;
        }
    }
}

/// One colour component of the frame.
#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    h: u8,
    v: u8,
    quant_table: usize,
    dc_table: usize,
    ac_table: usize,
    /// Running DC predictor; each block's DC is stored as a difference.
    dc_prediction: i32,
}

/// Reads a JPEG's dimensions and resolution without decoding its pixels.
///
/// The frame header (`SOFn`) carries the size and the JFIF `APP0` segment the
/// density; both come before the scan, so the walk stops at the first frame
/// header it understands. See `png::probe` for why this exists.
pub fn probe(data: &[u8]) -> Result<Info, Error> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return Err(Error::NotAJpeg);
    }
    let mut pos = 2;
    let mut dpi: Option<f64> = None;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            pos += 1;
            continue;
        }
        let marker = data[pos + 1];
        // Padding and standalone markers carry no length.
        if marker == 0xFF || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            pos += 2;
            continue;
        }
        let length = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        let body_start = pos + 4;
        let body_end =
            body_start.checked_add(length.saturating_sub(2)).ok_or(Error::UnexpectedEnd)?;
        if body_end > data.len() {
            return Err(Error::UnexpectedEnd);
        }
        let body = &data[body_start..body_end];
        match marker {
            0xE0 if body.len() >= 10 && body.starts_with(b"JFIF\0") => {
                let density = f64::from(u16::from_be_bytes([body[8], body[9]]));
                dpi = match body[7] {
                    1 if density > 0.0 => Some(density),
                    2 if density > 0.0 => Some(density * 2.54),
                    _ => None,
                };
            }
            // Every frame header, baseline or not, begins the same way: a
            // precision byte then height and width. So this answers for the
            // kinds `decode` refuses too -- lossless, hierarchical, arithmetic
            // -- which is right: layout gets its aspect ratio, and the decoder
            // reports the real problem when the pixels are wanted.
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if body.len() >= 5 => {
                let height = u32::from(u16::from_be_bytes([body[1], body[2]]));
                let width = u32::from(u16::from_be_bytes([body[3], body[4]]));
                // The same dimension check `decode` makes, and the same one
                // `png::probe` has always made. A probe's answer goes straight
                // into layout as an aspect ratio, and a zero divides; reporting
                // a size the decoder would refuse is worse than reporting
                // nothing, since the figure is laid out before anybody asks for
                // its pixels.
                if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
                    return Err(Error::BadDimensions(width as u16, height as u16));
                }
                return Ok(Info { width, height, dpi });
            }
            _ => {}
        }
        pos = body_end;
    }
    Err(Error::UnexpectedEnd)
}

/// Whether another program handed this file will see the picture this one does:
/// its size, and whether it is grey.
///
/// For putting a JPEG into a PDF as it stands. `None` for anything two readers
/// could disagree about -- four components, twelve bits, lossless or arithmetic
/// coding, colour stored some way other than YCbCr, a file that stops short --
/// which is then exported from the pixels this decoder made of it.
pub fn portable(data: &[u8]) -> Option<(u32, u32, bool)> {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let tail = &data[data.len().saturating_sub(1024)..];
    if !tail.windows(2).any(|pair| pair == [0xFF, 0xD9]) {
        return None;
    }
    let mut pos = 2;
    let mut frame = None;
    loop {
        if *data.get(pos)? != 0xFF {
            return None;
        }
        let marker = *data.get(pos + 1)?;
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        let length = usize::from(read_u16(data, pos + 2).ok()?);
        let body = data.get(pos + 4..pos + 2 + length.max(2))?;
        match marker {
            // Adobe's own segment: transform 1 is YCbCr, and grey says 0.
            0xEE if body.len() >= 12 && body.starts_with(b"Adobe") && body[11] != 1 => return None,
            0xC0..=0xC2 => {
                let [8, h1, h0, w1, w0, count, ids @ ..] = body else { return None };
                let size = |hi: &u8, lo: &u8| u32::from(u16::from_be_bytes([*hi, *lo]));
                let grey = match count {
                    1 => true,
                    3 if ids.len() >= 9 && [ids[0], ids[3], ids[6]] != *b"RGB" => false,
                    _ => return None,
                };
                frame = Some((size(w1, w0), size(h1, h0), grey));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            // The first scan: every header there is has been read.
            0xDA => return frame.filter(|(width, height, _)| *width > 0 && *height > 0),
            _ => {}
        }
        pos += 2 + length.max(2);
    }
}

/// Decodes a sequential or progressive JPEG into 8-bit RGBA.
///
/// Alpha is always opaque: JPEG has no alpha channel.
pub fn decode(data: &[u8]) -> Result<Image, Error> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return Err(Error::NotAJpeg);
    }

    // `None` is a table the file never defined, which is not the same as a
    // table of zeros. A file with no DQT at all used to dequantize by zero and
    // decode to a flat grey rectangle -- a picture, of nothing, with nothing
    // said about it.
    let mut quant: [Option<[u16; 64]>; 4] = [None; 4];
    let mut dc_tables: Vec<Option<Huffman>> = vec![None; 4];
    let mut ac_tables: Vec<Option<Huffman>> = vec![None; 4];
    let mut components: Vec<Component> = Vec::new();
    let (mut width, mut height) = (0u16, 0u16);
    let mut restart_interval = 0usize;
    let mut dpi: Option<f64> = None;
    // What the file says about its own colour, for `stored_as_rgb`.
    let mut jfif = false;
    let mut adobe_transform: Option<u8> = None;

    // A baseline file may carry one interleaved scan or one scan per component
    // (T.81 A.2.3 permits both), so the planes and the frame geometry outlive
    // any single scan and the marker loop runs until the end of the image.
    let mut planes: Vec<Vec<u8>> = Vec::new();
    let mut plane_sizes: Vec<(usize, usize)> = Vec::new();
    let mut frame: Option<Frame> = None;
    let mut any_scan = false;
    // Progressive only: the coefficients of every block, filled in over the
    // scans and turned into pixels once at the end.
    let mut progressive = false;
    let mut coefficients: Vec<Coefficients> = Vec::new();
    // The end-of-band run left over from the last AC block, which T.81 G.1.2.2
    // carries across blocks within a scan and resets at a restart.
    let mut eob_run = 0u32;
    // How many block visits the scans have cost between them, against what the
    // frame's own size allows. Set when the geometry is.
    let mut scan_work = 0u64;
    let mut scan_allowance = 0u64;

    let mut pos = 2;
    loop {
        // Markers may be preceded by fill bytes.
        while data.get(pos) == Some(&0xFF) && data.get(pos + 1) == Some(&0xFF) {
            pos += 1;
        }
        let marker = match (data.get(pos), data.get(pos + 1)) {
            (Some(0xFF), Some(&m)) => m,
            // A file that simply stops after its last scan, with no
            // end-of-image, is common enough in the wild; what has been decoded
            // is worth keeping (§34). Before any scan there is nothing to keep.
            _ if any_scan => break,
            _ => return Err(Error::UnexpectedEnd),
        };
        pos += 2;

        if marker == 0xD9 {
            if any_scan {
                break;
            }
            return Err(Error::BadFrame); // EOI before any scan
        }

        let length = read_u16(data, pos)? as usize;
        if length < 2 {
            return Err(Error::BadSegment);
        }
        let body = data.get(pos + 2..pos + length).ok_or(Error::BadSegment)?;

        match marker {
            // Quantization tables.
            0xDB => {
                let mut i = 0;
                while i < body.len() {
                    let spec = body[i];
                    let precision = spec >> 4;
                    let index = usize::from(spec & 0x0F);
                    if index >= 4 {
                        return Err(Error::BadTableIndex);
                    }
                    i += 1;
                    let mut table = [0u16; 64];
                    for (k, slot) in table.iter_mut().enumerate() {
                        *slot = if precision == 0 {
                            u16::from(*body.get(i + k).ok_or(Error::BadSegment)?)
                        } else {
                            read_u16(body, i + k * 2)?
                        };
                    }
                    quant[index] = Some(table);
                    i += if precision == 0 { 64 } else { 128 };
                }
            }

            // Huffman tables.
            0xC4 => {
                let mut i = 0;
                while i + 17 <= body.len() {
                    let spec = body[i];
                    let class = spec >> 4;
                    let index = usize::from(spec & 0x0F);
                    if index >= 4 || class > 1 {
                        return Err(Error::BadTableIndex);
                    }
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&body[i + 1..i + 17]);
                    let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    let values =
                        body.get(i + 17..i + 17 + total).ok_or(Error::BadSegment)?.to_vec();
                    let table = Huffman::new(&counts, values)?;
                    if class == 0 {
                        dc_tables[index] = Some(table);
                    } else {
                        ac_tables[index] = Some(table);
                    }
                    i += 17 + total;
                }
            }

            // Restart interval.
            0xDD => restart_interval = usize::from(read_u16(body, 0)?),

            // Baseline and extended sequential frames, and progressive: the
            // header is the same, and only the scans differ.
            0xC0..=0xC2 => {
                // One frame per file. Everything derived from the frame header
                // -- the planes, their sizes, the coefficient stores, the MCU
                // geometry -- is built at the first scan and never rebuilt, so a
                // second frame header after a scan leaves `components` and
                // `progressive` describing one picture while the buffers beside
                // them describe another. Every later index is then taken on
                // trust: four different `[ci]` panics are reachable from a
                // sixty-byte file this way, which is the shape §34 forbids.
                // Hierarchical JPEG genuinely has several frames and is refused
                // below, so nothing legal is lost by refusing this.
                if any_scan {
                    return Err(Error::BadFrame);
                }
                progressive = marker == 0xC2;
                let precision = *body.first().ok_or(Error::BadSegment)?;
                if precision != 8 {
                    return Err(Error::UnsupportedPrecision(precision));
                }
                height = read_u16(body, 1)?;
                width = read_u16(body, 3)?;
                if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
                    return Err(Error::BadDimensions(width, height));
                }
                let count = usize::from(*body.get(5).ok_or(Error::BadSegment)?);
                if count != 1 && count != 3 {
                    return Err(Error::UnsupportedComponents(count));
                }
                components.clear();
                for c in 0..count {
                    let at = 6 + c * 3;
                    let spec = body.get(at..at + 3).ok_or(Error::BadSegment)?;
                    let quant_table = usize::from(spec[2]);
                    if quant_table >= 4 {
                        return Err(Error::BadTableIndex);
                    }
                    components.push(Component {
                        id: spec[0],
                        h: spec[1] >> 4,
                        v: spec[1] & 0x0F,
                        quant_table,
                        ..Default::default()
                    });
                }
            }

            0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF => return Err(Error::ArithmeticCoding),
            0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xCC => return Err(Error::UnsupportedFrame(marker)),

            // Start of scan: everything up to the next marker is entropy-coded.
            0xDA => {
                if components.is_empty() {
                    return Err(Error::BadFrame);
                }
                // The planes are laid out on the first scan rather than on the
                // frame header, so a file that declares an enormous frame and
                // then carries no scan at all costs nothing.
                let geometry = match &frame {
                    Some(frame) => frame.clone(),
                    None => {
                        let geometry = Frame::new(&components, width, height)?;
                        (planes, plane_sizes) =
                            allocate_planes(&components, &geometry, width, height)?;
                        scan_allowance = plane_sizes
                            .iter()
                            .map(|&(w, h)| (w as u64 / 8) * (h as u64 / 8))
                            .sum::<u64>()
                            .saturating_mul(MAX_PASSES_OVER_THE_FRAME);
                        if progressive {
                            let committed = u64::from(width) * u64::from(height) * 4
                                + plane_sizes.iter().map(|&(w, h)| (w * h) as u64).sum::<u64>();
                            coefficients = allocate_coefficients(&plane_sizes, committed)?;
                        }
                        frame = Some(geometry.clone());
                        geometry
                    }
                };

                // The scan header says which components this scan carries, and
                // one scan per component is as legal as one scan carrying all
                // of them. Reading the count is what makes the difference:
                // decoding a single-component scan as though it were
                // interleaved reads the right bits into the wrong blocks and
                // scrambles the picture without reporting anything.
                let count = usize::from(*body.first().ok_or(Error::BadSegment)?);
                if count == 0 || count > components.len() {
                    return Err(Error::UnsupportedComponents(count));
                }
                let mut scan = Vec::with_capacity(count);
                for i in 0..count {
                    let at = 1 + i * 2;
                    let spec = body.get(at..at + 2).ok_or(Error::BadSegment)?;
                    let dc = usize::from(spec[1] >> 4);
                    let ac = usize::from(spec[1] & 0x0F);
                    if dc >= 4 || ac >= 4 {
                        return Err(Error::BadTableIndex);
                    }
                    let index = components
                        .iter()
                        .position(|c| c.id == spec[0])
                        .ok_or(Error::UnknownScanComponent(spec[0]))?;
                    // Reported here rather than where the table is used, so a
                    // progressive file missing its DQT says so before it spends
                    // every scan filling a coefficient store it cannot
                    // dequantize.
                    if quant[components[index].quant_table].is_none() {
                        return Err(Error::MissingTable);
                    }
                    components[index].dc_table = dc;
                    components[index].ac_table = ac;
                    scan.push(index);
                }

                let entropy = data.get(pos + length..).ok_or(Error::UnexpectedEnd)?;
                let consumed = if progressive {
                    // The spectral band and the successive-approximation bit
                    // positions, which a sequential scan carries too but fixes
                    // at 0..=63 and 0.
                    let band = body.get(1 + 2 * count..4 + 2 * count).ok_or(Error::BadSegment)?;
                    let band = Band {
                        start: usize::from(band[0]),
                        end: usize::from(band[1]),
                        high: band[2] >> 4,
                        low: band[2] & 0x0F,
                    };
                    decode_progressive_scan(
                        entropy,
                        &mut components,
                        &scan,
                        &mut coefficients,
                        &dc_tables,
                        &ac_tables,
                        &geometry,
                        width,
                        height,
                        restart_interval,
                        band,
                        &mut eob_run,
                        &mut scan_work,
                        scan_allowance,
                    )?
                } else {
                    decode_scan(
                        entropy,
                        &mut components,
                        &scan,
                        &mut planes,
                        &plane_sizes,
                        &quant,
                        &dc_tables,
                        &ac_tables,
                        &geometry,
                        width,
                        height,
                        restart_interval,
                        &mut scan_work,
                        scan_allowance,
                    )?
                };
                any_scan = true;
                pos += length + consumed;
                // The scan advanced past its own entropy data, so the marker
                // loop's usual step would skip a segment.
                continue;
            }

            // JFIF, which is where a JPEG says how big it is. Units 1 and 2
            // are inches and centimetres; unit 0 means the two numbers are an
            // aspect ratio and nothing more, so it is left unset rather than
            // guessed at.
            0xE0 if body.starts_with(b"JFIF\0") && body.len() >= 12 => {
                jfif = true;
                let density = f64::from(u16::from_be_bytes([body[8], body[9]]));
                dpi = match body[7] {
                    1 if density > 0.0 => Some(density),
                    2 if density > 0.0 => Some(density * 2.54),
                    _ => None,
                };
            }

            // Adobe's own segment, which is where a file written by Photoshop
            // or anything built on Adobe's libraries says what its components
            // are. `Adobe`, a version, two words of flags, and then the one
            // byte that matters: 0 for "as they are", 1 for YCbCr.
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => {
                adobe_transform = Some(body[11]);
            }

            // Other application segments, comments and anything else: skipped.
            _ => {}
        }
        pos += length;
    }

    let geometry = frame.ok_or(Error::BadFrame)?;
    if progressive {
        // Every scan is in; the picture exists only now.
        for (ci, store) in coefficients.iter().enumerate() {
            let table = quant[components[ci].quant_table].as_ref().ok_or(Error::MissingTable)?;
            store.reconstruct(table, &mut planes[ci], plane_sizes[ci]);
        }
    }
    Ok(Image {
        dpi,
        ..assemble(
            &planes,
            &plane_sizes,
            &components,
            geometry.h_max,
            geometry.v_max,
            usize::from(width),
            usize::from(height),
            stored_as_rgb(&components, jfif, adobe_transform),
        )
    })
}

/// Whether a three-component file holds red, green and blue rather than a
/// luma and two chroma.
///
/// JPEG the standard says nothing about what its components *mean*; that was
/// left to the wrappers. Nearly every file is YCbCr, because JFIF says so and
/// nearly every file is JFIF. But a file may store RGB directly -- lossless
/// workflows do, and so do scientific exporters that would rather not put a
/// figure's colour bar through a chroma matrix -- and running the YCbCr
/// conversion over one gives a picture with a violent cast and nothing to say
/// why. This decoder did exactly that to every such file.
///
/// The order of the three questions is libjpeg's, since that is what the files
/// were written to be read by:
///
/// 1. A JFIF segment means YCbCr. That is JFIF's definition, and it wins.
/// 2. Otherwise an Adobe segment says: transform 0 is "stored as given".
/// 3. Otherwise the component identifiers do, if they spell it out: `R`, `G`,
///    `B` as ASCII is the convention for an RGB file with no wrapper at all.
///
/// Anything else is YCbCr, which is what a file that says nothing is.
fn stored_as_rgb(components: &[Component], jfif: bool, adobe_transform: Option<u8>) -> bool {
    if components.len() != 3 || jfif {
        return false;
    }
    match adobe_transform {
        Some(transform) => transform == 0,
        None => components.iter().map(|c| c.id).eq(*b"RGB"),
    }
}

/// Reads a big-endian `u16`.
fn read_u16(data: &[u8], at: usize) -> Result<u16, Error> {
    let bytes = data.get(at..at + 2).ok_or(Error::BadSegment)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

/// The block geometry a frame header implies.
#[derive(Clone)]
struct Frame {
    h_max: u8,
    v_max: u8,
    /// Minimum coded units across and down, for an interleaved scan.
    mcus_across: usize,
    mcus_down: usize,
}

impl Frame {
    fn new(components: &[Component], width: u16, height: u16) -> Result<Self, Error> {
        let h_max = components.iter().map(|c| c.h).max().unwrap_or(1).max(1);
        let v_max = components.iter().map(|c| c.v).max().unwrap_or(1).max(1);
        if h_max > 4 || v_max > 4 {
            return Err(Error::UnsupportedSampling(h_max, v_max));
        }
        for component in components {
            if component.h == 0 || component.v == 0 {
                return Err(Error::UnsupportedSampling(component.h, component.v));
            }
        }
        Ok(Self {
            h_max,
            v_max,
            mcus_across: usize::from(width).div_ceil(usize::from(h_max) * 8),
            mcus_down: usize::from(height).div_ceil(usize::from(v_max) * 8),
        })
    }

    /// A component's own block grid, for a scan that carries it alone.
    ///
    /// T.81 A.2.2: a non-interleaved scan codes `ceil(x_i/8)` by `ceil(y_i/8)`
    /// blocks over the component's *own* sampled size, which is not the same as
    /// the MCU-padded plane — an 8x8 image at 2x2 sampling has one MCU but the
    /// chroma component is a single block, not four.
    fn blocks_for(&self, component: &Component, width: u16, height: u16) -> (usize, usize) {
        let w = usize::from(width) * usize::from(component.h);
        let h = usize::from(height) * usize::from(component.v);
        (
            w.div_ceil(usize::from(self.h_max)).div_ceil(8),
            h.div_ceil(usize::from(self.v_max)).div_ceil(8),
        )
    }
}

/// The component planes, each with its own width and height.
type Planes = (Vec<Vec<u8>>, Vec<(usize, usize)>);

/// One plane per component, sized to whole MCUs.
///
/// Chroma is decoded at its own resolution and upsampled on read, so the planes
/// are sized per component rather than all at full resolution.
fn allocate_planes(
    components: &[Component],
    frame: &Frame,
    width: u16,
    height: u16,
) -> Result<Planes, Error> {
    // Sized first and allocated afterwards. The frame header's own limit is on
    // *pixels*, and three components at 4x4 sampling plus the RGBA the decoder
    // hands back need several times that many bytes, so the whole total is
    // checked against `MAX_BYTES` before anything is committed — otherwise a
    // twelve-byte header can ask for gigabytes.
    let mut sizes = Vec::with_capacity(components.len());
    let mut total: u64 = u64::from(width) * u64::from(height) * 4;
    if total > MAX_BYTES {
        return Err(Error::ImageTooLarge);
    }
    for component in components {
        let w = frame.mcus_across * usize::from(component.h) * 8;
        let h = frame.mcus_down * usize::from(component.v) * 8;
        total = total
            .checked_add((w as u64).checked_mul(h as u64).ok_or(Error::ImageTooLarge)?)
            .ok_or(Error::ImageTooLarge)?;
        if total > MAX_BYTES {
            return Err(Error::ImageTooLarge);
        }
        sizes.push((w, h));
    }
    let planes = sizes.iter().map(|&(w, h)| vec![0u8; w * h]).collect();
    Ok((planes, sizes))
}

/// The coefficients of every block of one component, in zigzag order.
///
/// Progressive only. Sized to the component's MCU-padded plane, so a block at
/// `(bx, by)` is at `(by * across + bx) * 64` and the plane it is written into
/// has room for it without a check.
struct Coefficients {
    across: usize,
    down: usize,
    /// Sixteen bits each, which is what T.81 guarantees a quantized
    /// coefficient fits in and what halves the cost of a large photograph.
    data: Vec<i16>,
}

impl Coefficients {
    /// One block's coefficients, if the block is inside the store.
    fn block_mut(&mut self, bx: usize, by: usize) -> Option<&mut [i16]> {
        if bx >= self.across || by >= self.down {
            return None;
        }
        let at = (by * self.across + bx) * 64;
        self.data.get_mut(at..at + 64)
    }

    /// Dequantizes and transforms every block into a plane of samples.
    ///
    /// The last step of a progressive decode, and the only place the two paths
    /// meet the same code from different directions: the sequential path does
    /// this per block as it reads, this does it per component once everything
    /// has been read. The arithmetic is identical -- the same saturating
    /// multiply, the same zigzag, the same IDCT -- so a file written both ways
    /// decodes to the same picture.
    fn reconstruct(&self, quant: &[u16; 64], plane: &mut [u8], (plane_w, plane_h): (usize, usize)) {
        let mut block = [0i32; 64];
        let mut pixels = [0u8; 64];
        for by in 0..self.down {
            for bx in 0..self.across {
                let at = (by * self.across + bx) * 64;
                let Some(coded) = self.data.get(at..at + 64) else { continue };
                for (k, &value) in coded.iter().enumerate() {
                    block[ZIGZAG[k]] = i32::from(value).saturating_mul(i32::from(quant[k]));
                }
                idct_8x8(&block, &mut pixels);
                let (ox, oy) = (bx * 8, by * 8);
                if ox + 8 > plane_w || oy + 8 > plane_h {
                    continue;
                }
                for y in 0..8 {
                    let row = (oy + y) * plane_w + ox;
                    plane[row..row + 8].copy_from_slice(&pixels[y * 8..y * 8 + 8]);
                }
            }
        }
    }
}

/// One coefficient store per component, sized to its plane.
///
/// Two bytes a coefficient beside one a sample, so this is where a progressive
/// file costs three times what a baseline one does. Checked against the same
/// budget the planes were, with what the planes and the output already take
/// counted in, for the same reason: a twelve-byte header must not be able to
/// ask for gigabytes.
fn allocate_coefficients(
    plane_sizes: &[(usize, usize)],
    already: u64,
) -> Result<Vec<Coefficients>, Error> {
    let mut total = already;
    for &(w, h) in plane_sizes {
        total = total.checked_add((w as u64) * (h as u64) * 2).ok_or(Error::ImageTooLarge)?;
    }
    if total > MAX_BYTES {
        return Err(Error::ImageTooLarge);
    }
    Ok(plane_sizes
        .iter()
        .map(|&(w, h)| {
            let (across, down) = (w / 8, h / 8);
            Coefficients { across, down, data: vec![0; across * down * 64] }
        })
        .collect())
}

/// What one progressive scan carries: which coefficients, and which bits of
/// them (T.81 B.2.3).
#[derive(Clone, Copy, Debug)]
struct Band {
    /// First coefficient in zigzag order; 0 is a DC scan.
    start: usize,
    /// Last coefficient, inclusive.
    end: usize,
    /// Bit position of the previous approximation, 0 for a first pass.
    high: u8,
    /// Bit position of this pass: the coefficients arrive shifted up by this.
    low: u8,
}

impl Band {
    fn is_dc(&self) -> bool {
        self.start == 0
    }

    fn is_refinement(&self) -> bool {
        self.high != 0
    }

    /// Whether this is a band a scan may carry at all.
    ///
    /// A DC scan is exactly `0..=0`; an AC band lies within `1..=63`; a shift
    /// past 13 would put an 8-bit sample's coefficients off the top of the
    /// word; a refinement supplies exactly the bit below the last pass.
    fn is_legal(&self) -> bool {
        let range =
            if self.is_dc() { self.end == 0 } else { self.start <= self.end && self.end <= 63 };
        let bits = self.low <= 13 && (self.high == 0 || self.high == self.low + 1);
        range && bits
    }
}

/// Decodes one progressive scan into the coefficient stores (T.81 Annex G).
///
/// Four kinds of scan, told apart by the band: DC or AC, first pass or
/// refinement. A DC scan may interleave components and walks MCUs as a
/// sequential scan does; an AC scan carries one component and walks that
/// component's own block grid. Returns how many bytes of `entropy` the scan
/// occupied.
#[allow(clippy::too_many_arguments)]
fn decode_progressive_scan(
    entropy: &[u8],
    components: &mut [Component],
    scan: &[usize],
    coefficients: &mut [Coefficients],
    dc_tables: &[Option<Huffman>],
    ac_tables: &[Option<Huffman>],
    frame: &Frame,
    width: u16,
    height: u16,
    restart_interval: usize,
    band: Band,
    eob_run: &mut u32,
    work: &mut u64,
    allowance: u64,
) -> Result<usize, Error> {
    if !band.is_legal() || (!band.is_dc() && scan.len() != 1) {
        return Err(Error::BadScan);
    }
    for &index in scan {
        components[index].dc_prediction = 0;
    }
    // An end-of-band run never crosses a scan boundary.
    *eob_run = 0;

    let interleaved = scan.len() > 1;
    let (units_across, units_down) = if interleaved {
        (frame.mcus_across, frame.mcus_down)
    } else {
        frame.blocks_for(&components[scan[0]], width, height)
    };

    let blocks_per_unit: usize = if interleaved {
        scan.iter().map(|&i| usize::from(components[i].h) * usize::from(components[i].v)).sum()
    } else {
        1
    };
    let blocks = units_across
        .checked_mul(units_down)
        .and_then(|units| units.checked_mul(blocks_per_unit))
        .ok_or(Error::ImageTooLarge)?;

    // A DC scan codes at least one bit per block -- a category-zero code or a
    // refinement bit -- so a scan claiming more blocks than its bits is
    // malformed, and would otherwise be ground through for nothing. An AC scan
    // gets no such bound: an end-of-band run codes thousands of empty blocks
    // in two bytes, legitimately.
    if band.is_dc() && blocks > entropy.len().saturating_mul(8) {
        return Err(Error::ScanTooShort);
    }
    // What does bound an AC scan is the company it keeps: see
    // `MAX_PASSES_OVER_THE_FRAME`.
    *work = work.saturating_add(blocks as u64);
    if *work > allowance {
        return Err(Error::TooManyScans);
    }

    let mut reader = BitReader::new(entropy);
    let mut unit_index = 0usize;

    for unit_y in 0..units_down {
        for unit_x in 0..units_across {
            if restart_interval > 0 && unit_index > 0 && unit_index.is_multiple_of(restart_interval)
            {
                reader.restart();
                for &index in scan {
                    components[index].dc_prediction = 0;
                }
                *eob_run = 0;
            }
            unit_index += 1;

            for &ci in scan {
                let (across, down) = if interleaved {
                    (usize::from(components[ci].h), usize::from(components[ci].v))
                } else {
                    (1, 1)
                };
                for by in 0..down {
                    for bx in 0..across {
                        let (block_x, block_y) = if interleaved {
                            (unit_x * across + bx, unit_y * down + by)
                        } else {
                            (unit_x, unit_y)
                        };
                        // A block off the store is a block off the picture --
                        // the non-interleaved grid can be narrower than the
                        // padded plane but never wider -- and is decoded into
                        // nowhere rather than reported, since the bits still
                        // have to be consumed to reach the next block.
                        let mut scratch = [0i16; 64];
                        let coded = coefficients[ci].block_mut(block_x, block_y);
                        let block: &mut [i16] = match coded {
                            Some(block) => block,
                            None => &mut scratch,
                        };
                        match (band.is_dc(), band.is_refinement()) {
                            (true, false) => {
                                let dc = dc_tables[components[ci].dc_table]
                                    .as_ref()
                                    .ok_or(Error::MissingTable)?;
                                dc_first(&mut reader, dc, &mut components[ci], block, band.low)?;
                            }
                            (true, true) => dc_refine(&mut reader, block, band.low)?,
                            (false, false) => {
                                let ac = ac_tables[components[ci].ac_table]
                                    .as_ref()
                                    .ok_or(Error::MissingTable)?;
                                ac_first(&mut reader, ac, block, band, eob_run)?;
                            }
                            (false, true) => {
                                let ac = ac_tables[components[ci].ac_table]
                                    .as_ref()
                                    .ok_or(Error::MissingTable)?;
                                ac_refine(&mut reader, ac, block, band, eob_run)?;
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(next_marker(entropy, reader.pos))
}

/// A DC first pass: the difference, as in a sequential scan, shifted up by
/// the bits this pass withholds (G.1.2.1).
fn dc_first(
    reader: &mut BitReader<'_>,
    dc: &Huffman,
    component: &mut Component,
    block: &mut [i16],
    low: u8,
) -> Result<(), Error> {
    let category = dc.decode(reader)?;
    let diff = reader.receive_extend(category)?;
    component.dc_prediction = component.dc_prediction.saturating_add(diff);
    block[0] = narrow(component.dc_prediction.saturating_mul(1 << low));
    Ok(())
}

/// Into the sixteen bits a coefficient is stored in.
///
/// A conforming file never leaves the range; a hostile one is clamped rather
/// than wrapped, so the worst it produces is a saturated block.
fn narrow(value: i32) -> i16 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// A DC refinement: one bit per block, the next bit down (G.1.2.1).
fn dc_refine(reader: &mut BitReader<'_>, block: &mut [i16], low: u8) -> Result<(), Error> {
    if reader.bit()? == 1 {
        block[0] |= 1 << low;
    }
    Ok(())
}

/// An AC first pass over a band (G.1.2.2).
///
/// As a sequential block's AC loop, with two additions: the band's limits
/// rather than `1..=63`, and an *end-of-band run* -- an EOB symbol whose run
/// length says how many further blocks in this scan are empty from here, which
/// is how a progressive file codes the mostly-empty high-frequency bands of a
/// whole image in a few bytes.
fn ac_first(
    reader: &mut BitReader<'_>,
    ac: &Huffman,
    block: &mut [i16],
    band: Band,
    eob_run: &mut u32,
) -> Result<(), Error> {
    if *eob_run > 0 {
        *eob_run -= 1;
        return Ok(());
    }
    let mut k = band.start;
    while k <= band.end {
        let symbol = ac.decode(reader)?;
        let run = usize::from(symbol >> 4);
        let size = symbol & 0x0F;
        if size == 0 {
            if run == 15 {
                k += 16;
                continue;
            }
            // EOBn: this block and 2^run - 1 + extra more are empty from here.
            *eob_run = (1u32 << run) - 1;
            if run > 0 {
                *eob_run += reader.receive(run as u8)? as u32;
            }
            break;
        }
        k += run;
        if k > band.end {
            break;
        }
        let value = reader.receive_extend(size)?;
        block[k] = narrow(value.saturating_mul(1 << band.low));
        k += 1;
    }
    Ok(())
}

/// An AC refinement over a band (G.1.2.3).
///
/// The subtle one. Each coefficient already known to be non-zero receives one
/// correction bit, in zigzag order, *interleaved* with the run/size symbols
/// that place newly non-zero coefficients (which in a refinement can only be
/// ±1 at this bit position) -- so a run of `r` counts only coefficients that
/// are still zero, and the correction bits of the non-zero ones passed on the
/// way are read as they are passed. An end-of-band run here means the rest of
/// the band, in this block and the next `n - 1`, carries correction bits only.
///
/// This is the reading libjpeg takes of the standard's Figure G.7, which is
/// what every encoder was tested against.
fn ac_refine(
    reader: &mut BitReader<'_>,
    ac: &Huffman,
    block: &mut [i16],
    band: Band,
    eob_run: &mut u32,
) -> Result<(), Error> {
    let up = 1i16 << band.low;
    let down = -up;
    let correct =
        |value: i16| if value >= 0 { value.saturating_add(up) } else { value.saturating_add(down) };
    let mut k = band.start;

    if *eob_run == 0 {
        while k <= band.end {
            let symbol = ac.decode(reader)?;
            let mut run = usize::from(symbol >> 4);
            let size = symbol & 0x0F;
            let mut placed = 0i16;
            if size != 0 {
                // A newly non-zero coefficient is exactly one bit at this
                // position; anything else is a corrupt stream, and is read as
                // one bit so that decoding stays in step with the file.
                if size != 1 {
                    return Err(Error::BadHuffmanCode);
                }
                placed = if reader.bit()? == 1 { up } else { down };
            } else if run != 15 {
                *eob_run = 1u32 << run;
                if run > 0 {
                    *eob_run += reader.receive(run as u8)? as u32;
                }
                break;
            }
            // Advance over `run` still-zero coefficients, correcting the
            // non-zero ones passed on the way, to the zero this symbol places.
            while k <= band.end {
                let current = block[k];
                if current != 0 {
                    if reader.bit()? == 1 && (current & up) == 0 {
                        block[k] = correct(current);
                    }
                } else {
                    if run == 0 {
                        break;
                    }
                    run -= 1;
                }
                k += 1;
            }
            if placed != 0 && k <= band.end {
                block[k] = placed;
            }
            k += 1;
        }
    }

    if *eob_run > 0 {
        // The rest of this block's band: correction bits for the non-zero
        // coefficients, and nothing new.
        while k <= band.end {
            let current = block[k];
            if current != 0 && reader.bit()? == 1 && (current & up) == 0 {
                block[k] = correct(current);
            }
            k += 1;
        }
        *eob_run -= 1;
    }
    Ok(())
}

/// Where the next real marker begins, as an offset into `entropy`.
///
/// Inside a scan `FF 00` is a stuffed literal and `FF D0`..`FF D7` are restart
/// markers, so neither ends it. Anything else does, which is how a scan's
/// length is known: unlike every other segment, a scan does not declare one.
fn next_marker(entropy: &[u8], from: usize) -> usize {
    let mut at = from.min(entropy.len());
    while at + 1 < entropy.len() {
        if entropy[at] == 0xFF {
            let next = entropy[at + 1];
            if next != 0x00 && next != 0xFF && !(0xD0..=0xD7).contains(&next) {
                return at;
            }
        }
        at += 1;
    }
    entropy.len()
}

/// Decodes one entropy-coded scan into the component planes.
///
/// Returns how many bytes of `entropy` the scan occupied, so the marker loop
/// can carry on with whatever follows it.
#[allow(clippy::too_many_arguments)]
fn decode_scan(
    entropy: &[u8],
    components: &mut [Component],
    scan: &[usize],
    planes: &mut [Vec<u8>],
    plane_sizes: &[(usize, usize)],
    quant: &[Option<[u16; 64]>; 4],
    dc_tables: &[Option<Huffman>],
    ac_tables: &[Option<Huffman>],
    frame: &Frame,
    width: u16,
    height: u16,
    restart_interval: usize,
    work: &mut u64,
    allowance: u64,
) -> Result<usize, Error> {
    // T.81 F.1.1.5.1: the DC predictors are reset at the start of every scan,
    // not only at a restart marker.
    for &index in scan {
        components[index].dc_prediction = 0;
    }

    // Interleaved or not, a scan is a sequence of units, and each unit is a
    // list of (component, block-within-the-unit) pairs. Writing it this way
    // means the two cases share the decoding loop and differ only in what the
    // units are.
    let interleaved = scan.len() > 1;
    let (units_across, units_down) = if interleaved {
        (frame.mcus_across, frame.mcus_down)
    } else {
        frame.blocks_for(&components[scan[0]], width, height)
    };

    // A block cannot be coded in fewer than two bits — one for the shortest
    // possible DC code and one for the shortest possible end-of-block — so a
    // scan claiming more blocks than its own bytes could code is malformed.
    // Without this, a twelve-byte file declaring a huge frame spends minutes
    // decoding nothing before it fails.
    let blocks_per_unit: usize = if interleaved {
        scan.iter().map(|&i| usize::from(components[i].h) * usize::from(components[i].v)).sum()
    } else {
        1
    };
    let blocks = units_across
        .checked_mul(units_down)
        .and_then(|units| units.checked_mul(blocks_per_unit))
        .ok_or(Error::ImageTooLarge)?;
    if blocks > entropy.len().saturating_mul(4) {
        return Err(Error::ScanTooShort);
    }
    // And every scan in the file together is bounded by the frame: a file may
    // legally carry one scan per component, and nothing legal carries hundreds.
    *work = work.saturating_add(blocks as u64);
    if *work > allowance {
        return Err(Error::TooManyScans);
    }

    let mut reader = BitReader::new(entropy);
    let mut block = [0i32; 64];
    let mut pixels = [0u8; 64];
    let mut unit_index = 0usize;

    for unit_y in 0..units_down {
        for unit_x in 0..units_across {
            if restart_interval > 0 && unit_index > 0 && unit_index.is_multiple_of(restart_interval)
            {
                reader.restart();
                for &index in scan {
                    components[index].dc_prediction = 0;
                }
            }
            unit_index += 1;

            for &ci in scan {
                let component = &mut components[ci];
                let dc = dc_tables[component.dc_table].as_ref().ok_or(Error::MissingTable)?;
                let ac = ac_tables[component.ac_table].as_ref().ok_or(Error::MissingTable)?;
                let table = quant[component.quant_table].as_ref().ok_or(Error::MissingTable)?;
                // One block per unit when the scan carries this component
                // alone; the component's whole sampling block otherwise.
                let (across, down) = if interleaved {
                    (usize::from(component.h), usize::from(component.v))
                } else {
                    (1, 1)
                };

                for by in 0..down {
                    for bx in 0..across {
                        decode_block(&mut reader, dc, ac, table, component, &mut block)?;
                        idct_8x8(&block, &mut pixels);

                        let (plane_w, plane_h) = plane_sizes[ci];
                        let (ox, oy) = if interleaved {
                            ((unit_x * across + bx) * 8, (unit_y * down + by) * 8)
                        } else {
                            (unit_x * 8, unit_y * 8)
                        };
                        // A non-interleaved grid is derived from the image
                        // size rather than from the plane, so it is checked
                        // rather than assumed to fit.
                        if ox + 8 > plane_w || oy + 8 > plane_h {
                            continue;
                        }
                        for y in 0..8 {
                            let row = (oy + y) * plane_w + ox;
                            planes[ci][row..row + 8].copy_from_slice(&pixels[y * 8..y * 8 + 8]);
                        }
                    }
                }
            }
        }
    }

    Ok(next_marker(entropy, reader.pos))
}

/// Decodes one 8x8 block into dequantized, de-zigzagged coefficients.
fn decode_block(
    reader: &mut BitReader<'_>,
    dc: &Huffman,
    ac: &Huffman,
    quant: &[u16; 64],
    component: &mut Component,
    block: &mut [i32; 64],
) -> Result<(), Error> {
    block.fill(0);

    // DC is stored as a difference from the previous block of this component.
    //
    // The predictor accumulates across the whole scan, and the quantization
    // factor multiplying it is a `u16` the file chooses freely, so both steps
    // are saturating rather than wrapping: a file whose differences all run one
    // way overflows an `i32` after about sixty-five thousand blocks, which is a
    // panic in a checked build. Saturating gives a white or black block, which
    // the IDCT clamps anyway, instead of a crash.
    let category = dc.decode(reader)?;
    let diff = reader.receive_extend(category)?;
    component.dc_prediction = component.dc_prediction.saturating_add(diff);
    block[0] = component.dc_prediction.saturating_mul(i32::from(quant[0]));

    // AC coefficients are run-length coded: each symbol packs a run of zeros
    // and the magnitude category of the value that follows.
    let mut k = 1usize;
    while k < 64 {
        let symbol = ac.decode(reader)?;
        let run = usize::from(symbol >> 4);
        let size = symbol & 0x0F;

        if size == 0 {
            if run == 15 {
                // ZRL: sixteen zeros, no value.
                k += 16;
                continue;
            }
            break; // EOB: every remaining coefficient is zero.
        }

        k += run;
        if k >= 64 {
            break;
        }
        let value = reader.receive_extend(size)?;
        block[ZIGZAG[k]] = value.saturating_mul(i32::from(quant[k]));
        k += 1;
    }
    Ok(())
}

/// The 1-D IDCT basis, precomputed.
///
/// `COS[u][x] = c(u) * cos((2x + 1) * u * pi / 16)` with `c(0) = 1/sqrt(2)`.
fn cos_table() -> &'static [[f32; 8]; 8] {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[[f32; 8]; 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [[0.0f32; 8]; 8];
        for (u, row) in table.iter_mut().enumerate() {
            let scale = if u == 0 { 1.0 / std::f32::consts::SQRT_2 } else { 1.0 };
            for (x, cell) in row.iter_mut().enumerate() {
                let angle = ((2 * x + 1) as f32) * (u as f32) * std::f32::consts::PI / 16.0;
                *cell = scale * angle.cos();
            }
        }
        table
    })
}

/// Inverse DCT of one 8x8 block, producing level-shifted 8-bit samples.
///
/// Separable: rows first, then columns, so each output costs 16 multiplies
/// rather than 64.
///
/// TODO(P2): the AAN factorisation is roughly four times faster. Not yet worth
/// it — image decode happens once per asset at load, not per frame.
fn idct_8x8(block: &[i32; 64], out: &mut [u8; 64]) {
    let cos = cos_table();
    let mut rows = [0.0f32; 64];

    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0f32;
            for u in 0..8 {
                let coefficient = block[y * 8 + u];
                if coefficient != 0 {
                    sum += coefficient as f32 * cos[u][x];
                }
            }
            rows[y * 8 + x] = sum * 0.5;
        }
    }

    for x in 0..8 {
        for y in 0..8 {
            let mut sum = 0.0f32;
            for v in 0..8 {
                sum += rows[v * 8 + x] * cos[v][y];
            }
            // JPEG stores samples shifted down by 128 so they centre on zero.
            let value = sum * 0.5 + 128.0;
            out[y * 8 + x] = value.round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Upsamples the component planes and converts to RGBA.
///
/// `rgb` says three components are already red, green and blue; see
/// [`stored_as_rgb`].
#[allow(clippy::too_many_arguments)]
fn assemble(
    planes: &[Vec<u8>],
    sizes: &[(usize, usize)],
    components: &[Component],
    h_max: u8,
    v_max: u8,
    width: usize,
    height: usize,
    rgb: bool,
) -> Image {
    let mut pixels = vec![0u8; width * height * 4];

    // Nearest-neighbour chroma upsampling. Chroma is already low-frequency by
    // construction, so bilinear buys very little here; the visible difference
    // is confined to hard colour edges.
    let sample = |ci: usize, x: usize, y: usize| -> u8 {
        let component = &components[ci];
        let (plane_w, plane_h) = sizes[ci];
        let sx = (x * usize::from(component.h) / usize::from(h_max)).min(plane_w - 1);
        let sy = (y * usize::from(component.v) / usize::from(v_max)).min(plane_h - 1);
        planes[ci][sy * plane_w + sx]
    };

    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            let (r, g, b) = if components.len() == 1 {
                let grey = sample(0, x, y);
                (grey, grey, grey)
            } else if rgb {
                (sample(0, x, y), sample(1, x, y), sample(2, x, y))
            } else {
                ycbcr_to_rgb(sample(0, x, y), sample(1, x, y), sample(2, x, y))
            };
            pixels[i] = r;
            pixels[i + 1] = g;
            pixels[i + 2] = b;
            pixels[i + 3] = 255;
        }
    }

    Image { width: width as u32, height: height as u32, pixels, dpi: None }
}

/// The JFIF colour conversion.
fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> (u8, u8, u8) {
    let y = f32::from(y);
    let cb = f32::from(cb) - 128.0;
    let cr = f32::from(cr) - 128.0;
    let clamp = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    (clamp(y + 1.402 * cr), clamp(y - 0.344_136 * cb - 0.714_136 * cr), clamp(y + 1.772 * cb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zigzag_is_a_permutation() {
        // A duplicated or missing index would scramble every block in a way
        // that still looks vaguely like an image.
        let mut seen = [false; 64];
        for &i in &ZIGZAG {
            assert!(!seen[i], "index {i} appears twice");
            seen[i] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(ZIGZAG[0], 0, "the DC coefficient must come first");
    }

    #[test]
    fn rejects_non_jpeg_input() {
        assert_eq!(decode(b"not a jpeg"), Err(Error::NotAJpeg));
        assert_eq!(decode(&[]), Err(Error::NotAJpeg));
        assert_eq!(decode(&[0xFF, 0xD8]), Err(Error::NotAJpeg));
    }

    #[test]
    fn a_progressive_frame_header_is_accepted() {
        // Progressive used to be refused at the frame header. It is decoded
        // now, so a progressive frame with nothing after it fails for the
        // reason a baseline one does -- the data ended -- rather than for
        // being progressive. The real files are covered by
        // `tests/jpeg_progressive.rs`.
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xC2, 0x00, 0x0B];
        data.extend_from_slice(&[8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        assert_eq!(decode(&data), Err(Error::UnexpectedEnd));
    }

    #[test]
    fn a_phone_photograph_saved_progressive_fits_the_budget() {
        // 8000 x 6000 at 4:4:4: 192 MB of output, 144 of planes, 288 of
        // coefficients. A budget read off the pixel limit refused this while
        // the same picture saved baseline decoded, which is the wrong way
        // round for the photographs people actually have.
        let planes = [(8000, 6000); 3];
        let committed = 8000 * 6000 * 4 + 3 * 8000 * 6000;
        assert!(allocate_coefficients(&planes, committed).is_ok());
        // And a frame that would want several gigabytes is still refused
        // before anything is committed.
        let planes = [(20000, 20000); 3];
        let committed = 20000 * 20000 * 4 + 3 * 20000 * 20000;
        assert!(matches!(
            allocate_coefficients(&planes, committed).map(|c| c.len()),
            Err(Error::ImageTooLarge)
        ));
    }

    #[test]
    fn a_band_a_scan_cannot_carry_is_refused() {
        assert!(Band { start: 0, end: 0, high: 0, low: 0 }.is_legal());
        assert!(Band { start: 1, end: 63, high: 2, low: 1 }.is_legal());
        // A DC scan that claims AC coefficients too.
        assert!(!Band { start: 0, end: 5, high: 0, low: 0 }.is_legal());
        // A band past the block, and one that runs backwards.
        assert!(!Band { start: 1, end: 64, high: 0, low: 0 }.is_legal());
        assert!(!Band { start: 6, end: 5, high: 0, low: 0 }.is_legal());
        // A refinement that is not the next bit down, and a shift off the word.
        assert!(!Band { start: 1, end: 63, high: 3, low: 1 }.is_legal());
        assert!(!Band { start: 0, end: 0, high: 0, low: 14 }.is_legal());
    }

    #[test]
    fn an_end_of_band_run_empties_the_blocks_it_counts() {
        // EOB3 with extra bits `01`: 2^3 + 1 = 9 blocks empty from here --
        // this one and eight more. The first block consumes the symbol; the
        // next eight read nothing at all.
        let mut counts = [0u8; 16];
        counts[0] = 1;
        let ac = Huffman::new(&counts, vec![0x30]).expect("a legal table"); // EOB3
        // `0` selects the code, then the three extra bits `001`.
        let data = [0b0001_0000u8, 0, 0, 0];
        let mut reader = BitReader::new(&data);
        let band = Band { start: 1, end: 63, high: 0, low: 0 };
        let mut eob_run = 0;
        let mut block = [0i16; 64];
        ac_first(&mut reader, &ac, &mut block, band, &mut eob_run).expect("an EOB run");
        assert_eq!(eob_run, 8);
        let before = reader.pos * 8 - reader.count as usize;
        for _ in 0..8 {
            ac_first(&mut reader, &ac, &mut block, band, &mut eob_run).expect("a skipped block");
        }
        assert_eq!(eob_run, 0);
        assert_eq!(reader.pos * 8 - reader.count as usize, before, "skipped blocks read no bits");
    }

    #[test]
    fn a_refinement_bit_raises_a_coefficient_towards_its_sign() {
        // A coefficient known to be +4 at the previous pass (bit 2) gains bit
        // 1 when its correction bit is set; a negative one is pushed further
        // negative. A coefficient whose bit is already set is left alone.
        let mut counts = [0u8; 16];
        counts[0] = 1;
        let ac = Huffman::new(&counts, vec![0x00]).expect("a legal table"); // EOB0
        let band = Band { start: 1, end: 3, high: 2, low: 1 };
        let mut block = [0i16; 64];
        block[1] = 4;
        block[2] = -4;
        block[3] = 6; // bit 1 already set
        // `0` is EOB0 (run of one block), then correction bits 1, 1, 1.
        let data = [0b0111_0000u8, 0, 0, 0];
        let mut reader = BitReader::new(&data);
        let mut eob_run = 0;
        ac_refine(&mut reader, &ac, &mut block, band, &mut eob_run).expect("a refinement");
        assert_eq!(&block[1..4], &[6, -6, 6]);
        assert_eq!(eob_run, 0);
    }

    #[test]
    fn rejects_truncated_input_rather_than_panicking() {
        // §34: a malformed asset must produce a diagnostic, not a crash.
        let head = [0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11];
        for cut in 2..head.len() {
            assert!(decode(&head[..cut]).is_err(), "truncation at {cut} should fail");
        }
    }

    #[test]
    fn a_dc_only_block_decodes_to_a_flat_tile() {
        // The IDCT of a lone DC coefficient is a constant. Checking it in
        // isolation separates transform bugs from entropy-decoding bugs.
        let mut block = [0i32; 64];
        block[0] = 8 * 16; // a mid-grey DC after dequantization
        let mut out = [0u8; 64];
        idct_8x8(&block, &mut out);
        let first = out[0];
        assert!(out.iter().all(|&v| v == first), "DC-only block was not flat");
        // DC of d yields d/8 + 128 after the level shift.
        assert_eq!(first, (8 * 16 / 8 + 128) as u8);
    }

    #[test]
    fn the_idct_round_trips_a_known_constant() {
        // An all-zero block is mid grey, which is the level shift itself.
        let block = [0i32; 64];
        let mut out = [0u8; 64];
        idct_8x8(&block, &mut out);
        assert!(out.iter().all(|&v| v == 128));
    }

    #[test]
    fn colour_conversion_matches_the_jfif_definition() {
        // Neutral chroma is grey at any luma.
        assert_eq!(ycbcr_to_rgb(0, 128, 128), (0, 0, 0));
        assert_eq!(ycbcr_to_rgb(255, 128, 128), (255, 255, 255));
        assert_eq!(ycbcr_to_rgb(128, 128, 128), (128, 128, 128));
        // Out-of-gamut combinations clamp rather than wrapping. Y=255 with
        // maximum Cr computes to well over 255 for red; wrapping would make it
        // dark instead of saturated.
        assert_eq!(ycbcr_to_rgb(255, 128, 255).0, 255, "red should clamp high");
        assert_eq!(ycbcr_to_rgb(0, 128, 0).0, 0, "red should clamp low");
    }

    #[test]
    fn huffman_tables_decode_their_own_codes() {
        // Two symbols at length 1: codes 0 and 1.
        let mut counts = [0u8; 16];
        counts[0] = 2;
        let table = Huffman::new(&counts, vec![0xAA, 0xBB]).expect("a legal table");
        // Bit 0 -> first symbol, bit 1 -> second. 0b0100_0000 = 0, then 1.
        let data = [0b0100_0000u8];
        let mut reader = BitReader::new(&data);
        assert_eq!(table.decode(&mut reader).unwrap(), 0xAA);
        assert_eq!(table.decode(&mut reader).unwrap(), 0xBB);
    }

    #[test]
    fn receive_extend_recovers_negative_values() {
        // T.81's EXTEND: values in the lower half of a magnitude category are
        // negative. Getting this wrong flips the sign of half the coefficients.
        let data = [0b0000_0000u8];
        let mut reader = BitReader::new(&data);
        // Category 3, bits 000 -> the most negative value of that category, -7.
        assert_eq!(reader.receive_extend(3).unwrap(), -7);

        let data = [0b1110_0000u8];
        let mut reader = BitReader::new(&data);
        // Category 3, bits 111 -> 7.
        assert_eq!(reader.receive_extend(3).unwrap(), 7);

        let data = [0u8];
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.receive_extend(0).unwrap(), 0);
    }

    #[test]
    fn byte_stuffing_is_unescaped() {
        // A literal 0xFF in the entropy stream is written FF 00.
        let data = [0xFFu8, 0x00, 0b1010_0000];
        let mut reader = BitReader::new(&data);
        for _ in 0..8 {
            assert_eq!(reader.bit().unwrap(), 1, "0xFF should read as eight ones");
        }
        assert_eq!(reader.bit().unwrap(), 1);
        assert_eq!(reader.bit().unwrap(), 0);
    }

    #[test]
    fn a_magnitude_category_past_sixteen_is_reported_rather_than_shifting_past_the_word() {
        // `n` comes straight out of a Huffman table, and nothing stops a
        // hostile DHT from listing 200 as a DC category. `1 << 200` is a panic
        // in a checked build and nonsense in a released one.
        let data = [0xFFu8; 64];
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.receive_extend(17), Err(Error::BadCoefficientSize(17)));
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.receive_extend(200), Err(Error::BadCoefficientSize(200)));
        // Sixteen is legal and must still work.
        let data = [0u8; 4];
        let mut reader = BitReader::new(&data);
        assert!(reader.receive_extend(16).is_ok());
    }

    #[test]
    fn the_dc_predictor_saturates_rather_than_overflowing() {
        // The predictor accumulates across a whole scan and is then multiplied
        // by a quantization factor the file chooses freely. A file whose
        // differences all run one way overflows an `i32` after about sixty-five
        // thousand blocks; saturating gives a clamped block, which is what the
        // IDCT would produce anyway, rather than a crash.
        let mut counts = [0u8; 16];
        counts[0] = 1;
        let dc = Huffman::new(&counts, vec![0x04]).expect("legal"); // one code, category 4
        let ac = Huffman::new(&counts, vec![0x00]).expect("legal"); // one code, end of block
        let quant = [65535u16; 64];
        let mut component = Component { dc_prediction: i32::MAX - 1, ..Default::default() };
        // `0` selects the DC code, `1111` is a difference of +15, `0` ends the
        // block.
        let data = [0b0111_1000u8, 0, 0, 0];
        let mut reader = BitReader::new(&data);
        let mut block = [0i32; 64];
        decode_block(&mut reader, &dc, &ac, &quant, &mut component, &mut block)
            .expect("a saturating predictor is not an error");
        assert_eq!(component.dc_prediction, i32::MAX);
        assert_eq!(block[0], i32::MAX);
    }

    /// A minimal but legal baseline JPEG, assembled from parts.
    ///
    /// Hostile inputs have to be built rather than found: none of the committed
    /// assets is malformed, and the point of these tests is what happens to a
    /// file nobody would export.
    fn jpeg(width: u16, height: u16, sampling: &[(u8, u8, u8)], scans: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];

        // One quantization table, all ones, so a zero coefficient stays zero.
        out.extend_from_slice(&[0xFF, 0xDB, 0x00, 67, 0x00]);
        out.extend_from_slice(&[1u8; 64]);

        // A DC and an AC table each holding one one-bit code, so a block is the
        // two bits `00`: category zero, then end-of-block.
        for class in [0x00u8, 0x10] {
            out.extend_from_slice(&[0xFF, 0xC4, 0x00, 20, class]);
            out.push(1);
            out.extend_from_slice(&[0u8; 15]);
            out.push(0x00);
        }

        // A segment's length counts the two bytes of the length field itself.
        let length = 8 + 3 * sampling.len() as u16;
        out.extend_from_slice(&[0xFF, 0xC0]);
        out.extend_from_slice(&length.to_be_bytes());
        out.push(8);
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.push(sampling.len() as u8);
        for &(id, h, v) in sampling {
            out.extend_from_slice(&[id, (h << 4) | v, 0]);
        }

        for (i, entropy) in scans.iter().enumerate() {
            let ids: Vec<u8> = if scans.len() == 1 {
                sampling.iter().map(|&(id, _, _)| id).collect()
            } else {
                vec![sampling[i].0]
            };
            out.extend_from_slice(&[0xFF, 0xDA]);
            out.extend_from_slice(&(6 + 2 * ids.len() as u16).to_be_bytes());
            out.push(ids.len() as u8);
            for id in ids {
                out.extend_from_slice(&[id, 0x00]);
            }
            out.extend_from_slice(&[0, 63, 0]);
            out.extend_from_slice(entropy);
        }
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn a_single_component_scan_decodes_non_interleaved() {
        // Baseline JPEG allows one scan per component, and then each scan codes
        // that component's *own* block grid rather than the MCU's. An 8x8 image
        // with 2x2 luma sampling is one MCU, so an interleaved reading would
        // demand four luma blocks where a non-interleaved scan carries one —
        // the difference between a picture and scrambled bits.
        let data = jpeg(8, 8, &[(1, 2, 2), (2, 1, 1), (3, 1, 1)], &[&[0x00], &[0x00], &[0x00]]);
        let image = decode(&data).expect("three single-component scans");
        assert_eq!((image.width, image.height), (8, 8));
        // Every coefficient is zero, so every sample is the level shift: a flat
        // mid grey.
        assert!(
            image.pixels.as_chunks::<4>().0.iter().all(|p| *p == [128, 128, 128, 255]),
            "expected a flat mid grey, got {:?}",
            &image.pixels[..8]
        );
    }

    #[test]
    fn an_interleaved_scan_still_decodes() {
        // The same picture written the usual way, so the shared decoding path
        // is exercised from both sides.
        let data = jpeg(8, 8, &[(1, 1, 1), (2, 1, 1), (3, 1, 1)], &[&[0x00]]);
        let image = decode(&data).expect("one interleaved scan");
        assert_eq!((image.width, image.height), (8, 8));
        assert!(image.pixels.as_chunks::<4>().0.iter().all(|p| *p == [128, 128, 128, 255]));
    }

    #[test]
    fn a_scan_naming_a_component_the_frame_never_declared_is_reported() {
        let mut data = jpeg(8, 8, &[(1, 1, 1)], &[&[0x00]]);
        // Rewrite the scan's component id to one the frame does not have.
        let at = data.windows(2).position(|w| w == [0xFF, 0xDA]).expect("a scan") + 5;
        data[at] = 9;
        assert_eq!(decode(&data), Err(Error::UnknownScanComponent(9)));
    }

    #[test]
    fn an_enormous_frame_is_rejected_before_any_memory_is_committed() {
        // Twelve bytes of header ask for a gigabyte of output and half as
        // much again in planes. The pixel count alone passes the frame check,
        // so the limit has to be on the bytes the components need.
        let data = jpeg(16_000, 16_000, &[(1, 2, 2), (2, 1, 1), (3, 1, 1)], &[&[0x00]]);
        assert_eq!(decode(&data), Err(Error::ImageTooLarge));
        // And a frame whose pixel count alone is impossible is still caught
        // where it always was.
        let data = jpeg(65535, 65535, &[(1, 1, 1)], &[&[0x00]]);
        assert_eq!(decode(&data), Err(Error::BadDimensions(65535, 65535)));
    }

    #[test]
    fn a_scan_too_short_for_its_own_blocks_is_reported_rather_than_ground_through() {
        // A block cannot be coded in fewer than two bits, so a scan claiming
        // more blocks than its bytes could carry is malformed. Without the
        // check this spends minutes decoding nothing before it fails.
        let data = jpeg(4000, 4000, &[(1, 1, 1)], &[&[0x00]]);
        assert_eq!(decode(&data), Err(Error::ScanTooShort));
    }

    /// A marker segment: `FF`, the marker, its length, its body.
    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    /// One quantization table and one Huffman table of each class.
    ///
    /// `dc` and `ac` each list the single symbol its table's one one-bit code
    /// carries, so a whole block is the two bits `00` unless a test wants
    /// otherwise.
    fn tables(dc: u8, ac: u8) -> Vec<u8> {
        let mut body = vec![0x00u8];
        body.extend_from_slice(&[1u8; 64]);
        let mut out = segment(0xDB, &body);
        for (class, symbol) in [(0x00u8, dc), (0x10, ac)] {
            let mut body = vec![class, 1];
            body.extend_from_slice(&[0u8; 15]);
            body.push(symbol);
            out.extend_from_slice(&segment(0xC4, &body));
        }
        out
    }

    /// A frame header of whichever kind: `0xC0` sequential, `0xC2` progressive.
    fn frame_header(marker: u8, w: u16, h: u16, components: &[(u8, u8, u8)]) -> Vec<u8> {
        let mut body = vec![8u8];
        body.extend_from_slice(&h.to_be_bytes());
        body.extend_from_slice(&w.to_be_bytes());
        body.push(components.len() as u8);
        for &(id, hv, tq) in components {
            body.extend_from_slice(&[id, hv, tq]);
        }
        segment(marker, &body)
    }

    /// A scan header over the named components, carrying the given band.
    fn scan_header(ids: &[u8], band: (u8, u8, u8)) -> Vec<u8> {
        let mut body = vec![ids.len() as u8];
        for &id in ids {
            body.extend_from_slice(&[id, 0x00]);
        }
        body.extend_from_slice(&[band.0, band.1, band.2]);
        segment(0xDA, &body)
    }

    /// One 8x8 block of three components whose samples come out 255, 1 and 1.
    ///
    /// A DC table whose one code carries category ten, so each block is `0`,
    /// ten bits of difference and `0` for the end of the block: +1016 for the
    /// first component and -1016 for the other two. An eighth of that either
    /// side of the level shift is 255 and 1. `before` goes ahead of the tables,
    /// which is where an application segment sits.
    fn three_components(ids: [u8; 3], before: &[u8]) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8];
        data.extend_from_slice(before);
        data.extend_from_slice(&tables(10, 0x00));
        data.extend_from_slice(&frame_header(
            0xC0,
            8,
            8,
            &[(ids[0], 0x11, 0), (ids[1], 0x11, 0), (ids[2], 0x11, 0)],
        ));
        data.extend_from_slice(&scan_header(&ids, (0, 63, 0)));
        // 0 1111111000 0 | 0 0000000111 0 | 0 0000000111 0, padded with ones.
        data.extend_from_slice(&[0x7F, 0x00, 0x0E, 0x00, 0xEF, 0xFF, 0xD9]);
        data
    }

    /// An Adobe segment naming a colour transform.
    fn adobe(transform: u8) -> Vec<u8> {
        let mut body = b"Adobe".to_vec();
        body.extend_from_slice(&[0, 100, 0, 0, 0, 0, transform]);
        segment(0xEE, &body)
    }

    fn first_pixel(data: &[u8]) -> [u8; 3] {
        let image = decode(data).expect("a legal file");
        [image.pixels[0], image.pixels[1], image.pixels[2]]
    }

    #[test]
    fn a_file_that_says_nothing_about_its_colour_is_ycbcr() {
        // The fixture the three tests below vary, read the ordinary way first:
        // full luma with both chroma at the bottom of their range is a
        // saturated green, and is nothing like the bytes that were stored.
        let [r, g, b] = first_pixel(&three_components([1, 2, 3], &[]));
        assert!(g == 255 && r < 100 && b < 60, "{r},{g},{b}");
    }

    #[test]
    fn components_named_r_g_and_b_are_not_put_through_the_chroma_matrix() {
        // What an RGB file with no wrapper looks like. It used to be decoded as
        // YCbCr like everything else, so a red figure came out green and the
        // only symptom was the picture.
        assert_eq!(first_pixel(&three_components(*b"RGB", &[])), [255, 1, 1]);
    }

    #[test]
    fn an_adobe_segment_saying_the_components_are_as_stored_is_believed() {
        // Photoshop's way of saying the same thing, with the usual 1, 2, 3 for
        // identifiers -- so nothing but the segment can tell.
        assert_eq!(first_pixel(&three_components([1, 2, 3], &adobe(0))), [255, 1, 1]);
        // And transform 1 is YCbCr said out loud, whatever the identifiers say.
        let [r, g, _] = first_pixel(&three_components(*b"RGB", &adobe(1)));
        assert!(g == 255 && r < 100, "an Adobe file marked YCbCr is YCbCr: {r},{g}");
    }

    #[test]
    fn a_jfif_file_is_ycbcr_whatever_else_it_says() {
        // JFIF defines its components, so the wrapper wins over a stray Adobe
        // segment -- the order libjpeg asks in, which is the order the files
        // were written for.
        let mut before = segment(0xE0, b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        before.extend_from_slice(&adobe(0));
        let [r, g, _] = first_pixel(&three_components([1, 2, 3], &before));
        assert!(g == 255 && r < 100, "{r},{g}");
    }

    /// The four ways a second frame header used to reach an index panic.
    ///
    /// Each of these is a file whose first frame and scan are perfectly good —
    /// asserted, so that a mistake in the fixture cannot make the test pass for
    /// the wrong reason — followed by a second `SOFn` that replaces
    /// `components` and `progressive` while the planes, plane sizes and
    /// coefficient stores built for the *first* frame stay as they were. Every
    /// later `[ci]` is then taken on trust.
    #[test]
    fn a_frame_header_after_a_scan_is_refused_rather_than_left_out_of_step() {
        let dc_band = (0u8, 0, 0);
        let whole = (0u8, 63, 0);

        // `sizes[ci]` in `assemble`: three components against one plane. The
        // second scan names only the first component, so the mismatch is not
        // reached until the picture is put together.
        let mut good = vec![0xFFu8, 0xD8];
        good.extend_from_slice(&tables(0x00, 0x00));
        good.extend_from_slice(&frame_header(0xC0, 8, 8, &[(1, 0x11, 0)]));
        good.extend_from_slice(&scan_header(&[1], whole));
        good.push(0x00);
        let mut file = good.clone();
        file.extend_from_slice(&frame_header(
            0xC0,
            8,
            8,
            &[(1, 0x11, 0), (2, 0x11, 0), (3, 0x11, 0)],
        ));
        file.extend_from_slice(&scan_header(&[1], whole));
        file.push(0x00);
        file.extend_from_slice(&[0xFF, 0xD9]);
        good.extend_from_slice(&[0xFF, 0xD9]);
        assert!(decode(&good).is_ok(), "the fixture's first frame must decode on its own");
        assert_eq!(decode(&file), Err(Error::BadFrame), "components against plane sizes");

        // `plane_sizes[ci]` in `decode_scan`: the same mismatch, reached one
        // step earlier because the second scan names all three components.
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&tables(0x00, 0x00));
        file.extend_from_slice(&frame_header(0xC0, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], whole));
        file.push(0x00);
        file.extend_from_slice(&frame_header(
            0xC0,
            8,
            8,
            &[(1, 0x11, 0), (2, 0x11, 0), (3, 0x11, 0)],
        ));
        file.extend_from_slice(&scan_header(&[1, 2, 3], whole));
        file.push(0x00);
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(decode(&file), Err(Error::BadFrame), "a scan against the planes it writes");

        // `coefficients[ci]` in `decode_progressive_scan`: a sequential frame
        // allocates no coefficient stores, and a progressive frame after it
        // decodes into stores that are not there.
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&tables(0x00, 0x00));
        file.extend_from_slice(&frame_header(0xC0, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], whole));
        file.push(0x00);
        file.extend_from_slice(&frame_header(0xC2, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], dc_band));
        file.push(0x00);
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(decode(&file), Err(Error::BadFrame), "a progressive scan with no store");

        // `components[ci]` in the reconstruction: three coefficient stores and,
        // by the time the scans are in, one component to dequantize them with.
        let mut good = vec![0xFFu8, 0xD8];
        good.extend_from_slice(&tables(0x00, 0x00));
        good.extend_from_slice(&frame_header(
            0xC2,
            8,
            8,
            &[(1, 0x11, 0), (2, 0x11, 0), (3, 0x11, 0)],
        ));
        good.extend_from_slice(&scan_header(&[1, 2, 3], dc_band));
        good.push(0x00);
        let mut file = good.clone();
        file.extend_from_slice(&frame_header(0xC2, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], dc_band));
        file.push(0x00);
        file.extend_from_slice(&[0xFF, 0xD9]);
        good.extend_from_slice(&[0xFF, 0xD9]);
        assert!(decode(&good).is_ok(), "the fixture's first frame must decode on its own");
        assert_eq!(decode(&file), Err(Error::BadFrame), "stores against components");
    }

    #[test]
    fn a_file_with_no_quantization_table_is_reported_rather_than_decoded_flat() {
        // Dequantizing by a table nobody defined multiplies every coefficient
        // by zero, and the IDCT of an empty block is the level shift: a
        // perfectly uniform mid-grey rectangle, the same size as the picture
        // that should have been there, with nothing said about it.
        let mut file = vec![0xFFu8, 0xD8];
        // The Huffman tables, and deliberately no DQT.
        for (class, symbol) in [(0x00u8, 0x00u8), (0x10, 0x00)] {
            let mut body = vec![class, 1];
            body.extend_from_slice(&[0u8; 15]);
            body.push(symbol);
            file.extend_from_slice(&segment(0xC4, &body));
        }
        file.extend_from_slice(&frame_header(0xC0, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], (0, 63, 0)));
        file.push(0x00);
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(decode(&file), Err(Error::MissingTable));
    }

    #[test]
    fn an_over_subscribed_huffman_table_is_refused() {
        // Four codes of one bit where only two exist. The canonical
        // construction hands out codes that overlap, so two symbols decode from
        // the same bits and the entropy stream is read out of step with no
        // diagnostic at all — the same hole the inflate side closed when it was
        // written.
        let mut counts = [0u8; 16];
        counts[0] = 4;
        assert_eq!(Huffman::new(&counts, vec![1, 2, 3, 4]).err(), Some(Error::OverSubscribedTable));
        // Two one-bit codes is exactly complete, and an incomplete table is
        // legal: encoders emit one for an alphabet they never use.
        counts[0] = 2;
        assert!(Huffman::new(&counts, vec![1, 2]).is_ok());
        counts[0] = 1;
        assert!(Huffman::new(&counts, vec![1]).is_ok());

        // And a whole file carrying one is refused rather than mis-read.
        let mut file = vec![0xFFu8, 0xD8];
        let mut body = vec![0x00u8, 4];
        body.extend_from_slice(&[0u8; 15]);
        body.extend_from_slice(&[1, 2, 3, 4]);
        file.extend_from_slice(&segment(0xC4, &body));
        file.extend_from_slice(&frame_header(0xC0, 8, 8, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], (0, 63, 0)));
        file.extend_from_slice(&[0x00, 0xFF, 0xD9]);
        assert_eq!(decode(&file), Err(Error::OverSubscribedTable));
    }

    #[test]
    fn two_hundred_progressive_scans_over_one_frame_are_refused() {
        // A progressive AC scan has no length bound of its own -- an
        // end-of-band run codes sixteen thousand empty blocks in two bytes,
        // legitimately -- so a small file can declare scan after scan over a
        // large frame and make the decoder walk the whole grid each time. The
        // cost is linear in the *file*, which is an amplification bug rather
        // than a slow decode.
        //
        // 2048 square is 65536 blocks, so thirty-two passes is the allowance
        // and forty scans must be refused.
        let mut file = vec![0xFFu8, 0xD8];
        // The AC table's single one-bit code is EOB14: this block and 2^14 - 1
        // more are empty from here, which is four symbols to a whole frame.
        file.extend_from_slice(&tables(0x00, 0xE0));
        file.extend_from_slice(&frame_header(0xC2, 2048, 2048, &[(1, 0x11, 0)]));
        for _ in 0..40 {
            file.extend_from_slice(&scan_header(&[1], (1, 63, 0)));
            // Four EOB14 symbols: a selecting bit and fourteen extra bits each,
            // sixty bits in all, with room to spare.
            file.extend_from_slice(&[0u8; 10]);
        }
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert!(file.len() < 2048, "the whole point is that the file is small: {}", file.len());
        // `err()` rather than the whole result: a failure here would
        // otherwise print four megapixels of grey.
        assert_eq!(decode(&file).err(), Some(Error::TooManyScans));

        // A file that stays inside the allowance still decodes, so the bound is
        // not simply "progressive files with several scans are refused".
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&tables(0x00, 0xE0));
        file.extend_from_slice(&frame_header(0xC2, 256, 256, &[(1, 0x11, 0)]));
        file.extend_from_slice(&scan_header(&[1], (0, 0, 0)));
        file.extend_from_slice(&[0u8; 256]);
        for _ in 0..8 {
            file.extend_from_slice(&scan_header(&[1], (1, 63, 0)));
            file.extend_from_slice(&[0u8; 10]);
        }
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert!(decode(&file).is_ok(), "{:?}", decode(&file).err());
    }

    #[test]
    fn probe_refuses_the_dimensions_decode_would_refuse() {
        // A probe's answer goes straight into layout as an aspect ratio, and
        // zero divides. `png::probe` has always refused this; this one reported
        // a perfectly confident 0x0.
        let zero = frame_header(0xC0, 0, 0, &[(1, 0x11, 0)]);
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&zero);
        assert_eq!(probe(&file), Err(Error::BadDimensions(0, 0)));

        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&frame_header(0xC0, 8, 0, &[(1, 0x11, 0)]));
        assert_eq!(probe(&file), Err(Error::BadDimensions(8, 0)));

        // And a real header still probes.
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&frame_header(0xC0, 640, 480, &[(1, 0x11, 0)]));
        assert_eq!(probe(&file).map(|i| (i.width, i.height)), Ok((640, 480)));
    }

    #[test]
    fn hostile_files_are_reported_rather_than_panicking() {
        // §34. Every one of these is a diagnostic, not a crash, and the dev
        // profile has overflow checks on, so an unchecked shift or multiply
        // would show up here.
        let good = jpeg(8, 8, &[(1, 1, 1), (2, 1, 1), (3, 1, 1)], &[&[0x00]]);
        for cut in 0..good.len() {
            let _ = decode(&good[..cut]);
        }
        for at in 0..good.len() {
            for byte in [0x00u8, 0x01, 0x7F, 0xFF] {
                let mut broken = good.clone();
                broken[at] = byte;
                let _ = decode(&broken);
            }
        }
    }

    #[test]
    fn an_unstuffed_ff_ends_the_scan() {
        // FF followed by anything but 00 is a marker, not data.
        let data = [0xFFu8, 0xD9];
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.bit(), Err(Error::UnexpectedEnd));
    }
}
