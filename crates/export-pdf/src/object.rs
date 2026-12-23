//! The bones of a PDF file: indirect objects, streams, the cross-reference
//! table and the trailer.
//!
//! Nothing here knows what a presentation is. It knows that a PDF is a numbered
//! collection of objects with a table saying where each one starts, which is a
//! small enough job to own outright (§1) and a well-specified one — ISO 32000-1,
//! clauses 7.3 and 7.5.
//!
//! # Two-pass by construction
//!
//! A page object has to name its content stream, and the content stream has to
//! be an object before it can be named. Rather than order everything carefully,
//! an id can be [reserved](Writer::reserve) and filled in later. Every id is
//! checked to have been filled before the file is written, so a forward
//! reference that was never resolved is a panic here rather than a corrupt file
//! somebody opens next week.

use std::fmt::Write as _;

/// A reference to an indirect object.
///
/// Formats as `N 0 R`, which is how a PDF names one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct Ref(u32);

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} 0 R", self.0)
    }
}

/// Builds a PDF file.
#[derive(Default)]
pub(crate) struct Writer {
    /// Object bodies, indexed by number minus one. `None` until filled.
    objects: Vec<Option<Vec<u8>>>,
}

impl Writer {
    /// An empty file.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Reserves an object number to be filled in later.
    ///
    /// For the forward references a PDF cannot avoid: a page names its content
    /// stream, a catalogue names its page tree, an annotation names the page it
    /// sits on.
    pub(crate) fn reserve(&mut self) -> Ref {
        self.objects.push(None);
        Ref(self.objects.len() as u32)
    }

    /// Fills in a reserved object.
    pub(crate) fn fill(&mut self, at: Ref, body: impl Into<Vec<u8>>) {
        self.objects[at.0 as usize - 1] = Some(body.into());
    }

    /// Adds an object and returns its reference.
    pub(crate) fn add(&mut self, body: impl Into<Vec<u8>>) -> Ref {
        let at = self.reserve();
        self.fill(at, body);
        at
    }

    /// Adds a stream object: a dictionary followed by data.
    ///
    /// `extra` is the dictionary's contents without the enclosing `<<` `>>` and
    /// without `/Length`, which is computed here. The data is deflated unless it
    /// is small enough that the zlib header would cost more than it saves.
    pub(crate) fn add_stream(&mut self, extra: &str, data: &[u8]) -> Ref {
        let at = self.reserve();
        self.fill_stream(at, extra, data);
        at
    }

    /// Fills a reserved object with a stream; see [`Writer::add_stream`].
    ///
    /// For a stream something else has to name before it exists: a transparency
    /// group is invoked from the content stream that contains it, and may
    /// itself invoke groups that were drawn inside it.
    pub(crate) fn fill_stream(&mut self, at: Ref, extra: &str, data: &[u8]) {
        let compressed = compress(data);
        let (payload, filter) = match &compressed {
            Some(bytes) => (bytes.as_slice(), "/Filter /FlateDecode "),
            None => (data, ""),
        };
        self.fill(at, stream(extra, filter, payload));
    }

    /// Adds a stream object whose data is left as it is, whatever its size.
    ///
    /// For the document's XMP metadata, which ISO 32000-1 clause 14.3.2 would
    /// rather see unfiltered: a tool that is not a PDF reader finds it by
    /// scanning the file for the packet's header, and cannot through a filter.
    pub(crate) fn add_plain_stream(&mut self, extra: &str, data: &[u8]) -> Ref {
        self.add(stream(extra, "", data))
    }

    /// Serialises the file, with `root` as the document catalogue and `info`,
    /// when there is one, as its document information dictionary.
    ///
    /// # Panics
    ///
    /// If an object was reserved and never filled. That is a bug in the caller
    /// and produces a file no reader will open, so failing loudly here is the
    /// only useful thing to do.
    pub(crate) fn finish(self, root: Ref, info: Option<Ref>) -> Vec<u8> {
        let mut out = Vec::new();
        // The binary comment on the second line marks the file as binary for
        // tools that would otherwise transfer it as text and corrupt it.
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(self.objects.len());
        for (index, object) in self.objects.iter().enumerate() {
            let body = object
                .as_ref()
                .unwrap_or_else(|| panic!("object {} was reserved and never filled", index + 1));
            offsets.push(out.len());
            let _ = writeln!(&mut ByteWriter(&mut out), "{} 0 obj", index + 1);
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref = out.len();
        let count = self.objects.len() + 1;
        let _ = writeln!(&mut ByteWriter(&mut out), "xref\n0 {count}");
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            let _ = writeln!(&mut ByteWriter(&mut out), "{offset:010} 00000 n ");
        }
        // Without an `/Info` the trailer is the one every export wrote before a
        // deck could describe itself, so a deck that does not is the same file
        // to the byte.
        let info = info.map(|info| format!(" /Info {info}")).unwrap_or_default();
        let _ = write!(
            &mut ByteWriter(&mut out),
            "trailer\n<< /Size {count} /Root {root}{info} >>\nstartxref\n{xref}\n%%EOF\n"
        );
        out
    }
}

/// A stream object's body: `extra`, `filter` and the length in a dictionary,
/// then the data. `filter` is empty or ends in a space.
fn stream(extra: &str, filter: &str, payload: &[u8]) -> Vec<u8> {
    let mut body =
        format!("<< {extra} {filter}/Length {} >>\nstream\n", payload.len()).into_bytes();
    body.extend_from_slice(payload);
    body.extend_from_slice(b"\nendstream");
    body
}

/// Deflates a stream, or declines when it is not worth it.
///
/// The encoder is this project's own (`stage-image`), written for PNG export
/// and reused here because a PDF's `FlateDecode` filter *is* zlib. Small
/// streams are left alone: below a few dozen bytes the header and checksum cost
/// more than the compression saves, and an uncompressed stream is also readable
/// in a text editor, which is worth something while this code is young.
fn compress(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 64 {
        return None;
    }
    let deflated = stage_image::deflate::zlib(data);
    (deflated.len() < data.len()).then_some(deflated)
}

/// Lets `write!` target a byte vector.
struct ByteWriter<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for ByteWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// Escapes a string for a PDF literal string, `(` … `)`.
///
/// Three characters would end or unbalance the literal, and the end-of-line
/// characters are the other trap: ISO 32000-1 clause 7.3.4.2 says a literal
/// containing a bare CR, or a bare CRLF, holds a single LF instead — so a string
/// written with the line breaks left in is silently *not* the string that was
/// asked for, and nothing downstream can tell. They are written as the `\r` and
/// `\n` escapes, which mean exactly one character each.
///
/// # Anything that is not ASCII becomes a UTF-16BE hex string
///
/// This used to say that raw bytes inside the parentheses are "what
/// `PDFDocEncoding` expects", and that was simply wrong: it wrote UTF-8. The two
/// encodings agree on ASCII and on nothing else, so a caption with an accent in
/// it came back as two mojibake characters from every reader that believed the
/// file — which is the silent-wrongness clause 7.3.4.2 is about, one level up.
///
/// ISO 32000-1 clause 7.9.2.2 gives the way out: a text string beginning with
/// the two bytes `FE FF` is UTF-16BE. Written as a hex string rather than a
/// literal, because those two bytes are unprintable and a hex string has no
/// escaping rules to get wrong. ASCII still takes the literal form, so the
/// overwhelming majority of what this writes is still readable in a text editor.
pub(crate) fn literal(text: &str) -> String {
    if !text.is_ascii() {
        return utf16_hex(text);
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('(');
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            _ => out.push(c),
        }
    }
    out.push(')');
    out
}

/// A string as PDF's UTF-16BE hex form: `<FEFF…>`.
///
/// The byte-order mark is what tells a reader this is UTF-16 rather than
/// `PDFDocEncoding`, so it is not optional. Characters outside the basic
/// multilingual plane become a surrogate pair, which `char::encode_utf16` does.
fn utf16_hex(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 4 + 8);
    out.push_str("<FEFF");
    let mut buffer = [0u16; 2];
    for c in text.chars() {
        for unit in c.encode_utf16(&mut buffer) {
            let _ = write!(out, "{unit:04X}");
        }
    }
    out.push('>');
    out
}

/// A URL as the PDF string a `/URI` action takes.
///
/// A URI is ASCII by definition (RFC 3986 §2): every other character is carried
/// as the percent-encoded bytes of its UTF-8. A reader does not do that
/// conversion for us — handed the raw bytes of `https://example.org/café` it
/// either refuses the link or resolves some other address, depending on what it
/// guesses the encoding was — so the encoding happens here, once, where the
/// answer is known.
///
/// What survives unencoded is the RFC's own character set: the unreserved
/// characters, both classes of delimiter, and `%` itself. `%` is kept because a
/// URL that already carries an escape must not have it encoded a second time,
/// which would turn `%20` into a literal `%20` and change where the link goes.
/// Everything else — a space, a control character, a line break pasted in with
/// the address, anything above U+007F — is encoded rather than trusted.
pub(crate) fn uri(url: &str) -> String {
    let mut encoded = String::with_capacity(url.len() + 2);
    for byte in url.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                // Unreserved (RFC 3986 §2.3).
                b'-' | b'.' | b'_' | b'~'
                // Reserved: gen-delims then sub-delims (§2.2), which are
                // structural and must reach the reader as themselves.
                | b':' | b'/' | b'?' | b'#' | b'[' | b']' | b'@'
                | b'!' | b'$' | b'&' | b'\'' | b'(' | b')'
                | b'*' | b'+' | b',' | b';' | b'='
                // Already-encoded escapes stay escaped exactly once.
                | b'%'
            );
        if keep {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    literal(&encoded)
}

thread_local! {
    /// Non-finite coordinates written as zero since the tally was last taken.
    ///
    /// A thread-local rather than a global, because two exports running at once
    /// are two different documents and a shared counter would attribute one's
    /// fault to the other. An export walks its scenes on one thread, so this is
    /// exactly the right scope.
    ///
    /// It exists because [`number`] cannot report: it is called from a dozen
    /// places that have no diagnostics to push onto, and writing `0` for a `NaN`
    /// keeps the file readable, which is right. What was wrong was doing it
    /// *silently* — a coordinate that arrived as a `NaN` puts geometry at the
    /// origin and nothing anywhere said why (§34).
    static NON_FINITE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many non-finite numbers have been written as zero, resetting the count.
///
/// Called once at the start of an export to clear whatever a previous one left,
/// and once at the end to ask.
pub(crate) fn take_non_finite() -> usize {
    NON_FINITE.with(|count| count.replace(0))
}

/// Formats a number the way a content stream wants it.
///
/// Fixed to four decimals and stripped of trailing zeros. PDF has no exponent
/// notation, so Rust's default float formatting produces `1e-7` for a small
/// coordinate and a reader rejects the whole stream. Four decimals is a
/// thousandth of a point at the sizes a slide uses, which is far below the
/// resolution of anything that will ever display it.
///
/// A non-finite value becomes `0` and is counted: see [`NON_FINITE`].
pub(crate) fn number(value: f64) -> String {
    if !value.is_finite() {
        NON_FINITE.with(|count| count.set(count.get().saturating_add(1)));
        return "0".into();
    }
    let mut text = format!("{value:.4}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if text == "-0" { "0".into() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_formats_the_way_a_pdf_names_one() {
        let mut writer = Writer::new();
        let first = writer.add("<< >>");
        assert_eq!(first.to_string(), "1 0 R");
    }

    /// Finds a byte string, returning where it starts.
    fn find(haystack: &[u8], needle: &str) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle.as_bytes())
    }

    #[test]
    fn the_cross_reference_table_points_at_every_object() {
        // The one thing a reader needs before it can read anything else. An
        // offset that is wrong by a byte makes the file unopenable, and nothing
        // else in the writer would notice.
        //
        // Checked on bytes rather than on a string: the header carries a binary
        // comment that is deliberately not valid UTF-8, and a lossy conversion
        // would move every offset after it.
        let mut writer = Writer::new();
        let catalogue = writer.add("<< /Type /Catalog >>");
        let bytes = writer.finish(catalogue, None);

        let table = find(&bytes, "xref\n").expect("an xref table");
        let text = String::from_utf8_lossy(&bytes[table..]).into_owned();
        // Lines: `xref`, the subsection header, the free object, then object 1.
        let entry: usize = text
            .lines()
            .nth(3)
            .expect("one entry")
            .split_whitespace()
            .next()
            .expect("an offset")
            .parse()
            .expect("a number");
        assert_eq!(find(&bytes[entry..], "1 0 obj"), Some(0), "the offset must land on the object");
    }

    #[test]
    fn a_forward_reference_can_be_reserved_and_filled() {
        // A page names its content stream, which cannot exist yet.
        let mut writer = Writer::new();
        let content = writer.reserve();
        let page = writer.add(format!("<< /Type /Page /Contents {content} >>"));
        writer.fill(content, "<< /Length 0 >>\nstream\n\nendstream");
        let text = String::from_utf8_lossy(&writer.finish(page, None)).into_owned();
        assert!(text.contains("/Contents 1 0 R"));
    }

    #[test]
    #[should_panic(expected = "reserved and never filled")]
    fn an_unfilled_reservation_is_a_panic_rather_than_a_broken_file() {
        // It produces a file no reader will open, and the mistake is the
        // caller's. Failing here is the only useful thing to do.
        let mut writer = Writer::new();
        let dangling = writer.reserve();
        let catalogue = writer.add("<< /Type /Catalog >>");
        let _ = dangling;
        let _ = writer.finish(catalogue, None);
    }

    #[test]
    fn a_large_stream_is_deflated_and_says_so() {
        let mut writer = Writer::new();
        let data = vec![b'x'; 4096];
        writer.add_stream("/Type /Test", &data);
        let catalogue = writer.add("<< /Type /Catalog >>");
        let bytes = writer.finish(catalogue, None);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Filter /FlateDecode"));
        assert!(bytes.len() < 1024, "4 KB of one byte should compress hard: {}", bytes.len());
    }

    #[test]
    fn a_small_stream_is_left_alone() {
        // Below a few dozen bytes the zlib header costs more than it saves, and
        // an uncompressed stream can be read in a text editor.
        let mut writer = Writer::new();
        writer.add_stream("", b"1 0 0 1 0 0 cm");
        let catalogue = writer.add("<< /Type /Catalog >>");
        let text = String::from_utf8_lossy(&writer.finish(catalogue, None)).into_owned();
        assert!(!text.contains("FlateDecode"));
        assert!(text.contains("1 0 0 1 0 0 cm"));
    }

    #[test]
    fn numbers_never_come_out_in_exponent_notation() {
        // PDF has none, and a reader rejects the whole stream when it meets
        // one. A small coordinate is exactly how it would happen.
        assert_eq!(number(0.0000001), "0");
        assert_eq!(number(1e12), "1000000000000");
        assert_eq!(number(1.5), "1.5");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(2.0), "2");
        assert!(!number(f64::NAN).contains("NaN"));
    }

    #[test]
    fn a_non_finite_number_is_written_as_zero_and_counted() {
        // Writing `0` keeps the file readable, which is right; doing it in
        // silence is what was wrong. The count is how an export gets to say so.
        let _ = take_non_finite();
        assert_eq!(number(1.5), "1.5");
        assert_eq!(take_non_finite(), 0, "an ordinary number counts for nothing");
        assert_eq!(number(f64::NAN), "0");
        assert_eq!(number(f64::INFINITY), "0");
        assert_eq!(number(f64::NEG_INFINITY), "0");
        assert_eq!(take_non_finite(), 3);
        assert_eq!(take_non_finite(), 0, "and taking it clears it");
    }

    #[test]
    fn a_string_that_is_not_ascii_is_written_as_utf16() {
        // The bug: these were written as raw UTF-8 inside the parentheses, and
        // a reader that believed the file — correctly — read PDFDocEncoding and
        // produced two characters where there was one.
        assert_eq!(literal("caf\u{e9}"), "<FEFF00630061006600E9>");
        assert!(literal("\u{4e2d}").starts_with("<FEFF"), "a byte-order mark leads");
        assert_eq!(literal("\u{4e2d}"), "<FEFF4E2D>");
        // Outside the basic plane, so a surrogate pair.
        assert_eq!(literal("\u{1D400}"), "<FEFFD835DC00>");
        // And ASCII keeps the readable form, which is nearly everything.
        assert_eq!(literal("plain (text)"), r"(plain \(text\))");
    }

    #[test]
    fn a_literal_string_escapes_what_would_unbalance_it() {
        assert_eq!(literal("plain"), "(plain)");
        assert_eq!(literal("a(b)c"), r"(a\(b\)c)");
        assert_eq!(literal(r"back\slash"), r"(back\\slash)");
    }

    #[test]
    fn a_literal_string_escapes_the_end_of_line_characters() {
        // Clause 7.3.4.2: a bare CR, or a bare CRLF, inside a literal *is* a
        // single LF as far as a reader is concerned. Left raw, the string that
        // comes back out is quietly not the one that went in.
        assert_eq!(literal("a\r\nb"), r"(a\r\nb)");
        assert_eq!(literal("a\tb"), r"(a\tb)");
    }

    #[test]
    fn a_uri_percent_encodes_what_is_not_ascii() {
        // A reader handed raw UTF-8 bytes in a `/URI` guesses at the encoding,
        // and a link to a page with an accent in its path is where that shows.
        assert_eq!(uri("https://example.org/caf\u{e9}"), "(https://example.org/caf%C3%A9)");
        // Two bytes for the character, four for the escape: the encoding is of
        // the UTF-8, not of the code point.
        assert!(uri("https://example.org/\u{4e2d}").contains("%E4%B8%AD"));
    }

    #[test]
    fn a_uri_percent_encodes_a_line_break_rather_than_carrying_it() {
        // A URL pasted out of an email arrives with the break still in it. A
        // literal cannot hold one faithfully (see above) and a URI may not
        // contain one at all, so it is encoded rather than escaped away.
        let written = uri("https://example.org/a\r\nb");
        assert_eq!(written, "(https://example.org/a%0D%0Ab)");
        assert!(!written.contains('\n'), "no raw break survives: {written}");
    }

    #[test]
    fn a_uri_leaves_the_structure_and_existing_escapes_alone() {
        // Encoding `%` again would turn `%20` into a literal percent sign
        // followed by `20`, which is a different address; encoding `/` or `?`
        // would dismantle the URL entirely.
        assert_eq!(
            uri("https://example.org/a%20b?q=1&r=2#frag"),
            "(https://example.org/a%20b?q=1&r=2#frag)"
        );
        // A space is not structure, and is the other thing a pasted URL has.
        assert_eq!(uri("https://example.org/a b"), "(https://example.org/a%20b)");
        // Parentheses are legal in a URL and still have to be escaped for the
        // literal, or the string ends early.
        assert_eq!(uri("https://example.org/a(b)"), r"(https://example.org/a\(b\))");
    }
}
