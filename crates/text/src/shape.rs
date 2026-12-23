//! Shaping: a string plus a font chain in, positioned glyphs out.
//!
//! This is the stage §6 names between "glyph selection" and "glyph positions",
//! and it is where the rest of this crate composes. One call resolves each
//! character through the role-aware [`FontChain`], applies GPOS kerning,
//! applies `liga` ligature substitution, expands COLR colour glyphs into
//! their layers, and reports what nothing
//! covered.
//!
//! # What it does not do
//!
//! No line breaking, no bidirectional reordering, no complex-script shaping.
//! Ligatures are `liga` only; see [`crate::gsub`]. A [`ShapedRun`] is one run of one role on one line; deciding
//! where lines end belongs to layout, which needs to know about column widths
//! and is therefore a different crate's problem.
//!
//! # Positions are in points, relative to the run origin
//!
//! Not in font units, and not absolute. The caller places the run; §32 keeps
//! unit conversion out of the code that consumes this.

use crate::{Cut, Font, FontChain, GlyphId, MissingChar, Role};
use stage_core::Color;

/// One glyph, ready to draw.
///
/// A colour emoji contributes several of these at the same `x`, one per COLR
/// layer, which is why `color` lives here rather than on the run.
#[derive(Clone, PartialEq, Debug)]
pub struct PositionedGlyph {
    /// Which font in the chain supplied it, for [`FontChain::font`].
    pub font: usize,
    /// The glyph to draw.
    pub glyph: GlyphId,
    /// Horizontal offset from the run origin, in points.
    pub x: f64,
    /// Font size in points, so the caller can build the transform without
    /// carrying the size separately. Layers of one glyph share it.
    pub size: f64,
    /// The colour a COLR layer asked for, or `None` to use the text colour.
    ///
    /// `None` is the normal case: ordinary text carries no colour of its own.
    pub color: Option<Color>,
    /// Byte offset in the source string of the character this came from.
    ///
    /// §66 asks that source-level semantics survive into the scene. This is the
    /// thread that lets a caret position, a selection, or a diagnostic point at
    /// the right character after shaping has rearranged everything.
    pub cluster: usize,
}

/// The result of shaping one run.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ShapedRun {
    /// Glyphs in draw order.
    pub glyphs: Vec<PositionedGlyph>,
    /// Total advance width in points, including kerning.
    pub width: f64,
    /// Characters no font in the chain covered, deduplicated in first-seen
    /// order, each carrying the source offset it came from.
    ///
    /// Reported rather than substituted: §34 wants a diagnostic that can quote
    /// the text, and silently drawing `.notdef` boxes is how a missing font
    /// goes unnoticed until the talk. The cluster is what lets `report` turn
    /// each of these into a span and underline the character in the source.
    pub missing: Vec<MissingChar>,
}

impl ShapedRun {
    /// Whether anything will actually draw.
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// The number of distinct fonts the run drew from.
    ///
    /// More than one in a single run of mathematics is the signature of the
    /// fallback problem `chain` exists to prevent, so it is worth being able to
    /// ask cheaply.
    pub fn fonts_used(&self) -> usize {
        let mut seen: Vec<usize> = Vec::new();
        for glyph in &self.glyphs {
            if !seen.contains(&glyph.font) {
                seen.push(glyph.font);
            }
        }
        seen.len()
    }
}

/// Shapes a run of text.
///
/// `role` decides which font leads the chain — see [`Role`]. `size` is in
/// points.
pub fn shape(chain: &FontChain<'_>, text: &str, size: f64, role: Role) -> ShapedRun {
    shape_cut(chain, text, size, role, Cut::REGULAR)
}

/// Shapes a run in a particular cut of the typeface.
///
/// The cut only breaks ties within a role: a bold run still prefers the text
/// font over an emoji one. See `FontChain::order_for`.
pub fn shape_cut(chain: &FontChain<'_>, text: &str, size: f64, role: Role, cut: Cut) -> ShapedRun {
    shape_in(chain, text, size, role, cut, None)
}

/// Shapes a run that also names a font family.
///
/// The family leads the chain and everything else follows it, so a paragraph
/// set in one face still reaches the rest for anything that face lacks. See
/// `FontChain::order_in`.
pub fn shape_in(
    chain: &FontChain<'_>,
    text: &str,
    size: f64,
    role: Role,
    cut: Cut,
    family: Option<&str>,
) -> ShapedRun {
    let mut run = ShapedRun::default();

    // Resolving and positioning are two passes now, because a ligature needs to
    // see the glyphs *after* the one being placed. A single pass over
    // characters cannot: it has already committed to drawing the `f` by the
    // time it learns an `i` follows.
    let mut resolved: Vec<(usize, GlyphId, usize)> = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();

    // The order the chain is consulted in depends on the *run* -- its role, its
    // cut, the family it names -- and not on the character, so it is computed
    // once here rather than once per character. It was the latter: a `Vec`
    // allocation and a linear membership test per font, per character, for an
    // answer that could not change between them.
    let order = chain.order_in(role, cut, family);
    let mut c = 0;
    while c < chars.len() {
        let (cluster, ch) = chars[c];
        c += 1;

        // A variation selector is a request about the character before it, not
        // a character of its own. One reaching here has no base — a string
        // beginning with U+FE0F, or one whose base was already consumed — and
        // draws nothing either way, so it is dropped rather than reported: it
        // is not a coverage gap and telling an author to delete it is wrong.
        if is_variation_selector(ch) {
            continue;
        }

        // The selector belonging to this character, consumed with it. Without
        // this, `⛰️` is a mountain followed by an uncoverable U+FE0F, and the
        // colour presentation the selector asks for is never requested.
        let selector = chars.get(c).map(|&(_, next)| next).filter(|&n| is_variation_selector(n));
        if selector.is_some() {
            c += 1;
        }

        let found = match selector {
            Some(selector) => chain.resolve_variation_along(&order, ch, selector),
            None => chain.resolve_along(&order, ch),
        };
        let Some(found) = found else {
            // Whitespace and control characters are exempt, on both sides:
            // `FontChain::uncovered` has always skipped them and this did not,
            // so the same string answered two different questions. A live
            // process ending a value with a newline produced "no font contains
            // U+000A", which names a real gap in a real font and is still
            // nonsense -- nothing was supposed to draw it. A tab is the same
            // story. They advance by nothing here either way, which is what a
            // line break is worth inside one run. What a newline or a tab
            // *means* is layout's to say, and it does before a run reaches
            // here: a newline ends the line and a tab is a word boundary
            // (`stage_layout`'s `lines_of`), so neither is in a run shaped for
            // a slide.
            if !ch.is_whitespace() && !ch.is_control() && !run.missing.iter().any(|m| m.ch == ch) {
                run.missing.push(MissingChar { ch, cluster });
            }
            // Advance by nothing. A character no font covers occupies no space
            // rather than a guessed width, so the gap in the output is honest
            // about what happened. It also breaks any ligature across it, which
            // is right: those glyphs are no longer adjacent.
            resolved.push((usize::MAX, GlyphId(0), cluster));
            continue;
        };
        resolved.push((found.font, found.glyph, cluster));
    }

    let mut pen = 0.0f64;
    // The previous glyph, kept only to kern against. Kerning is a property of a
    // pair within one font, so this is cleared whenever the font changes:
    // adjusting across a font boundary would apply one font's metrics to
    // another's glyph.
    let mut previous: Option<(usize, GlyphId)> = None;

    let mut i = 0;
    while i < resolved.len() {
        let (index, glyph, cluster) = resolved[i];
        if index == usize::MAX {
            previous = None;
            i += 1;
            continue;
        }
        let Some(font) = chain.font(index) else {
            i += 1;
            continue;
        };

        // How many following glyphs a ligature may reach over. Only the same
        // font, because a substitution across a font boundary would be one
        // font's table claiming another's glyphs — and capped, because the
        // longest ligature anybody ships is four components and gathering the
        // whole run for every glyph would make shaping quadratic.
        let mut ahead = Vec::with_capacity(LOOKAHEAD);
        for (next, next_glyph, _) in resolved[i..].iter().take(LOOKAHEAD) {
            if *next != index {
                break;
            }
            ahead.push(*next_glyph);
        }
        let (glyph, consumed) = font.ligature(&ahead).unwrap_or((glyph, 1));

        // Kern against the previous glyph, but only within one font.
        if let Some((prev_font, prev_glyph)) = previous
            && prev_font == index
        {
            pen += f64::from(font.kern(prev_glyph, glyph)) * font.scale(size);
        }

        push_glyph(&mut run, font, index, glyph, pen, size, cluster);
        pen += f64::from(font.advance(glyph).unwrap_or(0)) * font.scale(size);
        previous = Some((index, glyph));
        i += consumed;
    }

    run.width = pen;
    run
}

/// Whether a character is a variation selector.
///
/// Two ranges: VS1-VS16 in the BMP, which is where the emoji presentation
/// selector U+FE0F lives, and VS17-VS256 in plane 14, which Ideographic
/// Variation Sequences use.
pub(crate) fn is_variation_selector(ch: char) -> bool {
    matches!(ch, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Re-exported under a shorter name for [`crate::FontChain::uncovered`], which
/// must agree with shaping about what is a character and what is a request.
pub(crate) use is_variation_selector as is_selector;

/// How far a ligature may look ahead, in glyphs.
///
/// Four is the longest anybody ships (`ffi`, `ffl`, and the odd `ffj`); eight
/// leaves room without making the scan matter. Unbounded lookahead would make
/// shaping quadratic in the length of a run for no font that exists.
const LOOKAHEAD: usize = 8;

/// Emits one character's glyphs: its COLR layers if it has them, otherwise
/// itself.
fn push_glyph(
    run: &mut ShapedRun,
    font: &Font<'_>,
    font_index: usize,
    glyph: GlyphId,
    x: f64,
    size: f64,
    cluster: usize,
) {
    match font.color_layers(glyph) {
        Some(layers) => {
            // All layers sit at the same origin; their outlines already carry
            // the offsets that separate them.
            for layer in layers {
                run.glyphs.push(PositionedGlyph {
                    font: font_index,
                    glyph: layer.glyph,
                    x,
                    size,
                    color: layer.color,
                    cluster,
                });
            }
        }
        None => run.glyphs.push(PositionedGlyph {
            font: font_index,
            glyph,
            x,
            size,
            color: None,
            cluster,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> Vec<(Role, Vec<u8>)> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let math: String =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();
        // A Mac's Arial is Monotype's 5.01 rather than Windows' 7.x, and kerns
        // the same pairs by the same amounts.
        let arial = if cfg!(target_os = "macos") {
            "/System/Library/Fonts/Supplemental/Arial.ttf".to_string()
        } else {
            format!("{windir}/Fonts/arial.ttf")
        };
        [
            (Role::Text, arial),
            (Role::Math, math),
            (Role::Emoji, format!("{windir}/Fonts/seguiemj.ttf")),
        ]
        .into_iter()
        .filter_map(|(role, path)| std::fs::read(path).ok().map(|d| (role, d)))
        .collect()
    }

    fn build<'a>(data: &'a [(Role, Vec<u8>)]) -> FontChain<'a> {
        let mut chain = FontChain::new();
        for (role, bytes) in data {
            if let Ok(font) = Font::parse(bytes) {
                chain.push(font, *role);
            }
        }
        chain
    }

    #[test]
    fn glyphs_advance_left_to_right_and_the_width_is_the_end() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let run = shape(&chain, "Hello", 24.0, Role::Text);
        assert_eq!(run.glyphs.len(), 5);
        assert!(run.missing.is_empty());
        for pair in run.glyphs.windows(2) {
            assert!(pair[1].x > pair[0].x, "glyphs must advance");
        }
        let last = run.glyphs.last().unwrap();
        assert!(run.width > last.x, "width must pass the last glyph's origin");
    }

    #[test]
    fn a_newline_inside_a_run_is_not_a_missing_character() {
        // No font maps U+000A, and none is supposed to: a line break is not a
        // character anybody draws. Reporting it said "no font contains U+000A"
        // to an author whose live process had ended its value with a newline,
        // and there is nothing they could have done about it. `FontChain::
        // uncovered` already exempted whitespace; this did not, so the same
        // string gave two answers depending on which one was asked.
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            stage_testkit::skip("skipped: no fonts on this machine");
            return;
        }
        for text in ["a\nb", "a\tb", "a\r\nb", "value: 2.31\n", "\u{0}a"] {
            let run = shape(&chain, text, 24.0, Role::Text);
            assert!(run.missing.is_empty(), "{text:?} reported {:?}", run.missing);
            assert!(
                chain.uncovered(text, Role::Text).is_empty(),
                "and the chain must agree about {text:?}"
            );
        }
        // The exemption is for whitespace, not for everything: a character
        // nothing covers is still reported.
        let run = shape(&chain, "a\u{10FFFD}b", 24.0, Role::Text);
        assert_eq!(run.missing.len(), 1, "a private-use character should still be named");
    }

    #[test]
    fn kerning_is_applied_within_a_run() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        // AV kerns in Arial; nn does not. Comparing the two isolates kerning
        // from every other difference between the strings.
        let kerned = shape(&chain, "AV", 100.0, Role::Text);
        let plain = shape(&chain, "nn", 100.0, Role::Text);
        if !chain.font(0).unwrap().has_kerning() {
            return;
        }
        let sum = |run: &ShapedRun| -> f64 {
            let font = chain.font(run.glyphs[0].font).unwrap();
            run.glyphs
                .iter()
                .map(|g| f64::from(font.advance(g.glyph).unwrap_or(0)) * font.scale(100.0))
                .sum()
        };
        assert!(kerned.width < sum(&kerned), "AV should be tightened by kerning");
        assert!((plain.width - sum(&plain)).abs() < 1e-9, "nn should not be");
    }

    #[test]
    fn kerning_does_not_cross_a_font_boundary() {
        // Applying one font's pair metrics to another font's glyph would be
        // meaningless. The property: shaping a two-font string gives each glyph
        // exactly its own font's advance, with no adjustment between them.
        let data = available();
        let chain = build(&data);
        if chain.len() < 2 {
            return;
        }
        // 'A' comes from Arial, U+210B only from the maths font.
        let run = shape(&chain, "A\u{210B}", 40.0, Role::Text);
        if run.fonts_used() < 2 {
            return;
        }
        let first = &run.glyphs[0];
        let font = chain.font(first.font).unwrap();
        let expected = f64::from(font.advance(first.glyph).unwrap()) * font.scale(40.0);
        assert!(
            (run.glyphs[1].x - expected).abs() < 1e-9,
            "second glyph should sit at exactly the first font's advance"
        );
    }

    #[test]
    fn a_colour_emoji_expands_into_layers_at_one_position() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let run = shape(&chain, "\u{1F30A}", 40.0, Role::Text);
        if run.glyphs.len() < 2 {
            return; // no emoji font on this machine
        }
        // More than one layer, not seven. The exact count is a property of the
        // Segoe UI Emoji release this machine happens to have, and pinning it
        // makes the test assert which Windows update is installed — the same
        // reason `colr.rs` gives for not pinning its glyph count.
        assert!(run.glyphs.len() >= 2, "a wave is drawn from several shapes");
        let x = run.glyphs[0].x;
        assert!(run.glyphs.iter().all(|g| g.x == x), "layers share one origin");
        assert!(run.glyphs.iter().all(|g| g.cluster == 0), "and one source character");
        assert!(run.glyphs.iter().any(|g| g.color.is_some()), "and carry palette colours");
    }

    #[test]
    fn a_variation_selector_is_never_a_missing_character() {
        // The reported symptom: U+FE0F shaped as an uncovered character and the
        // diagnostic advised deleting it — which would delete the one thing
        // asking for the colour form of the emoji before it. No font is needed
        // to show it, because the selector must be consumed whether or not
        // anything covers the base.
        let chain = FontChain::new();
        let run = shape(&chain, "a\u{FE0F}", 20.0, Role::Text);
        let missing: Vec<char> = run.missing.iter().map(|m| m.ch).collect();
        assert_eq!(missing, vec!['a'], "the selector was reported as a character");

        // And a selector with nothing before it is dropped rather than reported.
        let run = shape(&chain, "\u{FE0F}", 20.0, Role::Text);
        assert!(run.missing.is_empty(), "{:?}", run.missing);
        assert!(run.glyphs.is_empty());
    }

    #[test]
    fn an_emoji_presentation_selector_reaches_the_font() {
        // §5.3 and ADR-0006: `⛰️` is U+26F0 followed by VS16, and the selector
        // is what asks for the colour rendering rather than the monochrome
        // glyph. Resolving it means going through the font's format 14
        // subtable, which shaping never used to consult.
        let data = available();
        let chain = build(&data);
        let described = (0..)
            .map_while(|i| chain.font(i))
            .any(|f| f.variation('\u{26F0}', '\u{FE0F}') != crate::Variation::Unsupported);
        if !described {
            stage_testkit::skip("no font here describes U+26F0 U+FE0F");
            return;
        }

        let run = shape(&chain, "\u{26F0}\u{FE0F}", 40.0, Role::Text);
        assert!(run.missing.is_empty(), "the sequence should resolve: {:?}", run.missing);
        assert!(!run.glyphs.is_empty(), "and draw something");
        assert!(run.glyphs.iter().all(|g| g.cluster == 0), "all of it from the one character");
        assert!(run.width > 0.0, "and advance");
    }

    #[test]
    fn clusters_point_back_at_the_source_bytes() {
        // §66: the mapping from source to scene must survive shaping. Non-ASCII
        // characters make this fail loudly if byte and character offsets are
        // confused.
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let text = "a\u{03BE}b";
        let run = shape(&chain, text, 20.0, Role::Text);
        assert_eq!(run.glyphs.len(), 3);
        assert_eq!(run.glyphs[0].cluster, 0);
        assert_eq!(run.glyphs[1].cluster, 1, "xi starts at byte 1");
        assert_eq!(run.glyphs[2].cluster, 3, "and occupies two bytes");
        for glyph in &run.glyphs {
            assert!(text.is_char_boundary(glyph.cluster), "clusters must be char boundaries");
        }
    }

    #[test]
    fn uncovered_characters_are_reported_not_drawn() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        // U+2081 SUBSCRIPT ONE is in none of these fonts.
        let run = shape(&chain, "W\u{2081}W\u{2081}", 20.0, Role::Math);
        assert_eq!(run.missing.len(), 1, "named once, not counted");
        assert_eq!(run.missing[0].ch, '\u{2081}');
        assert_eq!(run.missing[0].cluster, 1, "and located at its first appearance");
        assert_eq!(run.glyphs.len(), 2, "only the covered characters draw");
    }

    #[test]
    fn an_equation_shapes_from_a_single_font() {
        // The whole point of the role. Stated here as a property of the shaped
        // output rather than of the chain, because this is what layout sees.
        let data = available();
        let chain = build(&data);
        if chain.len() < 2 {
            return;
        }
        let equation = "\u{210B}(\u{03BE})=\u{2211}\u{222B}f\u{2264}\u{221E}";
        let run = shape(&chain, equation, 30.0, Role::Math);
        assert!(run.missing.is_empty(), "chain should cover the equation");
        assert_eq!(run.fonts_used(), 1, "an equation must not be split across fonts");
    }

    #[test]
    fn shaping_is_deterministic() {
        // §34: the same inputs must give the same output. Cheap to check and
        // the sort of thing that quietly stops being true.
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let text = "Deterministic \u{03BE} \u{2211}";
        assert_eq!(shape(&chain, text, 18.0, Role::Text), shape(&chain, text, 18.0, Role::Text));
    }

    #[test]
    fn an_empty_run_is_empty_rather_than_a_special_case() {
        let data = available();
        let chain = build(&data);
        let run = shape(&chain, "", 12.0, Role::Text);
        assert!(run.is_empty());
        assert_eq!(run.width, 0.0);
        assert_eq!(run.fonts_used(), 0);
    }

    #[test]
    fn size_scales_the_run_linearly() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let small = shape(&chain, "Scaling", 12.0, Role::Text);
        let large = shape(&chain, "Scaling", 24.0, Role::Text);
        assert!(
            (large.width - small.width * 2.0).abs() < 1e-9,
            "doubling the size must double the width: {} vs {}",
            large.width,
            small.width
        );
    }
}

#[cfg(test)]
mod ligature_tests {
    use super::*;

    fn chain_of(name: &str) -> Option<Vec<u8>> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        std::fs::read(format!("{windir}/Fonts/{name}")).ok()
    }

    /// Shaping substitutes, not just the table lookup.
    ///
    /// The end-to-end claim: `fi` comes out as one glyph, and narrower than the
    /// two it replaced, which is the whole reason a type designer draws one.
    #[test]
    fn shaping_applies_a_ligature() {
        let Some(bytes) = chain_of("calibri.ttf") else {
            stage_testkit::skip("no Calibri on this machine");
            return;
        };
        let Ok(font) = Font::parse(&bytes) else { return };
        let mut chain = FontChain::new();
        chain.push_cut(font, Role::Text, Cut::REGULAR);

        let ligated = shape(&chain, "fi", 100.0, Role::Text);
        assert_eq!(ligated.glyphs.len(), 1, "fi should be one glyph");

        // Against a pair the same font does not ligate, to show the count is
        // about substitution rather than about this shaper losing glyphs.
        let plain = shape(&chain, "if", 100.0, Role::Text);
        assert_eq!(plain.glyphs.len(), 2);
        assert!(ligated.width < plain.width, "{} vs {}", ligated.width, plain.width);
    }

    /// Three characters, one glyph: the longest match is taken.
    #[test]
    fn shaping_prefers_the_longest_ligature() {
        let Some(bytes) = chain_of("calibri.ttf") else { return };
        let Ok(font) = Font::parse(&bytes) else { return };
        let mut chain = FontChain::new();
        chain.push_cut(font, Role::Text, Cut::REGULAR);

        // `ffi` as one, not `fi` + `i` or `f` + `fi`.
        assert_eq!(shape(&chain, "ffi", 100.0, Role::Text).glyphs.len(), 1);
        // And the rest of the word still arrives: five glyphs for `ffi` + `ce`
        // would be three, so this catches a substitution that ate too much.
        assert_eq!(shape(&chain, "ffice", 100.0, Role::Text).glyphs.len(), 3);
    }

    /// A face without Latin ligatures shapes exactly as it did before.
    ///
    /// This is what keeps the reference decks byte-identical: both are set in
    /// Arial and Times, and neither ships Latin `liga`.
    #[test]
    fn a_face_without_them_is_unchanged() {
        let Some(bytes) = chain_of("arial.ttf") else { return };
        let Ok(font) = Font::parse(&bytes) else { return };
        let mut chain = FontChain::new();
        chain.push_cut(font, Role::Text, Cut::REGULAR);
        assert_eq!(shape(&chain, "efficient", 100.0, Role::Text).glyphs.len(), 9);
    }
}
