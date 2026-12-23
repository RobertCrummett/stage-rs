//! GSUB: glyph substitution, currently the `liga` feature only.
//!
//! The counterpart to [`crate::gpos`], and it reads the same way because the
//! two tables share a header: a script list, a feature list and a lookup list,
//! at the same offsets.
//!
//! # Why this exists
//!
//! Without it, `fi` is an `f` followed by an `i`, and in a serif face at
//! display size the f's terminal hook runs into the dot of the i. In Times New
//! Roman at 96pt — a slide title — the `ffi` of "efficient" and the `fi` of
//! "figure" merge into a blot. A ligature is the type designer's answer to
//! exactly that collision, drawn into the font and waiting to be asked for.
//!
//! §5.3 asks for the Latin typography of the reference decks to be handled
//! *extremely well*, and one of those decks sets its logotype in Times.
//!
//! # What it does not do
//!
//! Only lookup type 4, ligature substitution, and only the `liga` feature.
//! Not `dlig`, which is discretionary and off by default in every renderer for
//! good reason; not `clig`, which needs the chaining-context machinery; not
//! types 1, 2 or 3, which serve scripts this cannot shape anyway.
//!
//! Feature selection skips script and language resolution, exactly as GPOS does
//! and for the same reason — the fonts in play do not vary `liga` by script,
//! and the simplification is recorded rather than presented as complete.

use crate::coverage::Coverage;
use crate::sfnt::{Reader, Tag, tags};
use crate::{Error, GlyphId};

/// The `liga` feature tag.
const LIGA_FEATURE: Tag = Tag::new(b"liga");

/// Lookup type 4: ligature substitution.
const LOOKUP_LIGATURE: u16 = 4;

/// Lookup type 7: an extension, which points at a real one.
const LOOKUP_EXTENSION: u16 = 7;

/// The ligature substitutions a font offers.
///
/// Resolved once when the font is parsed — the feature walk and the extension
/// indirections happen here — so shaping is a lookup over a short `Vec` rather
/// than a re-traversal of three nested lists per glyph.
#[derive(Clone)]
pub struct Gsub<'a> {
    reader: Reader<'a>,
    /// Absolute offsets of type-4 subtables belonging to `liga`, in lookup
    /// order.
    ligature_subtables: Vec<usize>,
}

impl<'a> Gsub<'a> {
    /// Parses the GSUB table of a font.
    ///
    /// A font without GSUB, or with one we cannot make sense of, is not an
    /// error: it means no ligatures. §34 forbids failing a presentation over
    /// it.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        let reader = Reader::new(data);
        let mut gsub = Self { reader, ligature_subtables: Vec::new() };

        let Some(feature_list) = reader.u16_at(6).map(usize::from) else {
            return Ok(gsub);
        };
        let Some(lookup_list) = reader.u16_at(8).map(usize::from) else {
            return Ok(gsub);
        };

        // Every feature tagged `liga`, in feature-list order. See the module
        // note on why this skips script and langsys resolution.
        let mut lookup_indices: Vec<u16> = Vec::new();
        if let Some(count) = reader.u16_at(feature_list) {
            for i in 0..usize::from(count) {
                let rec = feature_list + 2 + i * 6;
                let Some(tag) = Self::tag_at(&reader, rec) else { continue };
                if tag != LIGA_FEATURE {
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

        for index in lookup_indices {
            gsub.collect_lookup(lookup_list, index);
        }
        Ok(gsub)
    }

    fn tag_at(reader: &Reader<'a>, pos: usize) -> Option<Tag> {
        let mut r = Reader::at(reader.data(), pos);
        r.tag()
    }

    /// Resolves one lookup into concrete type-4 subtable offsets, following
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

        for i in 0..usize::from(subtables) {
            let Some(sub) = self.reader.u16_at(lookup + 6 + i * 2) else { continue };
            let sub = lookup + usize::from(sub);
            match kind {
                LOOKUP_LIGATURE => self.ligature_subtables.push(sub),
                LOOKUP_EXTENSION => {
                    // substFormat(2), extensionLookupType(2), extensionOffset(4),
                    // the offset being from the start of the extension subtable.
                    let (Some(inner), Some(delta)) =
                        (self.reader.u16_at(sub + 2), self.reader.u32_at(sub + 4))
                    else {
                        continue;
                    };
                    if inner == LOOKUP_LIGATURE {
                        self.ligature_subtables.push(sub + delta as usize);
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether this font offers any ligature at all.
    pub fn has_ligatures(&self) -> bool {
        !self.ligature_subtables.is_empty()
    }

    /// The ligature replacing the front of `glyphs`, and how many it consumes.
    ///
    /// The count is always at least two, and the caller advances by it.
    ///
    /// **Longest wins.** The spec calls a ligature set merely "ordered" and does
    /// not promise longest-first, so taking the first match would give `fi` +
    /// `i` for "ffi" in a font that happens to list the short one first. Taking
    /// the longest across every subtable costs a few comparisons on a set that
    /// is rarely more than a handful.
    pub fn ligature(&self, glyphs: &[GlyphId]) -> Option<(GlyphId, usize)> {
        let first = *glyphs.first()?;
        if glyphs.len() < 2 {
            return None;
        }
        let mut best: Option<(GlyphId, usize)> = None;

        for sub in &self.ligature_subtables {
            let sub = *sub;
            if self.reader.u16_at(sub) != Some(1) {
                // Format 1 is the only one defined for this lookup type.
                continue;
            }
            let Some(coverage) = self.reader.u16_at(sub + 2).map(usize::from) else { continue };
            let coverage = Coverage::new(self.reader, sub + coverage);
            let Some(index) = coverage.index(first) else { continue };

            let Some(sets) = self.reader.u16_at(sub + 4) else { continue };
            if index >= sets {
                continue;
            }
            let Some(set) = self.reader.u16_at(sub + 6 + usize::from(index) * 2).map(usize::from)
            else {
                continue;
            };
            let set = sub + set;

            let Some(ligatures) = self.reader.u16_at(set) else { continue };
            for i in 0..usize::from(ligatures) {
                let Some(offset) = self.reader.u16_at(set + 2 + i * 2).map(usize::from) else {
                    continue;
                };
                let ligature = set + offset;
                let (Some(glyph), Some(components)) =
                    (self.reader.u16_at(ligature), self.reader.u16_at(ligature + 2))
                else {
                    continue;
                };
                // `componentCount` counts the first glyph, which coverage has
                // already matched, so the array holds one fewer.
                let components = usize::from(components);
                if components < 2 || components > glyphs.len() {
                    continue;
                }
                let matched = (1..components).all(|c| {
                    self.reader.u16_at(ligature + 2 + c * 2).map(GlyphId) == Some(glyphs[c])
                });
                if matched && best.is_none_or(|(_, len)| components > len) {
                    best = Some((GlyphId(glyph), components));
                }
            }
        }
        best
    }
}

impl std::fmt::Debug for Gsub<'_> {
    /// Shows what the table resolved to rather than its bytes: the raw slice is
    /// tens of kilobytes and tells a reader nothing.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gsub").field("ligature_subtables", &self.ligature_subtables.len()).finish()
    }
}

/// Locates and parses GSUB from a table directory, if present.
pub fn parse<'a>(directory: &crate::Directory<'a>) -> Option<Gsub<'a>> {
    let data = directory.table(tags::GSUB)?;
    Gsub::parse(data).ok()
}

#[cfg(test)]
mod tests {
    use crate::Font;

    fn face(name: &str) -> Option<Vec<u8>> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        std::fs::read(format!("{windir}/Fonts/{name}")).ok()
    }

    /// A font that ships Latin ligatures offers them, longest first.
    ///
    /// Calibri and Constantia do; **Arial and Times New Roman do not**, which
    /// is worth knowing before looking for a change in a slide set in either.
    /// Microsoft's core web fonts never carried Latin `liga`, so the `fi`
    /// collision in Times at display size is simply how that face sets it, and
    /// there is no ligature glyph to put in its place.
    #[test]
    fn a_font_with_ligatures_offers_them_longest_first() {
        let mut checked = 0;
        for name in ["calibri.ttf", "constan.ttf"] {
            let Some(bytes) = face(name) else { continue };
            let Ok(font) = Font::parse(&bytes) else { continue };
            let (Some(f), Some(i), Some(l)) = (font.glyph('f'), font.glyph('i'), font.glyph('l'))
            else {
                continue;
            };
            checked += 1;

            let (_, two) = font.ligature(&[f, i]).unwrap_or_else(|| panic!("{name}: no fi"));
            assert_eq!(two, 2, "{name}: fi consumes both glyphs");

            // The one that matters: a set is merely "ordered" by the spec, so
            // taking the first match would give `fi` + `i` here.
            let (_, three) = font.ligature(&[f, f, i]).unwrap_or_else(|| panic!("{name}: no ffi"));
            assert_eq!(three, 3, "{name}: ffi must beat fi");

            assert!(font.ligature(&[f, l]).is_some(), "{name}: no fl");
            // And a pair with nothing to substitute stays a pair.
            assert!(font.ligature(&[i, f]).is_none(), "{name}: invented a ligature for `if`");
        }
        if checked == 0 {
            stage_testkit::skip("no font with Latin ligatures on this machine");
        }
    }

    /// A face without them says so rather than erroring.
    ///
    /// §34: a font this cannot read means no ligatures, never a failed
    /// presentation.
    #[test]
    fn a_face_without_latin_ligatures_substitutes_nothing() {
        for name in ["arial.ttf", "times.ttf"] {
            let Some(bytes) = face(name) else { continue };
            let Ok(font) = Font::parse(&bytes) else { continue };
            let (Some(f), Some(i)) = (font.glyph('f'), font.glyph('i')) else { continue };
            assert!(
                font.ligature(&[f, i]).is_none(),
                "{name} appears to have grown a Latin fi ligature; if that is real, the                  reference images need regenerating"
            );
        }
    }

    #[test]
    fn nothing_is_substituted_for_a_single_glyph() {
        let Some(bytes) = face("calibri.ttf") else { return };
        let Ok(font) = Font::parse(&bytes) else { return };
        let Some(f) = font.glyph('f') else { return };
        assert!(font.ligature(&[f]).is_none());
        assert!(font.ligature(&[]).is_none());
    }
}
