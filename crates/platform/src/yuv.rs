//! A decoder's own pictures, NV12, made into RGBA here rather than by the system.
//!
//! # Why this exists
//!
//! The reader used to ask Media Foundation for RGB32 and let the system convert.
//! On a 3840 x 2160 film that conversion was nearly the whole cost of a
//! picture: 36.7 ms each against 3.2 ms for the decode alone, measured on the
//! desktop this was found on, so a thirty-a-second 4K film could not keep up --
//! the picture showing fell a second behind the clock, and a pause or a play
//! seemed not to take until it caught up. This is the same conversion on every
//! core, from the plane layout the decoder hands over.
//!
//! # What NV12 is
//!
//! A plane of brightness, Y, one byte a pixel; then, usually at the same pitch, a plane
//! of colour at half the resolution each way, U and V interleaved, one pair for
//! each two-by-two block of pixels. Turning it into RGB needs two facts about
//! how it was made, which the stream says and this is given: the **matrix**
//! (which weights of red, green and blue made Y), and the **range** (whether
//! black and white are 16 and 235, as broadcast and nearly every file has it,
//! or 0 and 255).
//!
//! Each block's colour is used for all four of its pixels, which is what the
//! system's converter did: the result is within a level or two of it.

use std::num::NonZero;

/// Which weights of red and blue made the brightness plane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Matrix {
    /// Standard definition (ITU-R BT.601).
    Bt601,
    /// High definition and above (ITU-R BT.709): every HD and 4K file not
    /// saying otherwise.
    Bt709,
    /// Ultra-high definition with a wide gamut (ITU-R BT.2020).
    Bt2020,
    /// The early HD standard, SMPTE 240M.
    Smpte240,
}

impl Matrix {
    /// What a stream that does not say was made with: BT.601 up to standard
    /// definition and BT.709 above it, as the system and every player assume.
    #[must_use]
    pub fn assumed(width: u32, height: u32) -> Self {
        if width > 1024 || height > 576 { Self::Bt709 } else { Self::Bt601 }
    }

    /// The weights of red and blue in Y; green's is the rest.
    fn weights(self) -> (f64, f64) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
            Self::Smpte240 => (0.212, 0.087),
        }
    }
}

/// One NV12 picture, as the decoder's memory holds it.
#[derive(Clone, Copy, Debug)]
pub struct Nv12<'a> {
    /// The brightness plane, `pitch` bytes a row.
    pub luma: &'a [u8],
    /// The colour plane, `chroma_pitch` bytes a row, half as many rows.
    pub chroma: &'a [u8],
    /// Bytes from one row to the next, in both planes.
    pub pitch: usize,
    /// Bytes from one row of the colour plane to the next: the same as
    /// `pitch` when the planes are one block, as Media Foundation hands them
    /// over, and its own number when they are two, as a Mac's are.
    pub chroma_pitch: usize,
    /// Where the visible picture starts in the planes, in pixels.
    pub origin: (usize, usize),
    /// The visible picture's size, in pixels.
    pub size: (usize, usize),
}

/// The conversion in sixteen-bit fixed point: what one level of Y and of each
/// colour difference adds to red, green and blue.
#[derive(Clone, Copy, Debug)]
struct Coefficients {
    black: i32,
    y: i32,
    red_v: i32,
    green_u: i32,
    green_v: i32,
    blue_u: i32,
}

const ONE: f64 = 65536.0;

fn coefficients(matrix: Matrix, full_range: bool) -> Coefficients {
    let (kr, kb) = matrix.weights();
    let kg = 1.0 - kr - kb;
    // Studio range puts black at 16 and white at 235, and the colour
    // differences in 16..240; full range uses every level.
    let (y, c, black) = if full_range { (1.0, 1.0, 0) } else { (255.0 / 219.0, 255.0 / 224.0, 16) };
    let fixed = |v: f64| (v * ONE).round() as i32;
    Coefficients {
        black,
        y: fixed(y),
        red_v: fixed(c * 2.0 * (1.0 - kr)),
        green_u: fixed(c * 2.0 * kb * (1.0 - kb) / kg),
        green_v: fixed(c * 2.0 * kr * (1.0 - kr) / kg),
        blue_u: fixed(c * 2.0 * (1.0 - kb)),
    }
}

/// The picture as straight 8-bit RGBA, opaque, using up to `threads` cores.
///
/// `None` when the planes are too short for the picture they are said to
/// hold, which is a fault in whoever described them rather than something to
/// read past.
#[must_use]
pub fn to_rgba(
    picture: &Nv12<'_>,
    matrix: Matrix,
    full_range: bool,
    threads: usize,
) -> Option<Vec<u8>> {
    let mut rgba = Vec::new();
    to_rgba_into(picture, matrix, full_range, threads, &mut rgba).then_some(rgba)
}

/// [`to_rgba`] into storage that is already there: an earlier picture's,
/// which nobody is looking at any more.
///
/// A 4K picture is 33 MB, and made new for every picture it was memory the
/// system had to find, fault in page by page while the conversion first wrote
/// it, and give back when the picture was dropped -- on whichever thread
/// happened to drop it last, which was often the one that draws. Storage of
/// the right length is written over whole, every byte of it, so nothing is
/// cleared first; storage of any other length is replaced.
///
/// False, leaving `rgba` as it was, when the planes are too short for the
/// picture they are said to hold.
pub fn to_rgba_into(
    picture: &Nv12<'_>,
    matrix: Matrix,
    full_range: bool,
    threads: usize,
    rgba: &mut Vec<u8>,
) -> bool {
    to_rgba_checked(picture, matrix, full_range, threads, rgba).is_some()
}

/// Whether the planes hold the picture they are said to: every row of it, and
/// every colour pair those rows use.
#[must_use]
pub fn fits(picture: &Nv12<'_>) -> bool {
    let (width, height) = picture.size;
    let (left, top) = picture.origin;
    if width == 0 || height == 0 {
        return false;
    }
    // The last pixel of the last row, and its colour pair, must be there.
    let last_row = top + height - 1;
    let needed = || {
        let luma = last_row.checked_mul(picture.pitch)?.checked_add(left.checked_add(width)?)?;
        let chroma = (last_row / 2)
            .checked_mul(picture.chroma_pitch)?
            .checked_add((left + width - 1) / 2 * 2 + 2)?;
        Some((luma, chroma))
    };
    needed()
        .is_some_and(|(luma, chroma)| picture.luma.len() >= luma && picture.chroma.len() >= chroma)
}

fn to_rgba_checked(
    picture: &Nv12<'_>,
    matrix: Matrix,
    full_range: bool,
    threads: usize,
    rgba: &mut Vec<u8>,
) -> Option<()> {
    if !fits(picture) {
        return None;
    }
    let (width, height) = picture.size;
    let c = coefficients(matrix, full_range);
    let across = width * 4;
    let length = across.checked_mul(height)?;
    if rgba.len() != length {
        // Zeroed by the system when it is fresh memory, which is free; a
        // `resize` would write every byte twice.
        *rgba = vec![0u8; length];
    }
    let threads = threads.clamp(1, height);
    let rows_each = height.div_ceil(threads);
    std::thread::scope(|scope| {
        for (band, rows) in rgba.chunks_mut(rows_each * across).enumerate() {
            let first = band * rows_each;
            scope.spawn(move || {
                for (n, out) in rows.chunks_exact_mut(across).enumerate() {
                    convert_row(picture, &c, first + n, out);
                }
            });
        }
    });
    Some(())
}

/// The number of cores worth using: all of them, at most eight.
#[must_use]
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, NonZero::get).min(8)
}

fn convert_row(picture: &Nv12<'_>, c: &Coefficients, row: usize, out: &mut [u8]) {
    let (left, top) = picture.origin;
    let y_row = &picture.luma[(top + row) * picture.pitch..];
    let uv_row = &picture.chroma[(top + row) / 2 * picture.chroma_pitch..];
    let clamp = |v: i32| ((v + 32768) >> 16).clamp(0, 255) as u8;
    for (x, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let column = left + x;
        let luma = (i32::from(y_row[column]) - c.black) * c.y;
        let pair = column / 2 * 2;
        let u = i32::from(uv_row[pair]) - 128;
        let v = i32::from(uv_row[pair + 1]) - 128;
        pixel[0] = clamp(luma + c.red_v * v);
        pixel[1] = clamp(luma - c.green_u * u - c.green_v * v);
        pixel[2] = clamp(luma + c.blue_u * u);
        pixel[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of one colour, `width` by `height`, with a pitch wider than a
    /// row, as a decoder's memory usually is.
    fn flat(width: usize, height: usize, y: u8, u: u8, v: u8) -> (Vec<u8>, Vec<u8>, usize) {
        let pitch = width + 16;
        let luma = vec![y; pitch * height];
        let mut chroma = vec![0u8; pitch * height.div_ceil(2)];
        for pair in chroma.as_chunks_mut::<2>().0 {
            pair[0] = u;
            pair[1] = v;
        }
        (luma, chroma, pitch)
    }

    fn one(y: u8, u: u8, v: u8, matrix: Matrix, full: bool) -> [u8; 4] {
        let (luma, chroma, pitch) = flat(4, 2, y, u, v);
        let picture = Nv12 {
            luma: &luma,
            chroma: &chroma,
            pitch,
            chroma_pitch: pitch,
            origin: (0, 0),
            size: (4, 2),
        };
        let rgba = to_rgba(&picture, matrix, full, 1).expect("a picture");
        [rgba[0], rgba[1], rgba[2], rgba[3]]
    }

    fn near(got: [u8; 4], want: [u8; 3], slack: u8) -> bool {
        got[..3].iter().zip(want).all(|(g, w)| g.abs_diff(w) <= slack) && got[3] == 255
    }

    #[test]
    fn studio_black_and_white_are_black_and_white() {
        for matrix in [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020, Matrix::Smpte240] {
            assert_eq!(one(16, 128, 128, matrix, false), [0, 0, 0, 255], "{matrix:?}");
            assert_eq!(one(235, 128, 128, matrix, false), [255, 255, 255, 255], "{matrix:?}");
            assert_eq!(one(0, 128, 128, matrix, true), [0, 0, 0, 255], "{matrix:?}");
            assert_eq!(one(255, 128, 128, matrix, true), [255, 255, 255, 255], "{matrix:?}");
        }
        // And grey is grey: no colour difference adds no colour.
        let grey = one(126, 128, 128, Matrix::Bt709, false);
        assert!(grey[0] == grey[1] && grey[1] == grey[2] && grey[0].abs_diff(128) <= 1, "{grey:?}");
    }

    #[test]
    fn the_primaries_come_back_under_their_own_matrix() {
        // Studio-range YUV of pure red, green and blue, from the standards'
        // equations; each must come back within a level or two.
        let cases = [
            (Matrix::Bt709, (63, 102, 240), [255, 0, 0]),
            (Matrix::Bt709, (173, 42, 26), [0, 255, 0]),
            (Matrix::Bt709, (32, 240, 118), [0, 0, 255]),
            (Matrix::Bt601, (81, 90, 240), [255, 0, 0]),
            (Matrix::Bt601, (145, 54, 34), [0, 255, 0]),
            (Matrix::Bt601, (41, 240, 110), [0, 0, 255]),
        ];
        for (matrix, (y, u, v), want) in cases {
            let got = one(y, u, v, matrix, false);
            assert!(near(got, want, 3), "{matrix:?} {y},{u},{v} gave {got:?}, not {want:?}");
        }
        // The same red read with the wrong matrix is visibly off, or the
        // matrix would not be worth reading from the stream.
        let wrong = one(63, 102, 240, Matrix::Bt601, false);
        assert!(!near(wrong, [255, 0, 0], 3), "{wrong:?}");
    }

    #[test]
    fn a_picture_inside_padding_is_read_from_its_own_corner() {
        // A visible area that starts two pixels in and one row down, in planes
        // padded on the right: the pixels outside it must not be read.
        let (height, pitch) = (6usize, 24usize);
        let mut luma = vec![255u8; pitch * height];
        let mut chroma = vec![128u8; pitch * height.div_ceil(2)];
        for row in 1..5 {
            for column in 2..6 {
                luma[row * pitch + column] = 16 + (column as u8) * 10;
            }
        }
        // One block's colour, under the visible pixels (2..4, 0..2) and (2..4, 2..4).
        chroma[pitch + 2] = 90;
        chroma[pitch + 3] = 240;
        let picture = Nv12 {
            luma: &luma,
            chroma: &chroma,
            pitch,
            chroma_pitch: pitch,
            origin: (2, 1),
            size: (4, 4),
        };
        let rgba = to_rgba(&picture, Matrix::Bt601, false, 1).expect("a picture");
        assert_eq!(rgba.len(), 4 * 4 * 4);
        // The first visible pixel is column 2 of row 1, which shares the
        // colour of chroma row 0: grey, a quarter of the way up.
        let first = [rgba[0], rgba[1], rgba[2], rgba[3]];
        assert!(first[0] == first[1] && first[1] == first[2], "{first:?}");
        // Row 2 of the picture is source row 3, whose colour row is 1: red-ish.
        let third_row = &rgba[2 * 16..2 * 16 + 4];
        assert!(third_row[0] > third_row[2] + 50, "{third_row:?}");
    }

    #[test]
    fn every_core_draws_what_one_draws() {
        let (width, height) = (37usize, 23usize);
        let pitch = 48;
        let luma: Vec<u8> = (0..pitch * height).map(|i| (i * 7 % 251) as u8).collect();
        let chroma: Vec<u8> =
            (0..pitch * height.div_ceil(2)).map(|i| (i * 13 % 241) as u8).collect();
        let picture = Nv12 {
            luma: &luma,
            chroma: &chroma,
            pitch,
            chroma_pitch: pitch,
            origin: (3, 1),
            size: (width - 4, height - 2),
        };
        let one = to_rgba(&picture, Matrix::Bt709, false, 1);
        for threads in [2, 3, 8, 64] {
            assert_eq!(to_rgba(&picture, Matrix::Bt709, false, threads), one, "{threads} threads");
        }
    }

    #[test]
    fn a_picture_written_over_an_earlier_one_is_the_picture_made_new() {
        // Storage of the right length is written over without being cleared,
        // so every byte of it has to be the new picture's.
        let (width, height) = (37usize, 23usize);
        let pitch = 48;
        let luma: Vec<u8> = (0..pitch * height).map(|i| (i * 7 % 251) as u8).collect();
        let chroma: Vec<u8> =
            (0..pitch * height.div_ceil(2)).map(|i| (i * 13 % 241) as u8).collect();
        let picture = Nv12 {
            luma: &luma,
            chroma: &chroma,
            pitch,
            chroma_pitch: pitch,
            origin: (0, 0),
            size: (width, height),
        };
        let made = to_rgba(&picture, Matrix::Bt709, false, 3).expect("a picture");
        let mut storage = vec![0x5Au8; made.len()];
        assert!(to_rgba_into(&picture, Matrix::Bt709, false, 3, &mut storage));
        assert_eq!(storage, made);
        // And storage of another length is replaced, not read past or kept.
        let mut short = vec![1u8; 10];
        assert!(to_rgba_into(&picture, Matrix::Bt709, false, 3, &mut short));
        assert_eq!(short, made);
    }

    #[test]
    fn planes_too_short_are_refused_rather_than_read_past() {
        let (luma, chroma, pitch) = flat(8, 4, 100, 128, 128);
        let picture = Nv12 {
            luma: &luma[..pitch * 3],
            chroma: &chroma,
            pitch,
            chroma_pitch: pitch,
            origin: (0, 0),
            size: (8, 4),
        };
        assert!(to_rgba(&picture, Matrix::Bt709, false, 2).is_none());
        let picture = Nv12 {
            luma: &luma,
            chroma: &chroma[..pitch],
            pitch,
            chroma_pitch: pitch,
            origin: (0, 0),
            size: (8, 4),
        };
        assert!(to_rgba(&picture, Matrix::Bt709, false, 2).is_none());
    }

    #[test]
    fn the_assumed_matrix_follows_the_picture_size() {
        assert_eq!(Matrix::assumed(720, 576), Matrix::Bt601);
        assert_eq!(Matrix::assumed(1920, 1080), Matrix::Bt709);
        assert_eq!(Matrix::assumed(3840, 2160), Matrix::Bt709);
    }
}
