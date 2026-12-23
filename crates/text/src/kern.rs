//! The legacy `kern` table: pair kerning for fonts that keep it nowhere else.
//!
//! GPOS is the path kerning takes (`gpos`), and for every font the decks were
//! first measured against it was the only one needed: Windows' Arial and Times
//! New Roman carry their pairs in both tables, and the mathematics font in
//! GPOS alone. A Mac's Times New Roman is the font that measurement could not
//! see. Monotype's 5.01, which macOS installs, has a GPOS table with no `kern`
//! feature in it, and its 119 pairs only here -- so on a Mac a deck set in
//! Times was set unkerned, and every line of it was wider than on Windows.
//!
//! So this is read **only when GPOS kerns nothing** (`Font::kern`): a font
//! with both is kerned as before, by GPOS, and nothing changes on Windows.
//!
//! # Scope
//!
//! Format 0 subtables -- sorted pairs -- that are horizontal, not cross-stream
//! and not minimum values, which is what every font that has this table puts
//! in it. Both headers are read: Microsoft's (a 16-bit version 0 and count)
//! and Apple's (a 32-bit version 1.0 and count), since a font made for a Mac
//! may use either. Several subtables add, as the specification composes them.

use crate::{GlyphId, Reader};

/// A format 0 subtable's pairs: where they start and how many there are.
#[derive(Clone, Copy, Debug)]
struct Pairs {
    start: usize,
    count: usize,
}

/// The legacy `kern` table, reduced to its horizontal format 0 subtables.
#[derive(Clone, Debug)]
pub struct Kern<'a> {
    data: &'a [u8],
    subtables: Vec<Pairs>,
}

/// The bytes a pair takes: left, right, value.
const PAIR: usize = 6;

impl<'a> Kern<'a> {
    /// Reads the table, keeping the subtables kerning can use.
    ///
    /// `None` for a table that is too short to be one, or has nothing usable.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let header = Reader::at(data, 0);
        let mut subtables = Vec::new();
        match header.u16_at(0)? {
            // Microsoft: version 0, a count, then subtables of
            // (version, length, coverage) with the format in coverage's high
            // byte and the flags in its low byte.
            0 => {
                let count = usize::from(header.u16_at(2)?);
                let mut at = 4;
                for _ in 0..count {
                    let length = usize::from(header.u16_at(at + 2)?);
                    let coverage = header.u16_at(at + 4)?;
                    let format = coverage >> 8;
                    // Horizontal (bit 0) and not minimum (1) or cross-stream (2).
                    if format == 0 && coverage & 0b111 == 0b001 {
                        subtables.push(Self::pairs(data, at + 6)?);
                    }
                    // A length that cannot be right ends the walk rather than
                    // looping: some fonts write a 16-bit length that has
                    // overflowed, and their one subtable has been read.
                    if length < 6 {
                        break;
                    }
                    at += length;
                }
            }
            // Apple: version 1.0 as 32-bit fixed, a 32-bit count, then
            // subtables of (length u32, coverage u16, tuple index u16) with
            // the format in coverage's low byte and the flags in its high one.
            1 if header.u16_at(2)? == 0 => {
                let count = header.u32_at(4)? as usize;
                let mut at = 8;
                for _ in 0..count.min(64) {
                    let length = header.u32_at(at)? as usize;
                    let coverage = header.u16_at(at + 4)?;
                    let format = coverage & 0xFF;
                    // Vertical (0x8000), cross-stream (0x4000) and variation
                    // (0x2000) are all things horizontal kerning is not.
                    if format == 0 && coverage & 0xE000 == 0 {
                        subtables.push(Self::pairs(data, at + 8)?);
                    }
                    if length < 8 {
                        break;
                    }
                    at += length;
                }
            }
            _ => return None,
        }
        (!subtables.is_empty()).then_some(Self { data, subtables })
    }

    /// A format 0 body: a count and a binary-search header, then the pairs.
    fn pairs(data: &[u8], body: usize) -> Option<Pairs> {
        let count = usize::from(Reader::at(data, 0).u16_at(body)?);
        let start = body + 8;
        // The pairs must be there, or none of them is read.
        (start + count * PAIR <= data.len()).then_some(Pairs { start, count })
    }

    /// Whether any pair is kerned.
    pub fn has_kerning(&self) -> bool {
        self.subtables.iter().any(|pairs| pairs.count > 0)
    }

    /// How many pairs, across every subtable.
    pub fn pair_count(&self) -> usize {
        self.subtables.iter().map(|pairs| pairs.count).sum()
    }

    /// The adjustment between two adjacent glyphs, in font units: the sum
    /// across subtables, as they compose.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> i16 {
        let key = (u32::from(left.0) << 16) | u32::from(right.0);
        let reader = Reader::at(self.data, 0);
        self.subtables
            .iter()
            .filter_map(|pairs| {
                // Sorted by the pair as one 32-bit key, as the format requires.
                let (mut low, mut high) = (0, pairs.count);
                while low < high {
                    let middle = (low + high) / 2;
                    let at = pairs.start + middle * PAIR;
                    let found = reader.u32_at(at)?;
                    match found.cmp(&key) {
                        std::cmp::Ordering::Less => low = middle + 1,
                        std::cmp::Ordering::Greater => high = middle,
                        std::cmp::Ordering::Equal => {
                            return reader.u16_at(at + 4).map(|v| v as i16);
                        }
                    }
                }
                None
            })
            .fold(0i16, i16::saturating_add)
    }
}

/// Locates and parses the legacy `kern` table from a table directory.
pub fn parse<'a>(directory: &crate::Directory<'a>) -> Option<Kern<'a>> {
    Kern::parse(directory.table(crate::tags::KERN)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Microsoft-headed table with one format 0 subtable of `pairs`.
    fn microsoft(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
        let mut sorted = pairs.to_vec();
        sorted.sort_by_key(|&(left, right, _)| (left, right));
        let mut out = vec![0, 0, 0, 1]; // version 0, one subtable
        let length = 6 + 8 + sorted.len() * PAIR;
        out.extend_from_slice(&0u16.to_be_bytes()); // subtable version
        out.extend_from_slice(&(length as u16).to_be_bytes());
        out.extend_from_slice(&0x0001u16.to_be_bytes()); // format 0, horizontal
        out.extend_from_slice(&(sorted.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]); // the search header, unused here
        for (left, right, value) in sorted {
            out.extend_from_slice(&left.to_be_bytes());
            out.extend_from_slice(&right.to_be_bytes());
            out.extend_from_slice(&value.to_be_bytes());
        }
        out
    }

    #[test]
    fn a_pair_is_found_and_a_stranger_is_not() {
        let data = microsoft(&[(36, 57, -152), (3, 36, -113), (55, 82, -227)]);
        let kern = Kern::parse(&data).expect("a table");
        assert!(kern.has_kerning());
        assert_eq!(kern.pair_count(), 3);
        assert_eq!(kern.kern(GlyphId(36), GlyphId(57)), -152);
        assert_eq!(kern.kern(GlyphId(3), GlyphId(36)), -113);
        assert_eq!(kern.kern(GlyphId(55), GlyphId(82)), -227);
        assert_eq!(kern.kern(GlyphId(57), GlyphId(36)), 0, "the other way round is another pair");
        assert_eq!(kern.kern(GlyphId(81), GlyphId(81)), 0);
    }

    #[test]
    fn an_apple_header_is_read_too() {
        let body = microsoft(&[(36, 57, -100)]);
        // Re-wrapped: version 1.0, one subtable of (length, coverage, tuple).
        let pairs = &body[4 + 6..];
        let mut data = vec![0, 1, 0, 0, 0, 0, 0, 1];
        data.extend_from_slice(&((8 + pairs.len()) as u32).to_be_bytes());
        data.extend_from_slice(&0x0000u16.to_be_bytes()); // format 0, horizontal
        data.extend_from_slice(&0u16.to_be_bytes());
        data.extend_from_slice(pairs);
        let kern = Kern::parse(&data).expect("a table");
        assert_eq!(kern.kern(GlyphId(36), GlyphId(57)), -100);
    }

    /// On a real Times New Roman: Windows' carries its pairs in both tables,
    /// and this table must agree with GPOS on every pair of a sample; a Mac's
    /// carries them here alone, and must kern through it.
    #[test]
    fn times_new_roman_kerns_the_same_through_this_table() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let candidates = [
            format!("{windir}/Fonts/times.ttf"),
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf".to_string(),
        ];
        let Some(data) = candidates.iter().find_map(|path| std::fs::read(path).ok()) else {
            return;
        };
        let font = crate::Font::parse(&data).expect("Times parses");
        let legacy = parse(font.directory()).expect("Times has a kern table");
        let glyph = |c| font.glyph(c).expect("in Times");
        let sample: Vec<char> = "AVATAR To Yo LT P. Wa We Ty Va r. y. F, Tr".chars().collect();
        let mut kerned = 0;
        for pair in sample.windows(2) {
            let (Some(a), Some(b)) = (font.glyph(pair[0]), font.glyph(pair[1])) else { continue };
            assert_eq!(font.kern(a, b), legacy.kern(a, b), "{}{}", pair[0], pair[1]);
            kerned += usize::from(legacy.kern(a, b) != 0);
        }
        assert!(kerned >= 20, "only {kerned} pairs of the sample kerned");
        assert_eq!(legacy.kern(glyph('A'), glyph('V')), -264);
    }

    #[test]
    fn what_is_not_horizontal_kerning_is_left_out() {
        let mut data = microsoft(&[(36, 57, -152)]);
        data[9] = 0x05; // cross-stream: bit 2 set
        assert!(Kern::parse(&data).is_none());
        assert!(Kern::parse(&[0, 0]).is_none(), "too short");
        let mut short = microsoft(&[(36, 57, -152), (40, 41, -10)]);
        short.truncate(short.len() - 3);
        assert!(Kern::parse(&short).is_none(), "pairs that are not all there are not read");
    }
}
