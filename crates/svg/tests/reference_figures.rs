//! Every committed figure parses with nothing skipped (§44).
//!
//! §44 asks for "the required SVG subset", and what the committed assets need
//! is what defines it. This asserts the subset is still big enough for them:
//! every `.svg` in the repository's own asset directories parses, and reports
//! nothing skipped.
//!
//! It named the reference decks' figures, which have been removed (ADR-0017),
//! and so checked nothing at all for a while — `read_dir` on a missing
//! directory is a `continue`, and the count it guards was the only thing that
//! would have said so.
//!
//! It is a two-way guard. Narrowing the parser fails it — and so does adding a
//! *report* for something these figures contain, which is the failure mode that
//! matters now that a skipped element reaches the deck's diagnostics. Before
//! that wiring, a report cost nothing and could be added freely; now it puts a
//! warning in front of a presenter.

#[test]
fn every_reference_figure_parses_with_nothing_skipped() {
    let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut checked = 0;

    for place in ["examples/assets", "tests/fixtures"] {
        let dir = root.join(place);
        let entries = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{} should be readable: {e}", dir.display()));
        for entry in entries.flatten() {
            let path = entry.path();
            // Compared case-blind: a figure written `.SVG` is still one.
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a figure that is listed is readable");
            let parsed = stage_svg::parse(&text)
                .unwrap_or_else(|e| panic!("{} no longer parses: {e}", path.display()));
            checked += 1;

            assert!(
                parsed.diagnostics.is_empty(),
                "{} now reports {} skipped thing(s), the first being: {}",
                path.display(),
                parsed.diagnostics.len(),
                parsed.diagnostics[0].message,
            );
            assert!(
                !parsed.document.root.children.is_empty(),
                "{} parsed to nothing, which no assertion above would catch",
                path.display(),
            );
        }
    }

    // Counted, not merely walked. A directory that goes missing or a name that
    // changes would otherwise turn this into a test that reads nothing and
    // passes, which is exactly what it did after ADR-0017.
    assert_eq!(checked, 2, "the committed figures were found last time this was measured");
}
