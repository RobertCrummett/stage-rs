//! COLR/CPAL: layered colour glyphs.
//!
//! §5.3 asks for emoji "where technically feasible", and the reference decks
//! settle the question — pres1 uses ⛔ ⚡ 🔗 ⛰️ 🌊 😒 💻 ✅ in running text and as
//! list markers. Drawn from `glyf` alone they come out as flat monochrome
//! outlines, which is visibly wrong against the reference PDF.
//!
//! A colour glyph is not a bitmap. COLR expresses it as an ordered list of
//! *layers*, each an ordinary glyph in the same font paired with a palette
//! index; CPAL holds the palettes. So a colour emoji stays structured all the
//! way to the renderer, and §63's "don't bake pixels too early" holds for emoji
//! exactly as it does for text: each layer is a `Path` with a `Color`, and it
//! scales, transforms and exports to PDF like any other vector content.
//!
//! # Version
//!
//! Segoe UI Emoji declares COLR **version 1**, and version 1 keeps the version 0
//! tables: it lists all 3372 base glyphs in *both* the v0 records and the v1
//! `baseGlyphList`. That duplication is deliberate on the font's part — it is
//! how a v1 font stays renderable by a v0 reader — so consuming the v0 records
//! is a supported path rather than a shortcut around one.
//!
//! What v0 cannot express is v1's paint graph: gradients, per-layer transforms
//! and blend modes. Those are not implemented. The visible consequence is that
//! a glyph whose v1 form uses a gradient renders as its v0 flat-colour
//! approximation, which is what the font author authored the v0 records to be.
//!
//! # Palette entry 0xFFFF
//!
//! A layer may name palette index `0xFFFF`, meaning "the current text colour"
//! rather than a palette entry. That is how a font offers a glyph that takes on
//! the surrounding text colour, and it is reported as `None` rather than being
//! silently resolved to black.

use crate::{Directory, GlyphId, Reader, tags};
use stage_core::Color;

/// The palette index meaning "use the text foreground colour".
const FOREGROUND: u16 = 0xFFFF;

/// One layer of a colour glyph: an ordinary glyph plus the colour to fill it.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Layer {
    /// The glyph to draw. Its outline comes from `glyf` or `CFF ` as usual.
    pub glyph: GlyphId,
    /// The fill colour, or `None` to use the surrounding text colour.
    pub color: Option<Color>,
}

/// The COLR and CPAL tables, which are only useful together.
#[derive(Clone)]
pub struct Colr<'a> {
    colr: Reader<'a>,
    cpal: Option<Cpal<'a>>,
    base_count: u16,
    base_offset: usize,
    layer_offset: usize,
    layer_count: u16,
}

impl<'a> Colr<'a> {
    /// Parses COLR and CPAL from a table directory.
    ///
    /// Returns `None` when the font has no colour glyphs, which is not an
    /// error — it is the overwhelmingly common case.
    pub fn parse(directory: &Directory<'a>) -> Option<Self> {
        let data = directory.table(tags::COLR)?;
        let colr = Reader::new(data);

        // Version 1 extends this header rather than replacing it, so the v0
        // fields are read the same way at either version.
        let base_count = colr.u16_at(2)?;
        let base_offset = colr.u32_at(4)? as usize;
        let layer_offset = colr.u32_at(8)? as usize;
        let layer_count = colr.u16_at(12)?;

        let cpal = directory.table(tags::CPAL).and_then(Cpal::parse);
        Some(Self { colr, cpal, base_count, base_offset, layer_offset, layer_count })
    }

    /// The number of glyphs that have a colour form.
    pub fn glyph_count(&self) -> u16 {
        self.base_count
    }

    /// Whether a usable palette was found.
    ///
    /// COLR without CPAL is malformed. Rather than refusing to parse, layers
    /// are still reported with `color: None`, so such a font degrades to
    /// foreground-coloured layers instead of to no glyph at all.
    pub fn has_palette(&self) -> bool {
        self.cpal.is_some()
    }

    /// The layers of a colour glyph, in paint order, or `None` if the glyph has
    /// no colour form and should be drawn normally.
    ///
    /// Base glyph records are sorted by glyph id, so this is a binary search.
    /// Segoe UI Emoji has 3372 of them and 53071 layer records.
    pub fn layers(&self, glyph: GlyphId, palette: u16) -> Option<Vec<Layer>> {
        let (first, count) = self.record(glyph)?;
        let mut layers = Vec::with_capacity(usize::from(count));
        for i in 0..u32::from(count) {
            let index = u32::from(first) + i;
            if index >= u32::from(self.layer_count) {
                break;
            }
            let at = self.layer_offset + (index as usize) * 4;
            let (Some(gid), Some(entry)) = (self.colr.u16_at(at), self.colr.u16_at(at + 2)) else {
                break;
            };
            let color = if entry == FOREGROUND {
                None
            } else {
                self.cpal.as_ref().and_then(|c| c.color(palette, entry))
            };
            layers.push(Layer { glyph: GlyphId(gid), color });
        }
        // A record claiming zero layers is not a colour glyph in any useful
        // sense; report it as absent so the caller draws the plain outline.
        (!layers.is_empty()).then_some(layers)
    }

    /// Finds the `(firstLayerIndex, numLayers)` for a glyph.
    fn record(&self, glyph: GlyphId) -> Option<(u16, u16)> {
        let mut lo = 0usize;
        let mut hi = usize::from(self.base_count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let at = self.base_offset + mid * 6;
            let gid = self.colr.u16_at(at)?;
            match gid.cmp(&glyph.0) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    return Some((self.colr.u16_at(at + 2)?, self.colr.u16_at(at + 4)?));
                }
            }
        }
        None
    }
}

impl std::fmt::Debug for Colr<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Colr")
            .field("base_glyphs", &self.base_count)
            .field("layer_records", &self.layer_count)
            .field("has_palette", &self.has_palette())
            .finish()
    }
}

/// CPAL: the colour palettes a COLR layer indexes into.
#[derive(Clone)]
struct Cpal<'a> {
    reader: Reader<'a>,
    entries: u16,
    palettes: u16,
    records: u16,
    records_offset: usize,
}

impl<'a> Cpal<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        let reader = Reader::new(data);
        let entries = reader.u16_at(2)?;
        let palettes = reader.u16_at(4)?;
        let records = reader.u16_at(6)?;
        let records_offset = reader.u32_at(8)? as usize;
        Some(Self { reader, entries, palettes, records, records_offset })
    }

    /// One colour from a palette.
    ///
    /// Colour records are BGRA and non-premultiplied, which is the one detail
    /// here that silently produces wrong output if assumed to be RGBA — the
    /// error swaps red and blue, and plenty of emoji look plausible either way.
    fn color(&self, palette: u16, entry: u16) -> Option<Color> {
        if palette >= self.palettes || entry >= self.entries {
            return None;
        }
        // Each palette is a window into the shared colour-record array.
        let first = self.reader.u16_at(12 + usize::from(palette) * 2)?;
        let index = u32::from(first) + u32::from(entry);
        if index >= u32::from(self.records) {
            return None;
        }
        let at = self.records_offset + (index as usize) * 4;
        let b = self.reader.data().get(at).copied()?;
        let g = self.reader.data().get(at + 1).copied()?;
        let r = self.reader.data().get(at + 2).copied()?;
        let a = self.reader.data().get(at + 3).copied()?;
        Some(Color::rgba(r, g, b, a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Font;

    fn emoji_font() -> Option<Vec<u8>> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        std::fs::read(format!("{windir}/Fonts/seguiemj.ttf")).ok()
    }

    #[test]
    fn a_single_layer_glyph_reports_one_layer() {
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");
        assert!(colr.has_palette());
        // An emoji font, so thousands of them. Not an exact number: this file
        // is read off the machine, and pinning the count made the test assert
        // which Windows update had been installed. It caught nothing when
        // Segoe UI Emoji went from 3372 base glyphs to 3487, because there was
        // nothing to catch.
        assert!(colr.glyph_count() > 1000, "only {} colour glyphs", colr.glyph_count());

        // U+26A1 HIGH VOLTAGE SIGN is drawn as one filled shape, which is a
        // fact about the design rather than about a release.
        let glyph = font.glyph('\u{26A1}').expect("mapped");
        let layers = colr.layers(glyph, 0).expect("has colour form");
        assert_eq!(layers.len(), 1);
        assert_ne!(layers[0].glyph, glyph, "a layer is a separate glyph from its base");
        assert!(font.outline(layers[0].glyph).is_some(), "and one that can be drawn");
        assert!(layers[0].color.is_some(), "should resolve to a palette colour");
    }

    #[test]
    fn a_multi_layer_glyph_keeps_its_layers_in_order() {
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");

        // U+1F30A WATER WAVE is drawn from several shapes stacked up.
        let glyph = font.glyph('\u{1F30A}').expect("mapped");
        let layers = colr.layers(glyph, 0).expect("has colour form");
        assert!(layers.len() > 2, "a wave is drawn from more than two shapes");

        let ids: Vec<u16> = layers.iter().map(|l| l.glyph.0).collect();
        let mut seen = ids.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ids.len(), "a layer is listed twice: {ids:?}");
    }

    /// Layers come back in the order the font stores them, not sorted.
    ///
    /// This is the claim the test above used to make by pinning four glyph ids
    /// out of Segoe UI Emoji, which asserted the font's version: the ids
    /// changed when Windows shipped a new one, and the parser had not.
    ///
    /// The durable form of "paint order is preserved" is that the reader does
    /// not *impose* an order. So: find any base glyph whose layers the font
    /// happens to store out of ascending order, and check that they come back
    /// that way round. A reader that sorted, reversed or gathered them could
    /// not pass, and no glyph id is written down.
    ///
    /// Order matters because these are stacked opaquely — a wave drawn back to
    /// front is a rectangle of foam.
    #[test]
    fn layers_are_not_reordered_on_the_way_out() {
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");

        let mut checked = 0;
        for id in 0..u16::MAX {
            let Some(layers) = colr.layers(GlyphId(id), 0) else { continue };
            let ids: Vec<u16> = layers.iter().map(|l| l.glyph.0).collect();
            if ids.windows(2).all(|pair| pair[0] < pair[1]) {
                // Ascending anyway, so it says nothing about sorting.
                continue;
            }
            checked += 1;
            let mut ascending = ids.clone();
            ascending.sort_unstable();
            assert_ne!(ids, ascending, "the layers of glyph {id} came back sorted");
            if checked == 8 {
                break;
            }
        }
        assert!(checked > 0, "no glyph in this font stores its layers out of order to check");
    }

    #[test]
    fn every_layer_glyph_is_a_real_glyph_with_an_outline() {
        // A layer that does not resolve to a drawable outline would render as
        // nothing, which looks identical to a missing glyph.
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");

        for ch in ['\u{26D4}', '\u{26A1}', '\u{1F517}', '\u{1F30A}', '\u{2705}', '\u{1F4BB}'] {
            let glyph = font.glyph(ch).expect("mapped");
            let layers = colr.layers(glyph, 0).unwrap_or_else(|| panic!("{ch:?} has no layers"));
            for layer in &layers {
                assert!(layer.glyph.0 < font.glyph_count(), "{ch:?} layer out of range");
                assert!(font.outline(layer.glyph).is_some(), "{ch:?} layer has no outline");
            }
        }
    }

    #[test]
    fn palette_colours_are_read_as_bgra_not_rgba() {
        // The one byte-order mistake available here swaps red and blue, and
        // most emoji still look like *something* afterwards. These four are
        // chosen because their colour is part of what the character means: a
        // blue lightning bolt or an orange wave would be obviously wrong, so
        // this catches the swap rather than trusting the field order.
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");

        let first_colour = |ch: char| -> [u8; 4] {
            let glyph = font.glyph(ch).expect("mapped");
            let layers = colr.layers(glyph, 0).expect("colour form");
            layers[0].color.expect("palette colour").to_rgba8()
        };

        let [r, g, b, _] = first_colour('\u{26A1}'); // HIGH VOLTAGE, orange
        assert!(r > b && r > g, "lightning bolt should be warm, got #{r:02X}{g:02X}{b:02X}");

        let [r, g, b, _] = first_colour('\u{1F30A}'); // WATER WAVE, blue
        assert!(b > r, "wave should be blue, got #{r:02X}{g:02X}{b:02X}");

        let [r, g, b, _] = first_colour('\u{26D4}'); // NO ENTRY, red
        assert!(r > g && r > b, "no-entry should be red, got #{r:02X}{g:02X}{b:02X}");

        let [r, g, b, _] = first_colour('\u{2705}'); // WHITE HEAVY CHECK MARK, green
        assert!(g > r && g > b, "check mark should be green, got #{r:02X}{g:02X}{b:02X}");
    }

    #[test]
    fn a_plain_letter_has_no_colour_form() {
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");
        let glyph = font.glyph('A').expect("mapped");
        assert!(colr.layers(glyph, 0).is_none(), "letters must draw normally");
    }

    #[test]
    fn an_out_of_range_palette_yields_foreground_layers_not_a_panic() {
        // §34: degrade with a diagnostic rather than crash mid-presentation.
        let Some(data) = emoji_font() else { return };
        let font = Font::parse(&data).expect("emoji");
        let colr = Colr::parse(font.directory()).expect("COLR");
        let glyph = font.glyph('\u{1F30A}').expect("mapped");
        let layers = colr.layers(glyph, 9999).expect("layers still listed");
        // Several, in the order the font stores them -- not seven, for the
        // reason the glyph count above is not pinned either. What matters is
        // that an impossible palette costs the *colours* and not the layers.
        assert!(layers.len() >= 2, "a wave is drawn from several shapes: {}", layers.len());
        assert!(layers.iter().all(|l| l.color.is_none()), "unresolvable colours are None");
        let with_palette = colr.layers(glyph, 0).expect("the real palette");
        assert_eq!(
            layers.iter().map(|l| l.glyph).collect::<Vec<_>>(),
            with_palette.iter().map(|l| l.glyph).collect::<Vec<_>>(),
            "the same layers in the same order, only without colours"
        );
    }
}
