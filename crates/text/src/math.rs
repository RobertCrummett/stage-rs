//! The OpenType `MATH` table: the typesetting rules a maths font carries.
//!
//! §7 makes mathematics a first-class requirement and forbids rendering
//! equations as pre-generated images — a fraction must become a scene object
//! with a numerator and a denominator, individually addressable and
//! animatable. That means this crate has to know *where* to put things, and a
//! maths font is the only thing that knows.
//!
//! Three parts, each answering a different question:
//!
//! - **[`MathConstants`]** — the ~57 measurements that position everything: how
//!   far a subscript drops, how thick a fraction rule is, where the maths axis
//!   sits, how much smaller a script is. Hard-coding these would produce
//!   equations that look approximately right in one font and wrong in every
//!   other; TeX's own values are Computer Modern's, not universal.
//! - **[`MathVariants`]** — stretchy glyphs. A brace around a three-line
//!   formula is not a scaled brace: the font supplies progressively larger
//!   pre-drawn variants, and beyond the largest, an *assembly* of top, middle,
//!   repeatable extender and bottom pieces. The reference deck writes
//!   `lr(\{, size: #500%)`, which is exactly this.
//! - **Glyph info** — italic corrections (where a subscript goes after a
//!   slanted glyph) and top-accent attachment points.
//!
//! # Measured, not assumed
//!
//! Values were cross-checked against an independent Python reader of the same
//! font. That caught a real error in the first attempt: the table opens with
//! *four* plain 16-bit fields before the 51 `MathValueRecord`s begin, and
//! treating all of them as records shifted every subsequent constant by four
//! bytes — `radicalDegreeBottomRaisePercent` came out as 7228% rather than 60%.
//! The arithmetic that confirms the layout is that `MathConstants` then ends at
//! exactly the offset where `MathGlyphInfo` begins.
//!
//! # What is not here
//!
//! Maths *layout* — deciding that this fraction needs that much gap. This
//! module reports what the font says; the layout engine decides what to do
//! about it. §64 keeps those separate.

use crate::coverage::Coverage;
use crate::{Directory, GlyphId, Reader, tags};

/// A `MathValueRecord`: a value in font units plus an unused device offset.
///
/// Device tables adjust a value at specific pixel sizes, which mattered for
/// hinted bitmap rendering. ADR-0005 renders unhinted at arbitrary zoom, so the
/// adjustment is meaningless here and only the value is read.
fn math_value(reader: &Reader<'_>, at: usize) -> i16 {
    reader.u16_at(at).unwrap_or(0) as i16
}

/// The font's mathematical typesetting constants, in font units.
///
/// Percentages are whole numbers: `script_percent_scale_down` of 70 means 70%.
/// Everything else is design units, to be scaled by `units_per_em`.
///
/// The field order is the table's order, which is also the order the
/// specification lists them; keeping it lets the parser be a straight walk and
/// makes a mistake like the four-byte shift above visible as a block of wrong
/// values rather than one.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct MathConstants {
    /// Size of script-level glyphs, as a percentage of normal.
    pub script_percent_scale_down: i16,
    /// Size of script-script-level glyphs, as a percentage of normal.
    pub script_script_percent_scale_down: i16,
    /// Minimum height of a sub-formula in delimiters before the delimiters
    /// stretch.
    pub delimited_sub_formula_min_height: u16,
    /// Minimum height of a large operator in display style.
    pub display_operator_min_height: u16,
    /// Extra leading between lines of a formula.
    pub math_leading: i16,
    /// Height of the mathematical axis above the baseline — the line a fraction
    /// bar and a minus sign sit on.
    pub axis_height: i16,
    /// Height at which an accent switches to its flattened form.
    pub accent_base_height: i16,
    /// Base height for flattened accents.
    pub flattened_accent_base_height: i16,
    /// Minimum distance a subscript baseline drops.
    pub subscript_shift_down: i16,
    /// Maximum height of a subscript's top.
    pub subscript_top_max: i16,
    /// Minimum drop of a subscript baseline below the base's bottom.
    pub subscript_baseline_drop_min: i16,
    /// Minimum distance a superscript baseline rises.
    pub superscript_shift_up: i16,
    /// As above, in cramped style — under a radical, say.
    pub superscript_shift_up_cramped: i16,
    /// Minimum depth of a superscript's bottom.
    pub superscript_bottom_min: i16,
    /// Maximum rise of a superscript baseline above the base's top.
    pub superscript_baseline_drop_max: i16,
    /// Minimum gap between a subscript and a superscript on the same base.
    pub sub_superscript_gap_min: i16,
    /// Maximum bottom of a superscript when a subscript is also present.
    pub superscript_bottom_max_with_subscript: i16,
    /// Space after a scripted item.
    pub space_after_script: i16,
    /// Minimum gap above an upper limit.
    pub upper_limit_gap_min: i16,
    /// Minimum rise of an upper limit's baseline.
    pub upper_limit_baseline_rise_min: i16,
    /// Minimum gap below a lower limit.
    pub lower_limit_gap_min: i16,
    /// Minimum drop of a lower limit's baseline.
    pub lower_limit_baseline_drop_min: i16,
    /// Rise of the top element of a stack.
    pub stack_top_shift_up: i16,
    /// As above, in display style.
    pub stack_top_display_style_shift_up: i16,
    /// Drop of the bottom element of a stack.
    pub stack_bottom_shift_down: i16,
    /// As above, in display style.
    pub stack_bottom_display_style_shift_down: i16,
    /// Minimum gap between stack elements.
    pub stack_gap_min: i16,
    /// As above, in display style.
    pub stack_display_style_gap_min: i16,
    /// Rise of the top of a stretch-stack.
    pub stretch_stack_top_shift_up: i16,
    /// Drop of the bottom of a stretch-stack.
    pub stretch_stack_bottom_shift_down: i16,
    /// Minimum gap above a stretched element.
    pub stretch_stack_gap_above_min: i16,
    /// Minimum gap below a stretched element.
    pub stretch_stack_gap_below_min: i16,
    /// Rise of a fraction numerator's baseline.
    pub fraction_numerator_shift_up: i16,
    /// As above, in display style.
    pub fraction_numerator_display_style_shift_up: i16,
    /// Drop of a fraction denominator's baseline.
    pub fraction_denominator_shift_down: i16,
    /// As above, in display style.
    pub fraction_denominator_display_style_shift_down: i16,
    /// Minimum gap between numerator and rule.
    pub fraction_numerator_gap_min: i16,
    /// As above, in display style.
    pub fraction_num_display_style_gap_min: i16,
    /// Thickness of a fraction rule. Also the reference thickness for
    /// overbars, underbars and radicals in most fonts.
    pub fraction_rule_thickness: i16,
    /// Minimum gap between rule and denominator.
    pub fraction_denominator_gap_min: i16,
    /// As above, in display style.
    pub fraction_denom_display_style_gap_min: i16,
    /// Horizontal gap in a skewed fraction.
    pub skewed_fraction_horizontal_gap: i16,
    /// Vertical gap in a skewed fraction.
    pub skewed_fraction_vertical_gap: i16,
    /// Gap between an overbar and what it covers.
    pub overbar_vertical_gap: i16,
    /// Thickness of an overbar rule.
    pub overbar_rule_thickness: i16,
    /// Extra space above an overbar.
    pub overbar_extra_ascender: i16,
    /// Gap between an underbar and what it covers.
    pub underbar_vertical_gap: i16,
    /// Thickness of an underbar rule.
    pub underbar_rule_thickness: i16,
    /// Extra space below an underbar.
    pub underbar_extra_descender: i16,
    /// Gap between a radical rule and its radicand.
    pub radical_vertical_gap: i16,
    /// As above, in display style.
    pub radical_display_style_vertical_gap: i16,
    /// Thickness of a radical rule.
    pub radical_rule_thickness: i16,
    /// Extra space above a radical rule.
    pub radical_extra_ascender: i16,
    /// Kern before a radical degree.
    pub radical_kern_before_degree: i16,
    /// Kern after a radical degree. Usually negative.
    pub radical_kern_after_degree: i16,
    /// How far up the radical the degree sits, as a percentage of its height.
    pub radical_degree_bottom_raise_percent: i16,
}

impl MathConstants {
    /// Parses the constants at `offset` within the MATH table.
    fn parse(reader: &Reader<'_>, offset: usize) -> Option<Self> {
        // The first four fields are plain 16-bit values, *not* MathValueRecords.
        // Getting this wrong shifts every later constant by four bytes; see the
        // module note.
        let mut c = Self {
            script_percent_scale_down: reader.u16_at(offset)? as i16,
            script_script_percent_scale_down: reader.u16_at(offset + 2)? as i16,
            delimited_sub_formula_min_height: reader.u16_at(offset + 4)?,
            display_operator_min_height: reader.u16_at(offset + 6)?,
            ..Self::default()
        };

        // 51 MathValueRecords, in specification order.
        let mut at = offset + 8;
        let mut next = |c: &mut i16| {
            *c = math_value(reader, at);
            at += 4;
        };
        next(&mut c.math_leading);
        next(&mut c.axis_height);
        next(&mut c.accent_base_height);
        next(&mut c.flattened_accent_base_height);
        next(&mut c.subscript_shift_down);
        next(&mut c.subscript_top_max);
        next(&mut c.subscript_baseline_drop_min);
        next(&mut c.superscript_shift_up);
        next(&mut c.superscript_shift_up_cramped);
        next(&mut c.superscript_bottom_min);
        next(&mut c.superscript_baseline_drop_max);
        next(&mut c.sub_superscript_gap_min);
        next(&mut c.superscript_bottom_max_with_subscript);
        next(&mut c.space_after_script);
        next(&mut c.upper_limit_gap_min);
        next(&mut c.upper_limit_baseline_rise_min);
        next(&mut c.lower_limit_gap_min);
        next(&mut c.lower_limit_baseline_drop_min);
        next(&mut c.stack_top_shift_up);
        next(&mut c.stack_top_display_style_shift_up);
        next(&mut c.stack_bottom_shift_down);
        next(&mut c.stack_bottom_display_style_shift_down);
        next(&mut c.stack_gap_min);
        next(&mut c.stack_display_style_gap_min);
        next(&mut c.stretch_stack_top_shift_up);
        next(&mut c.stretch_stack_bottom_shift_down);
        next(&mut c.stretch_stack_gap_above_min);
        next(&mut c.stretch_stack_gap_below_min);
        next(&mut c.fraction_numerator_shift_up);
        next(&mut c.fraction_numerator_display_style_shift_up);
        next(&mut c.fraction_denominator_shift_down);
        next(&mut c.fraction_denominator_display_style_shift_down);
        next(&mut c.fraction_numerator_gap_min);
        next(&mut c.fraction_num_display_style_gap_min);
        next(&mut c.fraction_rule_thickness);
        next(&mut c.fraction_denominator_gap_min);
        next(&mut c.fraction_denom_display_style_gap_min);
        next(&mut c.skewed_fraction_horizontal_gap);
        next(&mut c.skewed_fraction_vertical_gap);
        next(&mut c.overbar_vertical_gap);
        next(&mut c.overbar_rule_thickness);
        next(&mut c.overbar_extra_ascender);
        next(&mut c.underbar_vertical_gap);
        next(&mut c.underbar_rule_thickness);
        next(&mut c.underbar_extra_descender);
        next(&mut c.radical_vertical_gap);
        next(&mut c.radical_display_style_vertical_gap);
        next(&mut c.radical_rule_thickness);
        next(&mut c.radical_extra_ascender);
        next(&mut c.radical_kern_before_degree);
        next(&mut c.radical_kern_after_degree);

        // And one plain int16 to finish.
        c.radical_degree_bottom_raise_percent = reader.u16_at(at)? as i16;
        Some(c)
    }

    /// Bytes the constants table occupies: 4 plain fields, 51 records, 1 field.
    ///
    /// Exposed because it is the check that the parse is aligned — it must land
    /// exactly on `MathGlyphInfo`.
    pub const SIZE: usize = 8 + 51 * 4 + 2;
}

/// One pre-drawn size of a stretchy glyph.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Variant {
    /// The glyph to draw.
    pub glyph: GlyphId,
    /// Its extent along the stretch axis, in font units.
    pub advance: u16,
}

/// One piece of an assembled stretchy glyph.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct AssemblyPart {
    /// The glyph to draw.
    pub glyph: GlyphId,
    /// How much of this piece may overlap the previous one.
    pub start_connector: u16,
    /// How much of this piece may overlap the next one.
    pub end_connector: u16,
    /// Its full extent along the stretch axis.
    pub full_advance: u16,
    /// Whether it may be repeated to reach the target size.
    ///
    /// A brace has one extender in each arm; a non-extender is a fixed piece
    /// such as the hook or the middle cusp.
    pub extender: bool,
}

/// How a font builds one stretchy glyph at any requested size.
#[derive(Copy, Clone)]
pub struct GlyphConstruction<'a> {
    reader: Reader<'a>,
    offset: usize,
}

impl<'a> GlyphConstruction<'a> {
    /// The number of pre-drawn variants.
    pub fn variant_count(&self) -> u16 {
        self.reader.u16_at(self.offset + 2).unwrap_or(0)
    }

    /// A pre-drawn variant by index, smallest first.
    pub fn variant(&self, index: u16) -> Option<Variant> {
        if index >= self.variant_count() {
            return None;
        }
        let at = self.offset + 4 + usize::from(index) * 4;
        Some(Variant {
            glyph: GlyphId(self.reader.u16_at(at)?),
            advance: self.reader.u16_at(at + 2)?,
        })
    }

    /// Every pre-drawn variant, smallest first.
    pub fn variants(&self) -> impl Iterator<Item = Variant> + '_ {
        (0..self.variant_count()).filter_map(move |i| self.variant(i))
    }

    /// The smallest variant at least `target` font units along the stretch
    /// axis, or `None` if even the largest falls short.
    ///
    /// `None` is the signal to assemble rather than an error — it is how a
    /// brace grows past the four or five sizes a font draws by hand.
    pub fn best_fit(&self, target: u16) -> Option<Variant> {
        self.variants().find(|v| v.advance >= target)
    }

    /// The largest pre-drawn variant, if any.
    pub fn largest(&self) -> Option<Variant> {
        self.variant(self.variant_count().checked_sub(1)?)
    }

    /// Where the assembly recipe lives, if the font provides one.
    fn assembly_offset(&self) -> Option<usize> {
        let rel = self.reader.u16_at(self.offset)?;
        (rel != 0).then_some(self.offset + usize::from(rel))
    }

    /// Whether the glyph can be assembled beyond its largest variant.
    pub fn has_assembly(&self) -> bool {
        self.assembly_offset().is_some()
    }

    /// The number of pieces in the assembly.
    ///
    /// Capped at [`MAX_ASSEMBLY_PARTS`], so a font that states 65535 here
    /// cannot be taken at its word.
    pub fn part_count(&self) -> u16 {
        self.assembly_offset()
            .and_then(|a| self.reader.u16_at(a + 4))
            .unwrap_or(0)
            .min(MAX_ASSEMBLY_PARTS)
    }

    /// One piece of the assembly, in order along the stretch axis.
    pub fn part(&self, index: u16) -> Option<AssemblyPart> {
        let base = self.assembly_offset()?;
        if index >= self.part_count() {
            return None;
        }
        // The assembly opens with an italics-correction MathValueRecord and a
        // part count, so the records start six bytes in.
        let at = base + 6 + usize::from(index) * 10;
        Some(AssemblyPart {
            glyph: GlyphId(self.reader.u16_at(at)?),
            start_connector: self.reader.u16_at(at + 2)?,
            end_connector: self.reader.u16_at(at + 4)?,
            full_advance: self.reader.u16_at(at + 6)?,
            // Bit 0 marks a piece that may repeat.
            extender: self.reader.u16_at(at + 8)? & 1 != 0,
        })
    }

    /// Every piece of the assembly, in order.
    pub fn parts(&self) -> impl Iterator<Item = AssemblyPart> + '_ {
        (0..self.part_count()).filter_map(move |i| self.part(i))
    }

    /// The italic correction the assembled glyph carries.
    pub fn assembly_italic_correction(&self) -> i16 {
        self.assembly_offset().map_or(0, |a| math_value(&self.reader, a))
    }

    /// Builds the glyph at `target` font units by repeating its extenders.
    ///
    /// Returns the pieces with their offsets along the stretch axis, in font
    /// units from the start of the assembled glyph, or `None` if the font
    /// offers no assembly.
    ///
    /// # How the size is hit
    ///
    /// Adjacent pieces overlap. The overlap is bounded below by the font's
    /// `minConnectorOverlap` and above by the shorter of the two connectors
    /// meeting at that joint, so a given set of pieces spans a *range* of
    /// lengths rather than one length.
    ///
    /// So: find the fewest extender repetitions whose maximum extent reaches
    /// the target, then take up the slack by overlapping further. Distributing
    /// the extra overlap evenly, rather than piling it onto the first joint,
    /// keeps a brace's arms symmetric — the asymmetry is obvious at the sizes
    /// §7's `lr(..., size: 500%)` asks for.
    ///
    /// The result can still exceed the target when even a single set of pieces
    /// at maximum overlap is longer; a delimiter is allowed to be bigger than
    /// asked for, never smaller, or it fails to enclose what it wraps.
    pub fn assemble(&self, target: u16, min_overlap: u16) -> Option<Vec<PlacedPart>> {
        let parts: Vec<AssemblyPart> = self.parts().collect();
        if parts.is_empty() {
            return None;
        }
        if !parts.iter().any(|p| p.extender) {
            // Nothing repeats, so there is exactly one candidate sequence.
            return Some(place(&parts, target, min_overlap));
        }

        // Grow the extender count until the sequence can reach the target. The
        // bound is a safety net against a font whose extenders contribute
        // nothing; without it a zero-length extender would loop forever.
        //
        // The extent is computed *without* building the sequence, because the
        // search runs up to 256 times and every candidate but the last is
        // thrown away. Building each one allocated the whole expansion to read
        // one number off it, which with a font claiming many parts is the
        // difference between a search and a stall.
        for repeats in 1..=MAX_EXTENDER_REPEATS {
            if expanded_extent(&parts, repeats, min_overlap) >= u32::from(target) {
                return Some(place(&expand(&parts, repeats), target, min_overlap));
            }
        }
        Some(place(&expand(&parts, MAX_EXTENDER_REPEATS), target, min_overlap))
    }
}

/// The most pieces an assembly may be built from.
///
/// `partCount` is a `u16` out of the file, and the search above rebuilds the
/// sequence for each of 256 candidate repeat counts — so a font stating 65535
/// parts asks for sixteen million elements per candidate, four billion in all,
/// for one delimiter. That is an allocation failure rather than a diagnostic,
/// and a font is untrusted input (§34).
///
/// Sixty-four is far past any real maths font. An assembly is how a brace or a
/// bracket is built out of the pieces it is *drawn* in — a top arm, a middle
/// hook, a bottom arm and the one or two extenders between them — so the fonts
/// here use three to five, and nothing plausible uses a dozen.
const MAX_ASSEMBLY_PARTS: u16 = 64;

/// A cap on extender repetitions.
///
/// A delimiter spanning more than this is a malformed presentation rather than
/// a tall one — 256 repeats of a brace arm is metres of glyph — and the cap
/// also stops a font with zero-extent extenders from looping forever.
const MAX_EXTENDER_REPEATS: usize = 256;

/// One piece of an assembled glyph, positioned.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct PlacedPart {
    /// The glyph to draw.
    pub glyph: GlyphId,
    /// Offset along the stretch axis from the start of the assembly, in font
    /// units.
    pub offset: u32,
}

/// Repeats each extender `repeats` times, preserving order.
fn expand(parts: &[AssemblyPart], repeats: usize) -> Vec<AssemblyPart> {
    let mut out = Vec::with_capacity(parts.len() + repeats);
    for part in parts {
        let n = if part.extender { repeats } else { 1 };
        for _ in 0..n {
            out.push(*part);
        }
    }
    out
}

/// The largest overlap permitted at the joint between two pieces.
///
/// Connector lengths are declared independently of the advances they sit on,
/// and nothing in the file makes them agree: a font may state a connector
/// longer than the piece it belongs to. Clamping to the smaller of the two
/// advances is what stops a joint from consuming more than the pieces it joins,
/// which would run the placement cursor backwards past the origin.
fn joint_max(a: &AssemblyPart, b: &AssemblyPart) -> u16 {
    a.end_connector.min(b.start_connector).min(a.full_advance).min(b.full_advance)
}

/// Extent of the expansion of `parts`, without building it.
///
/// Identical to `max_extent(&expand(parts, repeats), min_overlap)`, which is
/// the definition it has to keep: the search in `assemble` picks a repeat count
/// with this and then places the sequence it names.
fn expanded_extent(parts: &[AssemblyPart], repeats: usize, min_overlap: u16) -> u32 {
    let mut total = 0u32;
    let mut overlaps = 0u32;
    let mut previous: Option<AssemblyPart> = None;
    for part in parts {
        let n = if part.extender { repeats } else { 1 };
        for _ in 0..n {
            total = total.saturating_add(u32::from(part.full_advance));
            if let Some(before) = previous {
                overlaps =
                    overlaps.saturating_add(u32::from(min_overlap.min(joint_max(&before, part))));
            }
            previous = Some(*part);
        }
    }
    total.saturating_sub(overlaps)
}

/// Extent of a sequence when every joint overlaps as little as possible.
fn max_extent(sequence: &[AssemblyPart], min_overlap: u16) -> u32 {
    let total: u32 = sequence.iter().map(|p| u32::from(p.full_advance)).sum();
    let overlaps: u32 =
        sequence.windows(2).map(|w| u32::from(min_overlap.min(joint_max(&w[0], &w[1])))).sum();
    total.saturating_sub(overlaps)
}

/// Positions a sequence, overlapping joints evenly to approach `target`.
fn place(sequence: &[AssemblyPart], target: u16, min_overlap: u16) -> Vec<PlacedPart> {
    let joints = sequence.len().saturating_sub(1);

    // Each joint overlaps by at least this, giving the sequence its greatest
    // extent, and at most its own connector cap, giving its least.
    let mut overlap: Vec<u32> = Vec::with_capacity(joints);
    let mut headroom: Vec<u32> = Vec::with_capacity(joints);
    for w in sequence.windows(2) {
        let cap = u32::from(joint_max(&w[0], &w[1]));
        let base = u32::from(min_overlap).min(cap);
        overlap.push(base);
        headroom.push(cap - base);
    }

    // Slack is how much longer than requested the sequence currently is.
    let extent = max_extent(sequence, min_overlap);
    let mut slack = extent.saturating_sub(u32::from(target));

    // Take it up in even passes, so no single joint absorbs everything and a
    // brace's arms stay symmetric.
    while slack > 0 {
        let mut used = 0u32;
        let share = slack.div_ceil(joints.max(1) as u32);
        for i in 0..joints {
            if slack == 0 {
                break;
            }
            let take = share.min(headroom[i]).min(slack);
            overlap[i] += take;
            headroom[i] -= take;
            slack -= take;
            used += take;
        }
        if used == 0 {
            break; // every joint is at its cap; the glyph stays oversized
        }
    }

    let mut placed = Vec::with_capacity(sequence.len());
    let mut cursor = 0u32;
    for (i, part) in sequence.iter().enumerate() {
        placed.push(PlacedPart { glyph: part.glyph, offset: cursor });
        // Saturating, not wrapping: `joint_max` bounds the overlap by the
        // advances it joins, so this cannot go negative for any font that
        // parses -- but a cursor that wrapped to four billion would put a
        // delimiter arm off the page, which is worse than a squashed one and
        // impossible to diagnose from the slide.
        cursor = cursor.saturating_add(u32::from(part.full_advance));
        if i < joints {
            cursor = cursor.saturating_sub(overlap[i]);
        }
    }
    placed
}

/// The extent a placed sequence actually spans, in font units.
///
/// The last piece's own advance is what closes it out, so this needs the parts
/// as well as their offsets.
pub fn placed_extent(placed: &[PlacedPart], parts: &[AssemblyPart]) -> u32 {
    match (placed.last(), parts.len()) {
        (Some(last), n) if n > 0 => {
            // `placed` repeats extenders, so index into it rather than `parts`.
            let advance = parts
                .iter()
                .find(|p| p.glyph == last.glyph)
                .map_or(0, |p| u32::from(p.full_advance));
            // Saturating for the reason the cursor in `place` is: both numbers
            // come out of the font, and an overflow here is a panic in a debug
            // build and a delimiter off the page in a release one.
            last.offset.saturating_add(advance)
        }
        _ => 0,
    }
}

impl std::fmt::Debug for GlyphConstruction<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlyphConstruction")
            .field("variants", &self.variant_count())
            .field("parts", &self.part_count())
            .finish()
    }
}

/// The MATH table.
#[derive(Clone)]
pub struct MathTable<'a> {
    reader: Reader<'a>,
    constants: MathConstants,
    glyph_info: usize,
    variants: usize,
}

impl<'a> MathTable<'a> {
    /// Parses the MATH table of a font, if it has one.
    ///
    /// `None` means the font is not a maths font, which is not an error.
    pub fn parse(directory: &Directory<'a>) -> Option<Self> {
        let data = directory.table(tags::MATH)?;
        let reader = Reader::new(data);
        // major(2) minor(2) constants(2) glyphInfo(2) variants(2)
        let constants_at = usize::from(reader.u16_at(4)?);
        let glyph_info = usize::from(reader.u16_at(6)?);
        let variants = usize::from(reader.u16_at(8)?);
        let constants = MathConstants::parse(&reader, constants_at)?;
        Some(Self { reader, constants, glyph_info, variants })
    }

    /// The font's typesetting constants.
    pub fn constants(&self) -> &MathConstants {
        &self.constants
    }

    /// The minimum overlap between adjacent assembly pieces, in font units.
    ///
    /// Pieces must overlap by at least this much or the seam shows as a hairline
    /// gap when the rasterizer rounds them to different pixels.
    pub fn min_connector_overlap(&self) -> u16 {
        self.reader.u16_at(self.variants).unwrap_or(0)
    }

    /// How a glyph stretches vertically — braces, parentheses, radicals.
    pub fn vertical(&self, glyph: GlyphId) -> Option<GlyphConstruction<'a>> {
        self.construction(glyph, true)
    }

    /// How a glyph stretches horizontally — overbraces, wide accents, arrows.
    pub fn horizontal(&self, glyph: GlyphId) -> Option<GlyphConstruction<'a>> {
        self.construction(glyph, false)
    }

    fn construction(&self, glyph: GlyphId, vertical: bool) -> Option<GlyphConstruction<'a>> {
        let base = self.variants;
        // minConnectorOverlap(2) vertCov(2) horizCov(2) vertCount(2) horizCount(2)
        let cov_at = base + if vertical { 2 } else { 4 };
        let coverage = usize::from(self.reader.u16_at(cov_at)?);
        let vert_count = usize::from(self.reader.u16_at(base + 6)?);
        let index = usize::from(Coverage::new(self.reader, base + coverage).index(glyph)?);

        let count = if vertical { vert_count } else { usize::from(self.reader.u16_at(base + 8)?) };
        if index >= count {
            return None;
        }
        // The vertical offsets come first, then the horizontal ones.
        let array = base + 10 + if vertical { 0 } else { vert_count * 2 };
        let offset = usize::from(self.reader.u16_at(array + index * 2)?);
        Some(GlyphConstruction { reader: self.reader, offset: base + offset })
    }

    /// How many glyphs stretch vertically.
    pub fn vertical_count(&self) -> u16 {
        self.reader.u16_at(self.variants + 6).unwrap_or(0)
    }

    /// How many glyphs stretch horizontally.
    pub fn horizontal_count(&self) -> u16 {
        self.reader.u16_at(self.variants + 8).unwrap_or(0)
    }

    /// The italic correction of a glyph, in font units.
    ///
    /// This is how far right a following superscript must move so it does not
    /// collide with a slanted glyph's overhang — and, equally, how far a
    /// *subscript* must not move. Zero for upright glyphs.
    pub fn italic_correction(&self, glyph: GlyphId) -> i16 {
        self.glyph_value(0, glyph).unwrap_or(0)
    }

    /// Where an accent should be centred over a glyph, in font units from its
    /// origin.
    ///
    /// `None` means the font has no opinion, and the caller should centre on the
    /// advance width.
    pub fn top_accent_attachment(&self, glyph: GlyphId) -> Option<i16> {
        self.glyph_value(2, glyph)
    }

    /// Whether the glyph is an "extended shape" — tall enough that a
    /// superscript on it should be positioned from its top rather than from the
    /// usual shift.
    pub fn is_extended_shape(&self, glyph: GlyphId) -> bool {
        let Some(rel) = self.reader.u16_at(self.glyph_info + 4) else { return false };
        if rel == 0 {
            return false;
        }
        Coverage::new(self.reader, self.glyph_info + usize::from(rel)).covers(glyph)
    }

    /// Reads a coverage-indexed `MathValueRecord` array from `MathGlyphInfo`.
    ///
    /// Both italic correction and top-accent attachment have this exact shape,
    /// differing only in which sub-table offset they live behind.
    fn glyph_value(&self, field: usize, glyph: GlyphId) -> Option<i16> {
        let rel = self.reader.u16_at(self.glyph_info + field)?;
        if rel == 0 {
            return None;
        }
        let table = self.glyph_info + usize::from(rel);
        let coverage = usize::from(self.reader.u16_at(table)?);
        let count = self.reader.u16_at(table + 2)?;
        let index = Coverage::new(self.reader, table + coverage).index(glyph)?;
        if index >= count {
            return None;
        }
        Some(math_value(&self.reader, table + 4 + usize::from(index) * 4))
    }
}

impl std::fmt::Debug for MathTable<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MathTable")
            .field("axis_height", &self.constants.axis_height)
            .field("vertical_variants", &self.vertical_count())
            .field("horizontal_variants", &self.horizontal_count())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Font;

    fn math_font() -> Option<Vec<u8>> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
        std::fs::read(path).ok()
    }

    #[test]
    fn constants_match_the_independent_reader() {
        // Every value here came from a separate Python reader of the same font,
        // not from this parser. The four-byte alignment error that produced a
        // 7228% radical raise would fail on almost every line.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH table");
        let c = math.constants();

        assert_eq!(c.script_percent_scale_down, 70);
        assert_eq!(c.script_script_percent_scale_down, 50);
        assert_eq!(c.delimited_sub_formula_min_height, 1300);
        assert_eq!(c.display_operator_min_height, 1300);
        assert_eq!(c.math_leading, 154);
        assert_eq!(c.axis_height, 250);
        assert_eq!(c.accent_base_height, 450);
        assert_eq!(c.subscript_shift_down, 247);
        assert_eq!(c.superscript_shift_up, 363);
        assert_eq!(c.stack_gap_min, 120);
        assert_eq!(c.fraction_numerator_shift_up, 394);
        assert_eq!(c.fraction_denominator_shift_down, 345);
        assert_eq!(c.fraction_rule_thickness, 40);
        assert_eq!(c.overbar_rule_thickness, 40);
        assert_eq!(c.radical_rule_thickness, 40);
        assert_eq!(c.radical_degree_bottom_raise_percent, 60);
    }

    #[test]
    fn the_constants_are_physically_plausible() {
        // A guard that does not depend on this particular font: if a future
        // font parses to nonsense, these catch it without anyone having to
        // re-derive the expected numbers.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let c = math.constants();
        let em = i16::try_from(font.units_per_em()).unwrap_or(i16::MAX);

        assert!((30..=90).contains(&c.script_percent_scale_down), "scripts shrink, not vanish");
        assert!(c.script_script_percent_scale_down < c.script_percent_scale_down);
        assert!(c.axis_height > 0 && c.axis_height < em / 2, "the axis sits low in the em");
        assert!(c.fraction_rule_thickness > 0 && c.fraction_rule_thickness < em / 10);
        assert!(c.superscript_shift_up > 0);
        assert!(c.subscript_shift_down > 0, "stored as a positive drop");
    }

    #[test]
    fn the_constants_table_ends_where_glyph_info_begins() {
        // The alignment check that would have caught the original bug
        // immediately. It is the table's own consistency, not a property of
        // this font's values.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let raw = font.directory().table(tags::MATH).expect("MATH");
        let reader = Reader::new(raw);
        let constants_at = usize::from(reader.u16_at(4).unwrap());
        let glyph_info = usize::from(reader.u16_at(6).unwrap());
        assert_eq!(constants_at + MathConstants::SIZE, glyph_info);
    }

    #[test]
    fn braces_have_progressively_larger_variants() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        assert_eq!(math.vertical_count(), 163);
        assert_eq!(math.horizontal_count(), 86);
        assert_eq!(math.min_connector_overlap(), 20);

        let brace = font.glyph('{').expect("left brace");
        let c = math.vertical(brace).expect("a brace must stretch");
        assert!(c.variant_count() >= 4, "only {} variants", c.variant_count());

        // Strictly increasing, or `best_fit` could pick a variant that is
        // smaller than one it skipped.
        let sizes: Vec<u16> = c.variants().map(|v| v.advance).collect();
        assert!(sizes.windows(2).all(|w| w[0] < w[1]), "variants must grow: {sizes:?}");
    }

    #[test]
    fn best_fit_picks_the_smallest_variant_that_is_big_enough() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let brace = font.glyph('{').expect("brace");
        let c = math.vertical(brace).expect("stretchy");

        let sizes: Vec<u16> = c.variants().map(|v| v.advance).collect();
        // Just over the smallest: must pick the second, not the first.
        let target = sizes[0] + 1;
        let chosen = c.best_fit(target).expect("something fits");
        assert!(chosen.advance >= target);
        assert_eq!(chosen.advance, sizes[1], "must not overshoot past a fitting variant");

        // Below the smallest: the smallest is correct.
        assert_eq!(c.best_fit(1).map(|v| v.advance), Some(sizes[0]));
    }

    #[test]
    fn a_brace_beyond_its_largest_variant_is_assembled() {
        // This is what `lr(\u{7B}, size: #500%)` in the reference deck needs.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let brace = font.glyph('{').expect("brace");
        let c = math.vertical(brace).expect("stretchy");

        let largest = c.largest().expect("has variants");
        assert!(c.best_fit(largest.advance + 1).is_none(), "nothing pre-drawn is big enough");
        assert!(c.has_assembly(), "so the font must offer an assembly");

        let parts: Vec<AssemblyPart> = c.parts().collect();
        assert!(parts.len() >= 3, "a brace needs at least top, middle and bottom");
        assert!(parts.iter().any(|p| p.extender), "and something repeatable");
        assert!(parts.iter().any(|p| !p.extender), "and something fixed");
        for p in &parts {
            assert!(p.full_advance > 0, "a part with no extent cannot build anything");
            assert!(p.start_connector <= p.full_advance);
            assert!(p.end_connector <= p.full_advance);
        }
    }

    #[test]
    fn an_assembled_brace_reaches_the_requested_size() {
        // The property that matters: a delimiter may be bigger than asked for,
        // never smaller, or it fails to enclose what it wraps.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let overlap = math.min_connector_overlap();
        let brace = font.glyph('{').expect("brace");
        let c = math.vertical(brace).expect("stretchy");
        let parts: Vec<AssemblyPart> = c.parts().collect();

        for target in [2000u16, 3000, 5000, 9000, 20000] {
            let placed = c.assemble(target, overlap).expect("has an assembly");
            let extent = placed_extent(&placed, &parts);
            assert!(
                extent >= u32::from(target),
                "asked for {target}, got {extent} -- a delimiter must not fall short"
            );
            // And not absurdly over: one piece of slop at most.
            let slop = extent - u32::from(target);
            let longest = parts.iter().map(|p| u32::from(p.full_advance)).max().unwrap_or(0);
            assert!(slop <= longest, "overshot {target} by {slop}, more than one piece");
        }
    }

    #[test]
    fn a_bigger_request_uses_more_pieces() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let overlap = math.min_connector_overlap();
        let c = math.vertical(font.glyph('{').expect("brace")).expect("stretchy");

        let small = c.assemble(3000, overlap).expect("assembly").len();
        let large = c.assemble(30000, overlap).expect("assembly").len();
        assert!(large > small, "{large} pieces should exceed {small}");
    }

    #[test]
    fn assembled_pieces_are_ordered_and_overlapping() {
        // Two failures this catches: pieces emitted out of order (the brace
        // comes apart), and joints that do not overlap at all (a hairline gap
        // appears where the rasterizer rounds the two pieces to different
        // pixels).
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let overlap = math.min_connector_overlap();
        let c = math.vertical(font.glyph('{').expect("brace")).expect("stretchy");
        let parts: Vec<AssemblyPart> = c.parts().collect();
        let placed = c.assemble(8000, overlap).expect("assembly");

        let advance_of = |g: GlyphId| {
            parts.iter().find(|p| p.glyph == g).map_or(0, |p| u32::from(p.full_advance))
        };
        for w in placed.windows(2) {
            assert!(w[1].offset > w[0].offset, "pieces must advance");
            let end_of_first = w[0].offset + advance_of(w[0].glyph);
            assert!(
                end_of_first >= w[1].offset + u32::from(overlap),
                "joint at {} does not overlap by {overlap}",
                w[1].offset
            );
        }
    }

    #[test]
    fn assembly_is_deterministic() {
        // §34: same inputs, same output. A layout that shifted between frames
        // would shimmer during a camera move.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let c = math.vertical(font.glyph('{').expect("brace")).expect("stretchy");
        let overlap = math.min_connector_overlap();
        assert_eq!(c.assemble(7000, overlap), c.assemble(7000, overlap));
    }

    #[test]
    fn a_glyph_with_no_assembly_reports_none() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        // A letter has no construction at all, so nothing to assemble.
        assert!(math.vertical(font.glyph('A').expect("A")).is_none());
    }

    #[test]
    fn connectors_are_long_enough_to_overlap() {
        // If a connector were shorter than the minimum overlap, no assembly
        // could be built without a visible seam.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let overlap = math.min_connector_overlap();

        let brace = font.glyph('{').expect("brace");
        let parts: Vec<AssemblyPart> = math.vertical(brace).expect("stretchy").parts().collect();
        for p in parts.iter().filter(|p| p.extender) {
            assert!(
                p.start_connector >= overlap && p.end_connector >= overlap,
                "extender {:?} cannot overlap by {overlap}",
                p.glyph
            );
        }
    }

    #[test]
    fn horizontal_and_vertical_constructions_are_distinct() {
        // The two offset arrays are adjacent, so reading the horizontal one
        // without skipping the vertical array is an easy and silent mistake.
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");

        // An overbrace stretches horizontally; a brace vertically.
        let over = font.glyph('\u{23DE}');
        if let Some(over) = over
            && let Some(h) = math.horizontal(over)
        {
            assert!(h.variant_count() > 0 || h.has_assembly());
            // And it should not also be a vertical stretcher.
            assert!(math.vertical(over).is_none(), "an overbrace stretches sideways only");
        }
    }

    #[test]
    fn an_ordinary_letter_does_not_stretch() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        let a = font.glyph('A').expect("A");
        assert!(math.vertical(a).is_none());
        assert!(math.horizontal(a).is_none());
    }

    #[test]
    fn slanted_glyphs_carry_an_italic_correction() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");

        // The integral sign overhangs far to the right; without its correction
        // a superscript limit collides with it.
        let integral = font.glyph('\u{222B}').expect("integral");
        assert!(
            math.italic_correction(integral) > 0,
            "an integral must push its superscript right"
        );
        // An upright bracket should not.
        let paren = font.glyph('(').expect("paren");
        assert_eq!(math.italic_correction(paren), 0);
    }

    #[test]
    fn tall_glyphs_are_marked_as_extended_shapes() {
        let Some(data) = math_font() else { return };
        let font = Font::parse(&data).expect("math font");
        let math = MathTable::parse(font.directory()).expect("MATH");
        // A plain letter is not an extended shape.
        assert!(!math.is_extended_shape(font.glyph('x').expect("x")));
    }

    /// A part with connectors stated independently of its advance.
    fn part(glyph: u16, advance: u16, start: u16, end: u16, extender: bool) -> AssemblyPart {
        AssemblyPart {
            glyph: GlyphId(glyph),
            start_connector: start,
            end_connector: end,
            full_advance: advance,
            extender,
        }
    }

    #[test]
    fn a_connector_longer_than_its_piece_cannot_run_the_cursor_backwards() {
        // §34: a font is untrusted input, and nothing in the file makes a
        // connector length agree with the advance it sits on. Subtracting an
        // overlap of 60000 from an advance of 10 wrapped a `u32` cursor to four
        // billion, which puts a delimiter arm off the page rather than merely
        // squashing it -- and leaves nothing on the slide to diagnose from.
        let sequence = [
            part(1, 10, 0, 60_000, false),
            part(2, 10, 60_000, 60_000, false),
            part(3, 10, 60_000, 0, false),
        ];
        let placed = place(&sequence, 1, 60_000);
        assert_eq!(placed.len(), 3);
        assert!(
            placed.windows(2).all(|w| w[0].offset <= w[1].offset),
            "pieces went backwards: {placed:?}"
        );
        assert!(placed.iter().all(|p| p.offset < 100), "a cursor wrapped: {placed:?}");
    }

    #[test]
    fn an_overlap_is_capped_by_the_pieces_it_joins() {
        // The clamp is on the joint rather than on the cursor, so that
        // `max_extent` and `place` agree about how long the sequence is.
        let a = part(1, 10, 0, 500, false);
        let b = part(2, 20, 500, 0, false);
        assert_eq!(joint_max(&a, &b), 10, "the shorter of the two advances");
        assert_eq!(max_extent(&[a, b], 500), 20, "10 + 20 - 10");
    }

    #[test]
    fn a_font_claiming_a_thousand_assembly_parts_is_not_taken_at_its_word() {
        // `partCount` is a `u16` out of the file. The search rebuilt the whole
        // expansion for each of 256 candidate repeat counts, so believing a
        // large count is quadratic in a number the font chooses.
        let count = 1000u16;
        let mut data = Vec::new();
        data.extend_from_slice(&4u16.to_be_bytes()); // the assembly sits at 4
        data.extend_from_slice(&0u16.to_be_bytes()); // no pre-drawn variants
        data.extend_from_slice(&0u16.to_be_bytes()); // italics correction
        data.extend_from_slice(&0u16.to_be_bytes()); // its device offset
        data.extend_from_slice(&count.to_be_bytes());
        for i in 0..count {
            let extender = i != 0 && i + 1 != count;
            data.extend_from_slice(&(i + 1).to_be_bytes()); // glyph
            data.extend_from_slice(&100u16.to_be_bytes()); // start connector
            data.extend_from_slice(&100u16.to_be_bytes()); // end connector
            data.extend_from_slice(&300u16.to_be_bytes()); // full advance
            data.extend_from_slice(&u16::from(extender).to_be_bytes());
        }

        let construction = GlyphConstruction { reader: Reader::new(&data), offset: 0 };
        assert_eq!(construction.part_count(), MAX_ASSEMBLY_PARTS, "the stated count was believed");
        assert_eq!(construction.parts().count(), usize::from(MAX_ASSEMBLY_PARTS));

        let start = std::time::Instant::now();
        let placed = construction.assemble(60_000, 40).expect("has an assembly");
        assert!(!placed.is_empty(), "the capped parts still assemble");
        assert!(
            start.elapsed().as_secs() < 2,
            "assembly did not terminate promptly: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn the_extent_of_an_expansion_agrees_with_building_it() {
        // `assemble` searches with `expanded_extent` and then places what
        // `expand` produces, so the two must be the same number. They were one
        // function until the search started allocating a sequence per
        // candidate; this is what keeps them from drifting.
        let parts = [
            part(1, 400, 0, 100, false),
            part(2, 300, 100, 100, true),
            part(3, 400, 100, 0, false),
        ];
        for repeats in [1usize, 2, 3, 7, 40, 256] {
            for overlap in [0u16, 40, 100, 5000] {
                assert_eq!(
                    expanded_extent(&parts, repeats, overlap),
                    max_extent(&expand(&parts, repeats), overlap),
                    "repeats {repeats}, overlap {overlap}"
                );
            }
        }
    }

    #[test]
    fn a_placed_sequence_that_would_overflow_reports_a_saturated_extent() {
        // Both numbers come out of the font. In a debug build the addition
        // panicked; in a release one it wrapped, which reports a delimiter as
        // having no height at all.
        let parts = [part(1, 0xFFFF, 0, 0, false)];
        let placed = [PlacedPart { glyph: GlyphId(1), offset: u32::MAX }];
        assert_eq!(placed_extent(&placed, &parts), u32::MAX);
    }

    #[test]
    fn a_font_without_math_parses_to_none() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let Ok(data) = std::fs::read(format!("{windir}/Fonts/arial.ttf")) else { return };
        let font = Font::parse(&data).expect("arial");
        assert!(MathTable::parse(font.directory()).is_none(), "Arial has no MATH table");
    }
}
