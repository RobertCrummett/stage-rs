//! A parsed font: one type that answers everything layout needs to ask.
//!
//! The individual table parsers are deliberately separate, but nothing outside
//! this crate wants to assemble them by hand. Before this existed, the example,
//! the benchmark and the integration tests each repeated the same four-step
//! load — and each had to know whether a font's outlines lived in `glyf` or
//! `CFF `, which is precisely the detail a caller should not care about.
//!
//! [`Font::outline`] returns a [`Path`] whatever the flavour: TrueType
//! quadratics and CFF cubics both arrive in font units, y-down, baseline at the
//! origin. That the two formats disagree about curve degree and coordinate
//! direction is this module's problem, not layout's.

use crate::cff::CffOutlines;
use crate::cmap::{Cmap, Variation};
use crate::colr::{Colr, Layer};
use crate::glyf::Outlines;
use crate::gpos::Gpos;
use crate::gsub::Gsub;
use crate::kern::Kern;
use crate::metrics::{GlyphId, HorizontalMetrics, Metrics};
use crate::name::Names;
use crate::sfnt::{Directory, Error, Reader, tags};
use stage_core::Path;

/// The smallest cap height [`Font::cap_height`] will report, in points.
///
/// That function's contract is that the number is positive, because leading is
/// measured on top of it and a line of no height stacks a paragraph on one
/// baseline. Everything it computes is proportional to the requested size, so
/// the contract only holds for a size that is itself positive — and a size
/// arrives as an `f64` a deck wrote, which may be zero, negative or `NaN`.
/// Diagnosing that belongs to the builder that took it; what belongs here is
/// not handing layout a zero.
///
/// A thousandth of a point is far below what any rasterizer resolves and far
/// above zero, which is the only property the caller depends on. Text at a
/// nonsense size is unreadable either way; the difference is whether the
/// paragraph around it still lays out.
const MIN_CAP_HEIGHT_PT: f64 = 0.001;

/// Where a font's outlines come from.
#[derive(Clone, Copy, Debug)]
enum Glyphs<'a> {
    /// TrueType quadratic outlines, from `glyf` and `loca`.
    TrueType(Outlines<'a>),
    /// PostScript cubic outlines, from `CFF `.
    Cff(CffOutlines<'a>),
    /// A font with no outlines this project can read.
    ///
    /// Bitmap-only colour fonts land here. Not an error: metrics and character
    /// mapping still work, so the font can report what it covers even when it
    /// cannot be drawn.
    None,
}

/// How a font stores its glyph outlines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutlineFormat {
    /// Quadratic curves in `glyf`.
    TrueType,
    /// Cubic curves in `CFF `.
    Cff,
    /// Neither.
    None,
}

/// A parsed font.
///
/// `Clone` but not `Copy`: the table directory owns its index, so copying is a
/// small allocation rather than free, and hiding that behind `Copy` would make
/// it easy to do accidentally in a loop.
#[derive(Clone, Debug)]
pub struct Font<'a> {
    directory: Directory<'a>,
    metrics: Metrics,
    hmtx: HorizontalMetrics<'a>,
    cmap: Cmap<'a>,
    glyphs: Glyphs<'a>,
    names: Option<Names<'a>>,
    gpos: Option<Gpos<'a>>,
    /// The legacy table, read only where GPOS kerns nothing (`kern`).
    legacy: Option<Kern<'a>>,
    gsub: Option<Gsub<'a>>,
    colr: Option<Colr<'a>>,
}

impl<'a> Font<'a> {
    /// Parses a font from its bytes.
    ///
    /// Requires only the tables without which nothing can be laid out: `head`,
    /// `hhea`, `maxp`, `hmtx` and `cmap`. Outlines are optional, so a font that
    /// can be measured but not drawn parses successfully and reports
    /// [`OutlineFormat::None`] — which is a more useful diagnostic than a parse
    /// failure that says nothing about why.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        Self::from_directory(Directory::parse(data)?)
    }

    /// Parses one face of a font collection.
    ///
    /// Face 0 of an ordinary font is that font, so this is a superset of
    /// [`Font::parse`] for callers that hold an index. It is separate rather
    /// than the default because [`Font::parse`] refusing a collection is what
    /// makes "which face did you want?" a question the caller has to answer.
    pub fn parse_face(data: &'a [u8], index: u32) -> Result<Self, Error> {
        Self::from_directory(Directory::parse_face(data, index)?)
    }

    /// Builds a font from an already-parsed table directory.
    fn from_directory(directory: Directory<'a>) -> Result<Self, Error> {
        let metrics = Metrics::parse(&directory)?;
        let hmtx = HorizontalMetrics::parse(&directory, &metrics)?;
        let cmap = Cmap::parse(&directory)?;

        // TrueType first: a font carrying both is malformed, and `glyf` is what
        // the `loca` format in `head` describes.
        let glyphs = match Outlines::parse(&directory, &metrics)? {
            Some(outlines) => Glyphs::TrueType(outlines),
            None => match CffOutlines::parse(&directory)? {
                Some(cff) => Glyphs::Cff(cff),
                None => Glyphs::None,
            },
        };

        let names = Names::parse(&directory);
        // Positioning is optional: a font without it simply does not kern.
        let gpos = crate::gpos::parse(&directory);
        // And the legacy table, for a font that kerns only there.
        let legacy = crate::kern::parse(&directory);
        // Substitution is optional too: a font without it has no ligatures.
        let gsub = crate::gsub::parse(&directory);
        // Colour glyphs are optional and their absence is the common case.
        let colr = Colr::parse(&directory);
        Ok(Self { directory, metrics, hmtx, cmap, glyphs, names, gpos, legacy, gsub, colr })
    }

    /// The table directory, for callers that need a table this type does not
    /// expose yet.
    pub fn directory(&self) -> &Directory<'a> {
        &self.directory
    }

    /// Font-wide metrics.
    pub fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    /// The character map.
    pub fn cmap(&self) -> &Cmap<'a> {
        &self.cmap
    }

    /// The family name, e.g. "Arial".
    pub fn family(&self) -> Option<String> {
        self.names.and_then(|n| n.family())
    }

    /// The style within the family, e.g. "Bold Italic".
    pub fn subfamily(&self) -> Option<String> {
        self.names.and_then(|n| n.subfamily())
    }

    /// The full name, e.g. "Arial Bold Italic".
    pub fn full_name(&self) -> Option<String> {
        self.names.and_then(|n| n.full_name())
    }

    /// Font units per em.
    pub fn units_per_em(&self) -> u16 {
        self.metrics.units_per_em
    }

    /// The scale from font units to points at a given size.
    pub fn scale(&self, size_pt: f64) -> f64 {
        self.metrics.scale(size_pt)
    }

    /// How many glyphs the font contains.
    pub fn glyph_count(&self) -> u16 {
        self.metrics.glyph_count
    }

    /// Which outline format the font uses.
    pub fn outline_format(&self) -> OutlineFormat {
        match self.glyphs {
            Glyphs::TrueType(_) => OutlineFormat::TrueType,
            Glyphs::Cff(_) => OutlineFormat::Cff,
            Glyphs::None => OutlineFormat::None,
        }
    }

    /// Maps a character to a glyph, or `None` if the font does not cover it.
    ///
    /// `None` is the signal to try the next font in the fallback chain, not an
    /// error.
    pub fn glyph(&self, ch: char) -> Option<GlyphId> {
        self.cmap.glyph(ch)
    }

    /// Every character this font maps, with the glyph it maps to.
    ///
    /// The inverse question — which character does a glyph draw — has no direct
    /// answer in a font, because `cmap` maps one way only. This is how it is
    /// answered: enumerate the map and turn it round. PDF needs that for its
    /// `ToUnicode` table, which is what makes exported text selectable rather
    /// than a picture of itself.
    ///
    /// The same glyph may appear more than once, since a font is free to draw
    /// two characters with one shape.
    pub fn characters(&self) -> Vec<(char, GlyphId)> {
        self.cmap.characters()
    }

    /// Resolves a variation sequence, such as an emoji presentation selector.
    pub fn variation(&self, base: char, selector: char) -> Variation {
        self.cmap.variation(base, selector)
    }

    /// Whether the font covers a character.
    pub fn covers(&self, ch: char) -> bool {
        self.cmap.glyph(ch).is_some()
    }

    /// The advance width of a glyph, in font units.
    pub fn advance(&self, glyph: GlyphId) -> Option<u16> {
        self.hmtx.advance(glyph)
    }

    /// The left side bearing of a glyph, in font units.
    pub fn left_side_bearing(&self, glyph: GlyphId) -> Option<i16> {
        self.hmtx.left_side_bearing(glyph)
    }

    /// The advance width of a character at a given size, in points.
    ///
    /// The common case, and the one where forgetting to scale is easy.
    pub fn char_advance(&self, ch: char, size_pt: f64) -> Option<f64> {
        let glyph = self.glyph(ch)?;
        Some(f64::from(self.advance(glyph)?) * self.scale(size_pt))
    }

    /// How tall a capital letter is at a given size, in points.
    ///
    /// The height of a line of Latin copy as a reader sees it, and therefore
    /// what leading is measured on top of. Taken from `OS/2` where the font
    /// says, from the outline of `H` where it does not, and from seven tenths
    /// of the em where there is no `H` either.
    ///
    /// Never zero, and never negative or `NaN`: a line of no height would stack
    /// every line of a paragraph on the same baseline, and one of no *number*
    /// would take the layout with it. See [`MIN_CAP_HEIGHT_PT`].
    pub fn cap_height(&self, size_pt: f64) -> f64 {
        let stated = f64::from(self.metrics().cap_height);
        let height = if stated > 0.0 {
            stated * self.scale(size_pt)
        } else {
            let measured = self
                .glyph('H')
                .and_then(|glyph| self.outline(glyph))
                .map(|path| path.control_bounds())
                .filter(|bounds| !bounds.is_empty())
                // Outlines are y-down with the baseline at the origin, so a
                // capital's top is the most negative y it reaches.
                .map(|bounds| -bounds.min.y.to_pt())
                .filter(|top| *top > 0.0);
            match measured {
                Some(units) => units * self.scale(size_pt),
                None => size_pt * 0.7,
            }
        };
        // Every branch above multiplies by the size, so every branch above
        // returns zero for a size of zero -- which is what the doc comment has
        // been promising does not happen. Written as a comparison rather than
        // `max`, because this must also answer a `NaN` size and `NaN` fails
        // every comparison it is given.
        if height >= MIN_CAP_HEIGHT_PT { height } else { MIN_CAP_HEIGHT_PT }
    }

    /// The outline of a glyph, in font units, y-down, baseline at the origin.
    ///
    /// `None` for a glyph with no contours — a space, for instance — which is
    /// normal rather than an error.
    pub fn outline(&self, glyph: GlyphId) -> Option<Path> {
        match &self.glyphs {
            Glyphs::TrueType(outlines) => outlines.outline(glyph),
            Glyphs::Cff(cff) => cff.outline(glyph),
            Glyphs::None => None,
        }
    }

    /// Whether this font answers to a requested family name.
    ///
    /// Case-, space- and hyphen-insensitive; see [`Names::matches`] for why
    /// that is required rather than merely convenient.
    pub fn matches(&self, query: &str) -> bool {
        self.names.is_some_and(|n| n.matches(query))
    }

    /// The horizontal adjustment between two adjacent glyphs, in font units.
    ///
    /// Zero when the font does not kern the pair, which is the common case:
    /// Arial kerns 115 pairs among its first 500 glyph ids. Callers add this to
    /// the first glyph's advance.
    ///
    /// From GPOS, and from the legacy `kern` table only when GPOS kerns
    /// nothing -- a Mac's Times New Roman keeps its pairs there alone (`kern`
    /// has the story). A font with both is kerned by GPOS, as it always was.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> i16 {
        match &self.gpos {
            Some(gpos) if gpos.has_kerning() => gpos.kern(left, right),
            _ => self.legacy.as_ref().map_or(0, |legacy| legacy.kern(left, right)),
        }
    }

    /// Whether the font carries any pair kerning, in either table.
    pub fn has_kerning(&self) -> bool {
        self.gpos.as_ref().is_some_and(Gpos::has_kerning)
            || self.legacy.as_ref().is_some_and(Kern::has_kerning)
    }

    /// The ligature replacing the front of `glyphs`, and how many it consumes.
    ///
    /// `None` when the font offers none, when nothing matches, or when the run
    /// is a single glyph. See [`crate::gsub`] for what is and is not supported.
    pub fn ligature(&self, glyphs: &[GlyphId]) -> Option<(GlyphId, usize)> {
        self.gsub.as_ref()?.ligature(glyphs)
    }

    /// Whether this font offers any ligature at all.
    pub fn has_ligatures(&self) -> bool {
        self.gsub.as_ref().is_some_and(|g| g.has_ligatures())
    }

    /// The colour layers of a glyph, in paint order, or `None` when the glyph
    /// has no colour form and should be drawn as a plain outline.
    ///
    /// Each layer is an ordinary glyph in the same font, so the caller draws
    /// them exactly as it draws text — §63 keeps emoji structured rather than
    /// baking them to a bitmap. A layer colour of `None` means the font asked
    /// for the surrounding text colour.
    pub fn color_layers(&self, glyph: GlyphId) -> Option<Vec<Layer>> {
        self.colr.as_ref()?.layers(glyph, 0)
    }

    /// The bytes of the file this font was parsed from.
    ///
    /// What an embedder writes out. For a collection this is the whole
    /// collection, so [`Font::embeddable`] refuses those rather than letting a
    /// caller write a `ttcf` where one font's tables belong.
    pub fn data(&self) -> &'a [u8] {
        self.directory.data()
    }

    /// The raw `CFF ` table, for a PostScript-flavoured font.
    ///
    /// `None` for a TrueType font, which keeps its outlines in `glyf`. Exposed
    /// because PDF embeds a CFF as a table on its own rather than inside its
    /// container (ADR-0008).
    pub fn outline_table(&self) -> Option<&'a [u8]> {
        self.directory.table(tags::CFF)
    }

    /// The PostScript name (`name` ID 6), which is how PDF refers to a font.
    pub fn postscript_name(&self) -> Option<String> {
        self.names.and_then(|names| names.get(crate::name::ids::POSTSCRIPT))
    }

    /// The angle the font leans at, in degrees, negative for a forward lean.
    ///
    /// From `post`. Zero when the font has no `post` table, which is what an
    /// upright font would have said anyway.
    pub fn italic_angle(&self) -> f64 {
        self.directory
            .table(tags::POST)
            .and_then(|post| Reader::new(post).u32_at(4))
            // A 16.16 fixed-point number, read as two's complement.
            .map_or(0.0, |raw| f64::from(raw as i32) / 65536.0)
    }

    /// Whether every glyph has the same advance.
    pub fn is_fixed_pitch(&self) -> bool {
        self.directory
            .table(tags::POST)
            .and_then(|post| Reader::new(post).u32_at(12))
            .is_some_and(|value| value != 0)
    }

    /// Whether the licence embedded in the font permits embedding it in a
    /// document.
    ///
    /// `OS/2.fsType` is the designer's statement of what may be done with the
    /// file, and §1's "own the core" does not extend to ignoring it. The low
    /// four bits are an enumeration rather than a bitfield: 0 is installable, 2
    /// is restricted, 4 is preview-and-print and 8 is editable. Only 2 forbids
    /// embedding.
    ///
    /// A font with no `OS/2` table says nothing, and a font that says nothing
    /// is treated as installable — which is what the absence of the table
    /// meant before the field existed.
    ///
    /// Collections are refused for a mechanical reason rather than a legal one:
    /// the bytes behind a face in a `.ttc` are the whole collection, and no PDF
    /// font stream wants that.
    pub fn embeddable(&self) -> bool {
        if self.directory.is_collection() {
            return false;
        }
        let fs_type =
            self.directory.table(tags::OS2).and_then(|os2| Reader::new(os2).u16_at(8)).unwrap_or(0);
        fs_type & 0x000F != 2
    }

    /// Whether the font carries mathematical typesetting data.
    pub fn has_math(&self) -> bool {
        self.directory.has(tags::MATH)
    }

    /// Whether the font carries layered colour glyphs.
    pub fn has_color(&self) -> bool {
        self.directory.has(tags::COLR) && self.directory.has(tags::CPAL)
    }

    /// A one-line description, for diagnostics and the font inspector.
    ///
    /// §6 requires clear diagnostics, and "which font did it actually pick, and
    /// what can it do?" is the question that arises when a slide looks wrong on
    /// a different machine.
    pub fn describe(&self) -> String {
        let name =
            self.full_name().or_else(|| self.family()).unwrap_or_else(|| "<unnamed>".to_string());
        let format = match self.outline_format() {
            OutlineFormat::TrueType => "TrueType",
            OutlineFormat::Cff => "CFF",
            OutlineFormat::None => "no outlines",
        };
        let mut extras = Vec::new();
        if self.has_math() {
            extras.push("MATH");
        }
        if self.has_color() {
            extras.push("COLR");
        }
        let extras =
            if extras.is_empty() { String::new() } else { format!(", {}", extras.join("+")) };
        format!(
            "{name} [{format}, {} glyphs, {} upem{extras}]",
            self.glyph_count(),
            self.units_per_em()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_font(name: &str) -> Option<Vec<u8>> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        std::fs::read(format!("{windir}\\Fonts\\{name}")).ok()
    }

    fn math_font() -> Option<Vec<u8>> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NewCMMath-Regular.otf"
        ))
        .ok()
    }

    #[test]
    fn a_truetype_font_reports_itself_correctly() {
        let Some(data) = system_font("arial.ttf") else { return };
        let font = Font::parse(&data).expect("parses");
        assert_eq!(font.family().as_deref(), Some("Arial"));
        assert_eq!(font.outline_format(), OutlineFormat::TrueType);
        assert_eq!(font.units_per_em(), 2048);
        assert!(!font.has_math());
        assert!(font.describe().contains("Arial"), "{}", font.describe());
        assert!(font.describe().contains("TrueType"));
    }

    #[test]
    fn a_cff_font_reports_itself_correctly() {
        // The same API, a different outline format -- which is the point of the
        // facade: a caller never has to ask which.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("parses");
        // The font's own typographic family, spacing and all -- checked
        // against what the file actually declares rather than its human name.
        assert_eq!(font.family().as_deref(), Some("NewComputerModern Math"));
        // ...which is exactly why matching normalises.
        assert!(font.matches("New Computer Modern Math"));
        assert_eq!(font.outline_format(), OutlineFormat::Cff);
        assert!(font.has_math(), "a math font should carry a MATH table");
        assert!(font.describe().contains("MATH"), "{}", font.describe());
    }

    #[test]
    fn a_cap_height_is_positive_at_any_size_a_deck_can_ask_for() {
        // The doc comment says "never zero" and every branch multiplies by the
        // size, so it said something untrue for the three sizes a deck can
        // write and a type cannot refuse. Leading is measured on this number:
        // a zero stacks a paragraph on one baseline, and a `NaN` takes every
        // coordinate downstream of it.
        let Some(data) = system_font("arial.ttf") else {
            stage_testkit::skip("skipped: arial.ttf not installed");
            return;
        };
        let font = Font::parse(&data).expect("parses");
        for size in [0.0, -12.0, f64::NAN, f64::NEG_INFINITY] {
            let height = font.cap_height(size);
            assert!(height > 0.0, "cap_height({size}) was {height}");
            assert!(height.is_finite(), "cap_height({size}) was {height}");
        }
        // And an ordinary size is untouched by the floor.
        assert!(font.cap_height(24.0) > 10.0, "{}", font.cap_height(24.0));
    }

    #[test]
    fn a_colour_font_reports_its_colour_tables() {
        let Some(data) = system_font("seguiemj.ttf") else { return };
        let font = Font::parse(&data).expect("parses");
        assert!(font.has_color(), "Segoe UI Emoji should have COLR and CPAL");
        assert!(font.describe().contains("COLR"), "{}", font.describe());
    }

    #[test]
    fn outlines_come_back_the_same_way_from_both_formats() {
        // Both flavours must produce font-unit, y-down, baseline-at-origin
        // paths, or a caller would need to know which it was holding.
        for data in [system_font("arial.ttf"), math_font()].into_iter().flatten() {
            let font = Font::parse(&data).expect("parses");
            let glyph = font.glyph('W').expect("W is mapped");
            let path = font.outline(glyph).expect("W has an outline");
            let bounds = path.control_bounds();
            let em = f64::from(font.units_per_em());

            assert!(
                bounds.min.y.to_pt() < 0.0,
                "{}: W does not rise above the baseline",
                font.describe()
            );
            assert!(
                bounds.max.y.to_pt() <= em * 0.1,
                "{}: W hangs below the baseline",
                font.describe()
            );
            assert!(bounds.width().to_pt() > em * 0.3, "{}: W is too narrow", font.describe());
            assert!(bounds.width().to_pt() < em * 2.0, "{}: W is too wide", font.describe());
        }
    }

    #[test]
    fn char_advance_is_scaled_to_points() {
        let Some(data) = system_font("arial.ttf") else { return };
        let font = Font::parse(&data).expect("parses");
        let at_20 = font.char_advance('M', 20.0).expect("M advances");
        let at_40 = font.char_advance('M', 40.0).expect("M advances");
        assert!((at_40 / at_20 - 2.0).abs() < 1e-9, "advance did not scale linearly");
        assert!((5.0..40.0).contains(&at_20), "M at 20pt measured {at_20}pt");
    }

    #[test]
    fn coverage_reports_what_the_font_can_draw() {
        let Some(data) = system_font("arial.ttf") else { return };
        let font = Font::parse(&data).expect("parses");
        assert!(font.covers('A'));
        assert!(font.covers('α'));
        assert!(!font.covers('\u{E000}'), "private use should not be covered");
        assert!(!font.covers('\u{10FFFD}'));
    }

    #[test]
    fn a_space_has_an_advance_but_no_outline() {
        let Some(data) = system_font("arial.ttf") else { return };
        let font = Font::parse(&data).expect("parses");
        let space = font.glyph(' ').expect("space is mapped");
        assert!(font.advance(space).unwrap_or(0) > 0, "space should advance");
        assert!(font.outline(space).is_none(), "space should have no contours");
    }

    #[test]
    fn garbage_is_refused_with_a_diagnostic() {
        assert!(Font::parse(b"not a font at all").is_err());
        assert!(Font::parse(&[]).is_err());
    }

    #[test]
    fn a_truncated_real_font_is_refused_rather_than_panicking() {
        let Some(data) = system_font("arial.ttf") else { return };
        for cut in [0, 8, 12, 100, 1000, 50_000] {
            let _ = Font::parse(&data[..cut.min(data.len())]);
        }
    }
}
