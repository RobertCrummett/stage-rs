//! The XML parser against the SVG this repository actually contains.
//!
//! Synthetic documents prove the parser handles what it was written for. Real
//! ones prove it handles what an illustrator exports, which is where the
//! declarations, doctypes, namespace prefixes and megabyte-long attribute
//! values live.
//!
//! These looked for `examples/{ergodic,radiometric}/Figures`, which ADR-0017
//! removed, and so skipped — printing "skipped" and passing, which looks
//! exactly like passing. They now name the directories that exist, and the
//! tests that only described a retired deck's figures (a four-wedge pie chart,
//! an RGB triangle, a ternary arrow) are gone rather than rewritten against
//! files nobody has: a test of an asset that is not here is not a test.

use std::path::{Path, PathBuf};

/// Every SVG committed to this repository.
fn assets() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = Vec::new();
    for place in ["examples/assets", "tests/fixtures"] {
        let dir = root.join(place);
        let entries = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{} should be readable: {e}", dir.display()));
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
                out.push(path);
            }
        }
    }
    out.sort();
    // Counted rather than merely walked: a directory that moves again must
    // fail here rather than turn this into a test that reads nothing.
    assert!(!out.is_empty(), "no SVG assets found; has a directory moved?");
    out
}

#[test]
fn every_asset_parses() {
    let files = assets();
    for path in &files {
        let source =
            std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let root =
            stage_svg::parse_xml(&source).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(root.name, "svg", "{} is not an SVG", path.display());
    }
}

#[test]
fn the_tiger_has_the_shape_it_looks_like() {
    // One long path and nothing else. Asserted because "it parsed" says
    // nothing about whether it parsed *correctly*, and this figure's `d` is
    // twenty-three kilobytes of the run-together number forms that a parser
    // written against small examples gets wrong.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/tiger.svg");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let root = stage_svg::parse_xml(&source).expect("parses");

    assert_eq!(root.attribute("width"), Some("500"));
    assert_eq!(root.attribute("height"), Some("500"));

    let paths: Vec<_> = root.descendants().into_iter().filter(|e| e.name == "path").collect();
    assert_eq!(paths.len(), 1, "one path");
    let d = paths[0].attribute("d").expect("path data");
    assert!(d.starts_with('M'), "{}", &d[..8.min(d.len())]);
    assert!(d.len() > 20_000, "the whole attribute should survive: {} bytes", d.len());
    // No fill attribute at all, which in SVG means black — and on a black
    // page is the difference between visible and invisible.
    assert_eq!(paths[0].attribute("fill"), None);
}

#[test]
fn a_long_data_uri_survives_as_one_attribute_value() {
    // A figure that wraps a raster is a data URI tens of kilobytes long in a
    // single attribute. No committed asset has one since ADR-0017, so the
    // document is built here rather than read — the property under test is the
    // parser's, not the file's.
    let payload = "QUJDRA==".repeat(5_000);
    let source = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
              <image x="0" y="0" width="8" height="8"
                     xlink:href="data:image/png;base64,{payload}"/></svg>"##
    );
    let root = stage_svg::parse_xml(&source).expect("parses");
    let image =
        root.descendants().into_iter().find(|e| e.name == "image").expect("an embedded image");
    let href = image.attribute("xlink:href").expect("a data uri");
    assert!(href.starts_with("data:image/png;base64,"), "{}", &href[..40.min(href.len())]);
    assert_eq!(href.len(), "data:image/png;base64,".len() + payload.len());
}

#[test]
fn deeply_nested_clip_paths_parse() {
    // The fixture nests clipPaths five deep. The depth cap must be well clear
    // of anything real, and five is what the deepest figure this project has
    // met actually used.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/nested-clips.svg");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let root = stage_svg::parse_xml(&source).expect("parses");
    let clips = root.descendants().into_iter().filter(|e| e.name == "clipPath").count();
    assert!(clips > 0, "expected clip paths");
    // And they are findable by the id a `clip-path="url(#...)"` names.
    let referenced = root
        .descendants()
        .into_iter()
        .filter_map(|e| e.attribute("clip-path"))
        .filter_map(|v| v.strip_prefix("url(#").and_then(|v| v.strip_suffix(')')))
        .map(str::to_string)
        .collect::<Vec<_>>();
    for id in referenced {
        assert!(root.by_id(&id).is_some(), "`url(#{id})` names nothing");
    }
}

/// Every shape in a document, depth first.
fn shapes(group: &stage_svg::Group) -> Vec<&stage_svg::Shape> {
    let mut out = Vec::new();
    let mut stack: Vec<&stage_svg::Node> = group.children.iter().rev().collect();
    while let Some(node) = stack.pop() {
        match node {
            stage_svg::Node::Shape(shape) => out.push(shape),
            stage_svg::Node::Group(inner) => stack.extend(inner.children.iter().rev()),
            stage_svg::Node::Image(_) => {}
        }
    }
    out
}

/// Every embedded image in a document.
fn images(group: &stage_svg::Group) -> Vec<&stage_svg::Image> {
    let mut out = Vec::new();
    let mut stack: Vec<&stage_svg::Node> = group.children.iter().rev().collect();
    while let Some(node) = stack.pop() {
        match node {
            stage_svg::Node::Image(image) => out.push(image),
            stage_svg::Node::Group(inner) => stack.extend(inner.children.iter().rev()),
            stage_svg::Node::Shape(_) => {}
        }
    }
    out
}

fn read(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_tiger_becomes_one_shape_with_the_right_paint() {
    let source = read("tiger.svg");
    let parsed = stage_svg::parse(&source).expect("parses");
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

    let shapes = shapes(&parsed.document.root);
    assert_eq!(shapes.len(), 1, "one path");

    // No `fill` attribute, which in SVG is black — and on a black page, black
    // and transparent look the same until the figure moves.
    let fill = shapes[0].fill.expect("the path is filled");
    assert_eq!(fill.color.to_rgba8()[..3], [0, 0, 0]);
    assert!(shapes[0].stroke.is_none(), "SVG's initial stroke is none");
    assert!(!shapes[0].path.is_empty(), "the 23 kB of path data should reach the geometry");

    assert!((parsed.document.size.width.to_pt() - 500.0).abs() < 1e-9);
    assert!((parsed.document.size.height.to_pt() - 500.0).abs() < 1e-9);
}

#[test]
fn a_data_uri_image_is_decoded_rather_than_left_as_text() {
    // The point of the data-uri decoder. Built here rather than read: no
    // committed asset embeds a raster since ADR-0017, and what is under test is
    // the decoder, not a particular figure.
    //
    // A one-pixel PNG, base64, so the assertion is on real decoded bytes.
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let source = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
              <image x="1" y="2" width="4" height="4"
                     xlink:href="data:image/png;base64,{png}"/></svg>"##
    );
    let parsed = stage_svg::parse(&source).expect("parses");
    let images = images(&parsed.document.root);
    assert_eq!(images.len(), 1, "{:?}", parsed.diagnostics);
    assert_eq!(&images[0].data[..8], b"\x89PNG\r\n\x1a\n", "should be a PNG signature");
    // Placed at the rectangle the file declares, not at the origin.
    assert!((images[0].rect.min.x.to_pt() - 1.0).abs() < 1e-9);
    assert!((images[0].rect.width().to_pt() - 4.0).abs() < 1e-9);
}

#[test]
fn every_asset_yields_something_drawable() {
    let files = assets();
    for path in &files {
        let source = std::fs::read_to_string(path).expect("readable");
        let parsed =
            stage_svg::parse(&source).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let drawable = shapes(&parsed.document.root).len() + images(&parsed.document.root).len();
        assert!(drawable > 0, "{} produced nothing to draw", path.display());
    }
}
