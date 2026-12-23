//! The SFNT container: table directory and bounds-checked reading.
//!
//! Every OpenType and TrueType file is a table directory followed by tables.
//! This module locates them and provides the primitives to read them; the
//! individual tables are parsed in their own modules.
//!
//! # Fonts are untrusted input
//!
//! A font is a file the presentation happens to reference, and §34 forbids
//! crashing on malformed input when a diagnostic will do. Every read here is
//! bounds-checked and returns `Option`; nothing indexes a slice directly. A
//! corrupt `loca` table claiming a glyph runs past the end of the file must
//! produce a missing glyph and a diagnostic, not a panic mid-presentation.
//!
//! # Zero copy
//!
//! Tables are borrowed slices of the original bytes. Arial is 1 MB and Segoe UI
//! Emoji is 12.4 MB; copying either per glyph lookup would be absurd, and
//! copying once still doubles the resident cost for no benefit.

use std::fmt;

/// A bounds-checked reader over big-endian font data.
///
/// SFNT is big-endian throughout, including on little-endian machines, so every
/// multi-byte read goes through here rather than through a cast.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// Wraps a slice.
    #[inline]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Wraps a slice, starting at an offset.
    #[inline]
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    /// The current position.
    #[inline]
    pub const fn position(&self) -> usize {
        self.pos
    }

    /// Moves to an absolute position.
    #[inline]
    pub fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// Skips forward, saturating rather than wrapping.
    #[inline]
    pub fn skip(&mut self, bytes: usize) {
        self.pos = self.pos.saturating_add(bytes);
    }

    /// Whether the reader has passed the end of the data.
    #[inline]
    pub fn exhausted(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// How many bytes remain.
    #[inline]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Reads one byte.
    #[inline]
    pub fn u8(&mut self) -> Option<u8> {
        let value = self.data.get(self.pos).copied()?;
        self.pos += 1;
        Some(value)
    }

    /// Reads a big-endian `u16`.
    #[inline]
    pub fn u16(&mut self) -> Option<u16> {
        // Checked, like `bytes` below: `skip` saturates, so a font that skips a
        // declared length near `usize::MAX` leaves the cursor where `pos + 2`
        // would wrap and index from zero rather than fail.
        let bytes = self.data.get(self.pos..self.pos.checked_add(2)?)?;
        self.pos += 2;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    /// Reads a big-endian `i16`.
    #[inline]
    pub fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }

    /// Reads a big-endian `u32`.
    #[inline]
    pub fn u32(&mut self) -> Option<u32> {
        let bytes = self.data.get(self.pos..self.pos.checked_add(4)?)?;
        self.pos += 4;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Reads a big-endian `i32`.
    #[inline]
    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    /// Reads a four-character table tag.
    #[inline]
    pub fn tag(&mut self) -> Option<Tag> {
        let bytes = self.data.get(self.pos..self.pos.checked_add(4)?)?;
        self.pos += 4;
        Some(Tag([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Reads a slice of `len` bytes.
    #[inline]
    pub fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let slice = self.data.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(slice)
    }

    /// Reads a `u16` at an absolute offset without moving the cursor.
    ///
    /// Font tables are full of offset-indexed arrays, and threading a cursor
    /// through them reads far worse than indexing directly.
    ///
    /// Checked: `pos` is usually a sum of offsets read out of the file, which
    /// is where a wrap would come from, and in a debug build the wrap is a
    /// panic rather than a miss.
    #[inline]
    pub fn u16_at(&self, pos: usize) -> Option<u16> {
        let bytes = self.data.get(pos..pos.checked_add(2)?)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    /// Reads a `u32` at an absolute offset without moving the cursor.
    #[inline]
    pub fn u32_at(&self, pos: usize) -> Option<u32> {
        let bytes = self.data.get(pos..pos.checked_add(4)?)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The underlying data.
    #[inline]
    pub const fn data(&self) -> &'a [u8] {
        self.data
    }
}

/// A four-character table identifier.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tag(pub [u8; 4]);

impl Tag {
    /// Builds a tag from a four-byte literal.
    pub const fn new(tag: &[u8; 4]) -> Self {
        Self(*tag)
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Tags are printable ASCII in every real font, but a corrupt directory
        // could contain anything, so non-printable bytes are escaped rather
        // than dumped into a diagnostic.
        for &byte in &self.0 {
            if byte.is_ascii_graphic() || byte == b' ' {
                write!(f, "{}", byte as char)?;
            } else {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Table tags this project reads.
pub mod tags {
    use super::Tag;

    /// Font header: units per em, bounding box, index-to-location format.
    pub const HEAD: Tag = Tag::new(b"head");
    /// Horizontal header: ascender, descender, number of horizontal metrics.
    pub const HHEA: Tag = Tag::new(b"hhea");
    /// PostScript information, including where an underline goes.
    pub const POST: Tag = Tag::new(b"post");
    /// Maximum profile: glyph count.
    pub const MAXP: Tag = Tag::new(b"maxp");
    /// Horizontal metrics: advance widths and left side bearings.
    pub const HMTX: Tag = Tag::new(b"hmtx");
    /// Character to glyph mapping.
    pub const CMAP: Tag = Tag::new(b"cmap");
    /// Index to location: where each glyph's outline begins.
    pub const LOCA: Tag = Tag::new(b"loca");
    /// TrueType glyph outlines.
    pub const GLYF: Tag = Tag::new(b"glyf");
    /// Compact Font Format outlines, used by New Computer Modern Math.
    pub const CFF: Tag = Tag::new(b"CFF ");
    /// Naming table: family and style names.
    pub const NAME: Tag = Tag::new(b"name");
    /// OS/2 and Windows metrics.
    pub const OS2: Tag = Tag::new(b"OS/2");
    /// Kerning, the older format.
    pub const KERN: Tag = Tag::new(b"kern");
    /// Glyph positioning.
    pub const GPOS: Tag = Tag::new(b"GPOS");
    /// Glyph substitution.
    pub const GSUB: Tag = Tag::new(b"GSUB");
    /// Layered colour glyphs.
    pub const COLR: Tag = Tag::new(b"COLR");
    /// Colour palettes for `COLR`.
    pub const CPAL: Tag = Tag::new(b"CPAL");
    /// Mathematical typesetting constants and glyph variants.
    pub const MATH: Tag = Tag::new(b"MATH");
}

/// Why a font could not be parsed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The file is too short to contain a table directory.
    TooShort,
    /// The version tag matches no known font format.
    UnknownFormat(u32),
    /// A font collection was supplied where a single font was expected.
    ///
    /// Collections are legal but need a face index; this is a distinct
    /// diagnostic because "pick a face" is actionable and "bad font" is not.
    Collection,
    /// The table directory is malformed.
    BadDirectory,
    /// A table's offset or length runs past the end of the file.
    TableOutOfBounds(Tag),
    /// A required table is absent.
    MissingTable(Tag),
    /// A table was present but could not be understood.
    BadTable(Tag),
    /// A collection was asked for a face it does not contain.
    FaceOutOfRange {
        /// The index requested.
        index: u32,
        /// How many faces the collection holds.
        count: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => f.write_str("file is too short to be a font"),
            Self::UnknownFormat(v) => write!(f, "unrecognised font format (version {v:#010x})"),
            Self::Collection => f.write_str("this is a font collection; a face index is required"),
            Self::BadDirectory => f.write_str("malformed table directory"),
            Self::TableOutOfBounds(tag) => write!(f, "table '{tag}' runs past the end of the file"),
            Self::MissingTable(tag) => write!(f, "required table '{tag}' is missing"),
            Self::BadTable(tag) => write!(f, "table '{tag}' is malformed"),
            Self::FaceOutOfRange { index, count } => {
                write!(f, "face {index} was requested but this collection holds {count}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// A parsed table directory: which tables exist and where.
#[derive(Clone, Debug)]
pub struct Directory<'a> {
    data: &'a [u8],
    /// Tag, offset and length per table, sorted by tag for binary search.
    tables: Vec<(Tag, u32, u32)>,
}

/// The tag of a font collection, `ttcf`.
const COLLECTION_TAG: u32 = 0x7474_6366;

/// How many faces a font file holds.
///
/// One for an ordinary font; a collection says so in its header. Callers that
/// simply want to enumerate a file's contents need this without committing to
/// parsing any of them.
pub fn face_count(data: &[u8]) -> Result<u32, Error> {
    let reader = Reader::new(data);
    if reader.u32_at(0).ok_or(Error::TooShort)? != COLLECTION_TAG {
        return Ok(1);
    }
    reader.u32_at(8).ok_or(Error::TooShort)
}

impl<'a> Directory<'a> {
    /// Parses the table directory of a single font.
    ///
    /// Rejects a collection rather than silently taking its first face: which
    /// face was wanted is the caller's decision, and defaulting to face 0 is
    /// how a deck asking for Yu Gothic Bold quietly gets Yu Gothic Light. Use
    /// [`Directory::parse_face`] to choose.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        if Reader::new(data).u32_at(0) == Some(COLLECTION_TAG) {
            return Err(Error::Collection);
        }
        Self::parse_at(data, 0)
    }

    /// Parses one face of a font file.
    ///
    /// Face 0 of an ordinary font is that font. A collection stores several
    /// table directories in one file, each pointing at tables that the faces
    /// may share — which is the point of the format, and why `data` stays the
    /// whole file: table offsets are absolute within it.
    pub fn parse_face(data: &'a [u8], index: u32) -> Result<Self, Error> {
        let reader = Reader::new(data);
        if reader.u32_at(0).ok_or(Error::TooShort)? != COLLECTION_TAG {
            return match index {
                0 => Self::parse_at(data, 0),
                index => Err(Error::FaceOutOfRange { index, count: 1 }),
            };
        }
        let count = reader.u32_at(8).ok_or(Error::TooShort)?;
        if index >= count {
            return Err(Error::FaceOutOfRange { index, count });
        }
        // A u32 array of directory offsets follows the 12-byte header.
        let at = 12 + (index as usize) * 4;
        let offset = reader.u32_at(at).ok_or(Error::BadDirectory)? as usize;
        Self::parse_at(data, offset)
    }

    /// Parses a table directory that begins at `start`.
    fn parse_at(data: &'a [u8], start: usize) -> Result<Self, Error> {
        let mut reader = Reader::at(data, start);
        let version = reader.u32().ok_or(Error::TooShort)?;

        match version {
            // 0x00010000 is TrueType outlines; 'OTTO' is CFF outlines; 'true'
            // and 'typ1' are legacy Apple variants that are still TrueType.
            0x0001_0000 | 0x4F54_544F | 0x7472_7565 | 0x7479_7031 => {}
            COLLECTION_TAG => return Err(Error::Collection),
            other => return Err(Error::UnknownFormat(other)),
        }

        let count = reader.u16().ok_or(Error::TooShort)? as usize;
        // searchRange, entrySelector and rangeShift are derivable from `count`
        // and are not trusted; some real fonts get them wrong.
        reader.skip(6);

        let mut tables = Vec::with_capacity(count);
        for _ in 0..count {
            let tag = reader.tag().ok_or(Error::BadDirectory)?;
            let _checksum = reader.u32().ok_or(Error::BadDirectory)?;
            let offset = reader.u32().ok_or(Error::BadDirectory)?;
            let length = reader.u32().ok_or(Error::BadDirectory)?;

            // A table whose extent escapes the file is rejected here rather
            // than at every use site.
            let end = (offset as usize).checked_add(length as usize);
            match end {
                Some(end) if end <= data.len() => tables.push((tag, offset, length)),
                _ => return Err(Error::TableOutOfBounds(tag)),
            }
        }

        tables.sort_by_key(|&(tag, _, _)| tag);
        Ok(Self { data, tables })
    }

    /// The whole file the tables point into.
    ///
    /// For a font collection this is the entire collection rather than the one
    /// face, which is why a caller that means to *embed* a font has to know
    /// which it is holding — see [`Directory::is_collection`].
    pub const fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Whether the file this was parsed from is a collection of faces.
    ///
    /// A collection cannot be embedded whole: PDF's `FontFile2` wants one
    /// font's tables, and handing it a `ttcf` header is silently wrong.
    pub fn is_collection(&self) -> bool {
        self.data.starts_with(b"ttcf")
    }

    /// The bytes of a table, if present.
    pub fn table(&self, tag: Tag) -> Option<&'a [u8]> {
        let index = self.tables.binary_search_by_key(&tag, |&(t, _, _)| t).ok()?;
        let (_, offset, length) = self.tables[index];
        self.data.get(offset as usize..offset as usize + length as usize)
    }

    /// The bytes of a required table.
    pub fn require(&self, tag: Tag) -> Result<&'a [u8], Error> {
        self.table(tag).ok_or(Error::MissingTable(tag))
    }

    /// Whether a table is present.
    pub fn has(&self, tag: Tag) -> bool {
        self.tables.binary_search_by_key(&tag, |&(t, _, _)| t).is_ok()
    }

    /// Every table tag present, sorted.
    pub fn tags(&self) -> impl Iterator<Item = Tag> + '_ {
        self.tables.iter().map(|&(tag, _, _)| tag)
    }

    /// How many tables the font contains.
    pub fn len(&self) -> usize {
        self.tables.len()
    }

    /// Whether the font contains no tables.
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_refuses_to_run_off_the_end() {
        // Fonts are untrusted input; §34 forbids panicking on malformed data.
        let mut reader = Reader::new(&[0x00, 0x01]);
        assert_eq!(reader.u16(), Some(1));
        assert_eq!(reader.u16(), None);
        assert_eq!(reader.u8(), None);
        assert_eq!(reader.u32(), None);
        assert_eq!(reader.tag(), None);
        assert_eq!(reader.bytes(1), None);
    }

    #[test]
    fn reads_are_big_endian() {
        let mut reader = Reader::new(&[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(reader.u16(), Some(0x1234));
        reader.seek(0);
        assert_eq!(reader.u32(), Some(0x1234_5678));
    }

    #[test]
    fn signed_reads_sign_extend() {
        // Font metrics are routinely negative -- descenders, left side
        // bearings, kerning. Reading them unsigned yields ~65000.
        let mut reader = Reader::new(&[0xFF, 0xFF]);
        assert_eq!(reader.i16(), Some(-1));
        let mut reader = Reader::new(&[0xFF, 0x38]);
        assert_eq!(reader.i16(), Some(-200));
    }

    #[test]
    fn skipping_saturates_rather_than_wrapping() {
        let mut reader = Reader::new(&[0; 4]);
        reader.skip(usize::MAX);
        assert!(reader.exhausted());
        assert_eq!(reader.remaining(), 0);
        assert_eq!(reader.u8(), None);
    }

    #[test]
    fn absolute_reads_do_not_move_the_cursor() {
        let reader = Reader::new(&[0x00, 0x01, 0x00, 0x02]);
        assert_eq!(reader.u16_at(2), Some(2));
        assert_eq!(reader.position(), 0);
        assert_eq!(reader.u16_at(99), None);
        assert_eq!(reader.u32_at(0), Some(0x0001_0002));
        // A read that starts inside the slice but ends past it is still refused.
        assert_eq!(reader.u32_at(1), None);
    }

    #[test]
    fn a_length_that_would_overflow_is_refused() {
        let mut reader = Reader::new(&[0; 8]);
        reader.seek(4);
        assert_eq!(reader.bytes(usize::MAX), None);
    }

    #[test]
    fn tags_display_as_text() {
        assert_eq!(format!("{}", tags::HEAD), "head");
        assert_eq!(format!("{}", tags::CFF), "CFF ");
        assert_eq!(format!("{}", tags::OS2), "OS/2");
    }

    #[test]
    fn a_corrupt_tag_is_escaped_not_dumped_raw() {
        // A malformed directory can hold arbitrary bytes, and a diagnostic
        // containing control characters is worse than useless.
        let tag = Tag([0x00, 0x07, b'a', 0xFF]);
        assert_eq!(format!("{tag}"), "\\x00\\x07a\\xff");
    }

    #[test]
    fn too_short_input_is_refused() {
        assert_eq!(Directory::parse(&[]).unwrap_err(), Error::TooShort);
        assert_eq!(Directory::parse(&[0, 1, 0]).unwrap_err(), Error::TooShort);
    }

    #[test]
    fn an_unknown_version_is_named_in_the_error() {
        let data = [0xDE, 0xAD, 0xBE, 0xEF, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(Directory::parse(&data).unwrap_err(), Error::UnknownFormat(0xDEAD_BEEF));
    }

    #[test]
    fn a_collection_gets_its_own_diagnostic() {
        // "pick a face index" is actionable; "bad font" is not.
        let data = [b't', b't', b'c', b'f', 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(Directory::parse(&data).unwrap_err(), Error::Collection);
        assert!(Error::Collection.to_string().contains("face index"));
    }

    /// Builds a minimal but structurally valid font directory.
    fn synthetic_font(tables: &[(Tag, &[u8])]) -> Vec<u8> {
        let count = tables.len();
        let header = 12 + count * 16;
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&(count as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]); // searchRange etc, deliberately zero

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

    #[test]
    fn tables_are_located_by_tag() {
        let font = synthetic_font(&[(tags::HEAD, b"HEADDATA"), (tags::CMAP, b"CM")]);
        let directory = Directory::parse(&font).expect("parses");
        assert_eq!(directory.len(), 2);
        assert_eq!(directory.table(tags::HEAD), Some(&b"HEADDATA"[..]));
        assert_eq!(directory.table(tags::CMAP), Some(&b"CM"[..]));
        assert_eq!(directory.table(tags::GLYF), None);
        assert!(directory.has(tags::HEAD));
        assert!(!directory.has(tags::GLYF));
    }

    #[test]
    fn a_missing_required_table_names_itself() {
        let font = synthetic_font(&[(tags::HEAD, b"x")]);
        let directory = Directory::parse(&font).expect("parses");
        let error = directory.require(tags::GLYF).unwrap_err();
        assert_eq!(error, Error::MissingTable(tags::GLYF));
        assert!(error.to_string().contains("glyf"));
    }

    #[test]
    fn a_table_escaping_the_file_is_rejected_at_parse_time() {
        // Rejecting here rather than at every use site means the rest of the
        // parser can trust its slices.
        let mut font = synthetic_font(&[(tags::HEAD, b"HEADDATA")]);
        // Overwrite the length with something absurd.
        let length_at = 12 + 12;
        font[length_at..length_at + 4].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
        assert_eq!(Directory::parse(&font).unwrap_err(), Error::TableOutOfBounds(tags::HEAD));
    }

    #[test]
    fn a_truncated_directory_is_refused() {
        let font = synthetic_font(&[(tags::HEAD, b"x"), (tags::CMAP, b"y")]);
        for cut in 12..font.len().min(12 + 32) {
            assert!(Directory::parse(&font[..cut]).is_err(), "truncation at {cut} should fail");
        }
    }

    #[test]
    fn tags_come_back_sorted_for_inspection() {
        let font = synthetic_font(&[(tags::MAXP, b"a"), (tags::CMAP, b"b"), (tags::HEAD, b"c")]);
        let directory = Directory::parse(&font).expect("parses");
        let listed: Vec<String> = directory.tags().map(|t| t.to_string()).collect();
        assert_eq!(listed, vec!["cmap", "head", "maxp"]);
    }
}
