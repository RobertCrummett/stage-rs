//! What a deck would need on another machine (§28, §57).

use stage_core::{Abs, Color};
use stage_doc::{Content, Item, Page, TextStyle};
use stage_runtime::{Compiled, FontRequest, package};

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            font: Some("Arial".into()),
            ..TextStyle::default()
        },
    }
}

/// A slide holding one raster figure and one vector one.
///
/// The two named files must be *here*, not merely probed for: this test asked
/// for figures from a reference deck that has since been removed (ADR-0017),
/// so it skipped on every run while reporting green — which is the failure
/// `stage_testkit::figure` was written to warn about, arriving by the
/// other door. The assets it draws on now are committed, so an assertion is
/// honest where a skip was not.
fn deck() -> Compiled {
    for name in ["mark.png", "tiger.svg"] {
        let path = root().join(name);
        assert!(path.is_file(), "{} is missing; has an asset been renamed?", path.display());
    }
    let body = Content::from(vec![
        Item::Image {
            path: "mark.png".into(),
            width: Some(Abs::inches(4.0).into()),
            height: None,
            plane: None,
        },
        Item::Image {
            path: "tiger.svg".into(),
            width: Some(Abs::inches(4.0).into()),
            height: None,
            plane: None,
        },
    ]);
    Compiled::compile_content(&body, page(), &root(), &FontRequest::default())
}

#[test]
fn a_manifest_carries_both_kinds_of_figure() {
    let deck = deck();
    let manifest = package::manifest(&deck);
    let names: Vec<String> =
        manifest.assets.iter().map(|item| item.to.display().to_string()).collect();
    assert!(
        names.iter().any(|n| n.ends_with("mark.png")),
        "the raster figure is missing: {names:?}"
    );
    // A vector figure is *parsed* rather than registered as a texture, so
    // nothing in the resource registry knows it exists. The first version of
    // this left every SVG behind.
    assert!(
        names.iter().any(|n| n.ends_with("tiger.svg")),
        "the vector figure is missing: {names:?}"
    );
    assert!(manifest.missing.is_empty(), "nothing should be missing: {:?}", manifest.missing);
    assert!(manifest.size() > 0);
}

#[test]
fn a_font_installed_on_this_machine_does_not_travel() {
    let deck = deck();
    let manifest = package::manifest(&deck);

    // `fsType` says whether a font may be embedded in a *document*. Copying the
    // file next to an executable is redistribution, which is a different
    // permission — and Arial's fsType permits editable embedding, so a check
    // that read the bit concluded Arial could travel. It cannot.
    for item in &manifest.fonts {
        let name = item.from.display().to_string().to_ascii_lowercase();
        assert!(
            !name.contains("windows"),
            "a font from the system directory must not be copied: {}",
            item.from.display()
        );
    }
    assert!(
        manifest.withheld.iter().any(|w| w.family.eq_ignore_ascii_case("Arial")),
        "Arial has to be reported as something the other machine must supply: {:?}",
        manifest.withheld
    );
}

#[test]
fn a_family_is_reported_once_however_many_cuts_it_has() {
    let deck = deck();
    let manifest = package::manifest(&deck);
    let mut families: Vec<&str> = manifest.withheld.iter().map(|w| w.family.as_str()).collect();
    let before = families.len();
    families.sort_unstable();
    families.dedup();
    assert_eq!(before, families.len(), "a family was reported more than once: {families:?}");
    // And each carries the files behind it, since a presenter installing one
    // may want to know which cuts were in use.
    assert!(manifest.withheld.iter().all(|w| !w.files.is_empty()));
}

#[test]
fn the_note_says_what_to_do_next() {
    let deck = deck();
    let manifest = package::manifest(&deck);
    let note = package::note("A Talk", "talk.exe", &manifest);
    assert!(note.contains("A Talk"));
    assert!(note.contains("talk.exe"), "the note must name the thing to run");
    assert!(
        note.contains("Arial"),
        "a typeface that has to be installed must be named where a person will see it"
    );
}
