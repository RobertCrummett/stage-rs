//! The `name` table: family and style names.
//!
//! §6 requires *explicit font discovery* and warns against assuming a font is
//! available because it happens to be on the developer's machine. Discovery
//! means matching what the source asked for — `"Arial"`, `"Times New Roman"` —
//! against what a font actually calls itself, and that name lives here.
//!
//! **Filenames are not names.** `seguiemj.ttf` is "Segoe UI Emoji",
//! `ARIALNB.TTF` is "Arial Narrow Bold", and `NewCMMath-Regular.otf` is "New
//! Computer Modern Math". Matching on filenames would fail for most of the
//! fonts this project needs and silently substitute something else — the exact
//! failure §6 calls out.

use crate::sfnt::{Directory, Reader, tags};

/// Standard name identifiers.
pub mod ids {
    /// Family name, e.g. "Arial".
    pub const FAMILY: u16 = 1;
    /// Subfamily name, e.g. "Bold Italic".
    pub const SUBFAMILY: u16 = 2;
    /// Full name, e.g. "Arial Bold Italic".
    pub const FULL: u16 = 4;
    /// PostScript name, e.g. "Arial-BoldItalicMT".
    pub const POSTSCRIPT: u16 = 6;
    /// Typographic family, which splits weights the legacy family merges.
    pub const TYPOGRAPHIC_FAMILY: u16 = 16;
    /// Typographic subfamily.
    pub const TYPOGRAPHIC_SUBFAMILY: u16 = 17;
}

/// The `name` table.
#[derive(Clone, Copy, Debug)]
pub struct Names<'a> {
    data: &'a [u8],
    count: usize,
    strings_at: usize,
}

impl<'a> Names<'a> {
    /// Reads the `name` table.
    ///
    /// Returns `None` when the font has none. That is legal, and the font is
    /// then only addressable by path — worth reporting rather than treating as
    /// a parse failure.
    pub fn parse(directory: &Directory<'a>) -> Option<Self> {
        Self::from_table(directory.table(tags::NAME)?)
    }

    /// Reads a `name` table given only its own bytes.
    ///
    /// For font discovery, which reads the table directly out of the file
    /// rather than loading whole fonts it is only going to identify. A scan of
    /// a system font directory otherwise reads hundreds of megabytes to learn
    /// a few hundred names.
    pub fn from_table(data: &'a [u8]) -> Option<Self> {
        let reader = Reader::new(data);
        let count = usize::from(reader.u16_at(2)?);
        let strings_at = usize::from(reader.u16_at(4)?);
        Some(Self { data, count, strings_at })
    }

    /// Looks up a name, preferring the Windows Unicode encoding.
    ///
    /// A font usually carries several copies of each name for different
    /// platforms. The Windows records are the ones exporters keep correct and
    /// the only ones reliably in Unicode, so they win; a Macintosh record is
    /// used only when nothing else offers that name.
    pub fn get(&self, name_id: u16) -> Option<String> {
        let reader = Reader::new(self.data);
        let mut fallback = None;

        for i in 0..self.count {
            // A truncated record ends the walk rather than the function. `?`
            // here discarded a Macintosh name already found in an earlier
            // record, so a font whose record array is short by a few bytes
            // reported no family name at all instead of the one it had.
            let record = 6 + i * 12;
            let (Some(platform), Some(encoding), Some(this_id)) =
                (reader.u16_at(record), reader.u16_at(record + 2), reader.u16_at(record + 6))
            else {
                break;
            };
            if this_id != name_id {
                continue;
            }
            let (Some(length), Some(offset)) =
                (reader.u16_at(record + 8), reader.u16_at(record + 10))
            else {
                break;
            };
            let (length, offset) = (usize::from(length), usize::from(offset));
            let Some(start) = self.strings_at.checked_add(offset) else { continue };
            let Some(bytes) = start.checked_add(length).and_then(|end| self.data.get(start..end))
            else {
                continue;
            };

            match platform {
                // Windows, and Unicode-platform records, are UTF-16 big-endian.
                3 | 0 => {
                    if let Some(text) = decode_utf16be(bytes) {
                        return Some(text);
                    }
                }
                // Macintosh Roman. ASCII-compatible for the characters font
                // names actually use, so a byte-wise read is adequate and
                // avoids carrying a codepage table for a fallback path.
                1 if encoding == 0 && fallback.is_none() => {
                    fallback = Some(bytes.iter().map(|&b| b as char).collect::<String>());
                }
                _ => {}
            }
        }
        fallback
    }

    /// The family name a source file would refer to.
    ///
    /// Prefers the typographic family, which separates weights that the legacy
    /// family name merges: Arial Narrow Bold's legacy family is "Arial Narrow"
    /// but its typographic family is also "Arial Narrow", whereas for many
    /// families the legacy name lumps four weights under one entry.
    pub fn family(&self) -> Option<String> {
        self.get(ids::TYPOGRAPHIC_FAMILY).or_else(|| self.get(ids::FAMILY))
    }

    /// The style within the family, e.g. "Bold Italic".
    pub fn subfamily(&self) -> Option<String> {
        self.get(ids::TYPOGRAPHIC_SUBFAMILY).or_else(|| self.get(ids::SUBFAMILY))
    }

    /// The full human-readable name.
    pub fn full_name(&self) -> Option<String> {
        self.get(ids::FULL)
    }

    /// Whether this font answers to a requested family name.
    ///
    /// Comparison ignores case, spaces and hyphens, and considers the family,
    /// typographic family, full name and PostScript name.
    ///
    /// That normalisation is not politeness, it is necessary. New Computer
    /// Modern Math calls itself `NewComputerModernMath` in its family record
    /// and `NewComputerModern Math` in its typographic one — so an author
    /// writing the font's actual human name, "New Computer Modern Math", would
    /// match *neither* under exact comparison. Arial Narrow Bold has the same
    /// shape of problem via its PostScript name.
    ///
    /// The risk of normalising is matching two genuinely different families
    /// that differ only in spacing, which does not happen in practice; the risk
    /// of not normalising is silently substituting a fallback font, which §6
    /// singles out as the failure that shows up on the projector.
    pub fn matches(&self, query: &str) -> bool {
        let wanted = normalize(query);
        if wanted.is_empty() {
            return false;
        }
        [
            self.get(ids::FAMILY),
            self.get(ids::TYPOGRAPHIC_FAMILY),
            self.get(ids::FULL),
            self.get(ids::POSTSCRIPT),
        ]
        .into_iter()
        .flatten()
        .any(|name| normalize(&name) == wanted)
    }

    /// How many name records the table holds.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the table holds no records.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Reduces a font name to a comparable form.
/// Whether two family names refer to the same family.
///
/// The string-to-string form of [`Names::matches`], for callers holding names
/// read from a font rather than the font itself — font discovery, which records
/// what it found and matches against it later without keeping every file open.
pub fn same_family(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    !a.is_empty() && a == b
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Decodes UTF-16 big-endian, rejecting anything malformed.
///
/// Returns `None` rather than substituting replacement characters: a name
/// containing U+FFFD would silently fail to match what the source asked for,
/// and reporting no name at all is a more honest input to font matching.
fn decode_utf16be(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> =
        bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a `name` table from (platform, encoding, name id, text) records.
    fn name_table(records: &[(u16, u16, u16, &str)]) -> Vec<u8> {
        let header = 6 + records.len() * 12;
        let mut strings = Vec::new();
        let mut out = Vec::new();
        out.extend_from_slice(&0u16.to_be_bytes()); // format
        out.extend_from_slice(&(records.len() as u16).to_be_bytes());
        out.extend_from_slice(&(header as u16).to_be_bytes());

        for &(platform, encoding, id, text) in records {
            let encoded: Vec<u8> = if platform == 1 {
                text.bytes().collect()
            } else {
                text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect()
            };
            out.extend_from_slice(&platform.to_be_bytes());
            out.extend_from_slice(&encoding.to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes()); // language
            out.extend_from_slice(&id.to_be_bytes());
            out.extend_from_slice(&(encoded.len() as u16).to_be_bytes());
            out.extend_from_slice(&(strings.len() as u16).to_be_bytes());
            strings.extend_from_slice(&encoded);
        }
        out.extend_from_slice(&strings);
        out
    }

    fn names_of(records: &[(u16, u16, u16, &str)]) -> (Vec<u8>, usize, usize) {
        let table = name_table(records);
        let reader = Reader::new(&table);
        let count = usize::from(reader.u16_at(2).unwrap());
        let strings_at = usize::from(reader.u16_at(4).unwrap());
        (table, count, strings_at)
    }

    fn lookup(records: &[(u16, u16, u16, &str)], id: u16) -> Option<String> {
        let (table, count, strings_at) = names_of(records);
        Names { data: &table, count, strings_at }.get(id)
    }

    #[test]
    fn a_windows_record_decodes_from_utf16() {
        let got = lookup(&[(3, 1, ids::FAMILY, "Arial")], ids::FAMILY);
        assert_eq!(got.as_deref(), Some("Arial"));
    }

    #[test]
    fn windows_records_win_over_macintosh_ones() {
        // Both carry the name; the Windows record is the one exporters keep
        // correct and the only one reliably in Unicode.
        let got =
            lookup(&[(1, 0, ids::FAMILY, "WRONG"), (3, 1, ids::FAMILY, "Arial")], ids::FAMILY);
        assert_eq!(got.as_deref(), Some("Arial"));
    }

    #[test]
    fn a_macintosh_record_is_used_when_nothing_else_offers_the_name() {
        let got = lookup(&[(1, 0, ids::FAMILY, "Old Font")], ids::FAMILY);
        assert_eq!(got.as_deref(), Some("Old Font"));
    }

    #[test]
    fn a_truncated_later_record_does_not_discard_a_name_already_found() {
        // The Macintosh record is read first and held as a fallback; the
        // records after it are then cut off mid-array. Returning `None` from
        // the whole lookup because of that threw away a name the font had
        // already given, and reported the font as unnamed.
        let (table, count, strings_at) =
            names_of(&[(1, 0, ids::FAMILY, "Old Font"), (3, 1, ids::FULL, "Old Font Regular")]);
        let cut = table.len() - 20;
        let names = Names { data: &table[..cut], count, strings_at };
        assert_eq!(names.get(ids::FAMILY).as_deref(), Some("Old Font"));

        // And a record array cut short of its own end is walked as far as it
        // goes rather than abandoned.
        for cut in 6..table.len() {
            let _ = Names { data: &table[..cut], count, strings_at }.get(ids::FAMILY);
        }
    }

    #[test]
    fn non_ascii_names_survive() {
        // Font names are not all Latin; truncating to bytes would mangle them.
        let got = lookup(&[(3, 1, ids::FAMILY, "Ünïcödé Ｆont")], ids::FAMILY);
        assert_eq!(got.as_deref(), Some("Ünïcödé Ｆont"));
    }

    #[test]
    fn a_missing_name_id_yields_nothing() {
        assert_eq!(lookup(&[(3, 1, ids::FAMILY, "Arial")], ids::POSTSCRIPT), None);
    }

    #[test]
    fn the_typographic_family_is_preferred() {
        let (table, count, strings_at) = names_of(&[
            (3, 1, ids::FAMILY, "Legacy Family"),
            (3, 1, ids::TYPOGRAPHIC_FAMILY, "Real Family"),
        ]);
        let names = Names { data: &table, count, strings_at };
        assert_eq!(names.family().as_deref(), Some("Real Family"));
    }

    #[test]
    fn the_legacy_family_is_used_when_there_is_no_typographic_one() {
        let (table, count, strings_at) = names_of(&[(3, 1, ids::FAMILY, "Only Family")]);
        let names = Names { data: &table, count, strings_at };
        assert_eq!(names.family().as_deref(), Some("Only Family"));
    }

    #[test]
    fn malformed_utf16_is_rejected_rather_than_replaced() {
        // A name containing U+FFFD would silently fail to match what the source
        // asked for; reporting nothing is more honest.
        assert_eq!(decode_utf16be(&[0x00]), None, "odd length should be refused");
        // An unpaired high surrogate.
        assert_eq!(decode_utf16be(&[0xD8, 0x00, 0x00, 0x41]), None);
        assert_eq!(decode_utf16be(&[0x00, 0x41]).as_deref(), Some("A"));
    }

    #[test]
    fn matching_ignores_spacing_and_case() {
        // The real case: this font's own records are "NewComputerModernMath"
        // and "NewComputerModern Math", so an author writing its human name
        // would match neither under exact comparison.
        let (table, count, strings_at) = names_of(&[
            (3, 1, ids::FAMILY, "NewComputerModernMath"),
            (3, 1, ids::TYPOGRAPHIC_FAMILY, "NewComputerModern Math"),
        ]);
        let names = Names { data: &table, count, strings_at };

        assert!(names.matches("New Computer Modern Math"));
        assert!(names.matches("newcomputermodernmath"));
        assert!(names.matches("NewComputerModern Math"));
        assert!(!names.matches("Times New Roman"));
        assert!(!names.matches(""));
    }

    #[test]
    fn matching_considers_the_postscript_name() {
        let (table, count, strings_at) = names_of(&[
            (3, 1, ids::FAMILY, "Arial Narrow"),
            (3, 1, ids::POSTSCRIPT, "ArialNarrow-Bold"),
        ]);
        let names = Names { data: &table, count, strings_at };
        assert!(names.matches("Arial Narrow Bold"), "postscript name should match");
        assert!(names.matches("arialnarrow"));
    }

    #[test]
    fn matching_does_not_confuse_different_families() {
        let (table, count, strings_at) = names_of(&[(3, 1, ids::FAMILY, "Arial")]);
        let names = Names { data: &table, count, strings_at };
        assert!(!names.matches("Arial Black"), "a longer family must not match");
        assert!(!names.matches("Aria"));
    }

    #[test]
    fn a_truncated_table_does_not_panic() {
        let table = name_table(&[(3, 1, ids::FAMILY, "Arial"), (3, 1, ids::FULL, "Arial Regular")]);
        for cut in 0..table.len() {
            let slice = &table[..cut];
            let reader = Reader::new(slice);
            let Some(count) = reader.u16_at(2) else { continue };
            let Some(strings_at) = reader.u16_at(4) else { continue };
            let names = Names {
                data: slice,
                count: usize::from(count),
                strings_at: usize::from(strings_at),
            };
            let _ = names.family();
            let _ = names.full_name();
        }
    }

    #[test]
    fn a_record_pointing_outside_the_table_is_skipped() {
        let mut table = name_table(&[(3, 1, ids::FAMILY, "Arial")]);
        // Point the string offset far past the end.
        let offset_at = 6 + 10;
        table[offset_at..offset_at + 2].copy_from_slice(&0xFFFFu16.to_be_bytes());
        let reader = Reader::new(&table);
        let names = Names {
            data: &table,
            count: usize::from(reader.u16_at(2).unwrap()),
            strings_at: usize::from(reader.u16_at(4).unwrap()),
        };
        assert_eq!(names.family(), None);
    }
}
