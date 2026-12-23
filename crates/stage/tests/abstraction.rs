//! A helper written in a deck is indistinguishable from a built-in (§35, §14).
//!
//! §14 is the requirement this guards. The engine knows nothing called
//! `SlideTitle`, `PageNumber` or `GeoEntry`, and must not: they are the
//! author's, written in the deck, out of nothing the engine keeps for itself.
//! The API is *judged* by whether they can be. That is a property of the
//! surface rather than of any one builder, so no subsystem's own tests reach
//! it, and it can rot in two ways that both compile:
//!
//! 1. **A type stops being nameable.** A helper has to write its return type. A
//!    builder that is public but not in the prelude forces the author to import
//!    it by path from a crate the deck does not otherwise mention — which is
//!    not "indistinguishable from a built-in", it is a papercut with a
//!    workaround. Every helper here names its return type, so a type falling
//!    out of the prelude fails this file.
//!
//! 2. **A helper stops producing the same thing.** Being able to *write* the
//!    helper is not enough; what comes out has to equal what writing it inline
//!    would have produced. Each test below builds the same object twice, once
//!    through a helper and once by hand, and compares the document models.
//!
//! Model equality is the right assertion here rather than a rendered image:
//! the claim is about what a deck *constructs*, and two spellings that build
//! the same `Content` cannot then render differently.

use stage::prelude::*;

/// The document model with source locations elided.
///
/// Origins are the one thing that legitimately differs between a helper and the
/// same thing written inline: `#[track_caller]` records the line the builder
/// was called from, and those are different lines. That is §66 working, and it
/// gets its own test below rather than being compared away here.
fn shape(content: &Content) -> String {
    let mut text = format!("{content:?}");
    while let Some(at) = text.find("origin: Some(Origin {") {
        let end = at + text[at..].find("})").expect("a debug-printed Origin closes") + 2;
        text.replace_range(at..end, "origin: _");
    }
    text.replace("origin: None", "origin: _")
}

// --- the helpers a deck actually writes --------------------------------------
//
// Deliberately in the shape §14 lists, and deliberately typed: each names a
// type that must therefore be reachable from the prelude alone. This file
// imports nothing else, which is the first half of the test.

const CGEM: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");

/// §14's `SlideTitle`.
fn slide_title(title: &str) -> Content {
    place(Top + Left).at(inches(1.0), inches(0.8)).body(text(title).size(pt(76.0)))
}

/// §14's `PageNumber`.
fn page_number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.6), inches(-0.5))
        .body(styled().fill(CGEM).size(pt(32.0)).body(counter("page")))
}

/// §14's `GeoEntry`: a swatch and a word, on one line.
fn geo_entry(name: &str, colour: Color) -> Content {
    content![
        boxed().width(inches(0.4)).height(inches(0.4)).fill(colour),
        h(inches(0.2)),
        text(name).size(pt(36.0)),
    ]
}

/// A helper returning a *builder*, so the caller can go on configuring it.
///
/// This is the case that used to force `use stage_deck::Figure;` into a deck.
fn fig(name: &str) -> Figure {
    image(format!("Figures/{name}"))
}

/// A helper returning a step, which is one beat of a talk.
fn reveal(name: &str) -> Step {
    show(name).look_at(name).label(name)
}

/// A helper returning a whole slide, steps and all.
fn titled(title: &str, body: Content) -> Slide {
    slide(content![slide_title(title), body, page_number()])
}

// --- what they must equal ----------------------------------------------------

#[test]
fn a_title_helper_equals_the_placement_it_stands_for() {
    let by_hand: Content =
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Results").size(pt(76.0)));
    assert_eq!(shape(&slide_title("Results")), shape(&by_hand));
}

#[test]
fn a_helper_taking_arguments_equals_the_unrolled_version() {
    let rows = [("Potassium", CGEM), ("Thorium", ACCENT)];
    let from_helper: Content = rows.iter().map(|(n, c)| geo_entry(n, *c)).collect();

    let by_hand = content![
        content![
            boxed().width(inches(0.4)).height(inches(0.4)).fill(CGEM),
            h(inches(0.2)),
            text("Potassium").size(pt(36.0)),
        ],
        content![
            boxed().width(inches(0.4)).height(inches(0.4)).fill(ACCENT),
            h(inches(0.2)),
            text("Thorium").size(pt(36.0)),
        ],
    ];
    assert_eq!(shape(&from_helper), shape(&by_hand));
}

/// The point of returning a builder rather than finished `Content`.
#[test]
fn a_helper_returning_a_builder_can_still_be_configured_by_its_caller() {
    let through_helper: Content = fig("grid.png").width(inches(6.5)).into();
    let by_hand: Content = image("Figures/grid.png").width(inches(6.5)).into();
    assert_eq!(shape(&through_helper), shape(&by_hand));
}

/// A step is a value: nameable, returnable, and composable into a slide.
///
/// It also has to compose *further* — `reveal("x").dim("y", 0.4)` — which is
/// what makes it a value rather than a finished thing the API hands back.
#[test]
fn a_step_helper_equals_the_step_it_stands_for_and_composes_further() {
    assert_eq!(reveal("figure"), show("figure").look_at("figure").label("figure"));

    let extended = reveal("figure").dim("text", 0.4);
    let by_hand = show("figure").look_at("figure").label("figure").dim("text", 0.4);
    assert_eq!(extended, by_hand);
    assert_eq!(extended.changes.len(), 3, "reveal is two changes, the dim is a third");
}

#[test]
fn a_slide_helper_equals_the_slide_it_stands_for() {
    let body = place(Horizon + Center).body(text("centred"));
    let from_helper = titled("Results", body.clone()).step(reveal("figure"));

    let by_hand = slide(content![
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Results").size(pt(76.0))),
        body,
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(styled().fill(CGEM).size(pt(32.0)).body(counter("page"))),
    ])
    .step(show("figure").look_at("figure").label("figure"));

    assert_eq!(shape(&from_helper.body), shape(&by_hand.body));
    assert_eq!(from_helper.steps, by_hand.steps);
    assert_eq!(from_helper.states(), 2);
}

/// The whole of §14 at once: a deck of helpers is a deck.
///
/// Nothing here is reserved by the engine, and `counter("page")` is the only
/// piece the engine supplies — because a slide cannot know its own number
/// until the deck is laid out.
#[test]
fn a_deck_written_entirely_out_of_helpers_builds() {
    let deck: Vec<Slide> = ["Method", "Results", "Discussion"]
        .iter()
        .map(|title| titled(title, geo_entry("Potassium", CGEM)))
        .collect();

    assert_eq!(deck.len(), 3);
    assert!(deck.iter().all(|slide| slide.states() == 1));
    assert_ne!(deck[0], deck[1], "the title is part of what a helper produced");
}

// --- and the one thing that is *not* the same --------------------------------

/// A helper's placement reports the helper's line — unless the helper opts out.
///
/// §66 keeps a source location on every placement so the `b` overlay can say
/// which line of the deck put an object where it is. A helper is a line of the
/// deck too, so by default that is where it points: correct, and for a helper
/// used on one slide it is the answer you want.
///
/// For a helper used on forty slides it is not — every object on every slide
/// reports the same line inside `page_number`, and the question "which call put
/// *this* one here" has no answer. Rust already solves this and the deck can
/// reach it: **mark the helper `#[track_caller]`** and its placements report
/// the deck's call site instead.
///
/// The engine does nothing for this and should not. It is worth a test because
/// it is worth knowing, and because it would break silently if a builder
/// stopped carrying `#[track_caller]`.
#[test]
fn a_helper_can_choose_whether_it_or_its_caller_is_the_source_line() {
    fn opaque(title: &str) -> Content {
        place(Top + Left).body(text(title))
    }

    #[track_caller]
    fn transparent(title: &str) -> Content {
        place(Top + Left).body(text(title))
    }

    let inside = line_of(&opaque("a"));
    assert_eq!(inside, line_of(&opaque("b")), "an ordinary helper is one line, always");

    let here = line!();
    let call = line_of(&transparent("a"));
    assert_eq!(call, here + 1, "a #[track_caller] helper reports its caller");
    assert_ne!(call, inside, "which is a different line from the helper's own");
}

/// The line a placement says it came from.
///
/// Anchored on `Origin {` rather than on `line: `, because `TextStyle` prints
/// `underline: false` and the naive search found that first.
fn line_of(content: &Content) -> u32 {
    let text = format!("{content:?}");
    let origin = text.find("Origin {").expect("a placement carries an origin");
    let at = origin + text[origin..].find("line: ").expect("an origin has a line") + "line: ".len();
    let end = at + text[at..].find(|c: char| !c.is_ascii_digit()).expect("digits then a comma");
    text[at..end].parse().expect("a line number")
}
