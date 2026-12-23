//! Font-wide and per-glyph metrics: `head`, `hhea`, `maxp` and `hmtx`.
//!
//! Everything here is in **font units**, not points. A font declares how many
//! units make an em (`units_per_em`), and text at 60pt scales those units by
//! `60 / units_per_em`. Keeping the raw units until the last moment is what lets
//! the same parsed font serve every size on a slide, and matters more here than
//! usual because §18's camera changes the effective size continuously.

use crate::sfnt::{Directory, Error, Reader, tags};

/// A glyph index within a font.
///
/// Distinct from a character: a font maps characters to these, and shaping
/// works entirely in glyph space afterwards.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct GlyphId(pub u16);

/// Whether glyph offsets in `loca` are stored short or long.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LocaFormat {
    /// Offsets are `u16`, stored as half their real value.
    Short,
    /// Offsets are `u32`.
    Long,
}

/// Font-wide metrics, from `head`, `hhea` and `maxp`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Metrics {
    /// Font units per em. Almost always 1000 (CFF) or 2048 (TrueType).
    pub units_per_em: u16,
    /// Distance above the baseline, in font units.
    pub ascender: i16,
    /// Distance below the baseline, in font units. Conventionally negative.
    pub descender: i16,
    /// Recommended extra space between lines, in font units.
    pub line_gap: i16,
    /// How many glyphs the font contains.
    pub glyph_count: u16,
    /// How many entries the `hmtx` advance array has.
    pub horizontal_metrics: u16,
    /// The union of every glyph's bounding box, in font units.
    pub bounding_box: [i16; 4],
    /// How `loca` stores its offsets.
    pub loca_format: LocaFormat,
    /// Where an underline sits relative to the baseline, in font units.
    ///
    /// Negative, since it is below. From the `post` table, or a tenth of an em
    /// when the font has none — a figure worth taking from the designer rather
    /// than guessing, because an underline through the descenders of `g` and
    /// `y` is what a wrong one looks like.
    pub underline_position: i16,
    /// How thick that underline is, in font units.
    pub underline_thickness: i16,
    /// How tall a capital letter is, in font units.
    ///
    /// From `OS/2`'s `sCapHeight`, which only version 2 and later carry. Where
    /// the font does not say, the height of `H` is measured instead, and where
    /// there is no `H` either it falls back to seven tenths of the em -- the
    /// usual proportion for Latin type.
    ///
    /// This is the height of a *line* as a reader sees it: for Latin copy the
    /// visible band runs from the baseline to the capitals, and leading is the
    /// gap between that band and the next one. Measuring a line by the
    /// ascender instead would count the room a font reserves for accents on
    /// every line whether or not any line has one.
    pub cap_height: i16,
}

impl Metrics {
    /// Reads the metrics tables.
    pub fn parse(directory: &Directory<'_>) -> Result<Self, Error> {
        let head = directory.require(tags::HEAD)?;
        let hhea = directory.require(tags::HHEA)?;
        let maxp = directory.require(tags::MAXP)?;

        let head = Reader::new(head);
        // Field offsets are fixed by the specification; named here rather than
        // read sequentially because the intervening fields are never used.
        let units_per_em = head.u16_at(18).ok_or(Error::BadTable(tags::HEAD))?;
        // A units_per_em of zero would make every scale factor infinite.
        if units_per_em == 0 {
            return Err(Error::BadTable(tags::HEAD));
        }
        let bounding_box = [
            head.u16_at(36).ok_or(Error::BadTable(tags::HEAD))? as i16,
            head.u16_at(38).ok_or(Error::BadTable(tags::HEAD))? as i16,
            head.u16_at(40).ok_or(Error::BadTable(tags::HEAD))? as i16,
            head.u16_at(42).ok_or(Error::BadTable(tags::HEAD))? as i16,
        ];
        let loca_format = match head.u16_at(50).ok_or(Error::BadTable(tags::HEAD))? {
            0 => LocaFormat::Short,
            1 => LocaFormat::Long,
            // Any other value means the table is not what it claims to be;
            // guessing would misread every glyph offset in the font.
            _ => return Err(Error::BadTable(tags::HEAD)),
        };

        let hhea = Reader::new(hhea);
        let ascender = hhea.u16_at(4).ok_or(Error::BadTable(tags::HHEA))? as i16;
        let descender = hhea.u16_at(6).ok_or(Error::BadTable(tags::HHEA))? as i16;
        let line_gap = hhea.u16_at(8).ok_or(Error::BadTable(tags::HHEA))? as i16;
        let horizontal_metrics = hhea.u16_at(34).ok_or(Error::BadTable(tags::HHEA))?;

        let glyph_count = Reader::new(maxp).u16_at(4).ok_or(Error::BadTable(tags::MAXP))?;

        // `post` is optional. Its absence is ordinary, so a missing table falls
        // back rather than failing: a font that can be measured and drawn is
        // not unusable merely because it does not say where an underline goes.
        let (underline_position, underline_thickness) = directory
            .table(tags::POST)
            .and_then(|post| {
                let reader = Reader::new(post);
                Some((reader.u16_at(8)? as i16, reader.u16_at(10)? as i16))
            })
            .filter(|&(_, thickness)| thickness > 0)
            .unwrap_or((
                -(i32::from(units_per_em) / 10) as i16,
                (i32::from(units_per_em) / 20) as i16,
            ));

        // `sCapHeight` exists from `OS/2` version 2. A zero is as good as
        // absent: some fonts carry the field and never fill it in.
        let cap_height = directory
            .table(tags::OS2)
            .filter(|os2| Reader::new(os2).u16_at(0).is_some_and(|version| version >= 2))
            .and_then(|os2| Reader::new(os2).u16_at(88).map(|value| value as i16))
            .filter(|value| *value > 0)
            .unwrap_or(0);

        Ok(Self {
            units_per_em,
            ascender,
            descender,
            line_gap,
            glyph_count,
            horizontal_metrics,
            bounding_box,
            loca_format,
            underline_position,
            underline_thickness,
            cap_height,
        })
    }

    /// The scale from font units to points at a given size.
    #[inline]
    pub fn scale(&self, size_pt: f64) -> f64 {
        size_pt / f64::from(self.units_per_em)
    }

    /// Default line height in font units: ascender minus descender plus gap.
    ///
    /// The descender is negative by convention, so this is a subtraction.
    #[inline]
    pub fn line_height(&self) -> i32 {
        i32::from(self.ascender) - i32::from(self.descender) + i32::from(self.line_gap)
    }
}

/// Per-glyph horizontal metrics, from `hmtx`.
#[derive(Clone, Copy, Debug)]
pub struct HorizontalMetrics<'a> {
    data: &'a [u8],
    count: u16,
    glyph_count: u16,
}

impl<'a> HorizontalMetrics<'a> {
    /// Reads the `hmtx` table.
    pub fn parse(directory: &Directory<'a>, metrics: &Metrics) -> Result<Self, Error> {
        let data = directory.require(tags::HMTX)?;
        if metrics.horizontal_metrics == 0 {
            return Err(Error::BadTable(tags::HMTX));
        }
        Ok(Self { data, count: metrics.horizontal_metrics, glyph_count: metrics.glyph_count })
    }

    /// The advance width of a glyph, in font units.
    ///
    /// `hmtx` stores full entries only for the first `numberOfHMetrics` glyphs;
    /// every glyph after that **reuses the last advance**, which is how
    /// monospaced and CJK fonts avoid storing the same number thousands of
    /// times. Reading past the array instead of clamping is a classic bug that
    /// yields plausible-looking garbage widths.
    pub fn advance(&self, glyph: GlyphId) -> Option<u16> {
        if glyph.0 >= self.glyph_count {
            return None;
        }
        let index = glyph.0.min(self.count - 1);
        Reader::new(self.data).u16_at(usize::from(index) * 4)
    }

    /// The left side bearing of a glyph, in font units.
    pub fn left_side_bearing(&self, glyph: GlyphId) -> Option<i16> {
        if glyph.0 >= self.glyph_count {
            return None;
        }
        let reader = Reader::new(self.data);
        if glyph.0 < self.count {
            reader.u16_at(usize::from(glyph.0) * 4 + 2).map(|v| v as i16)
        } else {
            // Trailing bearings are stored in a separate array after the paired
            // entries, one `i16` each.
            let base = usize::from(self.count) * 4;
            let offset = usize::from(glyph.0 - self.count) * 2;
            reader.u16_at(base + offset).map(|v| v as i16)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a `head` table with the fields this parser reads.
    fn head(units_per_em: u16, loca_format: u16) -> Vec<u8> {
        let mut data = vec![0u8; 54];
        data[18..20].copy_from_slice(&units_per_em.to_be_bytes());
        data[36..38].copy_from_slice(&(-100i16).to_be_bytes());
        data[38..40].copy_from_slice(&(-200i16).to_be_bytes());
        data[40..42].copy_from_slice(&1000i16.to_be_bytes());
        data[42..44].copy_from_slice(&900i16.to_be_bytes());
        data[50..52].copy_from_slice(&loca_format.to_be_bytes());
        data
    }

    fn hhea(ascender: i16, descender: i16, line_gap: i16, count: u16) -> Vec<u8> {
        let mut data = vec![0u8; 36];
        data[4..6].copy_from_slice(&ascender.to_be_bytes());
        data[6..8].copy_from_slice(&descender.to_be_bytes());
        data[8..10].copy_from_slice(&line_gap.to_be_bytes());
        data[34..36].copy_from_slice(&count.to_be_bytes());
        data
    }

    fn maxp(glyphs: u16) -> Vec<u8> {
        let mut data = vec![0u8; 6];
        data[4..6].copy_from_slice(&glyphs.to_be_bytes());
        data
    }

    fn font(tables: &[(crate::Tag, &[u8])]) -> Vec<u8> {
        let count = tables.len();
        let header = 12 + count * 16;
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&(count as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut offset = header;
        let mut body = Vec::new();
        for (tag, data) in tables {
            out.extend_from_slice(&tag.0);
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&(offset as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            offset += data.len();
            body.extend_from_slice(data);
        }
        out.extend_from_slice(&body);
        out
    }

    fn parse_metrics(upem: u16, loca: u16, hh: &[u8], mx: &[u8]) -> Result<Metrics, Error> {
        let h = head(upem, loca);
        let data = font(&[(tags::HEAD, &h), (tags::HHEA, hh), (tags::MAXP, mx)]);
        let directory = Directory::parse(&data)?;
        Metrics::parse(&directory)
    }

    #[test]
    fn metrics_are_read_from_their_fixed_offsets() {
        let m = parse_metrics(2048, 1, &hhea(1854, -434, 67, 3), &maxp(1234)).expect("parses");
        assert_eq!(m.units_per_em, 2048);
        assert_eq!(m.ascender, 1854);
        assert_eq!(m.descender, -434);
        assert_eq!(m.line_gap, 67);
        assert_eq!(m.glyph_count, 1234);
        assert_eq!(m.horizontal_metrics, 3);
        assert_eq!(m.loca_format, LocaFormat::Long);
        assert_eq!(m.bounding_box, [-100, -200, 1000, 900]);
    }

    #[test]
    fn a_zero_units_per_em_is_refused() {
        // Every scale factor would be infinite; silently accepting it would
        // produce NaN coordinates far from the failure.
        let err = parse_metrics(0, 0, &hhea(800, -200, 0, 1), &maxp(1)).unwrap_err();
        assert_eq!(err, Error::BadTable(tags::HEAD));
    }

    #[test]
    fn an_unknown_loca_format_is_refused_rather_than_guessed() {
        // Guessing would misread every glyph offset in the font.
        let err = parse_metrics(1000, 7, &hhea(800, -200, 0, 1), &maxp(1)).unwrap_err();
        assert_eq!(err, Error::BadTable(tags::HEAD));
    }

    #[test]
    fn scaling_converts_font_units_to_points() {
        let m = parse_metrics(2048, 0, &hhea(1854, -434, 67, 1), &maxp(1)).expect("parses");
        // pres1 sets 60pt text.
        assert!((m.scale(60.0) - 60.0 / 2048.0).abs() < 1e-12);
        // A 1000-unit advance at 60pt is 29.3pt.
        assert!((1000.0 * m.scale(60.0) - 29.296_875).abs() < 1e-9);
    }

    #[test]
    fn line_height_subtracts_the_negative_descender() {
        let m = parse_metrics(2048, 0, &hhea(1854, -434, 67, 1), &maxp(1)).expect("parses");
        assert_eq!(m.line_height(), 1854 + 434 + 67);
    }

    #[test]
    fn a_missing_table_is_named() {
        let h = head(1000, 0);
        let data = font(&[(tags::HEAD, &h)]);
        let directory = Directory::parse(&data).expect("parses");
        assert_eq!(Metrics::parse(&directory).unwrap_err(), Error::MissingTable(tags::HHEA));
    }

    #[test]
    fn a_truncated_table_is_refused_not_read_past() {
        let short = vec![0u8; 10];
        let data =
            font(&[(tags::HEAD, &short), (tags::HHEA, &hhea(1, 1, 1, 1)), (tags::MAXP, &maxp(1))]);
        let directory = Directory::parse(&data).expect("parses");
        assert_eq!(Metrics::parse(&directory).unwrap_err(), Error::BadTable(tags::HEAD));
    }

    /// Builds an `hmtx` with `paired` full entries then bearing-only entries.
    fn hmtx(paired: &[(u16, i16)], trailing: &[i16]) -> Vec<u8> {
        let mut data = Vec::new();
        for (advance, bearing) in paired {
            data.extend_from_slice(&advance.to_be_bytes());
            data.extend_from_slice(&bearing.to_be_bytes());
        }
        for bearing in trailing {
            data.extend_from_slice(&bearing.to_be_bytes());
        }
        data
    }

    fn metrics_with_hmtx(
        glyphs: u16,
        paired: &[(u16, i16)],
        trailing: &[i16],
    ) -> (Metrics, Vec<u8>) {
        let h = head(1000, 0);
        let hh = hhea(800, -200, 0, paired.len() as u16);
        let mx = maxp(glyphs);
        let hm = hmtx(paired, trailing);
        let data =
            font(&[(tags::HEAD, &h), (tags::HHEA, &hh), (tags::MAXP, &mx), (tags::HMTX, &hm)]);
        let directory = Directory::parse(&data).expect("parses");
        let metrics = Metrics::parse(&directory).expect("metrics");
        (metrics, data)
    }

    #[test]
    fn advances_come_from_the_paired_array() {
        let (metrics, data) = metrics_with_hmtx(3, &[(500, 10), (600, 20), (700, 30)], &[]);
        let directory = Directory::parse(&data).expect("parses");
        let hmtx = HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");
        assert_eq!(hmtx.advance(GlyphId(0)), Some(500));
        assert_eq!(hmtx.advance(GlyphId(2)), Some(700));
        assert_eq!(hmtx.left_side_bearing(GlyphId(1)), Some(20));
    }

    #[test]
    fn glyphs_past_the_paired_array_reuse_the_last_advance() {
        // This is how monospaced and CJK fonts avoid storing one number
        // thousands of times. Reading past the array instead yields plausible
        // garbage widths, which is far worse than an obvious failure.
        let (metrics, data) = metrics_with_hmtx(5, &[(500, 10), (600, 20)], &[30, 40, 50]);
        let directory = Directory::parse(&data).expect("parses");
        let hmtx = HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");

        assert_eq!(hmtx.advance(GlyphId(1)), Some(600));
        assert_eq!(hmtx.advance(GlyphId(2)), Some(600), "should reuse the last advance");
        assert_eq!(hmtx.advance(GlyphId(4)), Some(600));

        // But their bearings come from the trailing array, not repeated.
        assert_eq!(hmtx.left_side_bearing(GlyphId(2)), Some(30));
        assert_eq!(hmtx.left_side_bearing(GlyphId(4)), Some(50));
    }

    #[test]
    fn a_glyph_beyond_the_font_has_no_metrics() {
        let (metrics, data) = metrics_with_hmtx(3, &[(500, 10)], &[20, 30]);
        let directory = Directory::parse(&data).expect("parses");
        let hmtx = HorizontalMetrics::parse(&directory, &metrics).expect("hmtx");
        assert_eq!(hmtx.advance(GlyphId(3)), None);
        assert_eq!(hmtx.advance(GlyphId(u16::MAX)), None);
        assert_eq!(hmtx.left_side_bearing(GlyphId(99)), None);
    }

    #[test]
    fn a_zero_metric_count_is_refused() {
        // min(count - 1) would underflow, and a font with no advances at all
        // cannot lay out text anyway.
        let h = head(1000, 0);
        let hh = hhea(800, -200, 0, 0);
        let mx = maxp(3);
        let hm = hmtx(&[], &[]);
        let data =
            font(&[(tags::HEAD, &h), (tags::HHEA, &hh), (tags::MAXP, &mx), (tags::HMTX, &hm)]);
        let directory = Directory::parse(&data).expect("parses");
        let metrics = Metrics::parse(&directory).expect("metrics");
        assert_eq!(
            HorizontalMetrics::parse(&directory, &metrics).unwrap_err(),
            Error::BadTable(tags::HMTX)
        );
    }
}
