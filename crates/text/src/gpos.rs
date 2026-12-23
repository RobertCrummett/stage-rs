//! GPOS: glyph positioning, currently the `kern` feature only.
//!
//! §6 lists shaping as a stage of the text pipeline that must not be skipped.
//! Kerning is the part of it the reference decks visibly need: without it,
//! pairs like `AV`, `To` and `f(` sit at their nominal advances and the
//! typography looks amateur at title sizes.
//!
//! # Why GPOS and not the legacy `kern` table
//!
//! Both exist. Measured across the fonts the decks use:
//!
//! | font | `kern` | GPOS `kern` feature |
//! |---|---|---|
//! | Arial, Arial Bold, Times, Segoe UI | yes | yes |
//! | New Computer Modern Math | **no** | yes |
//!
//! The maths font ships no legacy `kern` table at all, so implementing that
//! one would leave every equation unkerned — the exact content §7 cares most
//! about. GPOS is the required path; the legacy table would be pure duplication
//! and is deliberately not implemented.
//!
//! **Correction, 2026-10-23.** The table above was measured on Windows. A
//! Mac's Times New Roman (Monotype's 5.01) has a GPOS table with no `kern`
//! feature in it and keeps its pairs in the legacy table alone, so on a Mac
//! Times was set unkerned. GPOS stays the path; the legacy table is now read
//! as a fallback, only for a font whose GPOS kerns nothing (`crate::kern`).
//!
//! # Scope
//!
//! Lookup type 2 (pair adjustment), formats 1 and 2, reached through type 9
//! (extension positioning) where the font uses it — Arial's GPOS is 120 KB and
//! does. Only the first glyph's `XAdvance` is read, because that is what
//! horizontal kerning is; `YAdvance`, placement and device tables are parsed
//! past, not applied.
//!
//! # How lookups compose
//!
//! The specification's model is a *sequence* of lookups applied in LookupList
//! index order, each one adjusting what the previous one left. Within a single
//! lookup the subtables are alternatives — the first one covering the pair
//! wins, and a covered pair with a zero adjustment is a deliberate "do not kern
//! these" rather than a miss.
//!
//! So [`Gpos::kern`] sums one value per lookup rather than returning the first
//! it finds anywhere. The difference is invisible in the fonts here, whose
//! `kern` feature resolves to a single lookup; it is not invisible in a font
//! whose second lookup refines a pair the first has already moved.
//!
//! Lookups are also visited in index order rather than in the order the feature
//! list happens to name them, because that order is the one the specification
//! defines composition against.
//!
//! Mark attachment (`mark`, `mkmk`) is present in these fonts and is *not*
//! implemented. It matters for diacritics, which the decks do not use. When it
//! is needed it becomes another lookup type here rather than a rewrite.
//!
//! # Feature selection
//!
//! A correct shaper resolves script → language system → feature indices. This
//! collects every feature tagged `kern` in the feature list instead. For
//! horizontal kerning of Latin, Greek and mathematics that is equivalent, since
//! these fonts do not vary `kern` by script. It is recorded as a simplification
//! rather than presented as complete: complex-script shaping will need the real
//! resolution, and that is where it belongs.

use crate::coverage::{ClassDef, Coverage};
use crate::{Error, GlyphId, Reader, Tag, tags};

/// The `kern` feature tag within GPOS. Distinct from the `kern` *table* tag.
const KERN_FEATURE: Tag = Tag::new(b"kern");

/// Lookup type 2: pair adjustment.
const LOOKUP_PAIR: u16 = 2;
/// Lookup type 9: extension positioning, a `u32` indirection to another type.
const LOOKUP_EXTENSION: u16 = 9;

/// `ValueRecord` flag for a horizontal advance adjustment on the glyph.
const VALUE_X_ADVANCE: u16 = 0x0004;
/// Flags for the fields that precede `XAdvance` in a `ValueRecord`.
const VALUE_BEFORE_X_ADVANCE: u16 = 0x0003;

/// Bytes a `ValueRecord` occupies, given its format mask.
///
/// The format is a bitmask; every set bit contributes one `i16` field, in bit
/// order. There is no length field, so this is the only way to step over one.
fn value_size(format: u16) -> usize {
    usize::from(format.count_ones() as u16) * 2
}

/// The offset of `XAdvance` within a `ValueRecord`, if it is present at all.
fn x_advance_offset(format: u16) -> Option<usize> {
    (format & VALUE_X_ADVANCE != 0)
        .then(|| usize::from((format & VALUE_BEFORE_X_ADVANCE).count_ones() as u16) * 2)
}

/// The GPOS table, reduced to the pair-adjustment subtables of the `kern`
/// feature.
///
/// Subtable offsets are resolved once at parse time — including through
/// extension lookups — so a kern query is a walk over a short `Vec` rather than
/// a re-traversal of the script, feature and lookup lists.
#[derive(Clone)]
pub struct Gpos<'a> {
    reader: Reader<'a>,
    /// Absolute offsets of the type-2 subtables belonging to the `kern`
    /// feature, grouped by the lookup that owns them and ordered by lookup
    /// index. The grouping is what carries the distinction the module note
    /// describes: subtables within a group are alternatives, groups accumulate.
    lookups: Vec<Vec<usize>>,
}

impl<'a> Gpos<'a> {
    /// Parses the GPOS table of a font.
    ///
    /// A font without GPOS, or with one we cannot make sense of, is not an
    /// error: it means no kerning. §34 forbids failing a presentation over it.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        let reader = Reader::new(data);
        let mut gpos = Self { reader, lookups: Vec::new() };

        let Some(feature_list) = reader.u16_at(6).map(usize::from) else {
            return Ok(gpos);
        };
        let Some(lookup_list) = reader.u16_at(8).map(usize::from) else {
            return Ok(gpos);
        };

        // Every feature tagged `kern`, in feature-list order. See the module
        // note on why this skips script/langsys resolution.
        let mut lookup_indices: Vec<u16> = Vec::new();
        if let Some(count) = reader.u16_at(feature_list) {
            for i in 0..usize::from(count) {
                let rec = feature_list + 2 + i * 6;
                let Some(tag) = Self::tag_at(&reader, rec) else { continue };
                if tag != KERN_FEATURE {
                    continue;
                }
                let Some(feature) = reader.u16_at(rec + 4).map(usize::from) else { continue };
                let feature = feature_list + feature;
                let Some(n) = reader.u16_at(feature + 2) else { continue };
                for j in 0..usize::from(n) {
                    if let Some(index) = reader.u16_at(feature + 4 + j * 2)
                        && !lookup_indices.contains(&index)
                    {
                        lookup_indices.push(index);
                    }
                }
            }
        }

        // Feature records are free to name their lookups in any order, and two
        // `kern` features may name overlapping sets. Composition is defined
        // against the LookupList order, so sort into it here rather than
        // inheriting whatever order the feature list happened to use.
        lookup_indices.sort_unstable();

        for index in lookup_indices {
            gpos.collect_lookup(lookup_list, index);
        }
        Ok(gpos)
    }

    fn tag_at(reader: &Reader<'a>, pos: usize) -> Option<Tag> {
        let mut r = Reader::at(reader.data(), pos);
        r.tag()
    }

    /// Resolves one lookup into concrete type-2 subtable offsets, following
    /// extension indirections.
    fn collect_lookup(&mut self, lookup_list: usize, index: u16) {
        let Some(count) = self.reader.u16_at(lookup_list) else { return };
        if index >= count {
            return;
        }
        let Some(offset) = self.reader.u16_at(lookup_list + 2 + usize::from(index) * 2) else {
            return;
        };
        let lookup = lookup_list + usize::from(offset);
        let (Some(kind), Some(subtables)) =
            (self.reader.u16_at(lookup), self.reader.u16_at(lookup + 4))
        else {
            return;
        };

        let mut group: Vec<usize> = Vec::new();
        for i in 0..usize::from(subtables) {
            let Some(sub) = self.reader.u16_at(lookup + 6 + i * 2) else { continue };
            let sub = lookup + usize::from(sub);
            match kind {
                LOOKUP_PAIR => group.push(sub),
                LOOKUP_EXTENSION => {
                    // posFormat(2), extensionLookupType(2), extensionOffset(4),
                    // the offset being from the start of the extension subtable.
                    let (Some(inner), Some(delta)) =
                        (self.reader.u16_at(sub + 2), self.reader.u32_at(sub + 4))
                    else {
                        continue;
                    };
                    if inner == LOOKUP_PAIR {
                        group.push(sub + delta as usize);
                    }
                }
                _ => {}
            }
        }
        // A lookup of some other type contributes no group at all, so an empty
        // one never sits in the list pretending to be a kerning lookup.
        if !group.is_empty() {
            self.lookups.push(group);
        }
    }

    /// Whether the font carries any pair kerning at all.
    pub fn has_kerning(&self) -> bool {
        !self.lookups.is_empty()
    }

    /// The number of pair-adjustment subtables found. Diagnostic only.
    pub fn subtable_count(&self) -> usize {
        self.lookups.iter().map(Vec::len).sum()
    }

    /// The number of lookups contributing them. Diagnostic only.
    pub fn lookup_count(&self) -> usize {
        self.lookups.len()
    }

    /// The horizontal adjustment to apply between two glyphs, in font units.
    ///
    /// Zero means no kerning, which is by far the common case: fonts kern a
    /// small fraction of possible pairs.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> i16 {
        let mut total = 0i16;
        for lookup in &self.lookups {
            for &sub in lookup {
                if let Some(value) = self.kern_in(sub, left, right) {
                    // A subtable that covers the pair is authoritative for its
                    // lookup, even when its adjustment is zero: subtables
                    // within one lookup are alternatives, and continuing would
                    // let a later one override a deliberate "do not kern these".
                    //
                    // Saturating because the sum is font-stated and a wrap
                    // would throw a glyph across the slide rather than merely
                    // mis-space it.
                    total = total.saturating_add(value);
                    break;
                }
            }
        }
        total
    }

    /// Looks a pair up in one subtable. `None` means "this subtable does not
    /// cover the pair", which is different from "covers it, adjustment zero".
    fn kern_in(&self, base: usize, left: GlyphId, right: GlyphId) -> Option<i16> {
        let r = &self.reader;
        let format = r.u16_at(base)?;
        let coverage = usize::from(r.u16_at(base + 2)?);
        let value1 = r.u16_at(base + 4)?;
        let value2 = r.u16_at(base + 6)?;
        let index = Coverage::new(*r, base + coverage).index(left)?;

        let x_advance = x_advance_offset(value1);
        let record = value_size(value1) + value_size(value2);

        match format {
            1 => {
                let sets = r.u16_at(base + 8)?;
                if index >= sets {
                    return None;
                }
                let set = base + usize::from(r.u16_at(base + 10 + usize::from(index) * 2)?);
                let pairs = usize::from(r.u16_at(set)?);
                // PairValueRecords are sorted by secondGlyph, so binary search.
                let stride = 2 + record;
                let mut lo = 0usize;
                let mut hi = pairs;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let at = set + 2 + mid * stride;
                    let second = r.u16_at(at)?;
                    match second.cmp(&right.0) {
                        std::cmp::Ordering::Less => lo = mid + 1,
                        std::cmp::Ordering::Greater => hi = mid,
                        std::cmp::Ordering::Equal => {
                            return Some(match x_advance {
                                Some(d) => r.u16_at(at + 2 + d)? as i16,
                                None => 0,
                            });
                        }
                    }
                }
                None
            }
            2 => {
                let class1_offset = usize::from(r.u16_at(base + 8)?);
                let class2_offset = usize::from(r.u16_at(base + 10)?);
                let class1_count = r.u16_at(base + 12)?;
                let class2_count = r.u16_at(base + 14)?;

                let c1 = ClassDef::new(*r, base + class1_offset).class(left);
                let c2 = ClassDef::new(*r, base + class2_offset).class(right);
                if c1 >= class1_count || c2 >= class2_count {
                    return None;
                }

                // A rectangular class1_count x class2_count matrix of records.
                let row = usize::from(c1) * usize::from(class2_count) * record;
                let cell = base + 16 + row + usize::from(c2) * record;
                Some(match x_advance {
                    Some(d) => r.u16_at(cell + d)? as i16,
                    None => 0,
                })
            }
            _ => None,
        }
    }
}

impl std::fmt::Debug for Gpos<'_> {
    /// Shows what the table resolved to rather than its bytes: the raw slice is
    /// tens of kilobytes and tells a reader nothing.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gpos")
            .field("lookups", &self.lookups.len())
            .field("pair_subtables", &self.subtable_count())
            .finish()
    }
}

/// Locates and parses GPOS from a table directory, if present.
pub fn parse<'a>(directory: &crate::Directory<'a>) -> Option<Gpos<'a>> {
    let data = directory.table(tags::GPOS)?;
    Gpos::parse(data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_size_counts_every_set_bit() {
        assert_eq!(value_size(0x0000), 0);
        assert_eq!(value_size(0x0004), 2, "XAdvance alone");
        assert_eq!(value_size(0x0005), 4, "XPlacement and XAdvance");
        assert_eq!(value_size(0x00FF), 16, "all eight fields");
    }

    #[test]
    fn x_advance_offset_skips_only_preceding_fields() {
        assert_eq!(x_advance_offset(0x0004), Some(0), "first field present");
        assert_eq!(x_advance_offset(0x0005), Some(2), "XPlacement precedes it");
        assert_eq!(x_advance_offset(0x0007), Some(4), "both placements precede it");
        assert_eq!(x_advance_offset(0x000C), Some(0), "YAdvance follows, so no shift");
        assert_eq!(x_advance_offset(0x0003), None, "not present at all");
    }

    /// A coverage table listing one glyph, format 1.
    fn coverage(glyphs: &[u16]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&(glyphs.len() as u16).to_be_bytes());
        for &glyph in glyphs {
            data.extend_from_slice(&glyph.to_be_bytes());
        }
        data
    }

    /// A type-2 format-1 subtable adjusting one pair's `XAdvance`.
    fn pair_subtable(left: u16, right: u16, adjustment: i16) -> Vec<u8> {
        // posFormat, coverageOffset, valueFormat1, valueFormat2, pairSetCount,
        // one pairSetOffset -- twelve bytes, then the six-byte pair set (a
        // count and one four-byte record), then the coverage table.
        let set_at = 12u16;
        let coverage_at = set_at + 6;
        let mut data = Vec::new();
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&coverage_at.to_be_bytes());
        data.extend_from_slice(&VALUE_X_ADVANCE.to_be_bytes()); // XAdvance on the first glyph
        data.extend_from_slice(&0u16.to_be_bytes()); // nothing on the second
        data.extend_from_slice(&1u16.to_be_bytes()); // one pair set
        data.extend_from_slice(&set_at.to_be_bytes());

        data.extend_from_slice(&1u16.to_be_bytes()); // one PairValueRecord
        data.extend_from_slice(&right.to_be_bytes());
        data.extend_from_slice(&adjustment.to_be_bytes());

        data.extend_from_slice(&coverage(&[left]));
        data
    }

    /// A GPOS table whose `kern` feature names each of `lookups`, every one of
    /// them a type-2 lookup holding the subtables given for it.
    fn gpos_with_lookups(lookups: &[Vec<Vec<u8>>]) -> Vec<u8> {
        let n = lookups.len();
        // Header, then the feature list, then the lookup list, then the lookups
        // and their subtables. Everything is laid out first so the offsets can
        // be written as they are reached.
        let feature_list_at = 10usize;
        let feature_list_len = 2 + 6 + 4 + n * 2; // count, one record, feature table
        let lookup_list_at = feature_list_at + feature_list_len;
        let lookup_list_len = 2 + n * 2;
        let mut lookup_at = Vec::new();
        let mut at = lookup_list_at + lookup_list_len;
        for lookup in lookups {
            lookup_at.push(at);
            // type, flag, subtable count, one offset each.
            at += 6 + lookup.len() * 2;
        }
        let mut subtable_at: Vec<Vec<usize>> = Vec::new();
        for lookup in lookups {
            let mut group = Vec::new();
            for sub in lookup {
                group.push(at);
                at += sub.len();
            }
            subtable_at.push(group);
        }

        let mut data = Vec::new();
        data.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // version
        data.extend_from_slice(&0u16.to_be_bytes()); // scriptList, unread
        data.extend_from_slice(&(feature_list_at as u16).to_be_bytes());
        data.extend_from_slice(&(lookup_list_at as u16).to_be_bytes());

        // Feature list: one `kern` feature naming every lookup.
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&KERN_FEATURE.0);
        data.extend_from_slice(&8u16.to_be_bytes()); // the feature table follows
        data.extend_from_slice(&0u16.to_be_bytes()); // featureParams
        data.extend_from_slice(&(n as u16).to_be_bytes());
        for i in 0..n {
            data.extend_from_slice(&(i as u16).to_be_bytes());
        }

        // Lookup list.
        data.extend_from_slice(&(n as u16).to_be_bytes());
        for &lookup in &lookup_at {
            data.extend_from_slice(&((lookup - lookup_list_at) as u16).to_be_bytes());
        }
        for (i, &lookup) in lookup_at.iter().enumerate() {
            data.extend_from_slice(&LOOKUP_PAIR.to_be_bytes());
            data.extend_from_slice(&0u16.to_be_bytes()); // lookupFlag
            data.extend_from_slice(&(lookups[i].len() as u16).to_be_bytes());
            for &sub in &subtable_at[i] {
                data.extend_from_slice(&((sub - lookup) as u16).to_be_bytes());
            }
        }
        for lookup in lookups {
            for sub in lookup {
                data.extend_from_slice(sub);
            }
        }
        data
    }

    #[test]
    fn adjustments_accumulate_across_lookups() {
        // The specification's model is a sequence of lookups, each adjusting
        // what the last left. Returning the first value found anywhere makes a
        // font whose second lookup refines a pair the first moved come out at
        // the first lookup's value, silently.
        let data =
            gpos_with_lookups(&[vec![pair_subtable(1, 2, -30)], vec![pair_subtable(1, 2, -12)]]);
        let gpos = Gpos::parse(&data).expect("parses");
        assert_eq!(gpos.lookup_count(), 2, "both lookups should be found");
        assert_eq!(gpos.subtable_count(), 2);
        assert_eq!(gpos.kern(GlyphId(1), GlyphId(2)), -42, "the two should sum");
        assert_eq!(gpos.kern(GlyphId(2), GlyphId(1)), 0, "and an uncovered pair stays put");
    }

    #[test]
    fn within_one_lookup_the_first_covering_subtable_wins() {
        // Subtables of one lookup are alternatives rather than a sequence, so a
        // pair both cover is adjusted once and by the first of them.
        let data = gpos_with_lookups(&[vec![pair_subtable(1, 2, -30), pair_subtable(1, 2, -12)]]);
        let gpos = Gpos::parse(&data).expect("parses");
        assert_eq!(gpos.lookup_count(), 1);
        assert_eq!(gpos.subtable_count(), 2);
        assert_eq!(gpos.kern(GlyphId(1), GlyphId(2)), -30, "the first should win outright");
    }

    #[test]
    fn a_covered_pair_adjusted_by_zero_ends_its_lookup() {
        // A zero is a deliberate "do not kern these", not a miss: the second
        // subtable of the same lookup must not get a turn.
        let data = gpos_with_lookups(&[vec![pair_subtable(1, 2, 0), pair_subtable(1, 2, -12)]]);
        let gpos = Gpos::parse(&data).expect("parses");
        assert_eq!(gpos.kern(GlyphId(1), GlyphId(2)), 0, "a later subtable overrode the zero");
    }

    #[test]
    fn malformed_data_yields_no_kerning_rather_than_an_error() {
        // §34: a corrupt font must degrade, not crash the presentation.
        for data in [&b""[..], &b"\0\0"[..], &[0xFF; 32][..]] {
            let gpos = Gpos::parse(data).expect("must not error");
            assert_eq!(gpos.kern(GlyphId(1), GlyphId(2)), 0);
        }
    }
}
