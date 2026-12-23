//! DEFLATE decompression (RFC 1951) and zlib framing (RFC 1950).
//!
//! Hand-written under ADR-0001. PNG cannot be decoded without it, and PNG is
//! required by both `#image(...)` and by the base64 `<image>` payloads inside
//! the reference SVG assets (ADR-0007).
//!
//! # Implementation note
//!
//! Huffman decoding walks the code one bit at a time, comparing against the
//! canonical code counts per length — the approach used by zlib's own reference
//! decoder, `puff`. A table-driven decoder is several times faster, but this
//! version is short enough to read and verify against the RFC in one sitting,
//! and decompression is not the bottleneck: decoding a 100-megapixel PNG is
//! dominated by unfiltering and colour conversion, not by the entropy stage.
//!
//! Every failure is an [`Error`], never a panic — a corrupt asset must produce
//! a diagnostic naming the file, not take the presentation down (§34).

use std::fmt;

/// Why decompression failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The stream ended in the middle of a symbol.
    UnexpectedEnd,
    /// A block header named a reserved block type.
    InvalidBlockType,
    /// A stored block's length and its complement disagreed.
    StoredLengthMismatch,
    /// A Huffman code was not present in the tree.
    InvalidCode,
    /// A back-reference pointed before the start of the output.
    DistanceTooFar,
    /// The code-length sequence was malformed.
    InvalidCodeLengths,
    /// The zlib header was not deflate, or failed its check value.
    InvalidZlibHeader,
    /// The Adler-32 checksum did not match the decompressed data.
    ChecksumMismatch,
    /// The stream expanded beyond the caller's limit.
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::UnexpectedEnd => "compressed stream ended unexpectedly",
            Self::InvalidBlockType => "reserved deflate block type",
            Self::StoredLengthMismatch => "stored block length mismatch",
            Self::InvalidCode => "invalid huffman code",
            Self::DistanceTooFar => "back-reference points before the output",
            Self::InvalidCodeLengths => "malformed code length sequence",
            Self::InvalidZlibHeader => "invalid zlib header",
            Self::ChecksumMismatch => "adler-32 checksum mismatch",
            Self::TooLarge => "decompressed data exceeded the size limit",
        };
        f.write_str(s)
    }
}

impl std::error::Error for Error {}

/// Reads bits least-significant-first, as DEFLATE specifies.
struct BitReader<'a> {
    data: &'a [u8],
    /// Index of the next unread byte.
    pos: usize,
    /// Bits pulled from `data` but not yet consumed.
    buffer: u32,
    /// How many bits in `buffer` are valid.
    count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, buffer: 0, count: 0 }
    }

    /// Reads `n` bits (at most 16).
    fn bits(&mut self, n: u32) -> Result<u32, Error> {
        while self.count < n {
            let byte = *self.data.get(self.pos).ok_or(Error::UnexpectedEnd)?;
            self.pos += 1;
            self.buffer |= u32::from(byte) << self.count;
            self.count += 8;
        }
        let value = self.buffer & ((1u32 << n) - 1);
        self.buffer >>= n;
        self.count -= n;
        Ok(value)
    }

    /// Reads a single bit.
    #[inline]
    fn bit(&mut self) -> Result<u32, Error> {
        self.bits(1)
    }

    /// Discards buffered bits so reading resumes on a byte boundary.
    fn align(&mut self) {
        let whole = self.count / 8;
        self.pos -= whole as usize;
        self.buffer = 0;
        self.count = 0;
    }
}

/// A canonical Huffman decoding table.
struct Huffman {
    /// How many codes have each bit length, indexed by length.
    counts: [u16; MAX_BITS + 1],
    /// Symbols ordered by code length, then by symbol value.
    symbols: Vec<u16>,
}

/// Maximum Huffman code length in DEFLATE.
const MAX_BITS: usize = 15;

impl Huffman {
    /// Builds a table from per-symbol code lengths, where zero means unused.
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u16; MAX_BITS + 1];
        for &len in lengths {
            counts[len as usize] += 1;
        }
        // Length zero means "not present", so it must not participate.
        counts[0] = 0;

        // Reject over-subscribed trees: each extra bit of length doubles the
        // codes available and each code assigned spends one, so a negative
        // balance describes a tree that cannot exist and whose canonical
        // construction hands out codes that overlap.
        //
        // An *incomplete* tree — codes left over — is accepted, including but
        // not only the single-symbol case real encoders emit for a distance
        // alphabet they never use. This comment used to describe a stricter
        // policy, which the code below has never implemented: a code that is
        // not in the tree is caught in `decode`, where the bits that would
        // select it are read.
        let mut left = 1i32;
        for &count in &counts[1..=MAX_BITS] {
            left <<= 1;
            left -= i32::from(count);
            if left < 0 {
                return Err(Error::InvalidCodeLengths);
            }
        }

        let mut offsets = [0u16; MAX_BITS + 2];
        for len in 1..=MAX_BITS {
            offsets[len + 1] = offsets[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                symbols[offsets[len as usize] as usize] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    /// Decodes one symbol, walking the code one bit at a time.
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, Error> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..=MAX_BITS {
            code |= reader.bit()? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                let at = (index + (code - first)) as usize;
                return self.symbols.get(at).copied().ok_or(Error::InvalidCode);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::InvalidCode)
    }
}

/// Base match length for each length symbol (257..=285).
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
/// Extra bits following each length symbol.
const LENGTH_EXTRA: [u8; 29] =
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
/// Base distance for each distance symbol.
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
/// Extra bits following each distance symbol.
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order in which code-length code lengths appear in a dynamic block.
const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Decompresses a raw DEFLATE stream.
///
/// `limit` caps the output size, so a malformed or hostile stream cannot
/// exhaust memory — a 100:1 expansion is normal for DEFLATE, and unbounded
/// expansion is a standard decompression-bomb vector.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    inflate_to_end(data, limit).map(|(out, _)| out)
}

/// Decompresses a raw DEFLATE stream and says where it stopped.
///
/// The byte offset matters to the zlib framing above: the Adler-32 follows the
/// *stream*, not the buffer, and the two are not the same thing when anything
/// trails the stream.
fn inflate_to_end(data: &[u8], limit: usize) -> Result<(Vec<u8>, usize), Error> {
    let mut reader = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();

    loop {
        let is_final = reader.bit()? != 0;
        let block_type = reader.bits(2)?;
        match block_type {
            0 => inflate_stored(&mut reader, &mut out, limit)?,
            1 => {
                let (lit, dist) = fixed_tables()?;
                inflate_block(&mut reader, &mut out, &lit, &dist, limit)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut reader)?;
                inflate_block(&mut reader, &mut out, &lit, &dist, limit)?;
            }
            _ => return Err(Error::InvalidBlockType),
        }
        if is_final {
            break;
        }
    }
    // The final block usually ends part-way through a byte, and the checksum
    // that follows is byte-aligned, so the whole bytes still sitting in the bit
    // buffer belong to the trailer rather than to the stream.
    reader.align();
    Ok((out, reader.pos))
}

/// Copies an uncompressed block.
fn inflate_stored(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), Error> {
    reader.align();
    let len = reader.bits(16)? as usize;
    let nlen = reader.bits(16)? as usize;
    if len != (!nlen & 0xFFFF) {
        return Err(Error::StoredLengthMismatch);
    }
    if out.len() + len > limit {
        return Err(Error::TooLarge);
    }
    let start = reader.pos;
    let end = start.checked_add(len).ok_or(Error::UnexpectedEnd)?;
    let bytes = reader.data.get(start..end).ok_or(Error::UnexpectedEnd)?;
    out.extend_from_slice(bytes);
    reader.pos = end;
    Ok(())
}

/// Builds the fixed Huffman tables defined by the RFC.
fn fixed_tables() -> Result<(Huffman, Huffman), Error> {
    let mut lengths = [0u8; 288];
    for (symbol, len) in lengths.iter_mut().enumerate() {
        *len = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let literal = Huffman::new(&lengths)?;
    // All 30 distance codes are five bits in the fixed tree.
    let distance = Huffman::new(&[5u8; 30])?;
    Ok((literal, distance))
}

/// Reads the code-length-encoded Huffman tables of a dynamic block.
fn dynamic_tables(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), Error> {
    let hlit = reader.bits(5)? as usize + 257;
    let hdist = reader.bits(5)? as usize + 1;
    let hclen = reader.bits(4)? as usize + 4;

    let mut code_lengths = [0u8; 19];
    for &slot in CODE_LENGTH_ORDER.iter().take(hclen) {
        code_lengths[slot] = reader.bits(3)? as u8;
    }
    let code_length_tree = Huffman::new(&code_lengths)?;

    let total = hlit + hdist;
    let mut lengths = vec![0u8; total];
    let mut i = 0;
    while i < total {
        let symbol = code_length_tree.decode(reader)?;
        match symbol {
            0..=15 => {
                lengths[i] = symbol as u8;
                i += 1;
            }
            16 => {
                // Repeat the previous length 3..=6 times.
                if i == 0 {
                    return Err(Error::InvalidCodeLengths);
                }
                let prev = lengths[i - 1];
                let repeat = 3 + reader.bits(2)? as usize;
                if i + repeat > total {
                    return Err(Error::InvalidCodeLengths);
                }
                lengths[i..i + repeat].fill(prev);
                i += repeat;
            }
            17 => {
                let repeat = 3 + reader.bits(3)? as usize;
                if i + repeat > total {
                    return Err(Error::InvalidCodeLengths);
                }
                i += repeat;
            }
            18 => {
                let repeat = 11 + reader.bits(7)? as usize;
                if i + repeat > total {
                    return Err(Error::InvalidCodeLengths);
                }
                i += repeat;
            }
            _ => return Err(Error::InvalidCodeLengths),
        }
    }

    let literal = Huffman::new(&lengths[..hlit])?;
    let distance = Huffman::new(&lengths[hlit..])?;
    Ok((literal, distance))
}

/// Decodes literals and back-references until the end-of-block symbol.
fn inflate_block(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    literal: &Huffman,
    distance: &Huffman,
    limit: usize,
) -> Result<(), Error> {
    loop {
        let symbol = literal.decode(reader)?;
        match symbol {
            0..=255 => {
                if out.len() >= limit {
                    return Err(Error::TooLarge);
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = symbol as usize - 257;
                let length = LENGTH_BASE[index] as usize
                    + reader.bits(u32::from(LENGTH_EXTRA[index]))? as usize;

                let dist_symbol = distance.decode(reader)? as usize;
                if dist_symbol >= DIST_BASE.len() {
                    return Err(Error::InvalidCode);
                }
                let dist = DIST_BASE[dist_symbol] as usize
                    + reader.bits(u32::from(DIST_EXTRA[dist_symbol]))? as usize;

                if dist > out.len() {
                    return Err(Error::DistanceTooFar);
                }
                if out.len() + length > limit {
                    return Err(Error::TooLarge);
                }
                // Copied one byte at a time on purpose: DEFLATE permits the
                // match to overlap its own output, which is how runs are
                // encoded. A block copy would read stale bytes.
                let start = out.len() - dist;
                for k in 0..length {
                    let byte = out[start + k];
                    out.push(byte);
                }
            }
            _ => return Err(Error::InvalidCode),
        }
    }
}

/// Decompresses a zlib stream, verifying its header and checksum.
pub fn zlib_decompress(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    if data.len() < 2 {
        return Err(Error::UnexpectedEnd);
    }
    let cmf = data[0];
    let flg = data[1];
    if cmf & 0x0F != 8 {
        return Err(Error::InvalidZlibHeader);
    }
    if (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(Error::InvalidZlibHeader);
    }
    if flg & 0x20 != 0 {
        // A preset dictionary would need to be supplied out of band; no PNG
        // uses one, so refusing is better than decoding garbage.
        return Err(Error::InvalidZlibHeader);
    }

    let body = &data[2..];
    let (out, end) = inflate_to_end(body, limit)?;

    // The trailing Adler-32 is the only integrity check on the pixel data, so
    // it is verified rather than skipped — and it is read from where the
    // deflate stream *stopped*, not from the last four bytes of the buffer.
    // Those are only the same thing when nothing trails the stream, and a PNG
    // whose IDAT chunks carry padding after it is legal: the checksum then sits
    // in the middle of the buffer and the old reading rejected a perfectly good
    // image for a mismatch.
    //
    // A truncated trailer really is tolerated, and now means it: fewer than
    // four bytes after the stream is an encoder that omitted the checksum, and
    // the pixels are already decoded, so there is nothing to gain by refusing
    // them. This comment said so before while the code checked the buffer's
    // tail regardless, which tolerated nothing.
    if let Some(trailer) = body.get(end..end + 4) {
        let expected = u32::from_be_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        if crate::adler32(&out) != expected {
            return Err(Error::ChecksumMismatch);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: usize = 64 * 1024 * 1024;

    #[test]
    fn round_trips_our_own_stored_blocks() {
        let data = b"the quick brown fox jumps over the lazy dog";
        let compressed = crate::png::zlib_stored_for_test(data);
        assert_eq!(zlib_decompress(&compressed, LIMIT).unwrap(), data);
    }

    #[test]
    fn the_checksum_is_read_where_the_stream_stopped_not_at_the_end_of_the_buffer() {
        // A PNG's IDAT chunks are concatenated before being inflated, and
        // nothing stops an encoder from padding after the zlib stream. Reading
        // the last four bytes of the buffer then finds padding where the
        // checksum should be and rejects a perfectly good image.
        let data = b"the quick brown fox jumps over the lazy dog";
        let mut compressed = crate::png::zlib_stored_for_test(data);
        compressed.extend_from_slice(b"trailing rubbish");
        assert_eq!(zlib_decompress(&compressed, LIMIT).unwrap(), data);
    }

    #[test]
    fn a_truncated_trailer_is_tolerated_which_the_comment_now_means() {
        // Some encoders omit the Adler-32. The pixels are already decoded by
        // the time it would be checked, so there is nothing to gain by
        // refusing them.
        let data = b"the quick brown fox jumps over the lazy dog";
        let compressed = crate::png::zlib_stored_for_test(data);
        for missing in 1..=4 {
            let truncated = &compressed[..compressed.len() - missing];
            assert_eq!(
                zlib_decompress(truncated, LIMIT).unwrap(),
                data,
                "{missing} byte(s) of trailer missing"
            );
        }
    }

    #[test]
    fn a_wrong_checksum_is_still_a_mismatch() {
        // The tolerance above must not become a licence to ignore a trailer
        // that is present and wrong.
        let data = b"the quick brown fox jumps over the lazy dog";
        let mut compressed = crate::png::zlib_stored_for_test(data);
        let last = compressed.len() - 1;
        compressed[last] ^= 0xFF;
        assert_eq!(zlib_decompress(&compressed, LIMIT), Err(Error::ChecksumMismatch));
    }

    #[test]
    fn round_trips_data_spanning_several_stored_blocks() {
        let data: Vec<u8> = (0..0xFFFF * 2 + 100).map(|i| (i % 251) as u8).collect();
        let compressed = crate::png::zlib_stored_for_test(&data);
        assert_eq!(zlib_decompress(&compressed, LIMIT).unwrap(), data);
    }

    #[test]
    fn decodes_a_fixed_huffman_block() {
        // "abc" as a fixed-Huffman deflate stream, produced by zlib.
        // 0x78 0x01 header, then the block, then adler32.
        let stream = [0x78u8, 0x01, 0x4B, 0x4C, 0x4A, 0x06, 0x00, 0x02, 0x4D, 0x01, 0x27];
        assert_eq!(zlib_decompress(&stream, LIMIT).unwrap(), b"abc");
    }

    #[test]
    fn back_references_may_overlap_their_own_output() {
        // A run is encoded as a match whose distance is shorter than its
        // length. Copying as a block instead of byte-by-byte reads stale data
        // and silently corrupts every run-length-encoded region.
        //
        // Ten 'a's, as produced by zlib itself. Vectors here are generated
        // rather than hand-written: an earlier hand-assembled version of this
        // test was simply wrong, and a wrong vector tests nothing.
        let stream = [0x78u8, 0x9C, 0x4B, 0x4C, 0x84, 0x01, 0x00, 0x14, 0xE1, 0x03, 0xCB];
        assert_eq!(zlib_decompress(&stream, LIMIT).unwrap(), b"aaaaaaaaaa");
    }

    #[test]
    fn decodes_a_dynamic_huffman_block() {
        // Real-world PNGs are almost entirely dynamic blocks, so this is the
        // path that actually matters. Generated by zlib at level 6.
        let stream = [
            0x78u8, 0x9C, 0x2B, 0xC9, 0x48, 0x55, 0x28, 0x2C, 0xCD, 0x4C, 0xCE, 0x56, 0x48, 0x2A,
            0xCA, 0x2F, 0xCF, 0x53, 0x48, 0xCB, 0xAF, 0x50, 0xC8, 0x2A, 0xCD, 0x2D, 0x28, 0x56,
            0xC8, 0x2F, 0x4B, 0x2D, 0x52, 0x28, 0x01, 0x4A, 0xE7, 0x24, 0x56, 0x55, 0x2A, 0xA4,
            0xE4, 0xA7, 0xEB, 0x81, 0x79, 0xA3, 0x8A, 0x47, 0x8C, 0x62, 0x00, 0xF7, 0x24, 0xC3,
            0x55,
        ];
        let expected = b"the quick brown fox jumps over the lazy dog. ".repeat(12);
        assert_eq!(zlib_decompress(&stream, LIMIT).unwrap(), expected);
    }

    #[test]
    fn rejects_a_bad_zlib_header() {
        assert_eq!(zlib_decompress(&[0x00, 0x00], LIMIT), Err(Error::InvalidZlibHeader));
        // Right check value, wrong compression method.
        assert_eq!(zlib_decompress(&[0x79, 0x00], LIMIT), Err(Error::InvalidZlibHeader));
    }

    #[test]
    fn rejects_a_corrupt_checksum() {
        let data = b"hello world";
        let mut compressed = crate::png::zlib_stored_for_test(data);
        let last = compressed.len() - 1;
        compressed[last] ^= 0xFF;
        assert_eq!(zlib_decompress(&compressed, LIMIT), Err(Error::ChecksumMismatch));
    }

    #[test]
    fn rejects_a_stored_block_with_a_bad_complement() {
        // len = 4 but nlen does not match; a decoder that skipped this check
        // would happily read garbage.
        let stream = [0x78u8, 0x01, 0x01, 0x04, 0x00, 0x00, 0x00, b'a', b'b', b'c', b'd'];
        assert_eq!(zlib_decompress(&stream, LIMIT), Err(Error::StoredLengthMismatch));
    }

    #[test]
    fn rejects_a_reserved_block_type() {
        // Block type 3 is reserved.
        assert_eq!(inflate(&[0b111], LIMIT), Err(Error::InvalidBlockType));
    }

    #[test]
    fn rejects_truncated_input_rather_than_panicking() {
        // §34: a malformed asset must produce a diagnostic, not a crash.
        assert_eq!(inflate(&[], LIMIT), Err(Error::UnexpectedEnd));
        assert_eq!(zlib_decompress(&[0x78], LIMIT), Err(Error::UnexpectedEnd));
        let truncated = [0x78u8, 0x01, 0x4B, 0x4C];
        assert!(zlib_decompress(&truncated, LIMIT).is_err());
    }

    #[test]
    fn enforces_the_size_limit() {
        // Decompression bombs are a standard hazard; a 100:1 ratio is ordinary
        // for DEFLATE, so unbounded output is not an option.
        let data = vec![0u8; 100_000];
        let compressed = crate::png::zlib_stored_for_test(&data);
        assert_eq!(zlib_decompress(&compressed, 1000), Err(Error::TooLarge));
    }

    #[test]
    fn over_subscribed_huffman_trees_are_rejected() {
        // Four symbols cannot all have a one-bit code.
        assert_eq!(Huffman::new(&[1, 1, 1, 1]).err(), Some(Error::InvalidCodeLengths));
        // Two one-bit codes is exactly complete, and fine.
        assert!(Huffman::new(&[1, 1]).is_ok());
    }

    #[test]
    fn adler32_matches_the_known_vector() {
        assert_eq!(crate::adler32(b"Wikipedia"), 0x11E6_0398);
    }
}
