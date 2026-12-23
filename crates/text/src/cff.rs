//! Compact Font Format outlines and the Type 2 charstring interpreter.
//!
//! **Not optional.** ADR-0006 records the reason: New Computer Modern Math is
//! CFF-flavoured, with no `glyf` table at all, so without this no equation in
//! either reference presentation renders. It is the single item gating Phase 8.
//!
//! # What a charstring is
//!
//! A Type 2 charstring is a little stack program. Numbers push operands;
//! operators consume them and emit path segments. It is compact because the
//! operators encode *relative* moves and because runs of alternating horizontal
//! and vertical curves collapse into one operator with many arguments.
//!
//! Two features cause most of the difficulty, and both are handled here:
//!
//! - **Subroutines.** Repeated fragments live in global and local subroutine
//!   indexes, called by a *biased* index — the bias depends on how many
//!   subroutines exist, which is a space optimisation that makes an
//!   off-by-one silently draw a different glyph rather than fail.
//! - **The implicit width.** A glyph's advance may be prepended to the operands
//!   of the *first* stack-clearing operator. Whether it is present is inferred
//!   from the operand count being odd or even, per operator. Misreading it
//!   shifts every coordinate in the glyph by one argument.
//!
//! Hints (`hstem`, `hintmask` and friends) are parsed only far enough to skip
//! them correctly — ADR-0005 rejects hinting outright, but `hintmask` carries
//! a variable-length payload whose size depends on how many stems were declared,
//! so the declarations still have to be counted.

use crate::metrics::GlyphId;
use crate::sfnt::{Directory, Error, Reader, tags};
use stage_core::{Abs, Path, PathBuilder, Point};

/// Deepest subroutine nesting. The specification's own limit is 10.
const MAX_CALL_DEPTH: u8 = 10;
/// How many subroutine calls one charstring may make in total.
///
/// The depth cap bounds *nesting*; it does not bound *branching*. Ten global
/// subroutines, each calling the next ten times, nest only ten deep and make
/// 10^10 calls — sixteen seconds for one glyph, which is a hang rather than a
/// diagnostic, and a font reached through fallback is untrusted input (§34).
/// A whole-charstring budget bounds the product instead, exactly as `glyf.rs`'s
/// `MAX_COMPONENTS` does for composite outlines.
///
/// A thousand is far past any real font. Subroutines exist to share a stem, a
/// serif or a bowl between glyphs, so a charstring calls a handful of them; one
/// that called a thousand would be smaller written out.
const MAX_SUBR_CALLS: u32 = 1024;
/// Deepest `seac` composition. One accented letter over one base is all the
/// operator was ever for; the bound stops a font whose accent names itself.
const MAX_SEAC_DEPTH: u8 = 4;
/// Largest operand stack a charstring may use.
const MAX_STACK: usize = 48;

/// A CFF INDEX: a count, an offset array, and packed data.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Index<'a> {
    data: &'a [u8],
    offsets: &'a [u8],
    offset_size: usize,
    count: usize,
}

impl<'a> Index<'a> {
    /// Parses an INDEX, returning it and the position just past it.
    pub(crate) fn parse(data: &'a [u8], pos: usize) -> Option<(Self, usize)> {
        let reader = Reader::new(data);
        let count = usize::from(reader.u16_at(pos)?);
        if count == 0 {
            // An empty INDEX is just the two-byte count.
            return Some((Self::default(), pos + 2));
        }
        let offset_size = usize::from(*data.get(pos + 2)?);
        if !(1..=4).contains(&offset_size) {
            return None;
        }
        let offsets_at = pos + 3;
        let offsets_len = (count + 1) * offset_size;
        let offsets = data.get(offsets_at..offsets_at + offsets_len)?;

        // Offsets are 1-based from the byte *before* the data, which is why
        // this subtracts one rather than pointing at the data directly.
        let data_start = offsets_at + offsets_len - 1;
        let last = read_offset(offsets, count, offset_size)?;
        let end = data_start.checked_add(last)?;
        if end > data.len() {
            return None;
        }
        Some((Self { data: &data[data_start..end], offsets, offset_size, count }, end))
    }

    /// How many entries the index holds.
    pub(crate) fn len(&self) -> usize {
        self.count
    }

    /// One entry's bytes.
    pub(crate) fn get(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        // Offsets are 1-based from the byte *before* the data, and `self.data`
        // already starts at that byte -- so they index into it directly.
        // Subtracting one here as well was a double correction that shifted
        // every entry back by a byte.
        let start = read_offset(self.offsets, index, self.offset_size)?;
        let end = read_offset(self.offsets, index + 1, self.offset_size)?;
        if end < start {
            return None;
        }
        self.data.get(start..end)
    }
}

/// Reads the `n`-th offset from an INDEX offset array.
fn read_offset(offsets: &[u8], n: usize, size: usize) -> Option<usize> {
    let bytes = offsets.get(n * size..n * size + size)?;
    Some(bytes.iter().fold(0usize, |acc, &b| (acc << 8) | usize::from(b)))
}

/// Parses a CFF DICT into (operator, operands) pairs.
///
/// Operators are one byte, or two when the first is 12; this returns the
/// two-byte form as `1200 + second`, which keeps the key a single integer
/// without colliding with any one-byte operator.
pub(crate) fn parse_dict(data: &[u8]) -> Vec<(u16, Vec<f64>)> {
    let mut out = Vec::new();
    let mut operands: Vec<f64> = Vec::new();
    let mut i = 0usize;

    while i < data.len() {
        let b0 = data[i];
        match b0 {
            0..=21 => {
                let key = if b0 == 12 {
                    i += 2;
                    match data.get(i - 1) {
                        Some(&b1) => 1200 + u16::from(b1),
                        None => break,
                    }
                } else {
                    i += 1;
                    u16::from(b0)
                };
                out.push((key, std::mem::take(&mut operands)));
            }
            28 => {
                let Some(bytes) = data.get(i + 1..i + 3) else { break };
                operands.push(f64::from(i16::from_be_bytes([bytes[0], bytes[1]])));
                i += 3;
            }
            29 => {
                let Some(bytes) = data.get(i + 1..i + 5) else { break };
                operands
                    .push(f64::from(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])));
                i += 5;
            }
            30 => {
                // A real number, encoded as nibbles with a terminating 0xF.
                let (value, next) = parse_real(data, i + 1);
                operands.push(value);
                i = next;
            }
            32..=246 => {
                operands.push(f64::from(i16::from(b0) - 139));
                i += 1;
            }
            247..=250 => {
                let Some(&b1) = data.get(i + 1) else { break };
                operands.push(f64::from((i16::from(b0) - 247) * 256 + i16::from(b1) + 108));
                i += 2;
            }
            251..=254 => {
                let Some(&b1) = data.get(i + 1) else { break };
                operands.push(f64::from(-(i16::from(b0) - 251) * 256 - i16::from(b1) - 108));
                i += 2;
            }
            _ => i += 1,
        }
        if operands.len() > MAX_STACK {
            operands.clear();
        }
    }
    out
}

/// Decodes a nibble-encoded real number, returning it and the next position.
fn parse_real(data: &[u8], mut i: usize) -> (f64, usize) {
    let mut text = String::new();
    'outer: while i < data.len() {
        let byte = data[i];
        i += 1;
        for nibble in [byte >> 4, byte & 0x0F] {
            match nibble {
                0..=9 => text.push((b'0' + nibble) as char),
                0xA => text.push('.'),
                0xB => text.push('E'),
                0xC => text.push_str("E-"),
                0xE => text.push('-'),
                0xF => break 'outer,
                _ => {}
            }
        }
    }
    (text.parse().unwrap_or(0.0), i)
}

/// Looks up a DICT operator's operands.
pub(crate) fn dict_get(dict: &[(u16, Vec<f64>)], key: u16) -> Option<&[f64]> {
    dict.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_slice())
}

/// The local subroutine INDEX a dictionary's Private DICT points at.
///
/// Local subroutines live inside the Private DICT, at an offset relative to the
/// Private DICT's own position rather than to the table's.
fn local_of<'a>(data: &'a [u8], dict: &[(u16, Vec<f64>)]) -> Index<'a> {
    let Some(private) = dict_get(dict, 18) else { return Index::default() };
    if private.len() < 2 {
        return Index::default();
    }
    let (size, offset) = (private[0] as usize, private[1] as usize);
    let Some(private_data) = data.get(offset..offset.saturating_add(size)) else {
        return Index::default();
    };
    let private_dict = parse_dict(private_data);
    match dict_get(&private_dict, 19).and_then(|v| v.first()) {
        Some(subrs) => Index::parse(data, offset.saturating_add(*subrs as usize))
            .map_or_else(Index::default, |(index, _)| index),
        None => Index::default(),
    }
}

/// Which font dictionary a glyph belongs to, per FDSelect.
fn fd_of(data: &[u8], at: usize, glyph: GlyphId) -> Option<u8> {
    let glyph = u32::from(glyph.0);
    match *data.get(at)? {
        // Format 0: one byte per glyph, in order.
        0 => data.get(at + 1 + glyph as usize).copied(),
        // Format 3: sorted ranges, each giving the first glyph and its
        // dictionary, terminated by a sentinel glyph number.
        3 => {
            let reader = Reader::new(data);
            let ranges = usize::from(reader.u16_at(at + 1)?);
            for n in 0..ranges {
                let entry = at + 3 + n * 3;
                let first = u32::from(reader.u16_at(entry)?);
                let next = u32::from(reader.u16_at(entry + 3)?);
                if glyph >= first && glyph < next {
                    return data.get(entry + 2).copied();
                }
            }
            None
        }
        _ => None,
    }
}

/// CFF glyph outlines.
#[derive(Clone, Copy, Debug)]
pub struct CffOutlines<'a> {
    /// The whole table, for a font whose glyphs resolve to different
    /// dictionaries and so cannot be settled at parse time.
    table: &'a [u8],
    charstrings: Index<'a>,
    global_subrs: Index<'a>,
    local_subrs: Index<'a>,
    /// The font dictionaries, when a CID-keyed font has more than one.
    ///
    /// `None` for every font with a single set of local subroutines, which is
    /// every name-keyed font and every one this project writes.
    fdarray: Option<Index<'a>>,
    /// Where FDSelect sits, for the same case.
    fdselect: Option<usize>,
    /// Where the charset sits: glyph id to name, as a string id.
    ///
    /// Needed only by `seac`, which names its two components by their
    /// *standard encoding code* rather than by glyph id, so resolving one means
    /// going code -> name -> glyph. Values below 3 are the predefined charsets
    /// rather than offsets.
    charset: usize,
    /// Scale from charstring units to font units, from the FontMatrix.
    ///
    /// Almost always 0.001, meaning a 1000-unit em. Stored rather than assumed
    /// because a font is free to declare otherwise, and every coordinate in
    /// every glyph would be wrong by that factor.
    units_per_em: f64,
}

impl<'a> CffOutlines<'a> {
    /// Reads the `CFF ` table.
    ///
    /// Returns `Ok(None)` for a font that has no `CFF ` table, which is not an
    /// error — a TrueType-flavoured font stores its outlines in `glyf`.
    pub fn parse(directory: &Directory<'a>) -> Result<Option<Self>, Error> {
        let Some(data) = directory.table(tags::CFF) else { return Ok(None) };
        Self::parse_table(data).map(Some).ok_or(Error::BadTable(tags::CFF))
    }

    /// Parses a standalone `CFF ` table.
    fn parse_table(data: &'a [u8]) -> Option<Self> {
        let header_size = usize::from(*data.get(2)?);

        let (_names, pos) = Index::parse(data, header_size)?;
        let (top_dicts, pos) = Index::parse(data, pos)?;
        let (_strings, pos) = Index::parse(data, pos)?;
        let (global_subrs, _) = Index::parse(data, pos)?;

        let top = parse_dict(top_dicts.get(0)?);

        let charstrings_offset = *dict_get(&top, 17)?.first()? as usize;
        let (charstrings, _) = Index::parse(data, charstrings_offset)?;

        // FontMatrix's first entry is the x scale; 0.001 means 1000 units/em.
        let units_per_em = match dict_get(&top, 1207).and_then(|m| m.first().copied()) {
            Some(scale) if scale > 0.0 => 1.0 / scale,
            _ => 1000.0,
        };

        // A CID-keyed font has no private DICT of its own: each glyph is routed
        // through FDSelect to one of several font dictionaries, and the local
        // subroutines come from whichever one it lands in. Reading them from
        // the wrong dictionary does not fail -- the subroutine bias is wrong,
        // so every glyph draws a *different shape*.
        let (fdarray, fdselect) = match dict_get(&top, 1230) {
            Some(_) => {
                let fdarray_at = *dict_get(&top, 1236)?.first()? as usize;
                let (fdarray, _) = Index::parse(data, fdarray_at)?;
                let fdselect = dict_get(&top, 1237).and_then(|v| v.first()).map(|v| *v as usize);
                (Some(fdarray), fdselect)
            }
            None => (None, None),
        };

        // The common case, and the only one this project writes: one font
        // dictionary for every glyph. Resolved once here so that drawing a
        // glyph never has to parse a dictionary.
        let local_subrs = match fdarray {
            Some(fds) if fds.len() == 1 => local_of(data, &parse_dict(fds.get(0)?)),
            Some(_) => Index::default(),
            None => local_of(data, &top),
        };

        Some(Self {
            table: data,
            charstrings,
            global_subrs,
            local_subrs,
            fdarray: match fdarray {
                Some(fds) if fds.len() > 1 => Some(fds),
                _ => None,
            },
            fdselect,
            charset: dict_get(&top, 15).and_then(|v| v.first()).map_or(0, |v| *v as usize),
            units_per_em,
        })
    }

    /// The glyph a standard-encoding code names, for `seac`.
    ///
    /// Two indirections, both of which the file states: the code names a glyph
    /// *name* through the standard encoding, and the charset says which glyph
    /// carries that name.
    fn standard_glyph(&self, code: f64) -> Option<GlyphId> {
        let code = u8::try_from(code as i64).ok()?;
        let sid = standard_encoding_sid(code);
        if sid == 0 {
            return None;
        }
        self.glyph_named(sid)
    }

    /// The glyph whose charset entry is `sid`.
    fn glyph_named(&self, sid: u16) -> Option<GlyphId> {
        // 0, 1 and 2 are the predefined charsets rather than offsets. ISOAdobe
        // is the standard strings in order, so a glyph's id *is* its string id;
        // the two Expert charsets are not, and no font using `seac` has one.
        if self.charset < 3 {
            return (self.charset == 0 && usize::from(sid) < self.charstrings.len())
                .then_some(GlyphId(sid));
        }
        let reader = Reader::new(self.table);
        let format = *self.table.get(self.charset)?;
        let count = self.charstrings.len();
        // Glyph 0 is `.notdef` and is never listed, so the table describes
        // glyphs 1 onwards and every index below is offset by one.
        match format {
            0 => (1..count)
                .find(|&gid| reader.u16_at(self.charset + 1 + (gid - 1) * 2) == Some(sid))
                .and_then(|gid| u16::try_from(gid).ok().map(GlyphId)),
            // Ranges of consecutive string ids: a first id and how many *more*
            // follow it. Format 2 counts them in a `u16` rather than a `u8`.
            1 | 2 => {
                let stride = if format == 1 { 3 } else { 4 };
                let mut gid = 1usize;
                let mut at = self.charset + 1;
                while gid < count {
                    let first = reader.u16_at(at)?;
                    let left = if format == 1 {
                        u32::from(*self.table.get(at + 2)?)
                    } else {
                        u32::from(reader.u16_at(at + 2)?)
                    };
                    if sid >= first && u32::from(sid - first) <= left {
                        let gid = gid + (sid - first) as usize;
                        return u16::try_from(gid).ok().map(GlyphId);
                    }
                    gid += left as usize + 1;
                    at += stride;
                }
                None
            }
            _ => None,
        }
    }

    /// The local subroutines a glyph draws with.
    ///
    /// Almost always the ones settled at parse time. A CID-keyed font with
    /// several font dictionaries is the exception, and pays a dictionary parse
    /// per glyph for it -- which is the honest cost of a font that really does
    /// give its glyphs different private dictionaries.
    fn local_for(&self, glyph: GlyphId) -> Index<'a> {
        let Some(fdarray) = self.fdarray else { return self.local_subrs };
        let fd = self.fdselect.and_then(|at| fd_of(self.table, at, glyph)).unwrap_or(0);
        match fdarray.get(usize::from(fd)) {
            Some(entry) => local_of(self.table, &parse_dict(entry)),
            None => Index::default(),
        }
    }

    /// How many glyphs the CFF holds.
    pub fn glyph_count(&self) -> usize {
        self.charstrings.len()
    }

    /// Font units per em, from the FontMatrix.
    pub fn units_per_em(&self) -> f64 {
        self.units_per_em
    }

    /// The outline of a glyph, in font units, y-down, baseline at the origin.
    ///
    /// The y flip matches `glyf`, so a caller does not need to know which
    /// flavour of font it is holding.
    pub fn outline(&self, glyph: GlyphId) -> Option<Path> {
        self.outline_at(glyph, 0.0, 0.0, 0)
    }

    /// Draws a glyph with its origin moved to `(dx, dy)`.
    ///
    /// The offset is what `seac` needs: a charstring's every coordinate is
    /// relative to the current point, which starts at the origin, so starting
    /// it elsewhere translates the whole glyph and nothing else has to know.
    fn outline_at(&self, glyph: GlyphId, dx: f64, dy: f64, depth: u8) -> Option<Path> {
        if depth > MAX_SEAC_DEPTH {
            return None;
        }
        let charstring = self.charstrings.get(usize::from(glyph.0))?;
        let local = self.local_for(glyph);
        let mut state = Interpreter {
            global_subrs: &self.global_subrs,
            local_subrs: &local,
            builder: PathBuilder::new(),
            stack: Vec::with_capacity(MAX_STACK),
            x: dx,
            y: dy,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };
        state.run(charstring, 0)?;
        if state.open {
            state.builder.close();
        }
        let seac = state.seac;
        let path = state.builder.finish();

        // `endchar` with four operands is the standard-encoding accented
        // character: draw the base glyph, then the accent displaced by (adx,
        // ady). The charstring itself draws nothing, so without this an
        // accented letter is an empty path -- which is indistinguishable from a
        // space and so reports nothing (§34).
        if let Some([adx, ady, bchar, achar]) = seac {
            let mut builder = PathBuilder::new();
            if let Some(base) =
                self.standard_glyph(bchar).and_then(|g| self.outline_at(g, dx, dy, depth + 1))
            {
                builder.extend(&base);
            }
            if let Some(accent) = self
                .standard_glyph(achar)
                .and_then(|g| self.outline_at(g, dx + adx, dy + ady, depth + 1))
            {
                builder.extend(&accent);
            }
            let composed = builder.finish();
            return (!composed.is_empty()).then_some(composed);
        }

        (!path.is_empty()).then_some(path)
    }
}

/// The string id a code names in the standard encoding.
///
/// Zero means the code names nothing. The first 149 standard strings are the
/// standard encoding's names in order, which is why this is arithmetic on
/// ranges rather than a 256-entry table: the gaps are the unencoded codes.
fn standard_encoding_sid(code: u8) -> u16 {
    let code = u16::from(code);
    match code {
        32..=126 => code - 31,   // space (SID 1) through asciitilde (SID 95)
        161..=175 => code - 65,  // exclamdown through fl
        177..=180 => code - 66,  // endash through periodcentered
        182..=189 => code - 67,  // paragraph through perthousand
        191 => 123,              // questiondown
        193..=200 => code - 69,  // grave through dieresis
        202 | 203 => code - 70,  // ring, cedilla
        205..=208 => code - 71,  // hungarumlaut through emdash
        225 => 138,              // AE
        227 => 139,              // ordfeminine
        232..=235 => code - 92,  // Lslash through ordmasculine
        241 => 144,              // ae
        245 => 145,              // dotlessi
        248..=251 => code - 102, // lslash through germandbls
        _ => 0,
    }
}

/// The bias applied to a subroutine index.
///
/// A space optimisation: small indexes are biased so the most common
/// subroutine numbers encode in one byte. Getting it wrong calls a valid but
/// *different* subroutine, so the glyph draws something plausible and wrong.
fn bias(count: usize) -> i32 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

/// Type 2 charstring execution state.
struct Interpreter<'a, 'b> {
    global_subrs: &'b Index<'a>,
    local_subrs: &'b Index<'a>,
    builder: PathBuilder,
    stack: Vec<f64>,
    x: f64,
    y: f64,
    stems: usize,
    width_parsed: bool,
    open: bool,
    /// Whether `endchar` has run. It ends the *charstring*, not the subroutine
    /// it happens to sit in, so every caller has to unwind rather than carry on
    /// with whatever bytes follow the call.
    ended: bool,
    /// The `adx, ady, bchar, achar` of a four-operand `endchar`, if there was
    /// one. Composition is the caller's, because it needs the font.
    seac: Option<[f64; 4]>,
    /// Subroutine calls left to this charstring. See [`MAX_SUBR_CALLS`].
    ///
    /// On the interpreter rather than threaded through `run`, because one
    /// interpreter *is* one charstring: the budget's scope and the struct's
    /// lifetime are the same thing, and a parameter would only be a second way
    /// of saying so.
    calls: u32,
}

impl Interpreter<'_, '_> {
    /// Emits a point, flipping y into this project's downward axis.
    fn point(&self) -> Point {
        Point::new(Abs::pt(self.x), Abs::pt(-self.y))
    }

    fn move_to(&mut self) {
        if self.open {
            self.builder.close();
        }
        let p = self.point();
        self.builder.move_to(p);
        self.open = true;
    }

    fn line_to(&mut self) {
        let p = self.point();
        self.builder.line_to(p);
    }

    /// Emits a cubic from three relative deltas.
    fn curve_to(&mut self, dx1: f64, dy1: f64, dx2: f64, dy2: f64, dx3: f64, dy3: f64) {
        let c1 = Point::new(Abs::pt(self.x + dx1), Abs::pt(-(self.y + dy1)));
        let c2 = Point::new(Abs::pt(self.x + dx1 + dx2), Abs::pt(-(self.y + dy1 + dy2)));
        self.x += dx1 + dx2 + dx3;
        self.y += dy1 + dy2 + dy3;
        let end = self.point();
        self.builder.cubic_to(c1, c2, end);
    }

    /// Consumes a leading width operand if the operand count says one is there.
    ///
    /// The width is optional and unmarked; its presence is inferred from parity.
    /// `even` is what the operand count would be *without* a width.
    fn take_width(&mut self, even: bool) {
        if self.width_parsed {
            return;
        }
        self.width_parsed = true;
        let has_width = if even {
            !self.stack.len().is_multiple_of(2)
        } else {
            self.stack.len().is_multiple_of(2)
        };
        if has_width && !self.stack.is_empty() {
            self.stack.remove(0);
        }
    }

    /// Runs a charstring, returning `None` on malformed input.
    fn run(&mut self, code: &[u8], depth: u8) -> Option<()> {
        if depth > MAX_CALL_DEPTH {
            return None;
        }
        let mut i = 0usize;

        while i < code.len() {
            let b0 = code[i];
            i += 1;

            match b0 {
                // --- operands ---------------------------------------------
                32..=246 => self.push(f64::from(i16::from(b0) - 139)),
                247..=250 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    self.push(f64::from((i16::from(b0) - 247) * 256 + i16::from(b1) + 108));
                }
                251..=254 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    self.push(f64::from(-(i16::from(b0) - 251) * 256 - i16::from(b1) - 108));
                }
                28 => {
                    let bytes = code.get(i..i + 2)?;
                    i += 2;
                    self.push(f64::from(i16::from_be_bytes([bytes[0], bytes[1]])));
                }
                255 => {
                    // 16.16 fixed point, the only fractional form Type 2 has.
                    let bytes = code.get(i..i + 4)?;
                    i += 4;
                    let raw = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    self.push(f64::from(raw) / 65536.0);
                }

                // --- hints ------------------------------------------------
                1 | 3 | 18 | 23 => {
                    self.take_width(true);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    // Any operands still on the stack before a mask are implicit
                    // vstem declarations, and they count toward the mask width.
                    self.take_width(true);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    i += self.stems.div_ceil(8);
                    if i > code.len() {
                        return None;
                    }
                }

                // --- moves ------------------------------------------------
                21 => {
                    self.take_width(true);
                    let (dx, dy) = (self.arg(0), self.arg(1));
                    self.x += dx;
                    self.y += dy;
                    self.move_to();
                    self.stack.clear();
                }
                22 => {
                    self.take_width(false);
                    self.x += self.arg(0);
                    self.move_to();
                    self.stack.clear();
                }
                4 => {
                    self.take_width(false);
                    self.y += self.arg(0);
                    self.move_to();
                    self.stack.clear();
                }

                // --- lines ------------------------------------------------
                5 => {
                    let mut k = 0;
                    while k + 1 < self.stack.len() {
                        self.x += self.stack[k];
                        self.y += self.stack[k + 1];
                        self.line_to();
                        k += 2;
                    }
                    self.stack.clear();
                }
                6 | 7 => {
                    // Alternating horizontal and vertical lines from one
                    // operator; the starting axis is what distinguishes them.
                    let mut horizontal = b0 == 6;
                    for k in 0..self.stack.len() {
                        if horizontal {
                            self.x += self.stack[k];
                        } else {
                            self.y += self.stack[k];
                        }
                        self.line_to();
                        horizontal = !horizontal;
                    }
                    self.stack.clear();
                }

                // --- curves -----------------------------------------------
                8 => {
                    let mut k = 0;
                    while k + 5 < self.stack.len() {
                        let a = [
                            self.stack[k],
                            self.stack[k + 1],
                            self.stack[k + 2],
                            self.stack[k + 3],
                            self.stack[k + 4],
                            self.stack[k + 5],
                        ];
                        self.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
                        k += 6;
                    }
                    self.stack.clear();
                }
                24 => {
                    // Curves, then a final line.
                    let mut k = 0;
                    while self.stack.len() - k >= 8 {
                        let a = [
                            self.stack[k],
                            self.stack[k + 1],
                            self.stack[k + 2],
                            self.stack[k + 3],
                            self.stack[k + 4],
                            self.stack[k + 5],
                        ];
                        self.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
                        k += 6;
                    }
                    if k + 1 < self.stack.len() {
                        self.x += self.stack[k];
                        self.y += self.stack[k + 1];
                        self.line_to();
                    }
                    self.stack.clear();
                }
                25 => {
                    // Lines, then a final curve.
                    let mut k = 0;
                    while self.stack.len() - k >= 8 {
                        self.x += self.stack[k];
                        self.y += self.stack[k + 1];
                        self.line_to();
                        k += 2;
                    }
                    if k + 5 < self.stack.len() {
                        let a = [
                            self.stack[k],
                            self.stack[k + 1],
                            self.stack[k + 2],
                            self.stack[k + 3],
                            self.stack[k + 4],
                            self.stack[k + 5],
                        ];
                        self.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
                    }
                    self.stack.clear();
                }
                26 | 27 => {
                    // vvcurveto / hhcurveto: a run of curves sharing an axis,
                    // with an optional odd first delta on the other axis.
                    let vertical = b0 == 26;
                    let mut k = 0;
                    let mut cross = 0.0;
                    if !self.stack.len().is_multiple_of(4) {
                        cross = self.stack[0];
                        k = 1;
                    }
                    while k + 3 < self.stack.len() {
                        let (a, b, c, d) = (
                            self.stack[k],
                            self.stack[k + 1],
                            self.stack[k + 2],
                            self.stack[k + 3],
                        );
                        if vertical {
                            self.curve_to(cross, a, b, c, 0.0, d);
                        } else {
                            self.curve_to(a, cross, b, c, d, 0.0);
                        }
                        cross = 0.0;
                        k += 4;
                    }
                    self.stack.clear();
                }
                30 | 31 => {
                    // vhcurveto / hvcurveto: curves alternating between starting
                    // vertical and starting horizontal, with an optional final
                    // fifth argument on the last curve.
                    let mut horizontal = b0 == 31;
                    let mut k = 0;
                    while k + 3 < self.stack.len() {
                        let last = self.stack.len() - k == 5;
                        let (a, b, c, d) = (
                            self.stack[k],
                            self.stack[k + 1],
                            self.stack[k + 2],
                            self.stack[k + 3],
                        );
                        let extra = if last { self.stack[k + 4] } else { 0.0 };
                        if horizontal {
                            self.curve_to(a, 0.0, b, c, extra, d);
                        } else {
                            self.curve_to(0.0, a, b, c, d, extra);
                        }
                        horizontal = !horizontal;
                        k += 4;
                    }
                    self.stack.clear();
                }

                // --- subroutines ------------------------------------------
                10 | 29 => {
                    let subrs = if b0 == 10 { self.local_subrs } else { self.global_subrs };
                    let index = self.stack.pop()? as i32 + bias(subrs.len());
                    let code = usize::try_from(index).ok().and_then(|i| subrs.get(i))?;
                    // Spending the budget *before* the call, so that a
                    // subroutine which returns normally still pays for itself:
                    // the cost this bounds is fan-out, and fan-out is made of
                    // calls that return.
                    self.calls = self.calls.checked_sub(1)?;
                    self.run(code, depth + 1)?;
                    // An `endchar` down there ended the whole charstring, not
                    // just the subroutine; returning here is what makes that
                    // true rather than resuming after the call.
                    if self.ended {
                        return Some(());
                    }
                }
                11 => return Some(()),

                // --- end --------------------------------------------------
                14 => {
                    // Either no operands, or the four of `seac` -- plus an
                    // optional leading width in both cases, which is what the
                    // parity test above settles.
                    self.take_width(true);
                    if self.stack.len() >= 4 {
                        self.seac = Some([self.arg(0), self.arg(1), self.arg(2), self.arg(3)]);
                    }
                    if self.open {
                        self.builder.close();
                        self.open = false;
                    }
                    self.ended = true;
                    return Some(());
                }

                // --- two-byte operators -----------------------------------
                12 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    match b1 {
                        35 => {
                            // flex: two curves, with a depth argument ignored.
                            if self.stack.len() >= 13 {
                                let s: Vec<f64> = self.stack.clone();
                                self.curve_to(s[0], s[1], s[2], s[3], s[4], s[5]);
                                self.curve_to(s[6], s[7], s[8], s[9], s[10], s[11]);
                            }
                            self.stack.clear();
                        }
                        34 => {
                            // hflex: a flex whose control points share a y.
                            if self.stack.len() >= 7 {
                                let s: Vec<f64> = self.stack.clone();
                                self.curve_to(s[0], 0.0, s[1], s[2], s[3], 0.0);
                                self.curve_to(s[4], 0.0, s[5], -s[2], s[6], 0.0);
                            }
                            self.stack.clear();
                        }
                        36 => {
                            if self.stack.len() >= 9 {
                                let s: Vec<f64> = self.stack.clone();
                                let start_y = self.y;
                                self.curve_to(s[0], s[1], s[2], s[3], s[4], 0.0);
                                let dy = start_y - self.y;
                                self.curve_to(s[5], 0.0, s[6], s[7], s[8], dy - s[7]);
                            }
                            self.stack.clear();
                        }
                        37 => {
                            if self.stack.len() >= 11 {
                                let s: Vec<f64> = self.stack.clone();
                                let (start_x, start_y) = (self.x, self.y);
                                self.curve_to(s[0], s[1], s[2], s[3], s[4], s[5]);
                                let dx: f64 = s[0] + s[2] + s[4] + s[6] + s[8];
                                let dy: f64 = s[1] + s[3] + s[5] + s[7] + s[9];
                                // The final delta returns to the starting axis,
                                // whichever of x or y moved less overall.
                                if dx.abs() > dy.abs() {
                                    self.curve_to(
                                        s[6],
                                        s[7],
                                        s[8],
                                        s[9],
                                        s[10],
                                        start_y - self.y - s[7] - s[9],
                                    );
                                } else {
                                    self.curve_to(
                                        s[6],
                                        s[7],
                                        s[8],
                                        s[9],
                                        start_x - self.x - s[6] - s[8],
                                        s[10],
                                    );
                                }
                            }
                            self.stack.clear();
                        }
                        // Arithmetic and storage operators are not emitted by
                        // any real font; clearing the stack is safer than
                        // pretending to execute them.
                        _ => self.stack.clear(),
                    }
                }

                _ => self.stack.clear(),
            }
        }
        Some(())
    }

    fn push(&mut self, value: f64) {
        if self.stack.len() < MAX_STACK {
            self.stack.push(value);
        }
    }

    /// An operand, or zero when the charstring supplied too few.
    fn arg(&self, index: usize) -> f64 {
        self.stack.get(index).copied().unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subroutine_bias_matches_the_specification() {
        // An off-by-one here calls a valid but different subroutine, so the
        // glyph draws something plausible and wrong rather than failing.
        assert_eq!(bias(0), 107);
        assert_eq!(bias(1239), 107);
        assert_eq!(bias(1240), 1131);
        assert_eq!(bias(33899), 1131);
        assert_eq!(bias(33900), 32768);
    }

    #[test]
    fn dict_operands_decode_across_every_encoding() {
        // 139 encodes 0; 247/108 encodes 108; 28 is an i16; 29 is an i32.
        let data = [139u8, 247, 0, 251, 0, 28, 0x01, 0x00, 29, 0, 0, 0x02, 0x00, 17];
        let dict = parse_dict(&data);
        assert_eq!(dict.len(), 1);
        let (key, operands) = &dict[0];
        assert_eq!(*key, 17);
        assert_eq!(operands, &[0.0, 108.0, -108.0, 256.0, 512.0]);
    }

    #[test]
    fn two_byte_operators_do_not_collide_with_one_byte_ones() {
        let data = [139u8, 12, 7];
        let dict = parse_dict(&data);
        assert_eq!(dict[0].0, 1207, "FontMatrix should not alias operator 7");
    }

    #[test]
    fn real_numbers_decode() {
        // 0.001, the usual FontMatrix scale: nibbles 0 . 0 0 1 F
        let data = [30u8, 0x0A, 0x00, 0x1F, 12, 7];
        let dict = parse_dict(&data);
        assert!((dict[0].1[0] - 0.001).abs() < 1e-12, "got {:?}", dict[0].1);
    }

    #[test]
    fn real_numbers_handle_exponents_and_signs() {
        // -1.5E-3 : E(minus) nibbles
        let data = [30u8, 0xE1, 0xA5, 0xC3, 0xFF, 12, 7];
        let value = parse_dict(&data)[0].1[0];
        assert!((value - -1.5e-3).abs() < 1e-12, "got {value}");
    }

    #[test]
    fn a_malformed_dict_stops_rather_than_looping() {
        // Truncation in the middle of every operand form.
        for data in [vec![28u8], vec![29u8, 0, 0], vec![247u8], vec![30u8], vec![12u8]] {
            let _ = parse_dict(&data);
        }
    }

    /// Builds an INDEX with one-byte offsets.
    fn index_bytes(items: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(items.len() as u16).to_be_bytes());
        if items.is_empty() {
            return out;
        }
        out.push(1); // offSize
        let mut offset = 1u8;
        out.push(offset);
        for item in items {
            offset += item.len() as u8;
            out.push(offset);
        }
        for item in items {
            out.extend_from_slice(item);
        }
        out
    }

    #[test]
    fn an_index_yields_its_entries() {
        let data = index_bytes(&[b"abc", b"de", b"f"]);
        let (index, end) = Index::parse(&data, 0).expect("parses");
        assert_eq!(index.len(), 3);
        assert_eq!(index.get(0), Some(&b"abc"[..]));
        assert_eq!(index.get(1), Some(&b"de"[..]));
        assert_eq!(index.get(2), Some(&b"f"[..]));
        assert_eq!(index.get(3), None);
        assert_eq!(end, data.len());
    }

    #[test]
    fn an_empty_index_is_two_bytes() {
        let data = index_bytes(&[]);
        assert_eq!(data.len(), 2);
        let (index, end) = Index::parse(&data, 0).expect("parses");
        assert_eq!(index.len(), 0);
        assert_eq!(index.get(0), None);
        assert_eq!(end, 2);
    }

    #[test]
    fn a_truncated_index_is_refused() {
        let data = index_bytes(&[b"abc", b"de"]);
        for cut in 0..data.len() {
            let _ = Index::parse(&data[..cut], 0);
        }
        // A count that cannot fit its offsets must not be accepted.
        assert!(Index::parse(&[0x00, 0x05, 0x01], 0).is_none());
    }

    /// Runs a bare charstring with no subroutines.
    fn run(code: &[u8]) -> Option<Path> {
        let empty = Index::default();
        let mut state = Interpreter {
            global_subrs: &empty,
            local_subrs: &empty,
            builder: PathBuilder::new(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };
        state.run(code, 0)?;
        if state.open {
            state.builder.close();
        }
        let path = state.builder.finish();
        (!path.is_empty()).then_some(path)
    }

    /// Encodes a small integer as a Type 2 operand.
    fn num(v: i16) -> Vec<u8> {
        if (-107..=107).contains(&v) {
            vec![(v + 139) as u8]
        } else {
            let mut out = vec![28u8];
            out.extend_from_slice(&v.to_be_bytes());
            out
        }
    }

    #[test]
    fn a_triangle_of_lines_closes() {
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21); // rmoveto
        code.extend(num(100));
        code.extend(num(0));
        code.push(5); // rlineto
        code.extend(num(-50));
        code.extend(num(100));
        code.push(5);
        code.push(14); // endchar

        let path = run(&code).expect("draws");
        use stage_core::Verb;
        assert_eq!(path.verbs(), &[Verb::MoveTo, Verb::LineTo, Verb::LineTo, Verb::Close]);
    }

    #[test]
    fn the_y_axis_is_flipped_like_glyf() {
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(100));
        code.push(21);
        code.extend(num(50));
        code.extend(num(0));
        code.push(5);
        code.push(14);

        let path = run(&code).expect("draws");
        assert!(
            path.points().iter().any(|p| (p.y.to_pt() + 100.0).abs() < 1e-9),
            "expected a negated y, got {:?}",
            path.points()
        );
    }

    #[test]
    fn rrcurveto_emits_a_cubic() {
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21);
        for v in [10, 20, 30, 40, 50, 0] {
            code.extend(num(v));
        }
        code.push(8); // rrcurveto
        code.push(14);

        let path = run(&code).expect("draws");
        use stage_core::Verb;
        assert!(path.verbs().contains(&Verb::CubicTo));
    }

    #[test]
    fn alternating_line_operators_switch_axis() {
        // hlineto with several arguments draws a staircase.
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21);
        for v in [10, 20, 30] {
            code.extend(num(v));
        }
        code.push(6); // hlineto
        code.push(14);

        let path = run(&code).expect("draws");
        let points = path.points();
        // Start, then +x, then +y, then +x.
        assert_eq!(points[1].x.to_pt(), 10.0);
        assert_eq!(points[1].y.to_pt(), 0.0);
        assert_eq!(points[2].x.to_pt(), 10.0);
        assert_eq!(points[2].y.to_pt(), -20.0);
        assert_eq!(points[3].x.to_pt(), 40.0);
    }

    #[test]
    fn a_hintmask_skips_its_payload() {
        // Two stems means one mask byte. Reading the wrong number of bytes
        // desynchronises everything after it.
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(100));
        code.extend(num(0));
        code.extend(num(100));
        code.push(1); // hstem, two stems
        code.push(19); // hintmask
        code.push(0xFF); // one mask byte
        code.extend(num(0));
        code.extend(num(0));
        code.push(21);
        code.extend(num(50));
        code.extend(num(0));
        code.push(5);
        code.push(14);

        let path = run(&code).expect("draws");
        assert_eq!(path.points()[1].x.to_pt(), 50.0, "mask payload was mis-sized");
    }

    #[test]
    fn runaway_subroutine_recursion_is_bounded() {
        // A subroutine that calls itself would otherwise recurse forever.
        let subr = {
            let mut c = Vec::new();
            c.extend(num(-107)); // index 0 after bias
            c.push(10); // callsubr
            c
        };
        let data = index_bytes(&[&subr]);
        let (subrs, _) = Index::parse(&data, 0).expect("parses");
        let empty = Index::default();
        let mut state = Interpreter {
            global_subrs: &empty,
            local_subrs: &subrs,
            builder: PathBuilder::new(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };
        let mut code = num(-107);
        code.push(10);
        assert_eq!(state.run(&code, 0), None, "recursion was not bounded");
    }

    #[test]
    fn subroutine_fan_out_is_bounded_as_well_as_nesting() {
        // The depth cap alone does not bound the *work*. Ten subroutines, each
        // calling the next ten times, nest exactly ten deep -- inside the
        // specification's own limit, so nothing here ever refuses on depth --
        // and make about 10^9 calls between them. Sixteen seconds for one
        // glyph, which is a hang rather than a diagnostic (§34).
        const LEVELS: usize = 10;
        const BRANCH: usize = 10;

        let subrs: Vec<Vec<u8>> = (0..LEVELS)
            .map(|level| {
                let mut code = Vec::new();
                if level + 1 < LEVELS {
                    for _ in 0..BRANCH {
                        // The bias for a small index is 107, so subroutine `n`
                        // is called by pushing `n - 107`.
                        code.extend(num(level as i16 + 1 - 107));
                        code.push(29); // callgsubr
                    }
                }
                code
            })
            .collect();
        let refs: Vec<&[u8]> = subrs.iter().map(Vec::as_slice).collect();
        let data = index_bytes(&refs);
        let (globals, _) = Index::parse(&data, 0).expect("parses");

        let empty = Index::default();
        let mut state = Interpreter {
            global_subrs: &globals,
            local_subrs: &empty,
            builder: PathBuilder::new(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };
        let mut code = Vec::new();
        for _ in 0..BRANCH {
            code.extend(num(-107));
            code.push(29);
        }

        let start = std::time::Instant::now();
        assert_eq!(state.run(&code, 0), None, "fan-out was not bounded");
        assert!(
            start.elapsed().as_secs() < 2,
            "the budget did not stop the fan-out: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn a_charstring_may_still_call_a_subroutine_often() {
        // The other side of the bound: the budget must not refuse a glyph that
        // simply reuses a subroutine a lot. A hundred calls is already more
        // than any font here makes and is well inside it.
        let subr = {
            let mut c = Vec::new();
            c.extend(num(10));
            c.extend(num(0));
            c.push(5); // rlineto
            c
        };
        let data = index_bytes(&[&subr[..]]);
        let (subrs, _) = Index::parse(&data, 0).expect("parses");
        let empty = Index::default();
        let mut state = Interpreter {
            global_subrs: &empty,
            local_subrs: &subrs,
            builder: PathBuilder::new(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21); // rmoveto
        for _ in 0..100 {
            code.extend(num(-107));
            code.push(10); // callsubr
        }
        code.push(14);
        assert_eq!(state.run(&code, 0), Some(()), "an ordinary glyph was refused");
        assert_eq!(state.builder.finish().verbs().len(), 102, "every line should have been drawn");
    }

    #[test]
    fn standard_encoding_names_the_codes_seac_uses() {
        // The first 149 standard strings are the standard encoding's names in
        // order, so these are the anchors of the arithmetic: a shift of one
        // would compose an accented letter out of the wrong two glyphs.
        assert_eq!(standard_encoding_sid(b' '), 1);
        assert_eq!(standard_encoding_sid(b'A'), 34);
        assert_eq!(standard_encoding_sid(b'a'), 66);
        assert_eq!(standard_encoding_sid(b'~'), 95);
        assert_eq!(standard_encoding_sid(194), 125, "acute");
        assert_eq!(standard_encoding_sid(199), 130, "dotaccent");
        assert_eq!(standard_encoding_sid(251), 149, "germandbls, the last of them");
        assert_eq!(standard_encoding_sid(0), 0, "an unencoded code names nothing");
        assert_eq!(standard_encoding_sid(255), 0);
    }

    /// Builds a whole `CFF ` table around a set of charstrings.
    ///
    /// `sids` gives each glyph past `.notdef` its charset string id, which is
    /// how `seac` finds a component: by name, not by glyph id.
    fn cff_table(charstrings: &[Vec<u8>], sids: &[u16]) -> Vec<u8> {
        // Format 0: one string id per glyph, `.notdef` excluded.
        let mut charset = vec![0u8];
        for &sid in sids {
            charset.extend_from_slice(&sid.to_be_bytes());
        }
        cff_table_with_charset(charstrings, charset)
    }

    /// The same, with the charset written by the caller.
    fn cff_table_with_charset(charstrings: &[Vec<u8>], charset: Vec<u8>) -> Vec<u8> {
        // Always the five-byte integer form, so an offset can be written before
        // it is known without changing the dictionary's length.
        let int29 = |v: i32| {
            let mut bytes = vec![29u8];
            bytes.extend_from_slice(&v.to_be_bytes());
            bytes
        };
        let build = |charset_at: i32, charstrings_at: i32| {
            let mut top = Vec::new();
            top.extend(int29(charset_at));
            top.push(15); // charset
            top.extend(int29(charstrings_at));
            top.push(17); // CharStrings
            let mut out = vec![1u8, 0, 4, 1]; // major, minor, hdrSize, offSize
            out.extend(index_bytes(&[b"Test"]));
            out.extend(index_bytes(&[&top[..]]));
            out.extend(index_bytes(&[])); // strings
            out.extend(index_bytes(&[])); // global subrs
            out
        };

        let prefix = build(0, 0).len();
        let mut data = build(prefix as i32, (prefix + charset.len()) as i32);
        data.extend_from_slice(&charset);
        let items: Vec<&[u8]> = charstrings.iter().map(|c| c.as_slice()).collect();
        data.extend(index_bytes(&items));
        data
    }

    /// A charstring that moves to the origin and draws two lines.
    fn triangle(a: i16, b: i16) -> Vec<u8> {
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21); // rmoveto
        code.extend(num(a));
        code.extend(num(0));
        code.push(5); // rlineto
        code.extend(num(0));
        code.extend(num(b));
        code.push(5);
        code.push(14); // endchar
        code
    }

    #[test]
    fn a_four_operand_endchar_composes_an_accented_glyph() {
        // `seac`: the charstring draws nothing itself and names a base and an
        // accent by their standard-encoding codes. Discarding the operands
        // leaves an empty path, which is the same answer as a space, so
        // nothing anywhere reports that the letter vanished.
        let glyphs = vec![
            vec![14u8],         // .notdef
            triangle(100, 100), // 'A', string id 34
            triangle(10, 10),   // 'acute', string id 125
            {
                let mut code = Vec::new();
                code.extend(num(200)); // adx
                code.extend(num(300)); // ady
                code.extend(num(65)); // bchar: 'A'
                code.extend(num(194)); // achar: 'acute'
                code.push(14);
                code
            },
        ];
        let data = cff_table(&glyphs, &[34, 125, 3]);
        let cff = CffOutlines::parse_table(&data).expect("parses");

        let composed = cff.outline(GlyphId(3)).expect("an accented glyph draws something");
        let base = cff.outline(GlyphId(1)).expect("base");
        let accent = cff.outline(GlyphId(2)).expect("accent");
        assert_eq!(
            composed.verbs().len(),
            base.verbs().len() + accent.verbs().len(),
            "both components should be present"
        );

        // The accent's far corner is at (10, 10) in its own space, so at
        // (210, 310) once displaced -- y negated on the way out, as ever.
        let at = |x: f64, y: f64| {
            composed
                .points()
                .iter()
                .any(|p| (p.x.to_pt() - x).abs() < 1e-9 && (p.y.to_pt() - y).abs() < 1e-9)
        };
        assert!(at(100.0, 0.0), "the base moved: {:?}", composed.points());
        assert!(at(200.0, -300.0), "the accent is not at (adx, ady): {:?}", composed.points());
        assert!(at(210.0, -310.0), "the accent is not drawn: {:?}", composed.points());
    }

    #[test]
    fn a_seac_naming_an_unmapped_code_still_draws_what_it_can() {
        // §34: a font that names a glyph it does not have degrades to the base
        // rather than to nothing.
        let glyphs = vec![vec![14u8], triangle(100, 100), {
            let mut code = Vec::new();
            code.extend(num(0));
            code.extend(num(0));
            code.extend(num(65)); // 'A'
            code.extend(num(194)); // 'acute', which this font lacks
            code.push(14);
            code
        }];
        let data = cff_table(&glyphs, &[34, 3]);
        let cff = CffOutlines::parse_table(&data).expect("parses");
        let composed = cff.outline(GlyphId(2)).expect("the base should still draw");
        assert_eq!(composed.verbs().len(), cff.outline(GlyphId(1)).expect("base").verbs().len());
    }

    #[test]
    fn a_ranged_charset_names_the_same_glyphs_as_a_listed_one() {
        // Formats 1 and 2 state ranges of consecutive string ids rather than
        // one id per glyph, and they differ only in whether the count of extra
        // ids is a byte or a word. A font is free to use either, so `seac` has
        // to find its components through all three.
        let glyphs = vec![vec![14u8], triangle(100, 100), triangle(10, 10), triangle(20, 20)];

        // Glyphs 1, 2 and 3 carry string ids 34, 35 and 36 -- 'A', 'B', 'C'.
        let listed = cff_table(&glyphs, &[34, 35, 36]);
        let format1 = cff_table_with_charset(&glyphs, {
            let mut c = vec![1u8];
            c.extend_from_slice(&34u16.to_be_bytes());
            c.push(2); // two *more* after the first
            c
        });
        let format2 = cff_table_with_charset(&glyphs, {
            let mut c = vec![2u8];
            c.extend_from_slice(&34u16.to_be_bytes());
            c.extend_from_slice(&2u16.to_be_bytes());
            c
        });

        for (name, data) in [("format 0", listed), ("format 1", format1), ("format 2", format2)] {
            let cff = CffOutlines::parse_table(&data).expect("parses");
            assert_eq!(cff.glyph_named(34), Some(GlyphId(1)), "{name}");
            assert_eq!(cff.glyph_named(35), Some(GlyphId(2)), "{name}");
            assert_eq!(cff.glyph_named(36), Some(GlyphId(3)), "{name}");
            assert_eq!(cff.glyph_named(37), None, "{name}: a name this font lacks");
            assert_eq!(cff.standard_glyph(65.0), Some(GlyphId(1)), "{name}: 'A' by its code");
        }
    }

    #[test]
    fn a_malformed_charset_yields_no_glyph_rather_than_a_hang() {
        // §34. A range count of zero would leave the walk on the same glyph
        // forever if the loop trusted it to advance.
        let glyphs = vec![vec![14u8], triangle(100, 100), triangle(10, 10)];
        for charset in [vec![1u8], vec![1u8, 0, 34], vec![2u8, 0, 34, 0xFF, 0xFF], vec![9u8]] {
            let data = cff_table_with_charset(&glyphs, charset);
            let cff = CffOutlines::parse_table(&data).expect("parses");
            let start = std::time::Instant::now();
            let _ = cff.glyph_named(34);
            let _ = cff.glyph_named(9999);
            assert!(start.elapsed().as_secs() < 5, "the charset walk did not terminate");
        }
    }

    #[test]
    fn endchar_inside_a_subroutine_ends_the_whole_charstring() {
        // `endchar` ends the *charstring*, not the subroutine it sits in.
        // Unwinding one frame resumes at the bytes after the call and draws
        // whatever they say -- geometry the glyph does not have.
        let mut subr = Vec::new();
        subr.extend(num(0));
        subr.extend(num(0));
        subr.push(21); // rmoveto
        subr.extend(num(100));
        subr.extend(num(0));
        subr.push(5); // rlineto
        subr.push(14); // endchar

        let subr_data = index_bytes(&[&subr[..]]);
        let (subrs, _) = Index::parse(&subr_data, 0).expect("parses");
        let empty = Index::default();
        let mut state = Interpreter {
            global_subrs: &empty,
            local_subrs: &subrs,
            builder: PathBuilder::new(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_parsed: false,
            open: false,
            ended: false,
            seac: None,
            calls: MAX_SUBR_CALLS,
        };

        let mut code = num(-107); // subroutine 0, once the bias is applied
        code.push(10); // callsubr
        code.extend(num(500)); // and then a line that must never be drawn
        code.extend(num(500));
        code.push(5);
        code.push(14);
        state.run(&code, 0).expect("runs");
        let path = state.builder.finish();

        use stage_core::Verb;
        assert_eq!(path.verbs(), &[Verb::MoveTo, Verb::LineTo, Verb::Close], "{:?}", path.points());
        assert!(
            !path.points().iter().any(|p| p.x.to_pt() > 400.0),
            "execution resumed after the call: {:?}",
            path.points()
        );
    }

    #[test]
    fn a_truncated_charstring_does_not_panic() {
        let mut code = Vec::new();
        code.extend(num(0));
        code.extend(num(0));
        code.push(21);
        for v in [10, 20, 30, 40, 50, 0] {
            code.extend(num(v));
        }
        code.push(8);
        code.push(14);
        for cut in 0..code.len() {
            let _ = run(&code[..cut]);
        }
    }
}
