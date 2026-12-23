//! Decks that are wrong, and what they say about it (§34).
//!
//! > Never crash on a malformed presentation if a useful diagnostic can be
//! > produced.
//!
//! Every test here compiles a deck with something the matter and asserts two
//! things: that it did not panic, and that it *said* so. A silent hole on a
//! slide is the failure mode this file exists to prevent — a presenter finds
//! out about it from the audience.
//!
//! The bar for "useful" is that the message names the thing. "Cannot load" is
//! not a diagnostic; "cannot load `Figures/grid.png`" is.

use stage::prelude::*;
use stage_core::Color;

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

/// A one-slide deck holding whatever is passed in.
fn deck(body: Content) -> Deck {
    Deck::new()
        .title("Malformed")
        .font("Arial")
        .text_size(pt(48.0))
        .text_fill(Color::WHITE)
        .assets(root())
        .slide(body)
}

/// Compiles it and returns everything it said, joined.
fn complaints(body: Content) -> String {
    let compiled = deck(body).compile();
    compiled
        .diagnostics
        .items()
        .iter()
        .map(|d| {
            // Notes and helps included, because they are part of what makes a
            // diagnostic useful and this file is about usefulness. A note
            // explains and a help fixes; a message that names the thing but
            // never says what became of it has done half the job.
            let mut line = format!("{}: {}", d.severity, d.message);
            for note in &d.notes {
                line.push_str(&format!(
                    "
  note: {note}"
                ));
            }
            for help in &d.helps {
                line.push_str(&format!(
                    "
  help: {help}"
                ));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A scratch directory, for the tests that need a file to be wrong.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("stage-malformed-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

#[test]
fn a_figure_that_is_not_there_is_named() {
    let said = complaints(content![
        place(Horizon + Center).body(image("Figures/definitely-not-here.png").width(inches(4.0))),
    ]);
    assert!(said.contains("definitely-not-here.png"), "it did not name the figure: {said}");
    assert!(said.contains("error"), "a missing figure is an error, not a note: {said}");
}

#[test]
fn a_figure_that_is_not_an_image_is_named() {
    let dir = scratch("not-an-image");
    std::fs::write(dir.join("prose.png"), b"This is not a PNG. It is a sentence.").expect("write");
    let compiled = Deck::new()
        .font("Arial")
        .text_fill(Color::WHITE)
        .assets(dir)
        .slide(content![place(Horizon + Center).body(image("prose.png").width(inches(4.0)))])
        .compile();
    let said: String = compiled
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(said.contains("prose.png"), "a file that is not an image must be named: {said}");
}

#[test]
fn a_font_that_is_not_installed_is_reported_rather_than_substituted_silently() {
    let compiled = Deck::new()
        .font("No Such Typeface Anywhere")
        .text_fill(Color::WHITE)
        .slide(content![place(Horizon + Center).body(text("Hello"))])
        .compile();
    let problems: Vec<_> = compiled.font_problems().collect();
    assert!(
        !problems.is_empty(),
        "a font that is not installed must be reported: §6 says a substituted \
         face is the failure that shows up on the projector"
    );
    assert!(problems.iter().any(|p| p.requested.contains("No Such Typeface")));
}

#[test]
fn a_symbol_the_mathematics_does_not_know_is_named() {
    let said =
        complaints(content![place(Horizon + Center).body(math("x = notarealsymbolatall + 1")),]);
    assert!(
        said.contains("notarealsymbolatall"),
        "an unknown symbol must be named, not silently dropped: {said}"
    );
}

#[test]
fn a_step_naming_something_absent_is_reported() {
    let compiled = Deck::new()
        .font("Arial")
        .text_fill(Color::WHITE)
        .slide(
            slide(content![place(Horizon + Center).body(tag("here", text("Here")))])
                .step(show("somewhere-else")),
        )
        .compile();
    let said: String = compiled
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        said.contains("somewhere-else"),
        "a step that names nothing on the slide is §17's whole reason for \
         stable identity, and must say so: {said}"
    );
}

#[test]
fn a_video_directory_that_is_not_there_is_named() {
    let said = complaints(content![
        place(Horizon + Center).body(video("NoSuchFrames").width(inches(4.0))),
    ]);
    assert!(said.contains("NoSuchFrames"), "a missing video must be named: {said}");
}

#[test]
fn a_video_directory_with_nothing_in_it_is_reported() {
    let dir = scratch("empty-video");
    std::fs::create_dir_all(dir.join("Frames")).expect("a frames directory");
    let compiled = Deck::new()
        .font("Arial")
        .text_fill(Color::WHITE)
        .assets(dir)
        .slide(content![place(Horizon + Center).body(video("Frames").width(inches(4.0)))])
        .compile();
    let said: String = compiled
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !said.is_empty(),
        "a video directory holding no frames is not a video, and saying nothing \
         about it leaves a hole on the slide"
    );
}

#[test]
fn a_malformed_svg_is_reported_rather_than_drawn_as_nothing() {
    let dir = scratch("bad-svg");
    std::fs::write(dir.join("broken.svg"), b"<svg><path d=\"M ohdear\"></svg>").expect("write");
    let compiled = Deck::new()
        .font("Arial")
        .text_fill(Color::WHITE)
        .assets(dir)
        .slide(content![place(Horizon + Center).body(image("broken.svg").width(inches(4.0)))])
        .compile();
    // Whatever it decides, it must not panic and must still produce the slide.
    assert!(!compiled.is_empty(), "a broken figure must not cost the whole slide");

    let said =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect::<Vec<_>>().join(
            "
",
        );
    assert!(said.contains("broken.svg"), "nothing named the figure: {said}");
}

/// A figure this understands only part of says which part it left out.
///
/// `stage_svg::parse` draws as much as it understands and reports the rest,
/// because most of a figure is worth drawing. The report was being discarded:
/// `parse(..).ok().map(|p| p.document)` kept the document and dropped the
/// diagnostics, so an unsupported element left a hole in a figure and nothing
/// said so anywhere. Third instance of that shape in this session, after the
/// missing font family and the vanished maths character.
///
/// The `<filter>` here is real SVG and this renderer does not do it. The
/// rectangle beside it must still be drawn.
#[test]
fn a_figure_with_something_unsupported_in_it_says_what_it_skipped() {
    let dir = scratch("partial-svg");
    std::fs::write(
        dir.join("partial.svg"),
        br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
             <rect x="0" y="0" width="10" height="10" fill="#204080"/>
             <filter id="blur"><feGaussianBlur stdDeviation="2"/></filter>
           </svg>"##,
    )
    .expect("write");

    let said = {
        let compiled = Deck::new()
            .font("Arial")
            .text_fill(Color::WHITE)
            .assets(dir)
            .slide(content![place(Horizon + Center).body(image("partial.svg").width(inches(4.0)))])
            .compile();
        assert!(!compiled.is_empty(), "the supported part must still be drawn");
        compiled
            .diagnostics
            .items()
            .iter()
            .map(|d| format!("{} {}", d.message, d.helps.join(" ")))
            .collect::<Vec<_>>()
            .join(
                "
",
            )
    };
    assert!(said.contains("partial.svg"), "nothing named the figure: {said}");
    assert!(said.contains("filter"), "nothing named what was skipped: {said}");
    assert!(said.contains("rest of the figure was drawn"), "no help offered: {said}");
}

#[test]
fn a_deck_with_no_slides_produces_one_blank_page_rather_than_nothing() {
    // Written expecting zero slides, which was wrong and is worth keeping the
    // answer to: an empty document lays out to one empty page, exactly as a
    // page of prose with nothing on it would. That is defensible — `present`
    // opens a window on a blank slide rather than refusing — and it means the
    // "nothing to present" path is reached only by a deck whose slides all
    // failed to lay out.
    let compiled = Deck::new().font("Arial").text_fill(Color::WHITE).compile();
    assert_eq!(compiled.len(), 1, "an empty deck is one blank page");
    assert!(compiled.slide(0).is_some());
    // No programs, and assets beside the deck: nothing `check` could object to
    // about travelling either.
    let travels = stage::driver::Travels { programs: &[], deck_root: compiled.root() };
    assert_eq!(
        stage::driver::check(&compiled, &travels, 0),
        0,
        "and there is nothing wrong with it"
    );
}

#[test]
fn a_placement_off_the_page_still_lays_out() {
    // Absolute placement is first-class (§4.2) and negative or absurd offsets
    // are the author's business, not a reason to fail. What must not happen is
    // a panic or a lost slide.
    let compiled = deck(content![
        place(Top + Left).at(inches(-400.0), inches(-400.0)).body(text("Far away")),
        place(Top + Left).at(inches(9000.0), inches(9000.0)).body(text("Further")),
    ])
    .compile();
    assert!(!compiled.is_empty());
    assert!(compiled.slide(0).is_some(), "a slide placed off the page is still a slide");
}

#[test]
fn deeply_nested_content_lays_out_in_reasonable_time() {
    // §34: a malformed presentation must produce a diagnostic rather than take
    // the process with it — and a deck that never finishes compiling is the
    // same failure wearing a different hat.
    //
    // Two hundred and fifty-six, which is far past anything a deck does and is
    // the point: laying out a box used to measure its body and then lay it out
    // again, and measuring means laying out, so the work multiplied about
    // fourfold per level. Ten levels took 44 seconds. A box now lays its body
    // out once, and the cost is flat -- 70 ms at any of these depths. See
    // `tests/nesting_cost.rs`.
    let mut body = text("deep").into_content();
    for _ in 0..256 {
        body = boxed().body(body);
    }
    let started = std::time::Instant::now();
    let compiled = deck(body).compile();
    let took = started.elapsed();
    assert!(!compiled.is_empty(), "nested boxes are a strange deck, not a crash");
    assert!(
        took < std::time::Duration::from_secs(2),
        "256 nested boxes took {took:?}: layout cost is growing with depth again"
    );
}

/// A character mathematics cannot set is named, even when prose can set it.
///
/// This is the interesting half, and it went unreported for a long time. The
/// comment in the maths layout said an uncovered character was "reported by the
/// text layer's diagnostics" — and mathematics never passes through `shape_in`.
/// It is set glyph by glyph against **the maths font alone**, while prose has a
/// whole fallback chain. So a character that prose renders happily disappears
/// out of an equation, and an equation missing a variable does not look wrong,
/// it *says* something else.
///
/// Measured rather than guessed at. Of eight candidates, three are in the chain
/// but not in the maths font — U+2081 SUBSCRIPT ONE among them, which a
/// scientist might really type — and one (Linear B) is in neither:
///
/// | | prose | mathematics |
/// |---|---|---|
/// | `\u{2081}` subscript one | sets | **drops** |
/// | `\u{2705}` check mark | sets | **drops** |
/// | `\u{10000}` Linear B | drops | drops |
/// | `\u{00B0}` degree, `\u{2030}` per mille, `\u{212B}` angstrom | sets | sets |
#[test]
fn a_character_mathematics_cannot_set_is_named_even_when_prose_can() {
    let subscript = '\u{2081}';

    let prose = complaints(place(Top + Left).body(text(format!("before {subscript} after"))));
    // Windows' Times New Roman (7.x) has the subscript digits, and a Mac sets
    // them from Arial Unicode MS (`stage_platform::fallback_families`). A
    // system with neither has prose name it as well -- the other half of the
    // same promise, and no reason to skip this one.
    if !cfg!(any(windows, target_os = "macos")) && !prose.is_empty() {
        assert!(prose.contains("SUBSCRIPT ONE"), "prose dropped it without naming it: {prose}");
    } else {
        assert!(prose.is_empty(), "prose can set this; the premise is that maths cannot: {prose}");
    }

    // Standing alone. Written against a letter -- `x` then the subscript -- the
    // *parser* catches it first and says "unknown symbol", which is also a
    // diagnostic and also correct; this test is about the layout path behind it.
    let maths = complaints(place(Top + Left).body(math(format!("W = {subscript}"))));
    assert!(maths.contains("SUBSCRIPT ONE"), "the equation lost a character silently: {maths}");
    assert!(maths.contains("mathematics font"), "and did not say which font: {maths}");
    assert!(maths.contains("left out"), "and did not say what became of it: {maths}");
}

/// A character *nothing* can set is named on both paths.
#[test]
fn a_character_no_font_covers_at_all_is_named_on_both_paths() {
    let orphan = '\u{10000}'; // Linear B, in nothing the chain loads.
    assert!(
        complaints(place(Top + Left).body(text(format!("a{orphan}b")))).contains("U+10000"),
        "prose said nothing",
    );
    assert!(
        complaints(place(Top + Left).body(math(format!("x = {orphan}")))).contains("U+10000"),
        "mathematics said nothing",
    );
}

/// And an equation that is entirely coverable says nothing.
///
/// The guard against the fix above becoming noise. Both reference decks still
/// report "every figure, font and equation resolved", which is the real version
/// of this check; this is the small one that runs on every gate.
#[test]
fn an_ordinary_equation_produces_no_font_complaint() {
    let said =
        complaints(place(Top + Left).body(math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2")));
    assert!(!said.contains("font contains no"), "an ordinary equation complained: {said}");
}
