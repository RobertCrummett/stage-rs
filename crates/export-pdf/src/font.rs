//! Embedding a font, so that exported text is text (§27, ADR-0008).
//!
//! A scene carries glyph outlines *and*, beside them, what those outlines say:
//! which font, which glyph ids, where along the baseline, and the characters
//! they came from. The outlines are what the renderer draws. This module is
//! what turns the other half into a font a reader can select, search and copy
//! out of.
//!
//! # Why a composite font
//!
//! A simple PDF font addresses 256 glyphs through an encoding vector. A slide
//! with mathematics and emoji on it passes that in the first paragraph, and the
//! encoding would then have to be invented and maintained per page. A composite
//! (`Type0`) font with `Identity-H` addresses a glyph by its id in the font,
//! two bytes at a time — which is exactly what the shaper already produced, so
//! nothing has to be re-derived and nothing can be mis-derived.
//!
//! # Two embeddings, because there are two kinds of outline
//!
//! A TrueType-flavoured font goes in as `FontFile2` under a `CIDFontType2`
//! descendant, with the glyph id used directly as the index into `loca`. A
//! PostScript-flavoured one — an `.otf` with a `CFF ` table, which is what
//! mathematics is set in — goes in as `FontFile3` with
//! `/Subtype /CIDFontType0C` under a `CIDFontType0` descendant, holding a
//! CID-keyed `CFF ` table converted from the font's name-keyed one
//! (`stage_text::to_cid_keyed`).
//!
//! They are not interchangeable, and writing one as the other produces a file
//! readers accept and then draw nothing from, which is the worst available
//! outcome. So the caller says which it is holding and this writes the matching
//! pair; there is no sniffing here.
//!
//! # Whole files, not subsets
//!
//! The font is embedded entire. Subsetting would make smaller files and is what
//! a production writer does, but it means rebuilding `loca`, `glyf`, `hmtx`,
//! `cmap` and the composite-glyph references between them — a font *writer*,
//! which is a subsystem, not a detail. Embedding whole is legal wherever
//! embedding is legal at all (`OS/2.fsType`, read rather than assumed by the
//! caller), it is exact, and it compresses: Arial is 780 KB of tables and about
//! a third of that as a `FlateDecode` stream, once, for a whole deck.
//!
//! # Text space
//!
//! PDF measures a glyph in thousandths of the text-space unit, whatever the
//! font's own units per em happen to be. Every number written here is converted
//! once, on the way out, by `per_mille`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::object::{Ref, Writer, number};

/// A font the exporter can embed, as the caller supplies it.
///
/// The caller reads the file and answers the licence question, for the same
/// reason it decodes images rather than the exporter doing it: opening files
/// belongs to the resource system (§31), and this crate has no business
/// knowing where a font lives.
#[derive(Clone, PartialEq, Debug)]
pub struct Font {
    /// The whole font file, as it will be embedded.
    pub data: Vec<u8>,
    /// The PostScript name, e.g. `Arial-BoldMT`.
    pub name: String,
    /// Font units per em, the divisor for everything below.
    pub units_per_em: u16,
    /// Distance above the baseline, in font units.
    pub ascender: i16,
    /// Distance below the baseline, in font units, negative.
    pub descender: i16,
    /// Height of a capital, in font units, or zero where the font does not say.
    pub cap_height: i16,
    /// The union of every glyph's box, in font units: `[x0, y0, x1, y1]`.
    pub bounding_box: [i16; 4],
    /// The angle the font leans at, in degrees, negative for a forward lean.
    pub italic_angle: f64,
    /// Whether every glyph has the same advance.
    pub fixed_pitch: bool,
    /// Whether the outlines are PostScript (`CFF `) rather than TrueType.
    ///
    /// Decides the whole embedding — see the module documentation. The caller
    /// knows, because it parsed the font.
    ///
    /// `data` must then be a **CID-keyed** `CFF ` table, not an OpenType
    /// container and not a name-keyed CFF. The specification says a name-keyed
    /// CFF's CIDs are glyph indices and poppler honours that, but Ghostscript
    /// resolves roughly one glyph in twenty-eight to a different one -- so what
    /// is embedded here is a font that needs no such interpretation.
    /// `stage_text::to_cid_keyed` does the conversion; ADR-0008 has the
    /// reproduction that forced it.
    pub postscript: bool,
    /// Advance widths in font units, indexed by glyph id.
    pub advances: Vec<u16>,
}

impl Font {
    /// The scale from font units to PDF's thousandths of a text-space unit.
    fn per_mille(&self) -> f64 {
        1000.0 / f64::from(self.units_per_em.max(1))
    }

    /// A glyph's advance, in thousandths.
    ///
    /// Out-of-range glyph ids get the default width rather than zero: a missing
    /// number should make a reader's word-splitting slightly wrong, not stack
    /// every following character on top of the last.
    pub(crate) fn advance(&self, glyph: u16) -> f64 {
        match self.advances.get(usize::from(glyph)) {
            Some(units) => f64::from(*units) * self.per_mille(),
            None => DEFAULT_WIDTH,
        }
    }
}

/// The width PDF assumes for a glyph the `W` array does not mention.
const DEFAULT_WIDTH: f64 = 1000.0;

/// Writes the font objects and fills in the reserved `Type0` reference.
///
/// `used` is every glyph that appeared on any page, with the characters it
/// stood for — which is where the `ToUnicode` map comes from. Collecting it
/// across the whole document rather than per page is why this happens after
/// the pages are drawn: one font object serves all of them.
pub(crate) fn write(writer: &mut Writer, at: Ref, font: &Font, used: &BTreeMap<u16, String>) {
    let scale = font.per_mille();
    let round = |units: i16| (f64::from(units) * scale).round() as i64;

    // `FontFile3` carries its format in `/Subtype` and takes no `Length1`;
    // `FontFile2` takes a `Length1`, which is what an extractor needs to
    // recover the original file, and is the *uncompressed* length whatever the
    // stream filter turns out to be.
    let (file_key, extra) = if font.postscript {
        // The subtype for a bare CID-keyed CFF. `/OpenType` would say the
        // stream is a whole SFNT container, which it is not.
        ("FontFile3", "/Subtype /CIDFontType0C".to_string())
    } else {
        ("FontFile2", format!("/Length1 {}", font.data.len()))
    };
    let file = writer.add_stream(&extra, &font.data);

    // Flags (PDF 32000-1, table 123). Symbolic rather than Nonsymbolic because
    // `Identity-H` is not one of the standard Latin encodings, and claiming
    // otherwise invites a reader to second-guess the encoding.
    let mut flags = 1u32 << 2;
    if font.fixed_pitch {
        flags |= 1;
    }
    if font.italic_angle != 0.0 {
        flags |= 1 << 6;
    }

    // Zero cap height would tell a reader the capitals have no height. Where
    // the font does not say, three quarters of the ascender is the usual
    // proportion, and is better than a number that cannot be true.
    let cap =
        if font.cap_height > 0 { round(font.cap_height) } else { round(font.ascender) * 3 / 4 };

    let name = pdf_name(&font.name);
    let descriptor = writer.add(format!(
        "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} \
         /FontBBox [{x0} {y0} {x1} {y1}] /ItalicAngle {angle} \
         /Ascent {ascent} /Descent {descent} /CapHeight {cap} /StemV 80 \
         /{file_key} {file} >>",
        x0 = round(font.bounding_box[0]),
        y0 = round(font.bounding_box[1]),
        x1 = round(font.bounding_box[2]),
        y1 = round(font.bounding_box[3]),
        angle = number(font.italic_angle),
        ascent = round(font.ascender),
        descent = round(font.descender),
    ));

    // `CIDToGIDMap` belongs to `CIDFontType2` alone. A `CIDFontType0` finds its
    // glyph through the CFF's own charset, and for a font that is not CID-keyed
    // — which every ordinary `.otf` is not — the CID *is* the glyph index,
    // which is what `Identity-H` and the shaper already agree on.
    let (subtype, map) = if font.postscript {
        ("CIDFontType0", "")
    } else {
        ("CIDFontType2", "/CIDToGIDMap /Identity ")
    };
    let descendant = writer.add(format!(
        "<< /Type /Font /Subtype /{subtype} /BaseFont /{name} \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
         /FontDescriptor {descriptor} /DW {default} /W {widths} \
         {map}>>",
        default = DEFAULT_WIDTH as i64,
        widths = widths(font, used),
    ));

    let to_unicode = writer.add_stream("", to_unicode_cmap(&font.name, used).as_bytes());

    writer.fill(
        at,
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
             /DescendantFonts [{descendant}] /ToUnicode {to_unicode} >>"
        ),
    );
}

/// The `W` array: per-glyph widths, in thousandths.
///
/// Written as runs of consecutive glyph ids (`first [w w w]`) rather than one
/// entry each, because glyphs used together are usually numbered together — a
/// paragraph of Latin text lands in a handful of runs — and the array is
/// otherwise three times longer for no benefit.
fn widths(font: &Font, used: &BTreeMap<u16, String>) -> String {
    let mut out = String::from("[");
    let mut glyphs = used.keys().copied().peekable();
    while let Some(first) = glyphs.next() {
        let mut run = vec![font.advance(first)];
        while let Some(next) = glyphs.peek().copied() {
            if u32::from(next) != u32::from(first) + run.len() as u32 {
                break;
            }
            glyphs.next();
            run.push(font.advance(next));
        }
        let _ = write!(out, " {first} [");
        for (index, width) in run.iter().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            out.push_str(&number(*width));
        }
        out.push(']');
    }
    out.push_str(" ]");
    out
}

/// A `ToUnicode` CMap: glyph id back to the characters it stood for.
///
/// This is the whole point of the exercise. Without it a reader can render the
/// page but cannot tell anyone what it says, and copying a paragraph out yields
/// glyph ids dressed up as nonsense.
///
/// The mapping is not the font's `cmap` reversed, which would be wrong wherever
/// shaping did anything: a ligature is one glyph standing for two characters,
/// and a mark may be one glyph standing for none. It comes from the clusters
/// the shaper recorded, which is the only place the truth exists.
fn to_unicode_cmap(name: &str, used: &BTreeMap<u16, String>) -> String {
    let mut out = String::new();
    out.push_str(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n",
    );
    let _ = writeln!(out, "/CMapName /{} def", pdf_name(name));
    out.push_str(
        "/CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <ffff>\n\
         endcodespacerange\n",
    );

    // A `bfchar` section may hold at most 100 entries, so they are written in
    // hundreds. Exceeding it is the kind of fault that shows up as one reader
    // accepting the file and another rejecting it.
    let entries: Vec<(u16, String)> = used
        .iter()
        .map(|(glyph, text)| (*glyph, utf16be(text)))
        .filter(|(_, hex)| !hex.is_empty())
        .collect();
    for chunk in entries.chunks(100) {
        let _ = writeln!(out, "{} beginbfchar", chunk.len());
        for (glyph, hex) in chunk {
            let _ = writeln!(out, "<{glyph:04x}> <{hex}>");
        }
        out.push_str("endbfchar\n");
    }

    out.push_str(
        "endcmap\n\
         CMapName currentdict /CMap defineresource pop\n\
         end\n\
         end\n",
    );
    out
}

/// A string as big-endian UTF-16, in hex.
///
/// Capped at eight code units, which is well past anything real — the longest
/// entries are two- and three-character ligatures — and stops a pathological
/// cluster from producing a destination string a reader would reject along with
/// the rest of the map.
fn utf16be(text: &str) -> String {
    let mut out = String::new();
    for unit in text.encode_utf16().take(8) {
        let _ = write!(out, "{unit:04x}");
    }
    out
}

/// A PDF name, with anything that cannot appear in one removed.
///
/// Written as `/Name`, so whitespace and the delimiter characters have to go.
/// An empty or absent name still has to be *something*, because a font
/// dictionary without a `BaseFont` is malformed.
fn pdf_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .filter(|c| !matches!(c, '/' | '(' | ')' | '<' | '>' | '[' | ']' | '{' | '}' | '%' | '#'))
        .collect();
    if cleaned.is_empty() { "Embedded".to_string() } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        Font {
            data: vec![0; 16],
            name: "Test-Regular".to_string(),
            units_per_em: 2048,
            ascender: 1854,
            descender: -434,
            cap_height: 1467,
            bounding_box: [-1361, -665, 4096, 2060],
            italic_angle: 0.0,
            fixed_pitch: false,
            postscript: false,
            advances: vec![1024, 2048, 1024, 512],
        }
    }

    fn used(glyphs: &[(u16, &str)]) -> BTreeMap<u16, String> {
        glyphs.iter().map(|(g, t)| (*g, (*t).to_string())).collect()
    }

    #[test]
    fn widths_are_in_thousandths_of_the_em() {
        // 1024 of 2048 units per em is half an em, which is 500.
        assert_eq!(widths(&font(), &used(&[(0, "a")])), "[ 0 [500] ]");
    }

    #[test]
    fn consecutive_glyphs_share_one_run() {
        assert_eq!(widths(&font(), &used(&[(0, "a"), (1, "b"), (2, "c")])), "[ 0 [500 1000 500] ]");
    }

    #[test]
    fn a_gap_starts_a_new_run() {
        assert_eq!(widths(&font(), &used(&[(0, "a"), (3, "d")])), "[ 0 [500] 3 [250] ]");
    }

    #[test]
    fn an_unknown_glyph_gets_the_default_width() {
        assert_eq!(font().advance(999), 1000.0);
    }

    #[test]
    fn the_map_carries_the_characters_not_the_glyph_ids() {
        let map = to_unicode_cmap("Test", &used(&[(36, "A"), (75, "fi")]));
        assert!(map.contains("<0024> <0041>"), "{map}");
        assert!(map.contains("<004b> <00660069>"), "a ligature stands for two characters: {map}");
        assert!(map.contains("2 beginbfchar"));
    }

    #[test]
    fn a_name_that_could_not_be_written_is_replaced() {
        assert_eq!(pdf_name("Arial Bold/MT"), "ArialBoldMT");
        assert_eq!(pdf_name("   "), "Embedded");
    }
}
