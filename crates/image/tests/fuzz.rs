//! Decoders against files nobody would export.
//!
//! §34 asks that a malformed asset produce a diagnostic rather than a crash,
//! and the unit tests in each decoder check that for the cases somebody thought
//! of. This checks it for cases nobody thought of: files assembled from parts,
//! in orders and combinations a real encoder never writes, and bytes drawn from
//! a seeded generator.
//!
//! The claim is deliberately weak and therefore total: **every input returns**.
//! Not "returns the right error" — for most of these there is no right error,
//! and asserting one would be asserting today's control flow. A panic, an
//! overflow in a checked build, an unbounded allocation or a stack overflow
//! fails; anything that comes back, `Ok` or `Err`, passes. Where an input *does*
//! have one right answer, it is asserted beside the general case.
//!
//! # Why it is not a fuzzer
//!
//! No dependency, no corpus directory, no non-determinism (ADR-0001). A
//! sixty-four-bit linear congruential generator with a fixed seed produces the
//! same bytes on every machine and every run, so a failure here is reproducible
//! from the test name alone. A real fuzzer explores more; this runs on every
//! commit in a tenth of a second, which is the property that matters for a
//! check nobody remembers to do by hand.
//!
//! # Why the bounded stack
//!
//! A test harness thread has room for recursion a presentation does not. Each
//! body below runs on a thread with two megabytes, which is what an ordinary
//! thread gets — so a decoder that recurses per input byte fails here rather
//! than in front of an audience.

use stage_image::{inflate, jpeg, png};

/// Runs a body on a thread with an ordinary stack rather than a test harness's.
fn bounded(name: &str, body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name(name.to_string())
        .stack_size(2 << 20)
        .spawn(body)
        .expect("a thread")
        .join()
        .unwrap_or_else(|_| panic!("{name} did not survive its own inputs"));
}

/// A 64-bit linear congruential generator.
///
/// Knuth's constants. Deterministic across machines and runs, which is the
/// whole point: a corpus that differs per run reports failures nobody can
/// reproduce.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u32 {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        // The high bits, because the low ones of an LCG have short periods.
        (self.0 >> 33) as u32
    }

    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n.max(1)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

// ---------------------------------------------------------------------------
// JPEG: files assembled from a pool of marker segments
// ---------------------------------------------------------------------------

/// A marker segment: `FF`, the marker, its length, its body.
fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn quantization(precision: u8, index: u8) -> Vec<u8> {
    let mut body = vec![(precision << 4) | index];
    if precision == 0 {
        body.extend_from_slice(&[1u8; 64]);
    } else {
        body.extend_from_slice(&[0u8, 1].repeat(64));
    }
    segment(0xDB, &body)
}

/// A Huffman table holding one one-bit code carrying `symbol`.
fn huffman(class: u8, index: u8, symbol: u8) -> Vec<u8> {
    let mut body = vec![(class << 4) | index, 1];
    body.extend_from_slice(&[0u8; 15]);
    body.push(symbol);
    segment(0xC4, &body)
}

fn frame(marker: u8, precision: u8, w: u16, h: u16, components: &[(u8, u8, u8)]) -> Vec<u8> {
    let mut body = vec![precision];
    body.extend_from_slice(&h.to_be_bytes());
    body.extend_from_slice(&w.to_be_bytes());
    body.push(components.len() as u8);
    for &(id, hv, tq) in components {
        body.extend_from_slice(&[id, hv, tq]);
    }
    segment(marker, &body)
}

fn scan(ids: &[u8], band: (u8, u8, u8), entropy: &[u8]) -> Vec<u8> {
    let mut body = vec![ids.len() as u8];
    for &id in ids {
        body.extend_from_slice(&[id, 0x00]);
    }
    body.extend_from_slice(&[band.0, band.1, band.2]);
    let mut out = segment(0xDA, &body);
    out.extend_from_slice(entropy);
    out
}

/// Every marker segment the pool draws from.
///
/// The sampling factors are the ones real files use and the ones they do not:
/// 4:4:4, 4:2:0, 4:1:1 (four across), 4:4:0 (two down), and an odd 3x1 that no
/// encoder writes and nothing in the format forbids. Twelve-bit precision and
/// arithmetic coding are in here because they must be *refused*, which is a
/// different thing from crashing on them.
fn jpeg_segment_pool() -> Vec<Vec<u8>> {
    let mut pool = vec![
        quantization(0, 0),
        quantization(1, 1),
        quantization(0, 3),
        huffman(0, 0, 0x00),
        huffman(1, 0, 0x00),
        huffman(0, 1, 0x04),
        huffman(1, 1, 0xE0),
        // Restart interval, and one of zero, which means none.
        segment(0xDD, &[0x00, 0x01]),
        segment(0xDD, &[0x00, 0x00]),
        // Application segments and a comment: skipped, whatever is in them.
        segment(0xE0, b"JFIF\0\x01\x01\x01\x00\x48\x00\x48\x00\x00"),
        segment(0xE1, b"Exif\0\0nonsense"),
        segment(0xFE, b"a comment"),
        // Number of lines, which arrives after a scan in a file whose height
        // the encoder did not know in advance.
        segment(0xDC, &[0x00, 0x08]),
        // End of image, in the middle of things.
        vec![0xFF, 0xD9],
        // A restart marker outside any scan.
        vec![0xFF, 0xD0],
    ];
    for marker in [0xC0u8, 0xC1, 0xC2, 0xC9] {
        for precision in [8u8, 12] {
            pool.push(frame(marker, precision, 8, 8, &[(1, 0x11, 0)]));
            pool.push(frame(
                marker,
                precision,
                16,
                16,
                &[(1, 0x22, 0), (2, 0x11, 1), (3, 0x11, 1)],
            ));
            pool.push(frame(
                marker,
                precision,
                16,
                16,
                &[(1, 0x41, 0), (2, 0x11, 1), (3, 0x11, 1)],
            ));
            pool.push(frame(
                marker,
                precision,
                16,
                16,
                &[(1, 0x12, 0), (2, 0x11, 1), (3, 0x11, 1)],
            ));
            pool.push(frame(
                marker,
                precision,
                16,
                16,
                &[(1, 0x31, 0), (2, 0x11, 1), (3, 0x11, 1)],
            ));
        }
    }
    let entropy: &[u8] = &[0x00, 0xFF, 0x00, 0x00];
    let restarts: &[u8] = &[0x00, 0xFF, 0xD0, 0x00, 0xFF, 0xD1, 0x00];
    pool.push(scan(&[1], (0, 63, 0), entropy));
    pool.push(scan(&[1, 2, 3], (0, 63, 0), entropy));
    pool.push(scan(&[1], (0, 0, 0), entropy));
    pool.push(scan(&[1], (1, 63, 0), entropy));
    pool.push(scan(&[1], (1, 63, 1), &[0x00, 0x00]));
    pool.push(scan(&[1, 2, 3], (0, 63, 0), restarts));
    pool.push(scan(&[9], (0, 63, 0), entropy));
    pool
}

/// A file that decodes, of one of four shapes, as a list of segments.
///
/// Greyscale and colour, sequential and progressive, with and without restart
/// intervals — so a mutation of one has somewhere interesting to land.
fn working_jpeg(which: usize) -> Vec<Vec<u8>> {
    let dc = huffman(0, 0, 0x00);
    let ac = huffman(1, 0, 0x00);
    match which % 4 {
        0 => vec![
            quantization(0, 0),
            dc,
            ac,
            frame(0xC0, 8, 8, 8, &[(1, 0x11, 0)]),
            scan(&[1], (0, 63, 0), &[0x00]),
        ],
        1 => vec![
            quantization(0, 0),
            dc,
            ac,
            frame(0xC0, 8, 16, 16, &[(1, 0x22, 0), (2, 0x11, 0), (3, 0x11, 0)]),
            scan(&[1, 2, 3], (0, 63, 0), &[0x00, 0x00, 0x00, 0x00]),
        ],
        2 => vec![
            quantization(0, 0),
            dc,
            ac,
            segment(0xDD, &[0x00, 0x01]),
            frame(0xC0, 8, 16, 16, &[(1, 0x11, 0)]),
            scan(&[1], (0, 63, 0), &[0x00, 0xFF, 0xD0, 0x00, 0xFF, 0xD1, 0x00, 0xFF, 0xD2, 0x00]),
        ],
        _ => vec![
            quantization(0, 0),
            dc,
            ac,
            frame(0xC2, 8, 8, 8, &[(1, 0x11, 0)]),
            scan(&[1], (0, 0, 0), &[0x00]),
            scan(&[1], (1, 63, 0), &[0x00]),
        ],
    }
}

#[test]
fn jpeg_survives_every_order_of_the_segments_a_file_is_made_of() {
    bounded("jpeg-structural", || {
        let pool = jpeg_segment_pool();
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0001);
        let (mut decoded, mut probed) = (0usize, 0usize);
        for _ in 0..4000 {
            // Mutations of a file that works, rather than segments drawn from
            // nothing: a decoder is hard to reach past its first refusal, and a
            // corpus that never assembles a readable file exercises the first
            // few hundred bytes of it and nothing else.
            let mut segments = working_jpeg(rng.below(4));
            for _ in 0..rng.below(4) {
                match rng.below(4) {
                    0 if segments.len() > 1 => {
                        // Swap two: a scan before its frame, a table after the
                        // scan that needed it.
                        let (a, b) = (rng.below(segments.len()), rng.below(segments.len()));
                        segments.swap(a, b);
                    }
                    1 if !segments.is_empty() => {
                        // Duplicate one: two frame headers, two scans over one
                        // frame, a table redefined mid-file.
                        let at = rng.below(segments.len());
                        segments.insert(at, segments[at].clone());
                    }
                    2 if !segments.is_empty() => {
                        let at = rng.below(segments.len());
                        segments.remove(at);
                    }
                    _ => {
                        let at = rng.below(segments.len() + 1);
                        let which = rng.below(pool.len());
                        segments.insert(at, pool[which].clone());
                    }
                }
            }
            let mut file = vec![0xFFu8, 0xD8];
            for part in &segments {
                file.extend_from_slice(part);
            }
            if rng.below(2) == 0 {
                file.extend_from_slice(&[0xFF, 0xD9]);
            }
            // The assertion is that this line is reached.
            decoded += usize::from(jpeg::decode(&file).is_ok());
            probed += usize::from(jpeg::probe(&file).is_ok());
        }
        // A corpus that never once assembles a decodable file would pass the
        // test above while exercising only the first few hundred bytes of the
        // decoder. These counts are what the seed produces; they are floors,
        // not equalities, so a change to the pool does not have to be a change
        // to the test.
        assert!(decoded > 100, "only {decoded} of the generated files decoded");
        assert!(probed > 1000, "only {probed} of the generated files probed");
    });
}

#[test]
fn jpeg_survives_every_truncation_of_every_file_it_is_given() {
    bounded("jpeg-truncation", || {
        let pool = jpeg_segment_pool();
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0002);
        for _ in 0..300 {
            let mut file = vec![0xFFu8, 0xD8];
            for _ in 0..1 + rng.below(4) {
                file.extend_from_slice(&pool[rng.below(pool.len())]);
            }
            file.extend_from_slice(&[0xFF, 0xD9]);
            for cut in 0..file.len() {
                let _ = jpeg::decode(&file[..cut]);
            }
        }

        // And a file cut before its first scan has nothing to report *but* an
        // error: the decoder keeps what a complete scan produced, which is why
        // this is asserted here and not over the cuts above.
        let mut file = vec![0xFFu8, 0xD8];
        file.extend_from_slice(&quantization(0, 0));
        file.extend_from_slice(&huffman(0, 0, 0x00));
        file.extend_from_slice(&huffman(1, 0, 0x00));
        file.extend_from_slice(&frame(0xC0, 8, 8, 8, &[(1, 0x11, 0)]));
        let before_the_scan = file.len();
        file.extend_from_slice(&scan(&[1], (0, 63, 0), &[0x00]));
        file.extend_from_slice(&[0xFF, 0xD9]);
        assert!(jpeg::decode(&file).is_ok(), "the whole file must decode, or this proves nothing");
        for cut in 0..=before_the_scan {
            assert!(jpeg::decode(&file[..cut]).is_err(), "a cut at {cut} decoded something");
        }
    });
}

#[test]
fn jpeg_survives_a_random_corpus() {
    bounded("jpeg-random", || {
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0003);
        for _ in 0..2000 {
            let mut file = vec![0xFFu8, 0xD8];
            let n = 2 + rng.below(200);
            file.extend_from_slice(&rng.bytes(n));
            let _ = jpeg::decode(&file);
            let _ = jpeg::probe(&file);
        }
    });
}

// ---------------------------------------------------------------------------
// PNG: hand-built headers
// ---------------------------------------------------------------------------

/// PNG's CRC-32.
///
/// A second copy of what `png.rs` has, deliberately: this file builds chunks
/// from outside the crate, and a test that borrowed the implementation it is
/// checking against would agree with a wrong one.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut input = kind.to_vec();
    input.extend_from_slice(body);
    out.extend_from_slice(&crc32(&input).to_be_bytes());
}

fn ihdr(w: u32, h: u32, depth: u8, color: u8, interlace: u8) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&w.to_be_bytes());
    body.extend_from_slice(&h.to_be_bytes());
    body.extend_from_slice(&[depth, color, 0, 0, interlace]);
    body
}

fn signature() -> Vec<u8> {
    vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
}

fn channels(color: u8) -> u32 {
    match color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    }
}

/// The filtered rows a header of these dimensions implies, all zeros.
fn rows(w: u32, h: u32, depth: u8, color: u8, filter: u8) -> Vec<u8> {
    let stride =
        (u64::from(w) * u64::from(depth) * u64::from(channels(color))).div_ceil(8) as usize;
    let mut raw = Vec::new();
    for _ in 0..h {
        raw.push(filter);
        raw.extend(std::iter::repeat_n(0u8, stride));
    }
    raw
}

#[test]
fn png_survives_every_depth_and_colour_type() {
    bounded("png-headers", || {
        for color in 0u8..=7 {
            for depth in [0u8, 1, 2, 3, 4, 8, 16, 32] {
                for interlace in [0u8, 1, 7] {
                    let mut file = signature();
                    chunk(&mut file, b"IHDR", &ihdr(3, 2, depth, color, interlace));
                    chunk(&mut file, b"PLTE", &[1, 2, 3, 4, 5, 6]);
                    let raw = rows(3, 2, depth.max(1), color, 0);
                    chunk(&mut file, b"IDAT", &stage_image::deflate::zlib(&raw));
                    chunk(&mut file, b"IEND", &[]);
                    let decoded = png::decode(&file);
                    // The legal combinations must actually decode; nothing else
                    // may do anything but return.
                    let legal = match color {
                        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                        3 => matches!(depth, 1 | 2 | 4 | 8),
                        2 | 4 | 6 => matches!(depth, 8 | 16),
                        _ => false,
                    };
                    if legal && interlace == 0 {
                        assert!(
                            decoded.is_ok(),
                            "depth {depth} colour {color} should decode: {:?}",
                            decoded.err()
                        );
                    }
                    if legal && interlace != 0 {
                        assert_eq!(
                            decoded.unwrap_err(),
                            png::DecodeError::Interlaced,
                            "Adam7 is declined, not mis-read"
                        );
                    }
                }
            }
        }
    });
}

#[test]
fn png_reports_the_malformations_that_have_one_right_answer() {
    bounded("png-malformed", || {
        // A palette index past the end of the palette.
        let mut file = signature();
        chunk(&mut file, b"IHDR", &ihdr(2, 1, 8, 3, 0));
        chunk(&mut file, b"PLTE", &[1, 2, 3]);
        chunk(&mut file, b"IDAT", &stage_image::deflate::zlib(&[0u8, 0, 9]));
        chunk(&mut file, b"IEND", &[]);
        assert_eq!(png::decode(&file).unwrap_err(), png::DecodeError::BadPaletteIndex);

        // An indexed image with no palette at all.
        let mut file = signature();
        chunk(&mut file, b"IHDR", &ihdr(2, 1, 8, 3, 0));
        chunk(&mut file, b"IDAT", &stage_image::deflate::zlib(&[0u8, 0, 0]));
        chunk(&mut file, b"IEND", &[]);
        assert_eq!(png::decode(&file).unwrap_err(), png::DecodeError::MissingPalette);

        // A filter byte that names no filter. Guessing would produce a
        // plausible-looking and wrong image.
        for filter in [5u8, 6, 255] {
            let mut file = signature();
            chunk(&mut file, b"IHDR", &ihdr(2, 1, 8, 6, 0));
            chunk(&mut file, b"IDAT", &stage_image::deflate::zlib(&rows(2, 1, 8, 6, filter)));
            chunk(&mut file, b"IEND", &[]);
            assert!(png::decode(&file).is_err(), "filter {filter} should be refused");
        }

        // Zero in either dimension.
        for (w, h) in [(0u32, 1u32), (1, 0), (0, 0)] {
            let mut file = signature();
            chunk(&mut file, b"IHDR", &ihdr(w, h, 8, 6, 0));
            chunk(&mut file, b"IEND", &[]);
            assert_eq!(png::decode(&file).unwrap_err(), png::DecodeError::BadDimensions(w, h));
        }
    });
}

#[test]
fn png_survives_the_chunk_orders_a_file_should_not_have() {
    bounded("png-chunks", || {
        let good = stage_image::deflate::zlib(&rows(2, 2, 8, 6, 0));

        // A tRNS of every length, including the ones that mean nothing for the
        // colour type they sit beside.
        for color in [0u8, 2, 3, 4, 6] {
            for length in 0..8usize {
                let mut file = signature();
                chunk(&mut file, b"IHDR", &ihdr(2, 2, 8, color, 0));
                chunk(&mut file, b"PLTE", &[1, 2, 3, 4, 5, 6]);
                chunk(&mut file, b"tRNS", &vec![0x80u8; length]);
                chunk(&mut file, b"IDAT", &stage_image::deflate::zlib(&rows(2, 2, 8, color, 0)));
                chunk(&mut file, b"IEND", &[]);
                let _ = png::decode(&file);
            }
        }

        // Two headers, disagreeing; a header after the pixels; pixels with no
        // header; an interlaced image so small that most of Adam7's passes are
        // empty; chunks after the end.
        let mut two = signature();
        chunk(&mut two, b"IHDR", &ihdr(2, 2, 8, 6, 0));
        chunk(&mut two, b"IHDR", &ihdr(64, 64, 16, 2, 0));
        chunk(&mut two, b"IDAT", &good);
        chunk(&mut two, b"IEND", &[]);

        let mut after = signature();
        chunk(&mut after, b"IDAT", &good);
        chunk(&mut after, b"IHDR", &ihdr(2, 2, 8, 6, 0));
        chunk(&mut after, b"IEND", &[]);

        let mut headless = signature();
        chunk(&mut headless, b"IDAT", &good);
        chunk(&mut headless, b"IEND", &[]);

        let mut trailing = signature();
        chunk(&mut trailing, b"IHDR", &ihdr(2, 2, 8, 6, 0));
        chunk(&mut trailing, b"IDAT", &good);
        chunk(&mut trailing, b"IEND", &[]);
        chunk(&mut trailing, b"IDAT", &good);

        let mut tiny = signature();
        chunk(&mut tiny, b"IHDR", &ihdr(1, 1, 8, 6, 1));
        chunk(&mut tiny, b"IDAT", &stage_image::deflate::zlib(&rows(1, 1, 8, 6, 0)));
        chunk(&mut tiny, b"IEND", &[]);

        for file in [&two, &after, &headless, &trailing, &tiny] {
            let _ = png::decode(file);
            let _ = png::probe(file);
        }
        assert_eq!(png::decode(&headless).unwrap_err(), png::DecodeError::BadHeader);
        assert_eq!(png::decode(&tiny).unwrap_err(), png::DecodeError::Interlaced);
    });
}

#[test]
fn png_survives_a_random_corpus() {
    bounded("png-random", || {
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0011);
        for _ in 0..2000 {
            // Behind a real signature, so the bytes reach the chunk walker
            // rather than bouncing off the first comparison.
            let mut file = signature();
            let n = 8 + rng.below(120);
            file.extend_from_slice(&rng.bytes(n));
            let _ = png::decode(&file);
            let _ = png::probe(&file);
        }

        // And the same corpus grafted onto a real header, so it lands in the
        // inflate and unfilter paths instead of the chunk walker.
        for _ in 0..2000 {
            let mut file = signature();
            chunk(&mut file, b"IHDR", &ihdr(4, 4, 8, 6, 0));
            let n = 4 + rng.below(80);
            chunk(&mut file, b"IDAT", &rng.bytes(n));
            chunk(&mut file, b"IEND", &[]);
            let _ = png::decode(&file);
        }
    });
}

// ---------------------------------------------------------------------------
// inflate: bit streams built by hand
// ---------------------------------------------------------------------------

const LIMIT: usize = 4 * 1024 * 1024;

/// Writes a DEFLATE bit stream: values least-significant-bit first, Huffman
/// codes most-significant-bit first, which is the pair of conventions RFC 1951
/// uses and the usual place to get it backwards.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    partial: u8,
    filled: u32,
}

impl Bits {
    fn bit(&mut self, value: u32) {
        self.partial |= ((value & 1) as u8) << self.filled;
        self.filled += 1;
        if self.filled == 8 {
            self.bytes.push(self.partial);
            self.partial = 0;
            self.filled = 0;
        }
    }

    /// `n` bits of `value`, least significant first: how the format writes a
    /// field.
    fn field(&mut self, value: u32, n: u32) {
        for i in 0..n {
            self.bit(value >> i);
        }
    }

    /// `n` bits of `value`, most significant first: how the format writes a
    /// Huffman code.
    fn code(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            self.bit(value >> i);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            self.bytes.push(self.partial);
        }
        self.bytes
    }
}

/// The order a dynamic block writes its code-length code lengths in.
const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Opens a dynamic block and writes its code-length alphabet.
fn dynamic_header(bits: &mut Bits, hlit: usize, hdist: usize, code_lengths: &[u8; 19]) {
    bits.bit(1); // final
    bits.field(2, 2); // dynamic
    bits.field((hlit - 257) as u32, 5);
    bits.field((hdist - 1) as u32, 5);
    bits.field(19 - 4, 4);
    for &slot in &CODE_LENGTH_ORDER {
        bits.field(u32::from(code_lengths[slot]), 3);
    }
}

#[test]
fn inflate_reports_the_malformed_trees_that_have_one_right_answer() {
    bounded("inflate-trees", || {
        // A code-length alphabet with four one-bit codes, where two exist.
        let mut lengths = [0u8; 19];
        for slot in [0usize, 1, 2, 3] {
            lengths[slot] = 1;
        }
        let mut bits = Bits::default();
        dynamic_header(&mut bits, 257, 1, &lengths);
        assert_eq!(
            inflate::inflate(&bits.finish(), LIMIT),
            Err(inflate::Error::InvalidCodeLengths),
            "an over-subscribed code-length tree"
        );

        // A distance symbol the format reserves. Thirty-two distance codes are
        // representable and only thirty are defined, so a file may name one
        // that means nothing; `DIST_BASE[30]` would be off the end of the
        // table.
        let mut lengths = [0u8; 19];
        lengths[0] = 1; // "a length of zero"
        lengths[5] = 1; // "a length of five"
        let mut bits = Bits::default();
        dynamic_header(&mut bits, 258, 32, &lengths);
        // Literal lengths: five bits each for symbols 0, 256 and 257, nothing
        // for the rest.
        for symbol in 0..258 {
            bits.code(u32::from(matches!(symbol, 0 | 256 | 257)), 1);
        }
        // Every distance code is five bits, so all thirty-two are reachable.
        for _ in 0..32 {
            bits.code(1, 1);
        }
        // Canonical codes over three five-bit literals: 0 -> 00000,
        // 256 -> 00001, 257 -> 00010.
        bits.code(0b00000, 5); // a literal, so the output is not empty
        bits.code(0b00010, 5); // length symbol 257: four bytes
        bits.code(31, 5); // distance symbol 31, which does not exist
        assert_eq!(
            inflate::inflate(&bits.finish(), LIMIT),
            Err(inflate::Error::InvalidCode),
            "a reserved distance symbol"
        );

        // A stored block whose length and complement disagree, and one that
        // claims more bytes than the file holds.
        assert_eq!(
            inflate::inflate(&[0x01, 0x04, 0x00, 0x00, 0x00, b'a', b'b', b'c', b'd'], LIMIT),
            Err(inflate::Error::StoredLengthMismatch)
        );
        assert_eq!(
            inflate::inflate(&[0x01, 0x40, 0x00, 0xBF, 0xFF, b'a'], LIMIT),
            Err(inflate::Error::UnexpectedEnd)
        );
    });
}

#[test]
fn inflate_survives_the_extremes_of_every_field_a_block_header_has() {
    bounded("inflate-fields", || {
        // HLIT, HDIST and HCLEN at both ends of their ranges, with a
        // code-length alphabet drawn from a generator: most of these describe
        // trees that cannot exist, which is the point.
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0021);
        for hlit in [257usize, 258, 287, 288] {
            for hdist in [1usize, 2, 30, 31, 32] {
                for hclen in [4usize, 5, 18, 19] {
                    for _ in 0..8 {
                        let mut bits = Bits::default();
                        bits.bit(1);
                        bits.field(2, 2);
                        bits.field((hlit - 257) as u32, 5);
                        bits.field((hdist - 1) as u32, 5);
                        bits.field((hclen - 4) as u32, 4);
                        for _ in 0..hclen {
                            bits.field(rng.next() % 8, 3);
                        }
                        let mut stream = bits.finish();
                        stream.extend_from_slice(&rng.bytes(32));
                        let _ = inflate::inflate(&stream, LIMIT);
                    }
                }
            }
        }
    });
}

#[test]
fn inflate_survives_a_random_corpus() {
    bounded("inflate-random", || {
        let mut rng = Lcg::new(0x5EED_1234_ABCD_0022);
        for _ in 0..4000 {
            let n = 1 + rng.below(120);
            let bytes = rng.bytes(n);
            let _ = inflate::inflate(&bytes, LIMIT);
            let _ = inflate::zlib_decompress(&bytes, LIMIT);
        }
        // And behind a valid zlib header, so the bytes reach the block reader
        // rather than being turned away by the check value.
        for _ in 0..4000 {
            let mut stream = vec![0x78u8, 0x01];
            let n = 1 + rng.below(120);
            stream.extend_from_slice(&rng.bytes(n));
            let _ = inflate::zlib_decompress(&stream, LIMIT);
        }
    });
}
