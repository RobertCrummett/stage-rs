//! How a file becomes a figure, and what is said when it does not (§8, §9, §34).
//!
//! A figure is decided by **reading** it rather than by its extension, which is
//! right — an extension is a claim — and which puts the whole decision in one
//! sniff. What this file is about is the two ways that sniff used to be wrong in
//! silence: a byte-order mark, which is invisible to a person and a character to
//! `trim_start`, and a file in an encoding this cannot read at all.
//!
//! No fonts and no window: a vector figure is geometry, and geometry is what is
//! asserted.

use std::path::{Path, PathBuf};

use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::deck::{Compiled, FontRequest};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

/// The smallest thing that is unarguably an SVG: one square.
const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
<rect x="0" y="0" width="10" height="10" fill="#ff0000"/>
</svg>"##;

/// Writes some bytes into a directory of this test's own and returns it.
fn beside(name: &str, file: &str, bytes: &[u8]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("stage-figures-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("a directory");
    std::fs::write(root.join(file), bytes).expect("a file");
    root
}

fn compile(root: &Path, file: &str) -> Compiled {
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    Compiled::compile_content(
        &content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(image(file).width(inches(4.0)))
        ]
        .into_content(),
        page(),
        root,
        &request,
    )
}

/// How many pieces of geometry the deck drew.
///
/// A vector figure becomes shapes; a raster one becomes a single image node and
/// no shapes at all. So this is the question "was it read as a figure?" asked of
/// the thing that actually matters.
fn shapes(deck: &Compiled) -> usize {
    deck.slide(0).map_or(0, |scene| {
        scene
            .nodes()
            .iter()
            .filter(|node| matches!(node.kind, stage_scene::NodeKind::Shape(_)))
            .count()
    })
}

fn said(deck: &Compiled) -> String {
    deck.diagnostics.items().iter().map(|d| d.message.clone()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_vector_figure_becomes_geometry() {
    // The control, and it is what makes the next test mean anything: without it
    // a sniff that refused everything would look like a passing suite.
    let root = beside("plain", "square.svg", SQUARE.as_bytes());
    let deck = compile(&root, "square.svg");
    assert!(shapes(&deck) > 0, "the square was not drawn: {}", said(&deck));
    assert_eq!(said(&deck), "", "and nothing to complain about");
}

#[test]
fn a_byte_order_mark_does_not_stop_a_figure_being_one() {
    // U+FEFF is whitespace to a reader and a character to `trim_start`, which
    // does not remove it — so `<svg` was not the start of the string, the sniff
    // said "not a figure", and a perfectly good SVG was refused *before* the XML
    // reader that handles a mark ever saw the text. Several editors and
    // exporters write one, and the first thing an author sees is a blank slide.
    let mut bytes = "\u{feff}".as_bytes().to_vec();
    bytes.extend_from_slice(SQUARE.as_bytes());
    let root = beside("bom", "square.svg", &bytes);
    let deck = compile(&root, "square.svg");
    assert!(shapes(&deck) > 0, "a marked figure was refused: {}", said(&deck));
    assert_eq!(said(&deck), "");
}

#[test]
fn a_figure_in_an_encoding_this_cannot_read_says_so() {
    // UTF-16 cannot be parsed — the reader takes a `&str` — so this is about the
    // *diagnostic* rather than about drawing it. It was "cannot load", which is
    // true and says nothing an author can act on; naming the encoding turns it
    // into a ten-second fix.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in SQUARE.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let root = beside("utf16", "square.svg", &bytes);
    let deck = compile(&root, "square.svg");
    let said = said(&deck);
    assert!(said.contains("UTF-16"), "{said}");
    assert!(said.contains("square.svg"), "and name the file: {said}");
}

#[test]
fn a_file_that_is_neither_a_picture_nor_a_figure_says_which() {
    // Layout's own message is `cannot load`, which is right about what happened
    // and silent about why. The reader that refused it is the one that knows.
    let root = beside("nonsense", "square.svg", b"<html><body>not a figure</body></html>");
    let deck = compile(&root, "square.svg");
    let said = said(&deck);
    assert!(said.contains("not `<svg>`"), "{said}");
}
