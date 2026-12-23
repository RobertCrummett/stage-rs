//! Font discovery against the machine's real font directory.
//!
//! Discovery's unit tests use synthetic faces, which prove the rules do what
//! they say. They cannot prove the rules are the right ones, because the whole
//! difficulty is that real fonts describe themselves in ways a reasonable
//! reading of the specification does not predict. These tests scan the actual
//! directory.
//!
//! Skipped rather than failed on a machine without the fonts, for the reason
//! `real_fonts.rs` gives: the font set belongs to the operating system, not to
//! this repository.

use stage_text::Cut;
use stage_text::discover::Library;

/// Scans the system font directory, or `None` if there is not one.
fn system_library() -> Option<Library> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let directory = std::path::PathBuf::from(format!("{windir}\\Fonts"));
    if !directory.is_dir() {
        return None;
    }
    let library = Library::scan(&[directory]);
    if library.fonts().is_empty() { None } else { Some(library) }
}

macro_rules! library_or_skip {
    () => {
        match system_library() {
            Some(library) => library,
            None => {
                stage_testkit::skip("no system font directory");
                return;
            }
        }
    };
}

#[test]
fn asking_for_arial_does_not_get_arial_narrow() {
    // The bug this module's matching rule exists for. Arial Narrow Bold
    // declares family "Arial", typographic family "Arial" and subfamily
    // "Narrow Bold", so every family record says it is Arial and only the
    // subfamily says otherwise. On this machine it also sorts first, so a
    // first-match scan picks it.
    let library = library_or_skip!();
    let Some(found) = library.find("Arial", Cut::BOLD) else {
        stage_testkit::skip("no Arial installed");
        return;
    };
    let subfamily = found.file.subfamily.as_deref().unwrap_or("");
    if !found.exact {
        // `find` falls back to the nearest cut, so this machine has an Arial
        // but not a bold one — and the question this test asks is about which
        // *bold* face is chosen. Skipping is honest; asserting would fail on a
        // machine whose font set is merely different.
        stage_testkit::skip(format_args!("no bold Arial installed (got {subfamily:?})"));
        return;
    }
    assert!(
        !subfamily.to_ascii_lowercase().contains("narrow"),
        "asking for Arial got {} ({subfamily})",
        found.file.path.display()
    );
    assert!(
        !subfamily.to_ascii_lowercase().contains("black"),
        "asking for Arial got {} ({subfamily})",
        found.file.path.display()
    );
}

#[test]
fn a_qualified_face_is_still_reachable_by_its_own_name() {
    // The other half: excluding narrow faces from "Arial" must not make them
    // unreachable, or a deck that genuinely wants Arial Narrow cannot say so.
    let library = library_or_skip!();
    for want in ["Arial Narrow", "Arial Narrow Bold"] {
        let Some(found) = library.find(want, Cut::REGULAR) else {
            stage_testkit::skip(format_args!("{want} not installed"));
            continue;
        };
        let subfamily = found.file.subfamily.as_deref().unwrap_or("").to_ascii_lowercase();
        assert!(subfamily.contains("narrow"), "{want} resolved to {}", found.file.path.display());
    }
}

#[test]
fn every_face_is_registered_under_the_name_in_its_own_table() {
    // §6: filenames lie. `arialbd.ttf` is "Arial"; nothing should be filed
    // under a name derived from its path.
    let library = library_or_skip!();
    for font in library.fonts() {
        assert!(!font.family.is_empty(), "{} has an empty family", font.path.display());
        let stem =
            font.path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
        if stem == "arialbd" {
            assert_eq!(font.family, "Arial", "the filename must not become the family");
        }
    }
}

#[test]
fn the_scan_reports_how_long_it_took() {
    // Reading each file whole to learn its name took 2.2 seconds here, which
    // would be 2.2 seconds of every launch. Discovery reads the table directory
    // and seeks to the name table instead.
    //
    // This *measures* rather than asserts. A wall-clock bound here is a test of
    // the machine — how many fonts are installed, whether the file cache is
    // cold, what else is running — and 750 ms was already close enough to a
    // cold scan to fail for reasons that are not this crate's. §68 asks for
    // real measurements; the number to watch is printed, and the regression it
    // guards against would be visible as seconds rather than milliseconds.
    let start = std::time::Instant::now();
    let library = library_or_skip!();
    let elapsed = start.elapsed();
    eprintln!(
        "scanned {} faces in {} ms ({:.2} ms each)",
        library.fonts().len(),
        elapsed.as_millis(),
        elapsed.as_secs_f64() * 1000.0 / library.fonts().len().max(1) as f64
    );
}

#[test]
fn every_face_of_a_collection_is_found() {
    // Windows ships Yu Gothic, Nirmala, BIZ UD Gothic and others as .ttc
    // collections. Skipping them cost 96 faces and 47 families here, which is
    // most of this machine's CJK and Indic coverage.
    let library = library_or_skip!();
    let collections: Vec<_> = library.fonts().iter().filter(|f| is_collection(&f.path)).collect();
    if collections.is_empty() {
        stage_testkit::skip("no font collections installed");
        return;
    }
    // A collection contributing exactly one face would mean only face 0 was
    // read, which is the bug this replaced.
    let multi = collections.iter().any(|f| f.index > 0);
    assert!(multi, "no collection contributed a face past index 0");

    for face in collections.iter().take(4) {
        let loaded = library
            .load(&face.family, face.cut)
            .unwrap_or_else(|e| panic!("{} should load: {e}", face.path.display()));
        let parsed = loaded.parse();
        assert!(parsed.is_ok(), "{} face {} did not parse", face.path.display(), face.index);
    }
}

#[test]
fn a_collections_faces_are_not_all_the_same_face() {
    // Reading the header at offset 0 for every index would register the same
    // face repeatedly under different indices and look like success.
    let library = library_or_skip!();
    let Some(path) = library.fonts().iter().find(|f| is_collection(&f.path)).map(|f| &f.path)
    else {
        stage_testkit::skip("no font collections installed");
        return;
    };
    let faces: Vec<_> = library.fonts().iter().filter(|f| &f.path == path).collect();
    if faces.len() < 2 {
        stage_testkit::skip(format_args!("{} holds one face", path.display()));
        return;
    }
    let distinct: std::collections::BTreeSet<_> =
        faces.iter().map(|f| (f.family.as_str(), f.subfamily.as_deref())).collect();
    assert!(
        distinct.len() > 1,
        "{} reported {} faces that are all {:?}",
        path.display(),
        faces.len(),
        distinct
    );
}

#[test]
fn nothing_windows_ships_is_skipped() {
    // Before collections were supported this was 29 files. A file that is
    // skipped is coverage the author does not know they lost.
    //
    // The assertion is on the fonts Windows ships, not on everything in the
    // directory: a third-party font with no `name` table at all is a defect in
    // that font, and failing over it makes this test report which fonts the
    // developer happens to have installed. The rest are counted and named, so
    // a regression that started skipping real files is still visible.
    let library = library_or_skip!();
    let shipped = [
        "arial.ttf",
        "arialbd.ttf",
        "ariali.ttf",
        "times.ttf",
        "timesbd.ttf",
        "segoeui.ttf",
        "seguiemj.ttf",
        "cour.ttf",
    ];
    for skipped in library.skipped() {
        eprintln!("skipped {}: {}", skipped.path.display(), skipped.reason);
        let name = skipped
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(
            !shipped.contains(&name.as_str()),
            "{} is a font Windows ships and it was skipped: {}",
            skipped.path.display(),
            skipped.reason
        );
    }
    eprintln!(
        "{} of {} files skipped, none of them Windows-shipped",
        library.skipped().len(),
        library.fonts().len() + library.skipped().len()
    );
}

/// Whether a path names a font collection.
fn is_collection(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttc") || e.eq_ignore_ascii_case("otc"))
}

#[test]
fn asking_a_collection_for_a_face_it_lacks_says_how_many_it_has() {
    // §34: the actionable form of the error. "Bad font" is not.
    let library = library_or_skip!();
    let Some(face) = library.fonts().iter().find(|f| is_collection(&f.path)) else {
        stage_testkit::skip("no font collections installed");
        return;
    };
    let bytes = std::fs::read(&face.path).expect("the file was just scanned");
    let count = stage_text::sfnt::face_count(&bytes).expect("a face count");
    let error =
        stage_text::Font::parse_face(&bytes, count).expect_err("face count is out of range");
    let text = error.to_string();
    assert!(text.contains(&count.to_string()), "{text}");
}

#[test]
fn a_missing_font_names_where_it_looked() {
    let library = library_or_skip!();
    let text = library.missing("Definitely Not Installed", Cut::REGULAR).to_string();
    assert!(text.contains("Definitely Not Installed"), "{text}");
    assert!(text.contains("searched, in order"), "{text}");
    assert!(text.contains("families available"), "{text}");
}
