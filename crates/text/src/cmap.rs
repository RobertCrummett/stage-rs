//! Character to glyph mapping: the `cmap` table.
//!
//! ADR-0006 fixes the scope at formats 4, 12 and 14:
//!
//! - **Format 4** covers the Basic Multilingual Plane and is what every font
//!   has. Arial and Times use nothing else.
//! - **Format 12** covers the whole of Unicode, which emoji need — they live
//!   above U+FFFF and format 4 cannot address them at all.
//! - **Format 14** maps *variation sequences*. pres1's `⛰️` is U+26F0 followed
//!   by U+FE0F, and that selector is what asks for the colour emoji rendering
//!   rather than the monochrome glyph. Ignoring format 14 does not fail loudly;
//!   it silently produces the wrong glyph.
//!
//! Formats 0, 2, 6 and 13 exist but appear only in legacy or CJK-specific
//! fonts. They are skipped when choosing a subtable rather than parsed, so a
//! font offering only those reports no usable mapping instead of being
//! half-read.

use crate::metrics::GlyphId;
use crate::sfnt::{Directory, Error, Reader, tags};

/// A parsed character map.
#[derive(Clone, Debug)]
pub struct Cmap<'a> {
    /// The best Unicode subtable found, and its format.
    unicode: Option<(Subtable<'a>, u16)>,
    /// The format 14 variation-selector subtable, if present.
    variation: Option<&'a [u8]>,
}

/// One subtable's bytes.
#[derive(Clone, Copy, Debug)]
struct Subtable<'a> {
    data: &'a [u8],
}

/// What a variation sequence resolves to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variation {
    /// The selector asks for the font's default glyph for this character.
    UseDefault,
    /// The selector maps to a specific glyph.
    Glyph(GlyphId),
    /// The font does not describe this sequence.
    Unsupported,
}

impl<'a> Cmap<'a> {
    /// Reads the `cmap` table and selects the best available subtables.
    pub fn parse(directory: &Directory<'a>) -> Result<Self, Error> {
        let data = directory.require(tags::CMAP)?;
        let reader = Reader::new(data);
        let count = reader.u16_at(2).ok_or(Error::BadTable(tags::CMAP))?;

        let mut best: Option<(Subtable<'a>, u16, u32)> = None;
        let mut variation = None;

        for i in 0..usize::from(count) {
            let record = 4 + i * 8;
            let platform = reader.u16_at(record).ok_or(Error::BadTable(tags::CMAP))?;
            let encoding = reader.u16_at(record + 2).ok_or(Error::BadTable(tags::CMAP))?;
            let offset = reader.u32_at(record + 4).ok_or(Error::BadTable(tags::CMAP))? as usize;
            let Some(sub) = data.get(offset..) else { continue };
            let Some(format) = Reader::new(sub).u16_at(0) else { continue };

            if format == 14 {
                variation = Some(sub);
                continue;
            }
            if !matches!(format, 4 | 12) {
                continue;
            }

            // Preference order. Full-Unicode subtables win because they can
            // address emoji at all; within a format, the Windows platform is
            // preferred because its tables are the ones exporters actually
            // keep correct.
            let score = match (platform, encoding, format) {
                (3, 10, 12) => 100, // Windows, UCS-4
                (0, _, 12) => 90,   // Unicode platform, full repertoire
                (3, 1, 4) => 80,    // Windows, BMP
                (0, _, 4) => 70,    // Unicode platform, BMP
                (_, _, 12) => 60,
                _ => 50,
            };
            if best.as_ref().is_none_or(|&(_, _, s)| score > s) {
                best = Some((Subtable { data: sub }, format, score));
            }
        }

        Ok(Self { unicode: best.map(|(sub, format, _)| (sub, format)), variation })
    }

    /// Whether any usable Unicode subtable was found.
    pub fn has_unicode(&self) -> bool {
        self.unicode.is_some()
    }

    /// The format of the chosen subtable, for diagnostics.
    pub fn format(&self) -> Option<u16> {
        self.unicode.map(|(_, format)| format)
    }

    /// Whether the font describes variation sequences.
    pub fn has_variations(&self) -> bool {
        self.variation.is_some()
    }

    /// Maps a character to a glyph.
    ///
    /// Returns `None` when the font has no glyph for it — which is the signal
    /// for font fallback (§6), not an error.
    pub fn glyph(&self, ch: char) -> Option<GlyphId> {
        let (subtable, format) = self.unicode?;
        let code = ch as u32;
        let glyph = match format {
            4 => lookup_format4(subtable.data, code),
            12 => lookup_format12(subtable.data, code),
            _ => None,
        }?;
        // Glyph 0 is `.notdef` by definition. Reporting it as a hit would stop
        // fallback from ever running and put boxes on the slide.
        (glyph.0 != 0).then_some(glyph)
    }

    /// Resolves a variation sequence: a base character plus a selector.
    pub fn variation(&self, base: char, selector: char) -> Variation {
        let Some(data) = self.variation else { return Variation::Unsupported };
        lookup_format14(data, base as u32, selector as u32)
    }
}

/// Format 4: segmented mapping of the Basic Multilingual Plane.
impl Cmap<'_> {
    /// Every character the font maps, with the glyph it maps to.
    ///
    /// # Why enumeration rather than probing
    ///
    /// The reverse question — "which character does this glyph draw?" — has no
    /// direct answer in a font: `cmap` maps one way. Asking it a million times,
    /// once per codepoint, is the obvious way to invert it and takes long
    /// enough to notice. Walking the segments answers it in the size of the
    /// table instead.
    ///
    /// PDF wants the answer for its `ToUnicode` map, which is what makes an
    /// exported equation selectable rather than a picture of one.
    ///
    /// The order is the table's, and a character may appear once at most; the
    /// same *glyph* may appear several times, since a font is free to draw two
    /// characters with one shape.
    ///
    /// A malformed table may come back **short**: a segment that overlaps one
    /// already read is refused, and the whole walk stops at [`MAX_ENUMERATED`].
    /// See that constant for why a reverse map that is missing characters is
    /// the right answer for a font that claims more of them than Unicode has.
    pub fn characters(&self) -> Vec<(char, GlyphId)> {
        let Some((subtable, format)) = self.unicode else { return Vec::new() };
        match format {
            4 => enumerate_format4(subtable.data),
            12 => enumerate_format12(subtable.data),
            _ => Vec::new(),
        }
    }
}

/// How many characters an enumeration may report in total.
///
/// A well-formed `cmap` names each character at most once, so no honest table
/// can exceed the number of code points Unicode has — and the largest real font
/// here maps a few thousand. The bound is not for them.
///
/// It is for a font that says otherwise. Format 4 permits 32767 segments and
/// nothing in the file makes them disjoint, so 4000 segments each claiming
/// 0..0xFFFE enumerate 262 million entries: 1.9 GB of `Vec` for a table a few
/// kilobytes long, which is an allocation failure rather than a diagnostic
/// (§34). Format 12's groups bound their *count* against the table's length
/// already, but each group may span a whole plane, so the same argument applies
/// to the codes inside them.
///
/// Refusing an overlapping or descending segment is what actually closes that
/// hole — disjoint segments cannot between them name more characters than exist
/// — and this is the backstop behind it, so that a mistake in the ordering
/// argument costs a truncated reverse map rather than the process. Stopping
/// early reports what was read rather than nothing: the reverse map exists for
/// PDF's `ToUnicode`, where a partial answer still makes most of an equation
/// selectable.
const MAX_ENUMERATED: usize = 0x11_0000;

/// Walks a format 4 subtable's segments.
fn enumerate_format4(data: &[u8]) -> Vec<(char, GlyphId)> {
    let reader = Reader::new(data);
    let Some(seg_count) = reader.u16_at(6).map(|v| usize::from(v) / 2) else { return Vec::new() };
    let end_codes = 14;
    let start_codes = end_codes + seg_count * 2 + 2;
    let deltas = start_codes + seg_count * 2;
    let range_offsets = deltas + seg_count * 2;

    let mut out = Vec::new();
    // The end of the last segment accepted. Segments are required to be sorted
    // and disjoint, and a table that ignores that is what makes the budget
    // above reachable at all -- so one that does is refused segment by segment
    // rather than merely truncated, which keeps a duplicated character from
    // displacing the real one in the reverse map.
    let mut previous_end: Option<u16> = None;
    for segment in 0..seg_count {
        if out.len() >= MAX_ENUMERATED {
            break;
        }
        let (Some(first), Some(last)) =
            (reader.u16_at(start_codes + segment * 2), reader.u16_at(end_codes + segment * 2))
        else {
            continue;
        };
        // The last segment is required to end at 0xFFFF and maps nothing.
        if first > last || first == 0xFFFF {
            continue;
        }
        // Descending or overlapping: not a segment this table is allowed to
        // have, and the characters in it were already claimed by an earlier one.
        if previous_end.is_some_and(|prev| first <= prev) {
            continue;
        }
        previous_end = Some(last);
        let (Some(delta), Some(range_offset)) =
            (reader.u16_at(deltas + segment * 2), reader.u16_at(range_offsets + segment * 2))
        else {
            continue;
        };
        for code in first..=last {
            if out.len() >= MAX_ENUMERATED {
                break;
            }
            let glyph = if range_offset == 0 {
                code.wrapping_add(delta)
            } else {
                // The offset is from the range-offset slot itself, in bytes.
                let at = range_offsets
                    + segment * 2
                    + usize::from(range_offset)
                    + usize::from(code - first) * 2;
                match reader.u16_at(at) {
                    Some(0) | None => continue,
                    Some(glyph) => glyph.wrapping_add(delta),
                }
            };
            if glyph == 0 {
                continue;
            }
            if let Some(ch) = char::from_u32(u32::from(code)) {
                out.push((ch, GlyphId(glyph)));
            }
        }
    }
    out
}

/// Walks a format 12 subtable's groups.
fn enumerate_format12(data: &[u8]) -> Vec<(char, GlyphId)> {
    let reader = Reader::new(data);
    let Some(groups) = reader.u32_at(12) else { return Vec::new() };
    // `numGroups` is a `u32` a font is free to lie about: four billion groups
    // at twelve bytes each is a hang rather than a diagnostic (§34). The groups
    // are contiguous from offset 16, so the table's own length bounds how many
    // can possibly be there.
    let available = data.len().saturating_sub(16) / 12;
    let groups = (groups as usize).min(available);

    let mut out = Vec::new();
    // As in format 4: the groups are required to be sorted and disjoint, and the
    // count being bounded says nothing about how many *codes* they claim between
    // them.
    let mut previous_end: Option<u32> = None;
    for n in 0..groups {
        if out.len() >= MAX_ENUMERATED {
            break;
        }
        let at = 16 + n * 12;
        let (Some(first), Some(last), Some(glyph)) =
            (reader.u32_at(at), reader.u32_at(at + 4), reader.u32_at(at + 8))
        else {
            // Groups are contiguous, so a failed read means the table ended
            // early and nothing follows. Continuing would re-read past the end
            // once per remaining group.
            break;
        };
        if first > last {
            continue;
        }
        if previous_end.is_some_and(|prev| first <= prev) {
            continue;
        }
        previous_end = Some(last);
        // A group covering the whole plane would be malformed; guard rather
        // than allocate for it.
        if last - first > 0x0011_0000 {
            continue;
        }
        // The start glyph is unchecked in the file, so `glyph + (code - first)`
        // can leave the range a glyph id has. A group that would overflow is
        // skipped whole rather than wrapping into a plausible wrong glyph.
        if glyph.checked_add(last - first).is_none() {
            continue;
        }
        for code in first..=last {
            if out.len() >= MAX_ENUMERATED {
                break;
            }
            let id = glyph + (code - first);
            let Ok(id) = u16::try_from(id) else { continue };
            if id == 0 {
                continue;
            }
            if let Some(ch) = char::from_u32(code) {
                out.push((ch, GlyphId(id)));
            }
        }
    }
    out
}

fn lookup_format4(data: &[u8], code: u32) -> Option<GlyphId> {
    // Format 4 physically cannot address anything above the BMP.
    if code > 0xFFFF {
        return None;
    }
    let code = code as u16;
    let reader = Reader::new(data);
    let seg_count = reader.u16_at(6)? as usize / 2;
    if seg_count == 0 {
        return None;
    }

    let end_codes = 14;
    let start_codes = end_codes + seg_count * 2 + 2; // + reservedPad
    let deltas = start_codes + seg_count * 2;
    let range_offsets = deltas + seg_count * 2;

    // Segments are sorted by end code, so the right one is the first whose end
    // is at least the character.
    let mut lo = 0usize;
    let mut hi = seg_count;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if reader.u16_at(end_codes + mid * 2)? < code {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let segment = lo;
    if segment >= seg_count {
        return None;
    }

    let start = reader.u16_at(start_codes + segment * 2)?;
    if code < start {
        return None;
    }
    let delta = reader.u16_at(deltas + segment * 2)?;
    let range_offset = reader.u16_at(range_offsets + segment * 2)?;

    if range_offset == 0 {
        // The delta maps the whole segment arithmetically.
        return Some(GlyphId(code.wrapping_add(delta)));
    }

    // Otherwise the offset is a byte distance *from its own position* into the
    // glyph array -- an addressing scheme that only makes sense in the original
    // C, and the usual place format 4 parsers go wrong.
    let offset_position = range_offsets + segment * 2;
    let index = offset_position + usize::from(range_offset) + usize::from(code - start) * 2;
    let glyph = reader.u16_at(index)?;
    // A zero here means genuinely unmapped, and must not have the delta added.
    (glyph != 0).then(|| GlyphId(glyph.wrapping_add(delta)))
}

/// Format 12: segmented coverage over the whole of Unicode.
fn lookup_format12(data: &[u8], code: u32) -> Option<GlyphId> {
    let reader = Reader::new(data);
    let groups = reader.u32_at(12)? as usize;
    let base = 16;

    let mut lo = 0usize;
    let mut hi = groups;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = base + mid * 12;
        let start = reader.u32_at(at)?;
        let end = reader.u32_at(at + 4)?;
        if code < start {
            hi = mid;
        } else if code > end {
            lo = mid + 1;
        } else {
            let start_glyph = reader.u32_at(at + 8)?;
            let glyph = start_glyph.checked_add(code - start)?;
            return u16::try_from(glyph).ok().map(GlyphId);
        }
    }
    None
}

/// Format 14: variation sequences.
fn lookup_format14(data: &[u8], base: u32, selector: u32) -> Variation {
    let reader = Reader::new(data);
    let Some(count) = reader.u32_at(6) else { return Variation::Unsupported };

    // Records are sorted by selector.
    let mut lo = 0u32;
    let mut hi = count;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = 10 + (mid as usize) * 11;
        let Some(this) = read_u24(&reader, at) else { return Variation::Unsupported };
        if this < selector {
            lo = mid + 1;
        } else if this > selector {
            hi = mid;
        } else {
            let default_offset = reader.u32_at(at + 3).unwrap_or(0) as usize;
            let non_default_offset = reader.u32_at(at + 7).unwrap_or(0) as usize;

            // A non-default mapping names a specific glyph; check it first
            // because it is the more specific answer.
            if non_default_offset != 0
                && let Some(glyph) = lookup_non_default(&reader, non_default_offset, base)
            {
                return Variation::Glyph(glyph);
            }
            if default_offset != 0 && in_default_ranges(&reader, default_offset, base) {
                return Variation::UseDefault;
            }
            return Variation::Unsupported;
        }
    }
    Variation::Unsupported
}

/// Searches a format 14 non-default UVS table.
fn lookup_non_default(reader: &Reader<'_>, offset: usize, base: u32) -> Option<GlyphId> {
    let count = reader.u32_at(offset)?;
    let base_at = offset + 4;
    let mut lo = 0u32;
    let mut hi = count;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = base_at + (mid as usize) * 5;
        let value = read_u24(reader, at)?;
        if value < base {
            lo = mid + 1;
        } else if value > base {
            hi = mid;
        } else {
            return reader.u16_at(at + 3).map(GlyphId);
        }
    }
    None
}

/// Whether a character falls in a format 14 default UVS range.
fn in_default_ranges(reader: &Reader<'_>, offset: usize, base: u32) -> bool {
    let Some(count) = reader.u32_at(offset) else { return false };
    let base_at = offset + 4;
    let mut lo = 0u32;
    let mut hi = count;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = base_at + (mid as usize) * 4;
        let Some(start) = read_u24(reader, at) else { return false };
        let Some(additional) = reader.data().get(at + 3).copied() else { return false };
        let end = start + u32::from(additional);
        if base < start {
            hi = mid;
        } else if base > end {
            lo = mid + 1;
        } else {
            return true;
        }
    }
    false
}

/// Reads a 24-bit big-endian value, the width format 14 uses for codepoints.
fn read_u24(reader: &Reader<'_>, at: usize) -> Option<u32> {
    let bytes = reader.data().get(at..at + 3)?;
    Some(u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a format 4 subtable from explicit segments.
    ///
    /// Every segment uses the arithmetic delta form, which is what real fonts
    /// use for contiguous ranges.
    fn format4(segments: &[(u16, u16, u16)]) -> Vec<u8> {
        // A format 4 table must end with a 0xFFFF sentinel segment.
        let mut segments = segments.to_vec();
        segments.push((0xFFFF, 0xFFFF, 1));
        let n = segments.len();

        let mut data = Vec::new();
        data.extend_from_slice(&4u16.to_be_bytes());
        data.extend_from_slice(&0u16.to_be_bytes()); // length, unused here
        data.extend_from_slice(&0u16.to_be_bytes()); // language
        data.extend_from_slice(&((n * 2) as u16).to_be_bytes());
        data.extend_from_slice(&[0; 6]); // searchRange etc
        for &(_, end, _) in &segments {
            data.extend_from_slice(&end.to_be_bytes());
        }
        data.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
        for &(start, _, _) in &segments {
            data.extend_from_slice(&start.to_be_bytes());
        }
        for &(start, _, glyph) in &segments {
            // delta maps start -> glyph
            data.extend_from_slice(&glyph.wrapping_sub(start).to_be_bytes());
        }
        for _ in &segments {
            data.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset
        }
        data
    }

    /// Builds a format 12 subtable from groups of (start, end, start glyph).
    fn format12(groups: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&12u16.to_be_bytes());
        data.extend_from_slice(&0u16.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes()); // length
        data.extend_from_slice(&0u32.to_be_bytes()); // language
        data.extend_from_slice(&(groups.len() as u32).to_be_bytes());
        for &(start, end, glyph) in groups {
            data.extend_from_slice(&start.to_be_bytes());
            data.extend_from_slice(&end.to_be_bytes());
            data.extend_from_slice(&glyph.to_be_bytes());
        }
        data
    }

    #[test]
    fn format4_maps_within_a_segment() {
        // 'A'..'Z' -> glyphs 36..61, the usual arrangement.
        let table = format4(&[(0x41, 0x5A, 36)]);
        assert_eq!(lookup_format4(&table, 0x41), Some(GlyphId(36)));
        assert_eq!(lookup_format4(&table, 0x42), Some(GlyphId(37)));
        assert_eq!(lookup_format4(&table, 0x5A), Some(GlyphId(61)));
    }

    #[test]
    fn format4_rejects_characters_between_segments() {
        let table = format4(&[(0x41, 0x5A, 36), (0x61, 0x7A, 68)]);
        // '_' is 0x5F, in the gap.
        assert_eq!(lookup_format4(&table, 0x5F), None);
        assert_eq!(lookup_format4(&table, 0x61), Some(GlyphId(68)));
    }

    #[test]
    fn format4_cannot_address_above_the_bmp() {
        // The reason format 12 exists. Truncating the codepoint to 16 bits
        // instead would map an emoji onto whatever glyph shares its low bits.
        let table = format4(&[(0x00, 0xFF, 1)]);
        assert_eq!(lookup_format4(&table, 0x1_F600), None);
    }

    #[test]
    fn format4_handles_several_segments() {
        let table = format4(&[(0x20, 0x2F, 3), (0x41, 0x5A, 36), (0x3B1, 0x3C9, 900)]);
        assert_eq!(lookup_format4(&table, 0x20), Some(GlyphId(3)));
        assert_eq!(lookup_format4(&table, 0x4D), Some(GlyphId(48)));
        // Greek: pres1 uses alpha, beta, gamma, mu and xi directly.
        assert_eq!(lookup_format4(&table, 0x3B1), Some(GlyphId(900)));
        assert_eq!(lookup_format4(&table, 0x3BC), Some(GlyphId(911)));
    }

    #[test]
    fn format12_maps_above_the_bmp() {
        // Emoji live here; this is what format 4 cannot do.
        let table = format12(&[(0x20, 0x7E, 3), (0x1_F600, 0x1_F64F, 5000)]);
        assert_eq!(lookup_format12(&table, 0x41), Some(GlyphId(36)));
        assert_eq!(lookup_format12(&table, 0x1_F600), Some(GlyphId(5000)));
        assert_eq!(lookup_format12(&table, 0x1_F601), Some(GlyphId(5001)));
        assert_eq!(lookup_format12(&table, 0x1_F700), None);
    }

    #[test]
    fn a_lying_group_count_is_bounded_by_the_table() {
        // `numGroups` is a `u32` and nothing in the file has to agree with it.
        // Four billion iterations of a failed read is a hang, not a diagnostic
        // (§34), so the table's own length bounds the walk. This test taking
        // longer than a moment *is* the failure.
        let mut table = format12(&[(0x41, 0x42, 5)]);
        table[12..16].copy_from_slice(&u32::MAX.to_be_bytes());

        let start = std::time::Instant::now();
        let found = enumerate_format12(&table);
        assert!(start.elapsed().as_secs() < 5, "enumeration took {:?}", start.elapsed());
        assert_eq!(found, vec![('A', GlyphId(5)), ('B', GlyphId(6))], "the real group was lost");
    }

    #[test]
    fn a_group_whose_glyph_ids_overflow_is_skipped_whole() {
        // `startGlyphID + (code - startCharCode)` is unchecked in the file. A
        // group that runs off the end of the glyph id space must be dropped
        // rather than wrapped into a plausible wrong glyph.
        let table = format12(&[(0x41, 0x43, u32::MAX - 1), (0x61, 0x62, 7)]);
        let found = enumerate_format12(&table);
        assert_eq!(found, vec![('a', GlyphId(7)), ('b', GlyphId(8))], "got {found:?}");
    }

    #[test]
    fn format12_refuses_a_glyph_index_that_does_not_fit() {
        // Glyph indices are 16-bit; a group claiming otherwise is corrupt and
        // must not wrap into a valid-looking index.
        let table = format12(&[(0x41, 0x42, 70000)]);
        assert_eq!(lookup_format12(&table, 0x41), None);
    }

    #[test]
    fn format4_enumeration_is_bounded_however_many_segments_overlap() {
        // 4000 segments each claiming the whole plane is 262 million entries --
        // 1.9 GB of `Vec` from a 64 KB table. The segments are also descending
        // and overlapping, which no format 4 table is allowed to be, so what
        // comes back is the first segment and nothing after it.
        let segments: Vec<(u16, u16, u16)> =
            (0..4000u16).map(|i| (0, 0xFFFE, i.wrapping_add(1))).collect();
        let table = format4(&segments);

        let start = std::time::Instant::now();
        let found = enumerate_format4(&table);
        assert!(found.len() <= MAX_ENUMERATED, "{} entries enumerated", found.len());
        // One segment's worth and no more: 0x0000..=0xFFFE less the 2048
        // surrogates, which are not characters.
        assert_eq!(found.len(), 0xFFFF - 2048, "the overlapping segments were not refused");
        assert!(start.elapsed().as_secs() < 5, "enumeration did not terminate promptly");
    }

    #[test]
    fn format4_keeps_the_first_of_two_segments_that_claim_one_character() {
        // The reverse map is a lookup by glyph, so a duplicated character must
        // not be able to displace the real one.
        let table = format4(&[(0x41, 0x42, 10), (0x41, 0x42, 90)]);
        let found = enumerate_format4(&table);
        assert_eq!(found, vec![('A', GlyphId(10)), ('B', GlyphId(11))], "got {found:?}");
    }

    #[test]
    fn format12_enumeration_is_bounded_however_wide_the_groups() {
        // The group *count* is already bounded by the table's length; the codes
        // inside them are not, and one group may span every plane there is.
        let groups: Vec<(u32, u32, u32)> = (0..64u32).map(|i| (0, 0x10_FFFF, i + 1)).collect();
        let table = format12(&groups);

        let start = std::time::Instant::now();
        let found = enumerate_format12(&table);
        assert!(found.len() <= MAX_ENUMERATED, "{} entries enumerated", found.len());
        assert!(start.elapsed().as_secs() < 5, "enumeration did not terminate promptly");

        // And one honest group is enumerated to the end of what a 16-bit glyph
        // id can name, so the bound is not quietly truncating a real font.
        let whole = enumerate_format12(&format12(&[(0, 0x10_FFFF, 1)]));
        assert!(whole.len() > 60_000, "only {} characters", whole.len());
    }

    #[test]
    fn empty_tables_map_nothing() {
        assert_eq!(lookup_format12(&format12(&[]), 0x41), None);
        assert_eq!(lookup_format4(&[], 0x41), None);
        assert_eq!(lookup_format12(&[], 0x41), None);
    }

    #[test]
    fn truncated_subtables_do_not_panic() {
        // §34: malformed font data must produce a miss, not a crash.
        let table = format4(&[(0x41, 0x5A, 36)]);
        for cut in 0..table.len() {
            let _ = lookup_format4(&table[..cut], 0x4D);
        }
        let table = format12(&[(0x41, 0x5A, 36)]);
        for cut in 0..table.len() {
            let _ = lookup_format12(&table[..cut], 0x4D);
        }
    }

    /// Builds a format 14 subtable with one selector.
    fn format14(selector: u32, non_default: &[(u32, u16)], default: &[(u32, u8)]) -> Vec<u8> {
        let record_end = 10 + 11;
        let non_default_offset = if non_default.is_empty() { 0 } else { record_end };
        let non_default_len = if non_default.is_empty() { 0 } else { 4 + non_default.len() * 5 };
        let default_offset = if default.is_empty() { 0 } else { record_end + non_default_len };

        let mut data = Vec::new();
        data.extend_from_slice(&14u16.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes()); // length
        data.extend_from_slice(&1u32.to_be_bytes()); // one selector record
        data.extend_from_slice(&selector.to_be_bytes()[1..4]); // u24
        data.extend_from_slice(&(default_offset as u32).to_be_bytes());
        data.extend_from_slice(&(non_default_offset as u32).to_be_bytes());

        if !non_default.is_empty() {
            data.extend_from_slice(&(non_default.len() as u32).to_be_bytes());
            for &(value, glyph) in non_default {
                data.extend_from_slice(&value.to_be_bytes()[1..4]);
                data.extend_from_slice(&glyph.to_be_bytes());
            }
        }
        if !default.is_empty() {
            data.extend_from_slice(&(default.len() as u32).to_be_bytes());
            for &(start, additional) in default {
                data.extend_from_slice(&start.to_be_bytes()[1..4]);
                data.push(additional);
            }
        }
        data
    }

    #[test]
    fn a_variation_selector_resolves_to_a_specific_glyph() {
        // pres1 writes the mountain as U+26F0 U+FE0F. The selector is what asks
        // for the colour glyph; ignoring it silently renders the wrong one.
        let table = format14(0xFE0F, &[(0x26F0, 4321)], &[]);
        assert_eq!(lookup_format14(&table, 0x26F0, 0xFE0F), Variation::Glyph(GlyphId(4321)));
    }

    #[test]
    fn a_default_variation_range_says_use_the_default_glyph() {
        let table = format14(0xFE0E, &[], &[(0x26F0, 3)]);
        assert_eq!(lookup_format14(&table, 0x26F0, 0xFE0E), Variation::UseDefault);
        assert_eq!(lookup_format14(&table, 0x26F3, 0xFE0E), Variation::UseDefault);
        assert_eq!(lookup_format14(&table, 0x26F4, 0xFE0E), Variation::Unsupported);
    }

    #[test]
    fn an_unknown_selector_is_unsupported_rather_than_wrong() {
        let table = format14(0xFE0F, &[(0x26F0, 4321)], &[]);
        assert_eq!(lookup_format14(&table, 0x26F0, 0xFE0E), Variation::Unsupported);
        assert_eq!(lookup_format14(&table, 0x1234, 0xFE0F), Variation::Unsupported);
    }

    #[test]
    fn truncated_format14_does_not_panic() {
        let table = format14(0xFE0F, &[(0x26F0, 4321)], &[(0x2600, 5)]);
        for cut in 0..table.len() {
            let _ = lookup_format14(&table[..cut], 0x26F0, 0xFE0F);
        }
    }
}
