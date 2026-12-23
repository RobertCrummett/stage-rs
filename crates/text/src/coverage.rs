//! Coverage and class-definition tables, shared by every OpenType layout table.
//!
//! GPOS uses these to decide which glyphs a lookup applies to; MATH uses them
//! to decide which glyphs have italic corrections, accent attachments or
//! stretchy variants. They are the same structures in both, so they live here
//! rather than being written twice and drifting apart.
//!
//! Both are sorted, so both lookups are binary searches. Fonts rely on that:
//! Arial's coverage tables run to thousands of glyphs, and a linear scan per
//! glyph would show up in frame times.

use crate::{GlyphId, Reader};

/// The set of glyphs a table applies to, and each glyph's index within it.
///
/// The index matters as much as the membership: parallel arrays elsewhere in
/// the table are indexed by it, so "is it covered" and "where in the covered
/// set" are one question.
#[derive(Copy, Clone)]
pub struct Coverage<'a> {
    reader: Reader<'a>,
    offset: usize,
}

impl<'a> Coverage<'a> {
    /// Wraps a coverage table at an absolute offset within `reader`.
    pub fn new(reader: Reader<'a>, offset: usize) -> Self {
        Self { reader, offset }
    }

    /// The glyph's index within this coverage, or `None` if not covered.
    pub fn index(&self, glyph: GlyphId) -> Option<u16> {
        let base = self.offset;
        match self.reader.u16_at(base)? {
            1 => {
                // A sorted list of glyph ids; the index is the position.
                let count = usize::from(self.reader.u16_at(base + 2)?);
                let mut lo = 0usize;
                let mut hi = count;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let at = self.reader.u16_at(base + 4 + mid * 2)?;
                    match at.cmp(&glyph.0) {
                        std::cmp::Ordering::Less => lo = mid + 1,
                        std::cmp::Ordering::Greater => hi = mid,
                        std::cmp::Ordering::Equal => return Some(mid as u16),
                    }
                }
                None
            }
            2 => {
                // Sorted ranges, each carrying the index its first glyph maps to.
                let count = usize::from(self.reader.u16_at(base + 2)?);
                let mut lo = 0usize;
                let mut hi = count;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let rec = base + 4 + mid * 6;
                    let start = self.reader.u16_at(rec)?;
                    let end = self.reader.u16_at(rec + 2)?;
                    if glyph.0 < start {
                        hi = mid;
                    } else if glyph.0 > end {
                        lo = mid + 1;
                    } else {
                        // `startCoverageIndex` comes out of the file and the
                        // offset into the range is added to it, so a font that
                        // states 65535 there overflows a `u16`. In a debug or
                        // test build that is a panic, and a font is untrusted
                        // input picked up by fallback (§34). A record that
                        // cannot name a real index is treated as covering
                        // nothing, which is what an out-of-range index would
                        // have meant anyway.
                        return self.reader.u16_at(rec + 4)?.checked_add(glyph.0 - start);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Whether the glyph is covered at all.
    pub fn covers(&self, glyph: GlyphId) -> bool {
        self.index(glyph).is_some()
    }

    /// How many glyphs the table covers.
    ///
    /// Format 2 stores ranges, so this walks them; it is a diagnostic, not part
    /// of a draw path.
    pub fn len(&self) -> usize {
        let base = self.offset;
        match self.reader.u16_at(base) {
            Some(1) => self.reader.u16_at(base + 2).map_or(0, usize::from),
            Some(2) => {
                let count = self.reader.u16_at(base + 2).map_or(0, usize::from);
                (0..count)
                    .filter_map(|i| {
                        let rec = base + 4 + i * 6;
                        let start = self.reader.u16_at(rec)?;
                        let end = self.reader.u16_at(rec + 2)?;
                        Some(usize::from(end.saturating_sub(start)) + 1)
                    })
                    .sum()
            }
            _ => 0,
        }
    }

    /// Whether the table covers nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Glyph to class number. Glyphs the table does not list are class 0.
#[derive(Copy, Clone)]
pub struct ClassDef<'a> {
    reader: Reader<'a>,
    offset: usize,
}

impl<'a> ClassDef<'a> {
    /// Wraps a class-definition table at an absolute offset within `reader`.
    pub fn new(reader: Reader<'a>, offset: usize) -> Self {
        Self { reader, offset }
    }

    /// The glyph's class.
    ///
    /// Class 0 covers everything not otherwise listed, so a malformed or absent
    /// table degrades to "everything is class 0" rather than to an error —
    /// which is exactly what the spec says an absent table means.
    pub fn class(&self, glyph: GlyphId) -> u16 {
        self.lookup(glyph).unwrap_or(0)
    }

    fn lookup(&self, glyph: GlyphId) -> Option<u16> {
        let base = self.offset;
        match self.reader.u16_at(base)? {
            1 => {
                let start = self.reader.u16_at(base + 2)?;
                let count = self.reader.u16_at(base + 4)?;
                let index = glyph.0.checked_sub(start)?;
                (index < count).then(|| self.reader.u16_at(base + 6 + usize::from(index) * 2))?
            }
            2 => {
                let count = usize::from(self.reader.u16_at(base + 2)?);
                let mut lo = 0usize;
                let mut hi = count;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let rec = base + 4 + mid * 6;
                    let start = self.reader.u16_at(rec)?;
                    let end = self.reader.u16_at(rec + 2)?;
                    if glyph.0 < start {
                        hi = mid;
                    } else if glyph.0 > end {
                        lo = mid + 1;
                    } else {
                        return self.reader.u16_at(rec + 4);
                    }
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a format 1 coverage table: a sorted list of glyph ids.
    fn format1(glyphs: &[u16]) -> Vec<u8> {
        let mut data = vec![0, 1];
        data.extend_from_slice(&(glyphs.len() as u16).to_be_bytes());
        for &g in glyphs {
            data.extend_from_slice(&g.to_be_bytes());
        }
        data
    }

    /// Builds a format 2 coverage table: sorted (start, end, first index).
    fn format2(ranges: &[(u16, u16, u16)]) -> Vec<u8> {
        let mut data = vec![0, 2];
        data.extend_from_slice(&(ranges.len() as u16).to_be_bytes());
        for &(start, end, first) in ranges {
            data.extend_from_slice(&start.to_be_bytes());
            data.extend_from_slice(&end.to_be_bytes());
            data.extend_from_slice(&first.to_be_bytes());
        }
        data
    }

    #[test]
    fn format1_indexes_by_position() {
        let data = format1(&[5, 9, 20, 21, 400]);
        let cov = Coverage::new(Reader::new(&data), 0);
        assert_eq!(cov.index(GlyphId(5)), Some(0));
        assert_eq!(cov.index(GlyphId(20)), Some(2));
        assert_eq!(cov.index(GlyphId(400)), Some(4));
        assert_eq!(cov.index(GlyphId(6)), None);
        assert_eq!(cov.index(GlyphId(0)), None, "below the first entry");
        assert_eq!(cov.index(GlyphId(9999)), None, "above the last entry");
        assert_eq!(cov.len(), 5);
    }

    #[test]
    fn format2_continues_the_index_across_ranges() {
        // The second range starts at index 3, continuing from the first.
        let data = format2(&[(10, 12, 0), (50, 51, 3)]);
        let cov = Coverage::new(Reader::new(&data), 0);
        assert_eq!(cov.index(GlyphId(10)), Some(0));
        assert_eq!(cov.index(GlyphId(12)), Some(2));
        assert_eq!(cov.index(GlyphId(50)), Some(3), "index continues, it does not restart");
        assert_eq!(cov.index(GlyphId(51)), Some(4));
        assert_eq!(cov.index(GlyphId(13)), None, "the gap between ranges");
        assert_eq!(cov.len(), 5);
    }

    #[test]
    fn a_start_index_that_cannot_be_added_to_covers_nothing() {
        // `startCoverageIndex` is a `u16` out of the file and the offset into
        // the range is added to it. A font stating 65535 there overflows, which
        // in a debug or test build is a panic -- and system fonts reach this
        // code through fallback, so the bytes are untrusted (§34).
        let data = format2(&[(10, 20, 0xFFFF)]);
        let cov = Coverage::new(Reader::new(&data), 0);
        assert_eq!(cov.index(GlyphId(10)), Some(0xFFFF), "the first glyph still fits");
        assert_eq!(cov.index(GlyphId(11)), None, "one past it does not, and must not panic");
        assert_eq!(cov.index(GlyphId(20)), None);
        assert!(!cov.covers(GlyphId(15)));
    }

    #[test]
    fn an_empty_or_malformed_table_covers_nothing() {
        // §34: a corrupt font must degrade rather than crash.
        for data in [vec![], vec![0, 1], vec![0, 9, 0, 5], vec![0xFF; 8]] {
            let cov = Coverage::new(Reader::new(&data), 0);
            assert!(!cov.covers(GlyphId(1)));
            assert!(!cov.covers(GlyphId(60000)));
        }
        let empty = format1(&[]);
        assert!(Coverage::new(Reader::new(&empty), 0).is_empty());
    }

    #[test]
    fn a_coverage_at_a_nonzero_offset_reads_from_there() {
        // Real tables are always nested inside a parent, so the offset path is
        // the one that matters.
        let mut data = vec![0xAA; 16];
        data.extend(format1(&[7, 8]));
        let cov = Coverage::new(Reader::new(&data), 16);
        assert_eq!(cov.index(GlyphId(8)), Some(1));
    }

    #[test]
    fn class_definitions_default_to_class_zero() {
        // Format 1: a contiguous run starting at startGlyphID.
        let mut data = vec![0, 1];
        data.extend_from_slice(&100u16.to_be_bytes()); // start
        data.extend_from_slice(&3u16.to_be_bytes()); // count
        for c in [4u16, 5, 6] {
            data.extend_from_slice(&c.to_be_bytes());
        }
        let cd = ClassDef::new(Reader::new(&data), 0);
        assert_eq!(cd.class(GlyphId(100)), 4);
        assert_eq!(cd.class(GlyphId(102)), 6);
        assert_eq!(cd.class(GlyphId(103)), 0, "past the run");
        assert_eq!(cd.class(GlyphId(99)), 0, "before the run");
    }

    #[test]
    fn class_definition_ranges_are_searched() {
        let mut data = vec![0, 2];
        data.extend_from_slice(&2u16.to_be_bytes());
        for (s, e, c) in [(10u16, 19u16, 1u16), (30, 39, 2)] {
            data.extend_from_slice(&s.to_be_bytes());
            data.extend_from_slice(&e.to_be_bytes());
            data.extend_from_slice(&c.to_be_bytes());
        }
        let cd = ClassDef::new(Reader::new(&data), 0);
        assert_eq!(cd.class(GlyphId(15)), 1);
        assert_eq!(cd.class(GlyphId(35)), 2);
        assert_eq!(cd.class(GlyphId(25)), 0, "between ranges");
    }
}
