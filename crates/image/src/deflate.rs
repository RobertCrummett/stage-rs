//! A DEFLATE compressor.
//!
//! Written because the PNG encoder emitted stored blocks: a golden reference of
//! a mostly-black slide cost half a megabyte, and eight of them cost four. PDF
//! export needs the same thing (§56), so it belongs here rather than in either
//! caller.
//!
//! # Fixed Huffman codes, not dynamic
//!
//! DEFLATE offers three block types: stored, fixed-Huffman, and dynamic-Huffman
//! with the code lengths written into the stream. Dynamic wins by perhaps a
//! tenth on large inputs, and costs a frequency pass, a package-merge or
//! similar length-limited code construction, and the code-length alphabet's own
//! run-length encoding — several hundred lines whose bugs are silent and only
//! appear on inputs with unusual symbol distributions.
//!
//! Fixed codes cost none of that and already turn the half-megabyte reference
//! into a few kilobytes, because what dominates flat artwork is the *match*
//! encoding, not the entropy coding. If a later measurement shows dynamic codes
//! are worth it, they slot in behind the same interface.
//!
//! # Correctness before ratio
//!
//! The output is checked by round-tripping through this project's own inflater
//! on every test, including on inputs designed to hit the boundaries: matches at
//! the maximum length and distance, runs longer than the window, and data that
//! compresses to nothing.

/// How far back a match may refer. The format's maximum.
const WINDOW: usize = 32_768;
/// The longest match the format can encode.
const MAX_MATCH: usize = 258;
/// The shortest match worth encoding: two bytes cost more as a match than as
/// literals.
const MIN_MATCH: usize = 3;
/// How many candidates to try per position.
///
/// The chain is ordered nearest-first and a nearer match encodes in fewer bits,
/// so stopping early costs little. Sixteen is where the ratio stops improving
/// measurably on slide-sized artwork.
const MAX_CHAIN: usize = 16;

/// Compresses data into a zlib stream.
///
/// The wrapper PNG and PDF both expect: a two-byte header, the DEFLATE data,
/// and an Adler-32 of the input.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 4 + 64);
    // CMF: deflate, 32K window. FLG chosen so CMF*256 + FLG is a multiple of 31.
    out.push(0x78);
    out.push(0x9C);
    out.extend_from_slice(&deflate(data));
    out.extend_from_slice(&crate::adler32(data).to_be_bytes());
    out
}

/// Compresses data into a raw DEFLATE stream.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut bits = BitWriter::new();
    // One final block with fixed Huffman codes.
    bits.write(1, 1); // BFINAL
    bits.write(1, 2); // BTYPE = 01, fixed
    compress(data, &mut bits);
    bits.write_symbol(256, fixed_literal_code); // end of block
    bits.finish()
}

/// Finds matches and writes them as symbols.
fn compress(data: &[u8], bits: &mut BitWriter) {
    // A hash of three bytes to the most recent position starting with them,
    // and a chain from each position to the previous one with the same hash.
    // `u32::MAX` is "none", which no position this encoder indexes can be.
    //
    // `u32` rather than `usize` because there is one chain entry per *input
    // byte*: a golden reference of a 1920x1080 slide is eight megabytes of RGBA,
    // so the chain was sixty-four megabytes of pointer-width integers to hold
    // offsets that never exceed four gibibytes. Halved, for nothing.
    const NONE: u32 = u32::MAX;
    let mut head = vec![NONE; 1 << 15];
    let mut prev = vec![NONE; data.len().max(1)];

    let mut at = 0usize;
    while at < data.len() {
        let (mut length, mut distance) = (0usize, 0usize);

        if at + MIN_MATCH <= data.len() {
            let key = hash(&data[at..at + MIN_MATCH]);
            let mut candidate = head[key];
            let limit = at.saturating_sub(WINDOW);
            let mut tries = 0;

            while candidate != NONE && candidate as usize >= limit && tries < MAX_CHAIN {
                let possible = match_length(data, candidate as usize, at);
                if possible > length {
                    length = possible;
                    distance = at - candidate as usize;
                    // The format cannot encode more, so nothing better exists.
                    if length >= MAX_MATCH {
                        break;
                    }
                }
                candidate = prev[candidate as usize];
                tries += 1;
            }
        }

        if length >= MIN_MATCH {
            write_match(bits, length, distance);
            // Every position the match covers still has to enter the table, or
            // later matches cannot refer into it.
            for offset in 0..length {
                insert(data, at + offset, &mut head, &mut prev);
            }
            at += length;
        } else {
            bits.write_symbol(u16::from(data[at]), fixed_literal_code);
            insert(data, at, &mut head, &mut prev);
            at += 1;
        }
    }
}

/// Records a position in the hash chain.
///
/// A position at or past `u32::MAX` is simply not indexed: it would collide
/// with the "none" marker, and a four-gibibyte buffer is far past anything this
/// encoder is handed. The tail of such a buffer is still emitted correctly, as
/// literals, which is larger rather than wrong.
fn insert(data: &[u8], at: usize, head: &mut [u32], prev: &mut [u32]) {
    if at + MIN_MATCH > data.len() || at >= u32::MAX as usize {
        return;
    }
    let key = hash(&data[at..at + MIN_MATCH]);
    prev[at] = head[key];
    head[key] = at as u32;
}

/// Hashes three bytes into the table's index space.
fn hash(bytes: &[u8]) -> usize {
    let v = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
    // Knuth's multiplicative hash, taking the high bits of the product.
    ((v.wrapping_mul(2_654_435_761)) >> 17) as usize & ((1 << 15) - 1)
}

/// How many bytes match between two positions.
fn match_length(data: &[u8], from: usize, at: usize) -> usize {
    // Deliberately allowed to overlap: a match whose distance is shorter than
    // its length repeats, which is how a run of one byte becomes three symbols
    // rather than a thousand. The inflater copies byte by byte for exactly this
    // reason, so the encoder may rely on it.
    let max = MAX_MATCH.min(data.len() - at);
    let mut length = 0;
    while length < max && data[from + length] == data[at + length] {
        length += 1;
    }
    length
}

/// The length codes: symbol, extra bits, and the first length each covers.
const LENGTH_CODES: [(u16, u8, usize); 29] = [
    (257, 0, 3),
    (258, 0, 4),
    (259, 0, 5),
    (260, 0, 6),
    (261, 0, 7),
    (262, 0, 8),
    (263, 0, 9),
    (264, 0, 10),
    (265, 1, 11),
    (266, 1, 13),
    (267, 1, 15),
    (268, 1, 17),
    (269, 2, 19),
    (270, 2, 23),
    (271, 2, 27),
    (272, 2, 31),
    (273, 3, 35),
    (274, 3, 43),
    (275, 3, 51),
    (276, 3, 59),
    (277, 4, 67),
    (278, 4, 83),
    (279, 4, 99),
    (280, 4, 115),
    (281, 5, 131),
    (282, 5, 163),
    (283, 5, 195),
    (284, 5, 227),
    (285, 0, 258),
];

/// The distance codes: symbol, extra bits, and the first distance each covers.
const DISTANCE_CODES: [(u16, u8, usize); 30] = [
    (0, 0, 1),
    (1, 0, 2),
    (2, 0, 3),
    (3, 0, 4),
    (4, 1, 5),
    (5, 1, 7),
    (6, 2, 9),
    (7, 2, 13),
    (8, 3, 17),
    (9, 3, 25),
    (10, 4, 33),
    (11, 4, 49),
    (12, 5, 65),
    (13, 5, 97),
    (14, 6, 129),
    (15, 6, 193),
    (16, 7, 257),
    (17, 7, 385),
    (18, 8, 513),
    (19, 8, 769),
    (20, 9, 1025),
    (21, 9, 1537),
    (22, 10, 2049),
    (23, 10, 3073),
    (24, 11, 4097),
    (25, 11, 6145),
    (26, 12, 8193),
    (27, 12, 12289),
    (28, 13, 16385),
    (29, 13, 24577),
];

/// Writes a length/distance pair.
fn write_match(bits: &mut BitWriter, length: usize, distance: usize) {
    let &(symbol, extra, base) = LENGTH_CODES
        .iter()
        .rev()
        .find(|&&(_, _, base)| length >= base)
        .expect("length is at least 3");
    bits.write_symbol(symbol, fixed_literal_code);
    if extra > 0 {
        bits.write((length - base) as u32, extra);
    }

    let &(symbol, extra, base) = DISTANCE_CODES
        .iter()
        .rev()
        .find(|&&(_, _, base)| distance >= base)
        .expect("distance is at least 1");
    // Distances use a flat five-bit code in fixed blocks, written high bit
    // first like every other Huffman code.
    bits.write_reversed(u32::from(symbol), 5);
    if extra > 0 {
        bits.write((distance - base) as u32, extra);
    }
}

/// The fixed literal/length code: the bit pattern and its length.
///
/// From the format's table: 0-143 are eight bits, 144-255 nine, 256-279 seven,
/// 280-287 eight. The values are the codes themselves, written most significant
/// bit first.
fn fixed_literal_code(symbol: u16) -> (u32, u8) {
    match symbol {
        0..=143 => (0b0011_0000 + u32::from(symbol), 8),
        144..=255 => (0b1_1001_0000 + u32::from(symbol - 144), 9),
        256..=279 => (u32::from(symbol - 256), 7),
        _ => (0b1100_0000 + u32::from(symbol - 280), 8),
    }
}

/// Writes bits least-significant-first, as DEFLATE requires.
struct BitWriter {
    out: Vec<u8>,
    accumulator: u32,
    bits: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self { out: Vec::new(), accumulator: 0, bits: 0 }
    }

    /// Writes `count` bits of `value`, least significant first.
    ///
    /// This is the order DEFLATE uses for *everything except* Huffman codes,
    /// which are written the other way round. Mixing the two up produces a
    /// stream that decodes to plausible-looking rubbish rather than an error,
    /// which is why the tests round-trip rather than eyeball.
    fn write(&mut self, value: u32, count: u8) {
        self.accumulator |= (value & ((1u32 << count) - 1)) << self.bits;
        self.bits += u32::from(count);
        while self.bits >= 8 {
            self.out.push((self.accumulator & 0xFF) as u8);
            self.accumulator >>= 8;
            self.bits -= 8;
        }
    }

    /// Writes `count` bits of `value`, most significant first.
    fn write_reversed(&mut self, value: u32, count: u8) {
        for i in (0..count).rev() {
            self.write((value >> i) & 1, 1);
        }
    }

    /// Writes a Huffman symbol using the given code table.
    fn write_symbol(&mut self, symbol: u16, code: fn(u16) -> (u32, u8)) {
        let (bits, length) = code(symbol);
        self.write_reversed(bits, length);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.accumulator & 0xFF) as u8);
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adler32;
    use crate::inflate;

    /// Compresses and decompresses, asserting the data survives.
    fn round_trip(data: &[u8]) -> usize {
        let compressed = deflate(data);
        // The limit is a decompression-bomb guard, not a size hint; the data
        // is known here, so a little headroom is enough.
        let back = inflate::inflate(&compressed, data.len() + 1024)
            .unwrap_or_else(|e| panic!("{} bytes did not inflate: {e}", data.len()));
        assert_eq!(back, data, "round trip changed the data");
        compressed.len()
    }

    #[test]
    fn empty_data_round_trips() {
        assert!(round_trip(b"") > 0, "an empty stream still needs a final block");
    }

    #[test]
    fn short_data_round_trips() {
        for text in [&b"a"[..], b"ab", b"abc", b"hello"] {
            round_trip(text);
        }
    }

    #[test]
    fn a_repeated_run_compresses_hugely() {
        // The case that matters for a slide: a field of one colour. Without
        // overlapping matches this is a thousand literals.
        let data = vec![0u8; 10_000];
        let size = round_trip(&data);
        assert!(size < 100, "ten thousand zeros took {size} bytes");
    }

    #[test]
    fn repeated_text_compresses() {
        let data = b"the quick brown fox ".repeat(500);
        let size = round_trip(&data);
        assert!(size < data.len() / 10, "{size} of {}", data.len());
    }

    #[test]
    fn incompressible_data_survives_without_exploding() {
        // A cheap deterministic pseudo-random sequence. Fixed Huffman costs a
        // little on random bytes; it must not cost a lot.
        let mut state = 0x1234_5678u32;
        let data: Vec<u8> = (0..20_000)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect();
        let size = round_trip(&data);
        assert!(size < data.len() * 5 / 4, "{size} of {}", data.len());
    }

    #[test]
    fn a_match_at_the_maximum_length_round_trips() {
        // 258 is the longest encodable match and has its own code with no extra
        // bits, which is the one most likely to be written wrong.
        let mut data = b"abcdefgh".repeat(40);
        data.extend_from_slice(&b"abcdefgh".repeat(40));
        round_trip(&data);
    }

    #[test]
    fn a_match_at_the_maximum_distance_round_trips() {
        // A match 32768 back, at the edge of the window.
        let mut data = b"marker!!".to_vec();
        data.extend(std::iter::repeat_n(b'.', WINDOW - 8));
        data.extend_from_slice(b"marker!!");
        round_trip(&data);
    }

    #[test]
    fn data_longer_than_the_window_round_trips() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        round_trip(&data);
    }

    #[test]
    fn every_byte_value_round_trips() {
        // The literal code changes length at 144, which is a boundary worth
        // crossing in a test rather than in a user's file.
        let data: Vec<u8> = (0..=255u8).collect();
        round_trip(&data);
    }

    #[test]
    fn zlib_carries_a_correct_checksum() {
        let data = b"the quick brown fox".repeat(20);
        let stream = zlib(&data);
        assert_eq!(&stream[..2], &[0x78, 0x9C]);
        let checksum = u32::from_be_bytes(stream[stream.len() - 4..].try_into().expect("four"));
        assert_eq!(checksum, adler32(&data));
        // And the whole thing decodes through the project's own reader.
        assert_eq!(inflate::zlib_decompress(&stream, data.len() + 1024).expect("inflates"), data);
    }

    #[test]
    fn adler32_matches_the_specifications_example() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn hostile_lengths_round_trip() {
        // Sizes around the block and window boundaries, where an off-by-one in
        // the match search or the bit writer shows up.
        for size in [1, 2, 3, 4, 255, 256, 257, 258, 259, 32_767, 32_768, 32_769] {
            let data: Vec<u8> = (0..size).map(|i| (i % 7) as u8).collect();
            round_trip(&data);
        }
    }
}
