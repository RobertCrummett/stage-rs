//! What a deck says about itself comes back out of the PDF exactly.
//!
//! `Deck::metadata` writes each entry twice: into the document information
//! dictionary, which `pypdf`'s `reader.metadata` reads, and into an XMP stream,
//! which `exiftool` and `reader.xmp_metadata` read. Both copies have to be the
//! text that went in, to the character, or an agent reconstructing a result
//! from the notes is working from something the author did not write.
//!
//! So the check goes through an **independent** reader, `pypdf`, the same way
//! `pdf.rs` goes through poppler: a test-only dependency that never appears in
//! the build, and a skip rather than a failure on a machine without it.

use std::path::{Path, PathBuf};
use std::process::Command;

use stage::prelude::*;
use stage_core::Color;

/// Where one test may write. Cleared on each run so a stale file cannot pass.
fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stage-pdf-metadata-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

/// A one-slide deck with nothing on it that needs a font.
fn deck() -> Deck {
    Deck::new().fill(Color::BLACK).slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(
            shape(inches(0.0), inches(0.0))
                .to(inches(4.0), inches(0.0))
                .to(inches(2.0), inches(3.0))
                .close()
                .fill(Color::rgb(144, 197, 251)),
        )
    ])
}

/// Exports a deck and returns the file's bytes.
fn export(deck: &Deck, path: &Path) -> Vec<u8> {
    let compiled = deck.compile();
    assert!(!compiled.is_empty(), "a shape needs no font, so this always compiles");
    let code =
        stage::driver::export_pdf(compiled, deck.state_count(), path.to_str().expect("utf-8"), 0);
    assert_eq!(code, 0, "the export reported a failure");
    std::fs::read(path).expect("the file that was just written")
}

/// A reproduction guide with everything in it that a PDF string or an XML text
/// node could get wrong: parentheses and backslashes, markup characters, both
/// kinds of line break, a tab, and characters outside ASCII and outside the
/// basic plane.
fn guide() -> String {
    let mut guide = String::from(
        "# Reproducing the radon results\r\n\r\n\
         1. Fetch the survey (Northern Territory Geological Survey, 2019) & the \\data\\ folder.\n\
         2. Run `fit(x) <- 2 > 1` \u{2014} see Weihermann et al. (2021), Fig. 3.\n\
         \tCaf\u{e9}, \u{4e2d}\u{6587}, \u{1D400}, (unbalanced ( paren, \\\\ two backslashes.\n\
         <![CDATA[ not markup ]]> &amp; is text, not an entity.\n",
    );
    // Tens of kilobytes, as a real guide would be.
    while guide.len() < 40_000 {
        guide.push_str("A line of the guide, repeated to make it long (and realistic).\n");
    }
    guide
}

/// The first interpreter that can import `pypdf`, if any.
///
/// Probed rather than assumed: `python3` is the name on a Mac, `python` on
/// Windows, and either may be there without the package.
fn pypdf() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|python| {
        Command::new(python)
            .args(["-I", "-c", "import pypdf"])
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

/// Asks `pypdf` whether both copies of each entry are what went in.
///
/// The expected text is handed over in files rather than on a command line,
/// read with universal newlines off so a carriage return survives the trip.
const CHECK: &str = r#"
import sys, pypdf
pdf, folder = sys.argv[1], sys.argv[2]
def want(name):
    with open(folder + "/" + name + ".txt", encoding="utf-8", newline="") as f:
        return f.read()
reader = pypdf.PdfReader(pdf)
info, xmp = reader.metadata, reader.xmp_metadata
title, author, guide = want("title"), want("author"), want("guide")
got = {
    "Info /Title": info.get("/Title"),
    "Info /Author": info.get("/Author"),
    "Info /Reproduction": info.get("/Reproduction"),
    "XMP dc:title": (xmp.dc_title or {}).get("x-default"),
    "XMP dc:creator": xmp.dc_creator,
    "XMP pdfx:Reproduction": xmp.custom_properties.get("Reproduction"),
}
expected = {
    "Info /Title": title,
    "Info /Author": author,
    "Info /Reproduction": guide,
    "XMP dc:title": title,
    "XMP dc:creator": [author],
    "XMP pdfx:Reproduction": guide,
}
wrong = [k for k in expected if got[k] != expected[k]]
for k in wrong:
    g, e = got[k], expected[k]
    at = next((i for i, (a, b) in enumerate(zip(str(g), str(e))) if a != b), None)
    print(f"{k}: got {ascii(g)[:200]}, wanted {ascii(e)[:200]}, first difference at {at}")
sys.exit(1 if wrong else 0)
"#;

#[test]
fn the_metadata_a_deck_sets_reads_back_exactly_from_both_places() {
    let (title, author, guide) = ("Radon (pitch) \u{2014} GMRC \u{2019}26", "R. Crummett", guide());
    let deck = deck()
        .metadata("Title", title)
        .metadata("Author", author)
        .metadata("Reproduction", guide.as_str());
    let dir = workspace("round-trip");
    let pdf = dir.join("deck.pdf");
    let bytes = export(&deck, &pdf);
    let text = String::from_utf8_lossy(&bytes);

    // What can be said without a reader: the trailer names the dictionary, the
    // catalogue names the stream, and the stream holds the guide as XML text.
    assert!(text.contains("/Info "), "the trailer names the information dictionary");
    assert!(text.contains("/Metadata "), "the catalogue names the XMP stream");
    assert!(text.contains("/Type /Metadata /Subtype /XML"));
    let escaped = guide
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#xD;");
    assert!(
        text.contains(&format!("<pdfx:Reproduction>{escaped}</pdfx:Reproduction>")),
        "the XMP holds the guide, escaped and nothing else"
    );

    let Some(python) = pypdf() else {
        stage_testkit::skip("pypdf is not available here");
        return;
    };
    for (name, value) in [("title", title), ("author", author), ("guide", guide.as_str())] {
        std::fs::write(dir.join(format!("{name}.txt")), value).expect("a scratch file");
    }
    let output = Command::new(python)
        .args(["-I", "-c", CHECK])
        .arg(&pdf)
        .arg(&dir)
        .output()
        .expect("an interpreter that just imported pypdf");
    assert!(
        output.status.success(),
        "pypdf did not read back what the deck set:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_deck_that_sets_no_metadata_writes_none() {
    // The file every export wrote before a deck could describe itself: no
    // information dictionary, no XMP, and the trailer as it always was.
    let dir = workspace("none");
    let bytes = export(&deck(), &dir.join("deck.pdf"));
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("/Info") && !text.contains("/Metadata"), "nothing was asked for");
    let trailer = &text[text.find("trailer\n").expect("a trailer")..];
    let line = trailer.lines().nth(1).expect("the trailer dictionary");
    assert!(
        line.starts_with("<< /Size ") && line.split_whitespace().count() == 8,
        "only /Size and /Root: {line}"
    );
}
