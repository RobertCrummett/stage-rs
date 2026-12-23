//! A small XML parser.
//!
//! Enough XML to read the SVG the reference decks contain, and no more. XML is
//! a large specification and almost all of it — validation, DTD processing,
//! external entities, processing instructions with meaning — is irrelevant to a
//! drawing file and expensive to get wrong. What is here is what the assets
//! actually use, listed in `docs/architecture/imagery.md`.
//!
//! # A tree, not a stream
//!
//! SVG refers backwards: `clip-path="url(#a)"` names a `<clipPath id="a">` that
//! may appear anywhere, usually inside `<defs>` at the top but not necessarily.
//! Resolving that from a stream means buffering the parts that might be
//! referenced, which is a tree with extra steps.
//!
//! # Never panics, never recurses without a bound
//!
//! §34: a malformed presentation gets a diagnostic, not a crash. Every failure
//! here is a returned [`Error`] carrying the byte offset. Nesting is capped,
//! because a file consisting of eighty thousand `<g>` opens is a stack overflow
//! in any recursive parser and is exactly what a fuzzer finds first.

use std::collections::BTreeMap;

/// How deeply elements may nest.
///
/// The deepest nesting in the decks' assets is five (`TernaryArrow.svg`'s
/// clip paths). A thousand is far past anything an illustrator produces and far
/// short of a stack overflow.
pub const MAX_DEPTH: usize = 1000;

/// One element of the document.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Element {
    /// The tag name, with any namespace prefix removed.
    ///
    /// SVG files declare `xmlns="http://www.w3.org/2000/svg"` and then use bare
    /// names, but files exported from some tools qualify everything as
    /// `svg:path`. Since this parser reads nothing but SVG, the prefix carries
    /// no information worth the machinery to track it.
    pub name: String,
    /// Attributes, by name. Namespace prefixes are kept here: `xlink:href` is
    /// how an SVG file names an embedded image, and stripping the prefix would
    /// merge it with a plain `href`.
    pub attributes: BTreeMap<String, String>,
    /// Child elements, in order.
    pub children: Vec<Element>,
    /// Text directly inside this element, concatenated.
    ///
    /// SVG uses text only in `<text>`, and there only as a whole string, so
    /// there is nothing to gain from interleaving it with the children.
    pub text: String,
}

impl Element {
    /// An attribute's value.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    /// Every descendant element, depth first, including this one.
    ///
    /// Iterative: see the note about nesting at the top of the module.
    pub fn descendants(&self) -> Vec<&Element> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(element) = stack.pop() {
            out.push(element);
            stack.extend(element.children.iter().rev());
        }
        out
    }

    /// The first descendant with the given `id`.
    pub fn by_id(&self, id: &str) -> Option<&Element> {
        self.descendants().into_iter().find(|e| e.attribute("id") == Some(id))
    }
}

/// Why a document could not be parsed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error {
    /// What went wrong, phrased for the author of the file.
    pub message: String,
    /// Where, as a byte offset into the source.
    pub offset: usize,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for Error {}

/// Parses a document and returns its root element.
///
/// Re-exported as `parse_xml` so a caller using both this and the SVG parser
/// can tell them apart at the call site.
pub fn parse(source: &str) -> Result<Element, Error> {
    let bytes = source.as_bytes();
    // A UTF-8 byte-order mark is legal at the head of an XML document and
    // several exporters write one. It is not whitespace, so leaving it in place
    // makes the prologue see a character that starts no markup and rejects the
    // whole file. Skipped rather than trimmed from the source, so every offset
    // in a diagnostic still refers to the file as it is on disk.
    let at = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    Parser { bytes, at }.document()
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Parser<'a> {
    fn error<T>(&self, message: impl Into<String>) -> Result<T, Error> {
        Err(Error { message: message.into(), offset: self.at })
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.bytes[self.at..].starts_with(prefix.as_bytes())
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    /// Skips everything before the root element: the declaration, a doctype,
    /// comments and whitespace.
    ///
    /// The doctype is skipped rather than read. It exists in these files only
    /// because an exporter wrote it; nothing in it affects the drawing, and
    /// following its external subset would mean fetching a URL, which a
    /// presentation compiler has no business doing.
    fn prologue(&mut self) -> Result<(), Error> {
        loop {
            self.skip_whitespace();
            if self.starts_with("<?") {
                self.until("?>", "unterminated `<?...?>`")?;
            } else if self.starts_with("<!--") {
                self.until("-->", "unterminated comment")?;
            } else if self.starts_with("<!") {
                self.doctype()?;
            } else {
                return Ok(());
            }
        }
    }

    /// Skips a `<!DOCTYPE ...>`, including a bracketed internal subset.
    fn doctype(&mut self) -> Result<(), Error> {
        let start = self.at;
        self.at += 2;
        let mut depth = 0usize;
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => return Ok(()),
                _ => {}
            }
        }
        self.at = start;
        self.error("unterminated `<!DOCTYPE`")
    }

    /// Advances past the next occurrence of `terminator`.
    fn until(&mut self, terminator: &str, unterminated: &str) -> Result<(), Error> {
        let start = self.at;
        match find(&self.bytes[self.at..], terminator.as_bytes()) {
            Some(offset) => {
                self.at += offset + terminator.len();
                Ok(())
            }
            None => {
                self.at = start;
                self.error(unterminated)
            }
        }
    }

    fn document(&mut self) -> Result<Element, Error> {
        self.prologue()?;
        if self.peek() != Some(b'<') {
            return self.error("expected an element");
        }
        let root = self.element(0)?;
        // Trailing comments and whitespace are legal; anything else is not.
        self.prologue()?;
        if self.at < self.bytes.len() {
            return self.error("unexpected content after the root element");
        }
        Ok(root)
    }

    /// Parses one element, assuming `<` is next.
    fn element(&mut self, depth: usize) -> Result<Element, Error> {
        if depth >= MAX_DEPTH {
            return self.error(format!("elements nested deeper than {MAX_DEPTH}"));
        }
        self.at += 1; // `<`
        let name = self.name()?;
        let mut attributes = BTreeMap::new();

        loop {
            self.skip_whitespace();
            match self.peek() {
                Some(b'/') => {
                    self.at += 1;
                    if self.peek() != Some(b'>') {
                        return self.error("expected `>` after `/`");
                    }
                    self.at += 1;
                    return Ok(Element {
                        name: strip_prefix(&name),
                        attributes,
                        children: Vec::new(),
                        text: String::new(),
                    });
                }
                Some(b'>') => {
                    self.at += 1;
                    break;
                }
                Some(_) => {
                    let (key, value) = self.attribute()?;
                    // A repeated attribute is malformed XML. Keeping the first
                    // is arbitrary but predictable, and rejecting the file over
                    // it would cost the slide a figure for nothing.
                    attributes.entry(key).or_insert(value);
                }
                None => return self.error("unterminated element"),
            }
        }

        let (children, text) = self.content(&name, depth)?;
        Ok(Element { name: strip_prefix(&name), attributes, children, text })
    }

    /// Parses everything up to this element's closing tag.
    fn content(&mut self, name: &str, depth: usize) -> Result<(Vec<Element>, String), Error> {
        let mut children = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None => return self.error(format!("unclosed `<{name}>`")),
                Some(b'<') => {
                    if self.starts_with("</") {
                        self.at += 2;
                        let closing = self.name()?;
                        self.skip_whitespace();
                        if self.peek() != Some(b'>') {
                            return self.error("expected `>` closing a tag");
                        }
                        self.at += 1;
                        if closing != name {
                            return self.error(format!("`</{closing}>` closes `<{name}>`"));
                        }
                        return Ok((children, text));
                    }
                    if self.starts_with("<!--") {
                        self.until("-->", "unterminated comment")?;
                        continue;
                    }
                    if self.starts_with("<![CDATA[") {
                        let start = self.at + "<![CDATA[".len();
                        self.until("]]>", "unterminated CDATA")?;
                        let end = self.at - "]]>".len();
                        text.push_str(&String::from_utf8_lossy(&self.bytes[start..end]));
                        continue;
                    }
                    if self.starts_with("<?") {
                        self.until("?>", "unterminated `<?...?>`")?;
                        continue;
                    }
                    children.push(self.element(depth + 1)?);
                }
                Some(_) => {
                    let start = self.at;
                    while !matches!(self.peek(), None | Some(b'<')) {
                        self.at += 1;
                    }
                    let raw = String::from_utf8_lossy(&self.bytes[start..self.at]);
                    text.push_str(&unescape(&raw));
                }
            }
        }
    }

    fn name(&mut self) -> Result<String, Error> {
        let start = self.at;
        while matches!(
            self.peek(),
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b':')
        ) {
            self.at += 1;
        }
        if self.at == start {
            return self.error("expected a name");
        }
        Ok(String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned())
    }

    fn attribute(&mut self) -> Result<(String, String), Error> {
        let key = self.name()?;
        self.skip_whitespace();
        if self.peek() != Some(b'=') {
            return self.error(format!("expected `=` after `{key}`"));
        }
        self.at += 1;
        self.skip_whitespace();
        let quote = match self.peek() {
            Some(q @ (b'"' | b'\'')) => q,
            _ => return self.error(format!("`{key}` is not quoted")),
        };
        self.at += 1;
        let start = self.at;
        while self.peek().is_some_and(|b| b != quote) {
            self.at += 1;
        }
        if self.peek().is_none() {
            return self.error(format!("unterminated value for `{key}`"));
        }
        let raw = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
        self.at += 1; // closing quote
        Ok((key, unescape(&raw)))
    }
}

/// Removes a namespace prefix from a tag name.
fn strip_prefix(name: &str) -> String {
    match name.split_once(':') {
        Some((_, local)) => local.to_string(),
        None => name.to_string(),
    }
}

/// Resolves the five predefined entities and numeric character references.
///
/// Anything else is left as written. An unknown entity in a drawing file is
/// almost always a literal ampersand an exporter failed to escape, and showing
/// it is more useful than refusing the file.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..end];
        match entity {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            numeric if numeric.starts_with('#') => {
                let (digits, radix) =
                    match numeric.strip_prefix("#x").or(numeric.strip_prefix("#X")) {
                        Some(hex) => (hex, 16),
                        None => (&numeric[1..], 10),
                    };
                match u32::from_str_radix(digits, radix).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => out.push_str(&after[..=end]),
                }
            }
            _ => out.push_str(&after[..=end]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The offset of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(source: &str) -> Element {
        parse(source).unwrap_or_else(|e| panic!("{source:?}: {e}"))
    }

    #[test]
    fn an_element_carries_its_name_and_attributes() {
        let e = root(r#"<svg width="720" height="720"></svg>"#);
        assert_eq!(e.name, "svg");
        assert_eq!(e.attribute("width"), Some("720"));
        assert_eq!(e.attribute("height"), Some("720"));
        assert_eq!(e.attribute("depth"), None);
    }

    #[test]
    fn a_self_closing_element_has_no_children() {
        let e = root(r#"<svg><rect x="0"/></svg>"#);
        assert_eq!(e.children.len(), 1);
        assert_eq!(e.children[0].name, "rect");
        assert!(e.children[0].children.is_empty());
    }

    #[test]
    fn the_prologue_is_skipped() {
        // Every file an illustrator exports begins with these, and none of it
        // affects the drawing.
        let e = root(
            "<?xml version=\"1.0\"?>\n\
             <!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://example/svg11.dtd\">\n\
             <!-- a comment -->\n\
             <svg/>",
        );
        assert_eq!(e.name, "svg");
    }

    #[test]
    fn a_byte_order_mark_is_skipped() {
        // Exporters write one, it is legal, and it is not whitespace — so
        // without this the whole figure is rejected for its first three bytes.
        let e = root("\u{FEFF}<svg width=\"10\"/>");
        assert_eq!(e.name, "svg");
        let e = root("\u{FEFF}<?xml version=\"1.0\"?><svg/>");
        assert_eq!(e.name, "svg");
    }

    #[test]
    fn a_doctype_with_an_internal_subset_is_skipped_whole() {
        // The `>` inside the brackets does not end the doctype.
        let e = root("<!DOCTYPE svg [ <!ENTITY x \"y\"> ]><svg/>");
        assert_eq!(e.name, "svg");
    }

    #[test]
    fn namespace_prefixes_are_stripped_from_names_and_kept_on_attributes() {
        // `svg:path` and `path` are the same element. `xlink:href` and `href`
        // are not the same attribute: the first is how an image is embedded.
        let e = root(r#"<svg:svg><svg:image xlink:href="data:x"/></svg:svg>"#);
        assert_eq!(e.name, "svg");
        assert_eq!(e.children[0].name, "image");
        assert_eq!(e.children[0].attribute("xlink:href"), Some("data:x"));
    }

    #[test]
    fn both_quote_styles_work() {
        let e = root("<svg a='1' b=\"2\"/>");
        assert_eq!(e.attribute("a"), Some("1"));
        assert_eq!(e.attribute("b"), Some("2"));
    }

    #[test]
    fn entities_are_resolved() {
        let e = root(r#"<svg title="a &lt; b &amp; c &#65; &#x42;">t &gt; u</svg>"#);
        assert_eq!(e.attribute("title"), Some("a < b & c A B"));
        assert_eq!(e.text, "t > u");
    }

    #[test]
    fn an_unknown_entity_is_left_as_written() {
        // Nearly always an unescaped ampersand. Showing it beats refusing the
        // file over it.
        let e = root(r#"<svg a="x &nosuch; y"/>"#);
        assert_eq!(e.attribute("a"), Some("x &nosuch; y"));
    }

    #[test]
    fn cdata_is_text() {
        let e = root("<svg><![CDATA[a < b]]></svg>");
        assert_eq!(e.text, "a < b");
    }

    #[test]
    fn descendants_are_depth_first_and_include_the_root() {
        let e = root("<a><b><c/></b><d/></a>");
        let names: Vec<&str> = e.descendants().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c", "d"]);
    }

    #[test]
    fn an_element_can_be_found_by_id() {
        let e = root(r#"<svg><defs><clipPath id="c"><rect/></clipPath></defs></svg>"#);
        assert_eq!(e.by_id("c").map(|e| e.name.as_str()), Some("clipPath"));
        assert!(e.by_id("nosuch").is_none());
    }

    #[test]
    fn a_mismatched_closing_tag_is_reported_with_both_names() {
        // The most common hand-edit mistake, and the message has to say which
        // two tags disagree or it is no help at all.
        let e = parse("<svg><g></svg></g>").expect_err("should not parse");
        assert!(e.message.contains("</svg>") && e.message.contains("<g>"), "{e}");
    }

    #[test]
    fn every_truncation_is_an_error_rather_than_a_panic() {
        // §34. Each prefix of a real file must produce a diagnostic, not a
        // crash; truncated downloads and half-written files are ordinary.
        let full = r#"<?xml version="1.0"?><svg width="1"><g><path d="M0 0"/></g></svg>"#;
        for end in 0..full.len() {
            let _ = parse(&full[..end]);
        }
    }

    #[test]
    fn nesting_is_bounded() {
        // A stack overflow is not a diagnostic. Deep nesting is what a fuzzer
        // finds first and what a corrupt file looks like.
        let deep = "<g>".repeat(MAX_DEPTH + 10);
        let e = parse(&deep).expect_err("should not parse");
        assert!(e.message.contains("nested"), "{e}");
    }

    #[test]
    fn hostile_input_never_panics() {
        for source in [
            "",
            "<",
            "<>",
            "</>",
            "<a",
            "<a ",
            "<a b",
            "<a b=",
            "<a b='",
            "<a/",
            "<!",
            "<!--",
            "<?",
            "<![CDATA[",
            "&",
            "<a>&</a>",
            "<a>&#;</a>",
            "<a>&#xZZ;</a>",
            "<::>",
            "<a a='1' a='2'/>",
        ] {
            let _ = parse(source);
        }
    }

    #[test]
    fn a_repeated_attribute_keeps_the_first() {
        let e = root("<svg a='1' a='2'/>");
        assert_eq!(e.attribute("a"), Some("1"));
    }
}
