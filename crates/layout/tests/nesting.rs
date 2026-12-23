//! What deeply nested content costs, and what it does when there is too much
//! of it.
//!
//! Both of these were found the same way: by writing content a person would not
//! write and watching what happened. Neither failure is one a slide can survive
//! — a stack overflow is an abort, with no diagnostic and no window (§34), and
//! a layout that doubles per level stops being a presentation system somewhere
//! around twenty.
//!
//! Run on a thread with a **two megabyte** stack, deliberately. That is about
//! what a deck's main thread has on Windows, and the default test thread has
//! four times more — so a cap tested on the default thread would not be testing
//! the thing that aborts.

use stage_core::Abs;
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, Rendered, render};
use stage_text::FontChain;

/// A sixteen-by-nine page with nothing painted on it.
fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle::default(),
    }
}

/// Lays content out with no fonts, which is enough for boxes and shapes.
fn lay_out(content: &Content) -> Rendered {
    let chain = FontChain::new();
    let fonts = Fonts { chain: &chain, math: None };
    render(content, &page(), &fonts, &mut NoAssets)
}

/// Runs `body` on a thread with a presenter's stack rather than a test's.
fn on_a_small_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(body)
        .expect("a thread")
        .join()
        .expect("the thread finished rather than aborting");
}

#[test]
fn a_thousand_nested_boxes_are_reported_rather_than_aborting() {
    // Measured before the cap: a chain of plain boxes overflowed a two megabyte
    // stack somewhere between 500 and 1000, and an overflow is not a panic —
    // the process is killed, so there is no diagnostic, no slide and no talk.
    on_a_small_stack(|| {
        let mut inner: Content = text("x").into_content();
        for _ in 0..1000 {
            inner = boxed().body(inner);
        }
        let out = lay_out(&inner);
        let said: Vec<&str> = out.diagnostics.items().iter().map(|d| d.message.as_str()).collect();
        assert!(
            said.iter().any(|m| m.contains("nested more than")),
            "nothing said about the nesting: {said:?}"
        );
        assert_eq!(said.len(), 1, "and said once, not once per level: {said:?}");
        assert_eq!(out.slides.len(), 1, "the slide still exists");
    });
}

#[test]
fn five_thousand_nested_boxes_survive_construction_and_layout() {
    // The other half of the same failure, and the one that happens *before*
    // layout: `run` used to copy every item of every slide into a fresh
    // `Content` before laying it out, and `Item`'s derived `Clone` recurses —
    // so a deck nested a couple of thousand deep aborted with layout never
    // having seen it. It lays slides out from slices of the document now.
    on_a_small_stack(|| {
        let mut inner: Content = text("x").into_content();
        for _ in 0..5000 {
            inner = boxed().body(inner);
        }
        let out = lay_out(&inner);
        assert_eq!(out.slides.len(), 1);
        drop(out);
        drop(inner);
    });
}

#[test]
fn nesting_costs_are_not_exponential() {
    // Measured before `measure_item` and `measure_content` were cached: 22
    // nested tags took 13.9 s and eight nested lists around a 400-shape leaf
    // took 43.3 s, each rising by a factor of four per level. Afterwards they
    // are 0.3 ms and 7.4 ms on the same machine.
    //
    // The bound asserted is two seconds, which is three orders of magnitude
    // above what it costs and three below what it cost — loose enough that a
    // slow machine or a contended run cannot flake it, and tight enough that it
    // cannot pass if the doubling comes back.
    let mut tags: Content =
        boxed().width(inches(1.0)).height(inches(1.0)).fill(Color::WHITE).into_content();
    for level in 0..24 {
        tags = tag(format!("t{level}"), tags);
    }

    let leaf: Content = (0..400)
        .map(|n| {
            shape(inches(0.0), inches(0.0))
                .to(inches(0.01 * f64::from(n)), inches(0.1))
                .stroke(Color::WHITE, pt(1.0))
                .into_content()
        })
        .collect();
    let mut lists = leaf;
    for _ in 0..8 {
        lists = list([lists]);
    }

    for (what, content) in [("24 nested tags", tags), ("8 nested lists", lists)] {
        let started = std::time::Instant::now();
        let out = lay_out(&content);
        let took = started.elapsed();
        println!("{what}: {took:?}");
        assert_eq!(out.slides.len(), 1);
        assert!(took < std::time::Duration::from_secs(2), "{what} took {took:?}");
    }
}
