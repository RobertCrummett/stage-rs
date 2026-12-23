//! A measurement that does not make sense says so (§34).
//!
//! A negative width, height or inset describes a rectangle with its right edge
//! left of its left one. Every consumer of that draws nothing — the rasterizer,
//! the PDF exporter, the bounds overlay — and none of them says why, which is
//! the failure §34 exists to prevent: the wrong output, produced quietly.
//!
//! Rendered rather than inspected as a document, because the value is not known
//! until it is resolved against the frame: the check has to live where the
//! resolution happens.

use stage_core::{Abs, Color, Rect};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, Rendered, render};
use stage_text::FontChain;

/// A sixteen-by-nine page, as a deck's default is.
///
/// Unpainted, so that the ink of a slide is the box and nothing else: a page
/// fill is a rectangle of its own and would be all any measurement here found.
fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

/// Lays content out with no fonts at all, which is enough for rectangles.
fn lay_out(content: Content) -> Rendered {
    lay_out_on(content, page())
}

/// The same, on a page the caller has made unusable on purpose.
fn lay_out_on(content: Content, page: Page) -> Rendered {
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    render(&content, &page, &fonts, &mut NoAssets)
}

/// What was reported, as whole messages.
///
/// Coverage complaints are dropped. There is no font chain here at all, which
/// is deliberate — a rectangle needs none — but it means every letter on a
/// slide reports itself as one no font contains. That is a true thing to say
/// and not what any test in this file is about.
fn complaints(out: &Rendered) -> Vec<String> {
    out.diagnostics
        .items()
        .iter()
        .map(|d| d.message.clone())
        .filter(|m| !m.starts_with("no available font contains"))
        .collect()
}

/// The ink of the first slide.
fn drawn(out: &Rendered) -> Rect {
    out.slides.first().expect("a slide").bounds()
}

#[test]
fn a_negative_width_is_reported_and_drawn_as_none() {
    let out =
        lay_out(boxed().width(inches(-2.0)).height(inches(1.0)).fill(Color::WHITE).into_content());
    assert_eq!(complaints(&out), ["a box's width cannot be negative"]);
    let rect = drawn(&out);
    assert!(rect.max.x >= rect.min.x, "the rectangle is not inside out: {rect:?}");
    assert_eq!(rect.max.x - rect.min.x, Abs::ZERO, "clamped to nothing, not to -2in");
}

#[test]
fn a_negative_height_is_reported_too() {
    let out =
        lay_out(boxed().width(inches(1.0)).height(inches(-1.0)).fill(Color::WHITE).into_content());
    assert_eq!(complaints(&out), ["a box's height cannot be negative"]);
    let rect = drawn(&out);
    assert!(rect.max.y >= rect.min.y, "{rect:?}");
}

#[test]
fn a_negative_inset_is_reported() {
    // The quietest of the three: a negative inset is subtracted twice from the
    // space the contents get, so the *contents* come out wider than the box
    // that is meant to hold them, and nothing looks obviously broken.
    let out = lay_out(boxed().width(inches(2.0)).inset(inches(-0.5)).into_content());
    assert_eq!(complaints(&out), ["a box's inset cannot be negative"]);
}

#[test]
fn each_bad_measurement_is_reported_once() {
    // Both of them, and neither twice. A box whose contents are aligned is
    // measured and then laid out, and a message from each pass would have a
    // reader looking for two broken boxes.
    let out = lay_out(
        boxed().width(inches(-1.0)).height(inches(-1.0)).inset(inches(-1.0)).into_content(),
    );
    let said = complaints(&out);
    assert_eq!(said.len(), 3, "{said:?}");
    let mut once = said.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), said.len(), "something was said twice: {said:?}");
}

#[test]
fn a_box_with_sensible_measurements_is_not_complained_about() {
    // The other half: no diagnostic for the ordinary case, including a box
    // that states nothing at all and fits its contents.
    let out = lay_out(content![
        boxed().width(inches(2.0)).height(inches(1.0)).inset(pt(6.0)).into_content(),
        boxed().into_content(),
        boxed().width(inches(0.0)).into_content(),
    ]);
    assert_eq!(complaints(&out), Vec::<String>::new());
}

#[test]
fn an_inset_wider_than_the_box_is_reported_and_clamped() {
    // The quietest of the family. An inset is kept clear at *both* edges, so
    // one wider than half the box leaves the contents a frame with its right
    // edge left of its left one -- and nothing downstream refuses that. Text
    // wraps against a negative width, so every word starts a line of its own,
    // and the body is drawn from an origin past the far edge of the box that
    // is meant to hold it.
    let out = lay_out(
        boxed()
            .width(inches(1.0))
            .height(inches(1.0))
            .inset(inches(2.0))
            .fill(Color::WHITE)
            .body("x"),
    );
    assert_eq!(complaints(&out), ["a box's inset is wider than half the box"]);
    let rect = drawn(&out);
    assert!(rect.max.x - rect.min.x <= Abs::inches(1.0) + Abs::pt(0.5), "{rect:?}");
}

#[test]
fn an_ordinary_inset_is_not_complained_about() {
    // The other half: half the box exactly is the most that can be honoured
    // and is not a mistake, and the common case of a small inset in a large
    // box is silent.
    let out = lay_out(content![
        boxed().width(inches(4.0)).height(inches(2.0)).inset(pt(12.0)).body("x"),
        boxed().width(inches(1.0)).height(inches(1.0)).inset(inches(0.5)).body("x"),
    ]);
    assert_eq!(complaints(&out), Vec::<String>::new());
}

#[test]
fn a_text_size_that_cannot_be_set_is_reported_once_and_clamped() {
    // Three ways to arrive at one, and each of them fails differently and
    // quietly: a negative size mirrors every glyph about its own origin, a
    // zero one collapses the line box, and a NaN turns every coordinate
    // downstream into a NaN -- which the rasterizer simply declines to draw.
    for bad in [pt(-40.0), pt(0.0), pt(f64::NAN)] {
        let out = lay_out(content![place(Top + Left).body("x").size(bad)]);
        assert_eq!(
            complaints(&out),
            ["a text size must be a positive length"],
            "nothing said about a size of {bad:?}"
        );
    }
}

#[test]
fn a_bad_text_size_is_said_once_however_many_runs_carry_it() {
    // A deck that sets one bad size sets it on a whole slide's worth of runs,
    // and a message per word is a message nobody reads.
    let out = lay_out(content![
        place(Top + Left).body(text("one") + text(" two") + text(" three")).size(pt(-10.0)),
    ]);
    assert_eq!(complaints(&out).len(), 1, "{:?}", complaints(&out));
}

#[test]
fn an_ordinary_text_size_is_not_complained_about() {
    let out = lay_out(content![place(Top + Left).body("x").size(pt(60.0))]);
    assert_eq!(complaints(&out), Vec::<String>::new());
}

#[test]
fn a_figures_negative_width_is_reported() {
    // A figure's width is resolved against a frame the deck never sees, so
    // `percent(-10.0)` and a width computed from a data file are both numbers
    // nobody looked at. The path is never opened, because the check happens
    // before the asset does -- which is the point: there is no file here.
    let out = lay_out(content![place(Top + Left).body(image("nothing.png").width(percent(-10.0)))]);
    let said = complaints(&out);
    assert!(
        said.iter().any(|m| m == "`nothing.png`'s width cannot be negative"),
        "nothing said about the width: {said:?}"
    );
}

#[test]
fn a_panes_negative_size_is_reported() {
    let out = lay_out(content![
        place(Top + Left).body(pane("west").width(inches(-4.0)).height(inches(3.0)).body("x")),
    ]);
    assert_eq!(complaints(&out), ["the pane `west`'s width cannot be negative"]);
}

#[test]
fn a_page_with_no_size_is_reported_and_given_one() {
    // The driver divides by the page width to work out its scale, so a zero
    // there is an infinity and a NaN is a blank window -- neither of which
    // says anything. Diagnosed here because this is the layer that turns the
    // numbers into a frame and the only one that sees them together.
    for (width, height) in [
        (Abs::ZERO, Abs::inches(9.0)),
        (Abs::inches(16.0), Abs::ZERO),
        (Abs::pt(f64::NAN), Abs::inches(9.0)),
        (Abs::inches(-16.0), Abs::inches(9.0)),
    ] {
        let out = lay_out_on(Content::from("x"), Page { width, height, ..page() });
        let said = complaints(&out);
        assert!(
            said.iter().any(|m| m.starts_with("a page's")),
            "nothing said about a {width:?} by {height:?} page: {said:?}"
        );
        assert_eq!(out.slides.len(), 1, "the slide still exists");
    }
}

#[test]
fn a_margin_wider_than_half_the_page_is_reported() {
    // Counted at every edge, so more than half leaves a content box with its
    // right edge left of its left one.
    let out = lay_out_on(Content::from("x"), Page { margin: Abs::inches(5.0), ..page() });
    assert_eq!(complaints(&out), ["a page's margin must be between nothing and half the page"]);
}

#[test]
fn an_ordinary_page_is_not_complained_about() {
    let out = lay_out_on(Content::from("x"), Page { margin: Abs::inches(0.5), ..page() });
    assert_eq!(complaints(&out), Vec::<String>::new());
}
