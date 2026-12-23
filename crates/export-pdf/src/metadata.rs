//! What the file says about itself: the document information dictionary and
//! the XMP metadata stream (ISO 32000-1, clauses 14.3.3 and 14.3.2).
//!
//! A deck can carry text for whoever opens the file with a tool rather than a
//! viewer: a title and an author, or pages of notes on how its results were
//! made. None of it is on a page. It is written twice, the same text in both
//! places, because readers disagree about where to look: `pypdf`'s
//! `reader.metadata` reads the dictionary, `exiftool` and Acrobat prefer XMP.
//!
//! Four keys are the standard ones, spelt as the dictionary spells them, and
//! go to the XMP properties that mean the same: `Title` (`dc:title`), `Author`
//! (`dc:creator`), `Subject` (`dc:description`) and `Keywords`
//! (`pdf:Keywords`). Every other key is written into the dictionary under its
//! own name and into XMP in the `pdfx` namespace, which is where Acrobat puts
//! a document's custom properties and where `pypdf`'s `custom_properties`
//! finds them.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::object::{Ref, Writer, literal};

/// The objects written: the dictionary the trailer names, and the stream the
/// catalogue names.
pub(crate) struct Written {
    pub(crate) info: Ref,
    pub(crate) xmp: Ref,
}

/// The XMP namespaces the standard keys and the custom ones are written in.
const NAMESPACES: &str = "xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
                          xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
                          xmlns:pdfx=\"http://ns.adobe.com/pdfx/1.3/\"";

/// Writes the entries, or nothing when there are none.
///
/// Nothing at all, rather than an empty dictionary: a deck that sets no
/// metadata exports the file it exported before there was any to set.
///
/// A key that cannot be both a PDF name and an XML element name is left out,
/// and so is one the dictionary reserves for something other than text. Each
/// is a sentence in `problems` rather than a file a reader rejects.
pub(crate) fn write(
    writer: &mut Writer,
    entries: &BTreeMap<String, String>,
    problems: &mut Vec<String>,
) -> Option<Written> {
    let mut info = String::from("<<");
    let mut properties = String::new();
    let mut any = false;
    for (key, value) in entries {
        if !is_name(key) {
            problems.push(format!(
                "the metadata key `{key}` was left out of the PDF: a key is ASCII letters, \
                 digits, `-` and `_`, starting with a letter"
            ));
            continue;
        }
        if matches!(key.as_str(), "CreationDate" | "ModDate" | "Trapped") {
            problems.push(format!(
                "the metadata key `{key}` was left out of the PDF: the document information \
                 dictionary keeps it for a date or a name, not text"
            ));
            continue;
        }
        any = true;
        let _ = write!(info, " /{key} {}", literal(value));
        let (text, lost) = xml_text(value);
        if lost {
            problems.push(format!(
                "the metadata `{key}` holds control characters XML cannot carry: the PDF's \
                 information dictionary has them, its XMP copy leaves them out"
            ));
        }
        properties.push_str(&match key.as_str() {
            "Title" => alternative("dc:title", &text),
            "Subject" => alternative("dc:description", &text),
            "Author" => {
                format!("<dc:creator><rdf:Seq><rdf:li>{text}</rdf:li></rdf:Seq></dc:creator>\n")
            }
            "Keywords" => format!("<pdf:Keywords>{text}</pdf:Keywords>\n"),
            _ => format!("<pdfx:{key}>{text}</pdfx:{key}>\n"),
        });
    }
    if !any {
        return None;
    }
    info.push_str(" >>");

    // The packet wrapper is XMP's (Part 1, clause 7.3): `begin` holds a
    // byte-order mark, which in UTF-8 says only that this is UTF-8, and `id` is
    // the fixed string every packet carries so a scanner can find it.
    let packet = format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" {NAMESPACES}>\n\
         {properties}\
         </rdf:Description>\n\
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>"
    );
    let xmp = writer.add_plain_stream("/Type /Metadata /Subtype /XML", packet.as_bytes());
    let info = writer.add(info);
    Some(Written { info, xmp })
}

/// A language alternative with one entry, the default: how XMP holds a title
/// or a description that could be translated.
fn alternative(property: &str, text: &str) -> String {
    format!(
        "<{property}><rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt></{property}>\n"
    )
}

/// Whether a key is a PDF name and an XML element name, as written, with
/// nothing to escape in either.
fn is_name(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Text as XML element content, and whether anything had to be left out.
///
/// `&`, `<` and `>` are escaped. A carriage return is written as a character
/// reference, because XML 1.0 clause 2.11 has a parser turn a literal one into
/// a line feed and the text that came back would not be the text that went in.
/// The other C0 controls, and U+FFFE and U+FFFF, are not XML characters at all,
/// even as references (clause 2.2), so they are dropped and the caller told.
fn xml_text(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut lost = false;
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            '\t' | '\n' => out.push(c),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => lost = true,
            c => out.push(c),
        }
    }
    (out, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `entries` into a file of their own and returns its text.
    fn written(entries: &[(&str, &str)]) -> (Option<String>, Vec<String>) {
        let entries: BTreeMap<String, String> =
            entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut writer = Writer::new();
        let mut problems = Vec::new();
        let refs = write(&mut writer, &entries, &mut problems);
        let catalogue = writer.add("<< /Type /Catalog >>");
        let text = refs.map(|refs| {
            String::from_utf8_lossy(&writer.finish(catalogue, Some(refs.info))).into_owned()
        });
        (text, problems)
    }

    #[test]
    fn no_entries_write_nothing() {
        let mut writer = Writer::new();
        assert!(write(&mut writer, &BTreeMap::new(), &mut Vec::new()).is_none());
        let catalogue = writer.add("<< /Type /Catalog >>");
        let text = String::from_utf8_lossy(&writer.finish(catalogue, None)).into_owned();
        assert!(!text.contains("/Info") && !text.contains("/Metadata"), "{text}");
    }

    #[test]
    fn a_standard_key_goes_to_the_dictionary_and_the_property_that_means_it() {
        let (text, problems) = written(&[
            ("Title", "Radon"),
            ("Author", "R. C."),
            ("Subject", "s"),
            ("Keywords", "k"),
        ]);
        let text = text.expect("a file");
        assert!(problems.is_empty(), "{problems:?}");
        assert!(
            text.contains("/Author (R. C.) /Keywords (k) /Subject (s) /Title (Radon)"),
            "{text}"
        );
        assert!(text.contains("<rdf:li xml:lang=\"x-default\">Radon</rdf:li>"), "{text}");
        assert!(
            text.contains("<dc:creator><rdf:Seq><rdf:li>R. C.</rdf:li></rdf:Seq></dc:creator>")
        );
        assert!(text.contains("<dc:description><rdf:Alt>"));
        assert!(text.contains("<pdf:Keywords>k</pdf:Keywords>"));
        assert!(text.contains("/Info "), "the trailer names the dictionary");
    }

    #[test]
    fn a_custom_key_keeps_its_name_in_both() {
        let (text, _) = written(&[("Reproduction", "run it")]);
        let text = text.expect("a file");
        assert!(text.contains("/Reproduction (run it)"));
        assert!(text.contains("<pdfx:Reproduction>run it</pdfx:Reproduction>"));
    }

    #[test]
    fn the_xmp_is_unfiltered_and_wrapped_in_a_packet() {
        // Long enough that an ordinary stream would have been deflated.
        let long = "a reproduction guide, ".repeat(100);
        let (text, _) = written(&[("Guide", &long)]);
        let text = text.expect("a file");
        assert!(text.contains("/Type /Metadata /Subtype /XML /Length"));
        assert!(!text.contains("FlateDecode"), "a scanner cannot read through a filter");
        assert!(text.contains("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>"));
        assert!(text.contains("<?xpacket end=\"w\"?>\nendstream"));
    }

    #[test]
    fn xml_text_escapes_what_a_parser_would_read_as_markup_or_change() {
        assert_eq!(xml_text("a < b && c > d"), ("a &lt; b &amp;&amp; c &gt; d".into(), false));
        // A literal CR comes back from any parser as LF (XML 1.0 clause 2.11).
        assert_eq!(xml_text("a\r\nb\tc"), ("a&#xD;\nb\tc".into(), false));
        assert_eq!(xml_text("caf\u{e9} (x) \\"), ("caf\u{e9} (x) \\".into(), false));
        assert_eq!(xml_text("bell\u{7}"), ("bell".into(), true));
    }

    #[test]
    fn a_key_that_is_not_a_name_is_left_out_and_said() {
        let (text, problems) = written(&[("two words", "x"), ("1st", "x"), ("Good", "y")]);
        let text = text.expect("the good one is still written");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("`1st`") && problems[1].contains("`two words`"));
        assert!(!text.contains("two words") && text.contains("/Good (y)"));
    }

    #[test]
    fn a_key_the_dictionary_keeps_for_a_date_is_left_out_and_said() {
        let (text, problems) = written(&[("CreationDate", "yesterday")]);
        assert!(text.is_none(), "with nothing left, nothing is written");
        assert!(problems[0].contains("`CreationDate`"), "{problems:?}");
    }

    #[test]
    fn a_control_character_xml_cannot_carry_is_dropped_from_xmp_and_said() {
        let (text, problems) = written(&[("Note", "a\u{1}b")]);
        let text = text.expect("a file");
        assert!(text.contains("<pdfx:Note>ab</pdfx:Note>"));
        assert!(problems[0].contains("`Note`"), "{problems:?}");
    }
}
