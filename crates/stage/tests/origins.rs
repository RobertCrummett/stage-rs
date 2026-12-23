//! Which line of the deck wrote a thing (§66, §15b).
//!
//! `Span` was the mechanism for this and never carried anything: it is byte
//! offsets into a parsed file, and nothing parses a deck — it is a Rust
//! program. `#[track_caller]` on `place` and `tag` is the live wire, and these
//! check it end to end, from the builder to the scene node a developer tool
//! reads.
//!
//! The line numbers are asserted against `line!()` taken at the call site
//! rather than written out, so editing this file cannot make them wrong.

use stage::prelude::*;
use stage_scene::Scene;

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: None,
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            size: Some(pt(48.0)),
            font: Some("Arial".into()),
            ..stage_doc::TextStyle::default()
        },
    }
}

fn scene(content: Content) -> Scene {
    stage_runtime::Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    )
    .slides
    .into_iter()
    .next()
    .expect("one slide")
}

/// A placement remembers the line of the *deck* that wrote it, not the line of
/// the builder inside the engine.
#[test]
fn a_placement_knows_which_line_wrote_it() {
    let here = line!() + 1;
    let content = place(Top + Left).at(inches(1.0), inches(2.0)).body("hello");

    let scene = scene(content);
    let placed =
        scene.nodes().iter().find(|node| node.placement.is_some()).expect("the placement group");
    let origin = placed.origin.expect("the line that wrote it");
    assert_eq!(origin.line, here, "expected the deck's own line");
    assert!(origin.file.ends_with("origins.rs"), "{}", origin.file);
    assert_eq!(origin.to_string(), format!("origins.rs:{here}"));
}

/// And so does a tag, which is the one an overlay puts beside the name.
#[test]
fn a_tag_knows_which_line_named_it() {
    let here = line!() + 1;
    let content = tag("figure", "hello").into_content();

    let scene = scene(content);
    let named = scene.nodes().iter().find(|node| node.name.is_some()).expect("the named group");
    assert_eq!(named.origin.expect("a line").line, here);
}

/// A deck's own helper reports *its* line, unless the helper asks otherwise.
///
/// This is how `#[track_caller]` works and not a shortcoming to route around:
/// the attribute propagates only through functions that also carry it. So an
/// ordinary helper called six times gives one line — the helper's — and a
/// helper marked `#[track_caller]` gives six, one per call.
///
/// Both are useful and neither is wrong, so the engine does not try to choose.
/// What matters is that a deck author can *have* the call sites by adding one
/// attribute, and `docs/writing-a-deck.md` says so.
#[test]
fn a_helper_reports_its_own_line_and_can_forward_the_call_site() {
    fn plain(words: &str, y: f64) -> Content {
        // A distinct name each time: a name addresses one thing, so reusing one
        // unnames the earlier object (and now warns).
        place(Top + Left)
            .at(inches(1.0), inches(y))
            .body(tag(format!("plain-{words}"), text(words)))
    }

    #[track_caller]
    fn forwarding(words: &str, y: f64) -> Content {
        place(Top + Left).at(inches(6.0), inches(y)).body(tag(format!("fwd-{words}"), text(words)))
    }

    let a = plain("one", 1.0);
    let b = plain("two", 2.5);
    let first = line!() + 1;
    let c = forwarding("three", 4.0);
    let second = line!() + 1;
    let d = forwarding("four", 5.5);

    let scene = scene(content![a, b, c, d]);
    let lines = |want: &str| {
        let mut out: Vec<u32> = scene
            .nodes()
            .iter()
            .filter(|node| node.name.as_ref().is_some_and(|n| n.as_str().starts_with(want)))
            .filter_map(|node| node.origin.map(|o| o.line))
            .collect();
        out.sort_unstable();
        out
    };

    // Both calls report one line, and it is not either call site: it is inside
    // the helper. The exact number is not the claim and is not asserted --
    // moving a line of this test must not break it.
    let plain = lines("plain-");
    assert_eq!(plain.len(), 2);
    assert_eq!(plain[0], plain[1], "an ordinary helper reports its own line, twice");
    assert!(plain[0] < first, "and that line is above the call sites: {plain:?}");
    assert_eq!(
        lines("fwd-"),
        vec![first, second],
        "a `#[track_caller]` helper reports each call site"
    );
}

/// The outline overlay puts the line beside the name.
#[test]
fn the_overlay_shows_the_line() {
    let here = line!() + 1;
    let content = place(Top + Left).at(inches(2.0), inches(3.0)).body(tag("figure", "x"));

    let session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
        &content.into_content(),
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    ));
    let slide = session.deck.slide(session.slide()).expect("a slide");
    let survey = stage_runtime::outline::survey(slide);
    let figure = survey.iter().find(|o| o.name == "figure").expect("the named object");
    let origin = figure.origin.expect("a line");
    // The tag and the place are on the same line here; either is the right
    // answer, and both are this one.
    assert_eq!(origin.line, here);
}

/// A node the engine synthesised has no deck line, and says so rather than
/// inventing one.
#[test]
fn synthesised_content_claims_no_line() {
    let scene = scene(Content::from("just some text".to_string()));
    assert!(
        scene.nodes().iter().all(|node| node.origin.is_none()),
        "nothing here was written with a builder"
    );
}

/// The inspector reports it, which is how the same question is asked from a
/// shell rather than from the window (§58).
#[test]
fn the_inspector_reports_the_line() {
    let here = line!() + 1;
    let content = place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("thing", "x"));

    let scene = scene(content.into_content());
    let named = scene.nodes().iter().find(|node| node.name.is_some()).expect("the named group");
    let text = stage_scene::inspect::explain(&scene, named.id);
    assert!(text.contains(&format!("origins.rs:{here}")), "{text}");

    // And the placement's arithmetic, in the same report.
    let placed =
        scene.nodes().iter().find(|node| node.placement.is_some()).expect("the placement group");
    let text = stage_scene::inspect::explain(&scene, placed.id);
    assert!(text.contains("anchor (0.00, 0.00) in"), "{text}");
    assert!(text.contains("offset (+1.00, +1.00) in"), "{text}");
}

/// Naming two things the same is a warning that names both lines.
///
/// A name addresses one object, so the second `tag` unnames the first. That
/// happened in silence, and the symptom was baffling rather than diagnostic: a
/// step reveals nothing, or the camera frames the wrong figure, because
/// something the deck still refers to no longer answers to its name. §34 says
/// produce a useful diagnostic rather than fail quietly, and a line number is
/// what makes it useful.
#[test]
fn naming_two_things_the_same_warns_and_says_where() {
    let first = line!() + 1;
    let a = place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("figure", "one"));
    let second = line!() + 1;
    let b = place(Top + Left).at(inches(1.0), inches(4.0)).body(tag("figure", "two"));

    let compiled = stage_runtime::Compiled::compile_content(
        &content![a, b],
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    );
    let warnings: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    let about = warnings
        .iter()
        .find(|m| m.contains("figure"))
        .unwrap_or_else(|| panic!("no warning about the reused name: {warnings:?}"));
    assert!(about.contains(&format!("origins.rs:{second}")), "{about}");
    assert!(about.contains(&format!("origins.rs:{first}")), "{about}");
}

/// And a deck that names each thing once says nothing.
#[test]
fn distinct_names_are_not_warned_about() {
    let compiled = stage_runtime::Compiled::compile_content(
        &content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("one", "a")),
            place(Top + Left).at(inches(1.0), inches(4.0)).body(tag("two", "b")),
        ],
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    );
    let noise: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(noise.is_empty(), "{noise:?}");
}
