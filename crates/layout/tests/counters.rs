//! Where a counter's digits sit, laid out and laid out again.
//!
//! `relay_out` exists so a number can be set again without the slide around it
//! moving (§24). It must also not move the number: a page number that shifts
//! when the runtime writes the same value into it would make every state after
//! the first disagree with the one before, for no reason a reader could see.

use stage_core::{Abs, Color, Point};
use stage_deck::prelude::*;
use stage_doc::{Content as DocContent, Page, TextStyle};
use stage_layout::{Fonts, NoAssets, relay_out, render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, Role};

fn arial() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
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
            ..TextStyle::default()
        },
    }
}

/// The top-left of everything drawn under `node`.
fn corner(scene: &Scene, node: stage_core::NodeId) -> Point {
    let bounds = scene.world_bounds(node);
    Point::new(bounds.min.x, bounds.min.y)
}

#[test]
fn setting_a_counter_again_does_not_move_it() {
    let Some(bytes) = arial() else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let page = page();

    let content = content![
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(styled().size(pt(32.0)).body(counter("page"))),
    ];
    let mut rendered = render(&content, &page, &fonts, &mut NoAssets);
    let slot = rendered.counters.first().cloned().expect("the counter was recorded");
    let scene = rendered.slides.first_mut().expect("one slide");

    let before = corner(scene, slot.node);
    let relaid =
        relay_out(scene, &slot, &DocContent::from("1".to_string()), &page, &fonts, &mut NoAssets);
    assert!(!relaid.diagnostics.has_errors(), "setting a page number is not an error");
    let after = corner(scene, slot.node);

    assert!(
        (after.y - before.y).abs() < Abs::pt(0.01),
        "the same digit, set again, moved {} vertically",
        (after.y - before.y).to_pt()
    );
    assert!(
        (after.x - before.x).abs() < Abs::pt(0.01),
        "the same digit, set again, moved {} horizontally",
        (after.x - before.x).to_pt()
    );
}

/// Setting the same counter many times must not walk it down the page.
///
/// `Compiled::number_pages` relays a counter on every state change, so a
/// presenter stepping through a slide relays it dozens of times in a talk.
#[test]
fn setting_a_counter_many_times_does_not_walk_it_down_the_page() {
    let Some(bytes) = arial() else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let page = page();

    let content = content![
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(styled().size(pt(32.0)).body(counter("page"))),
    ];
    let mut rendered = render(&content, &page, &fonts, &mut NoAssets);
    let slot = rendered.counters.first().cloned().expect("the counter was recorded");
    let scene = rendered.slides.first_mut().expect("one slide");

    let mut seen = Vec::new();
    for _ in 0..6 {
        relay_out(scene, &slot, &DocContent::from("1".to_string()), &page, &fonts, &mut NoAssets);
        seen.push(corner(scene, slot.node).y.to_pt());
    }
    println!("y after each relay: {seen:?}");
    let first = seen[0];
    for (n, y) in seen.iter().enumerate() {
        assert!(
            (y - first).abs() < 0.01,
            "relay {n} put the counter at {y}, where the first put it at {first}"
        );
    }
}

/// Where a page number's baseline sits, page by page, with nothing relaid.
///
/// A page number must sit on the same baseline on every page. If it moves with
/// the digits, a reader paging through the deck sees it jitter.
#[test]
fn a_page_number_sits_on_the_same_baseline_on_every_page() {
    let Some(bytes) = arial() else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let page = page();

    let number = || {
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(styled().size(pt(32.0)).body(counter("page")))
    };
    let mut body = DocContent::new();
    for n in 0..9 {
        if n > 0 {
            body.push(stage_doc::Item::Pagebreak);
        }
        body.items.extend(number().items);
    }
    let rendered = render(&body, &page, &fonts, &mut NoAssets);

    // The top of the drawn digit on each page, which is the baseline plus a
    // glyph-dependent overshoot -- so instead compare the *slot frames*, which
    // are where layout decided the number goes and carry no glyph shape at all.
    let tops: Vec<f64> =
        rendered.counters.iter().map(|slot| slot.frame.origin().y.to_pt()).collect();
    println!("slot origin y per page: {tops:?}");
    let first = tops[0];
    for (n, y) in tops.iter().enumerate() {
        assert!(
            (y - first).abs() < 0.001,
            "page {} puts the number at {y}, page 1 puts it at {first}",
            n + 1
        );
    }
}

/// A right-aligned number that grows a digit must grow *leftwards*.
///
/// The block holding a page number is positioned using the width of the value
/// layout knew about, and that position is fixed by the time the runtime sets a
/// new one. Drawing the new value from the same left edge therefore runs a
/// two-digit number past the margin the deck asked for — which is what happens
/// the moment a run of slides becomes one slide with steps (§50), since the
/// slide index stops equalling the page number.
#[test]
fn a_wider_value_keeps_the_right_edge_it_was_aligned_to() {
    let Some(bytes) = arial() else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let page = page();

    let content = content![
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(styled().size(pt(32.0)).body(counter("page"))),
    ];
    let mut rendered = render(&content, &page, &fonts, &mut NoAssets);
    let slot = rendered.counters.first().cloned().expect("the counter was recorded");
    let scene = rendered.slides.first_mut().expect("one slide");

    // Values that end in the same digit, so their *ink* right edges are
    // directly comparable — the ink of a `1` stops well short of its advance,
    // which would otherwise be read as a misalignment.
    let right = |scene: &Scene| scene.world_bounds(slot.node).max.x.to_pt();
    relay_out(scene, &slot, &DocContent::from("9".to_string()), &page, &fonts, &mut NoAssets);
    let one_digit = right(scene);
    for value in ["19", "109", "1009"] {
        relay_out(scene, &slot, &DocContent::from(value.to_string()), &page, &fonts, &mut NoAssets);
        let edge = right(scene);
        assert!(
            (edge - one_digit).abs() < 0.05,
            "\"{value}\" ends at {edge}, where \"9\" ended at {one_digit}: a number that grew a digit must grow leftwards from a fixed right edge"
        );
    }
}

#[test]
fn a_counter_that_overflows_its_line_wraps_like_a_word_does() {
    // Moving the pen to the next row is not wrapping. `Line::wrap` is what
    // closes the line being built — aligning what is on it and starting a fresh
    // group — and the counter arm moved the pen without calling it. The counter
    // stayed parented to the previous line's group and was aligned with it, so
    // under right alignment the whole preceding line was shifted by the
    // counter's width and ran out of its container.
    let Some(bytes) = arial() else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let page = page();

    // One word, so nothing but the counter can wrap, and a container just wide
    // enough to hold it: the digits are what runs off the end.
    let content = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(
            boxed()
                .width(inches(1.4))
                .body((text("Anomalies") + counter("page")).size(pt(24.0)).align(Right)),
        ),
    ];
    let rendered = render(&content, &page, &fonts, &mut NoAssets);
    let slot = rendered.counters.first().cloned().expect("the counter was recorded");
    let scene = rendered.slides.first().expect("one slide");

    // The counter did wrap: it sits a line below the words, not beside them.
    let digits = scene.world_bounds(slot.node);
    let words: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| n.text.as_ref().is_some_and(|r| r.text.contains("Anomalies")))
        .map(|n| scene.world_bounds(n.id))
        .collect();
    let sentence = words.first().copied().expect("the words were set");
    assert!(
        digits.min.y > sentence.min.y,
        "nothing wrapped: the digits are at {:?} and the words at {:?}",
        digits.min,
        sentence.min
    );

    // And -- the assertion with teeth -- it is on a line of its own. Moving the
    // pen left it parented to the group `Line` was still building, so the two
    // rows were one line as far as alignment was concerned; the geometry looked
    // right here only because both happen to be right-aligned by the same
    // amount.
    let counter_line = scene.get(slot.node).expect("the counter node").parent.expect("a line");
    let word_node = scene
        .nodes()
        .iter()
        .find(|n| n.text.as_ref().is_some_and(|r| r.text.contains("Anomalies")))
        .expect("the words were set")
        .id;
    assert!(
        !scene.is_ancestor(counter_line, word_node),
        "the counter landed in the previous line's group"
    );

    // Neither row runs out of its container: an inch plus four across.
    let right_edge = Abs::inches(1.0) + Abs::inches(1.4);
    assert!(
        sentence.max.x <= right_edge + Abs::pt(0.5),
        "the words end at {:?}, past the container's right edge at {right_edge:?}",
        sentence.max.x
    );
    assert!(
        digits.max.x <= right_edge + Abs::pt(0.5),
        "the digits end at {:?}, past the container's right edge",
        digits.max.x
    );
}

#[test]
fn a_counter_nobody_keeps_is_reported_rather_than_drawn_as_a_question_mark() {
    // A deck is a Rust program (§15b), so there is no evaluation step between
    // writing `counter("pgae")` and laying it out -- the string goes straight
    // through, and layout is the first and only place that could notice. It
    // drew a bare `?` and said nothing, which is §34's exact failure.
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    let out =
        render(&content![place(Top + Left).body(counter("pgae"))], &page(), &fonts, &mut NoAssets);
    let said: Vec<&str> = out.diagnostics.items().iter().map(|d| d.message.as_str()).collect();
    assert!(
        said.iter().any(|m| m.contains("`pgae` is not a counter")),
        "nothing said about the name: {said:?}"
    );
}

#[test]
fn an_unknown_counter_is_reported_once_per_name() {
    // A page number is on every slide, so a message per occurrence is a
    // message nobody reads. Two names are two messages; the same name twice is
    // still one.
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    let out = render(
        &content![
            place(Top + Left).body(counter("pgae")),
            place(Top + Right).body(counter("pgae")),
            place(Bottom + Left).body(counter("chapter")),
        ],
        &page(),
        &fonts,
        &mut NoAssets,
    );
    let said: Vec<&str> = out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.as_str())
        .filter(|m| m.contains("is not a counter"))
        .collect();
    assert_eq!(said.len(), 2, "{said:?}");
}

#[test]
fn the_counters_that_are_kept_are_not_complained_about() {
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    let out = render(
        &content![
            place(Top + Left).body(counter("page")),
            place(Top + Right).body(counter("slide")),
            place(Bottom + Left).body(counter("total")),
            place(Bottom + Right).body(counter("slides")),
        ],
        &page(),
        &fonts,
        &mut NoAssets,
    );
    let said: Vec<&str> = out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.as_str())
        .filter(|m| m.contains("is not a counter"))
        .collect();
    assert!(said.is_empty(), "{said:?}");
}
