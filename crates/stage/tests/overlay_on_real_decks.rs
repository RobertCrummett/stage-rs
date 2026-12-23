//! The annotated overlay, over every slide of both reference decks.
//!
//! The reference images check that a handful of contrived slides look right.
//! This checks the two properties that kept breaking on *real* ones, across all
//! ninety slides — because each was found by looking at a picture, and looking
//! does not scale to ninety.
//!
//! Both failures came from the same place: a label is laid out in the space from
//! its origin to the page edge, and put where its subject is rather than where
//! there is room.
//!
//! - A label near the bottom was pushed off the page by `spread`, which only
//!   pushes downwards. The page number's label went missing that way.
//! - A label near the right edge **wrapped**, because it had an inch to lay out
//!   in: `dy -0.30 in` came out as three lines with the last half off the page.
//!
//! Neither is visible at a glance on a full slide; both are obvious once
//! measured. So they are measured.

use stage::prelude::*;
use stage_core::{Abs, Rect, Size};
use stage_runtime::{Session, outline};

/// How far past the page edge a label may reach before it counts as off it.
///
/// Not zero: a glyph's ink can overhang its advance by a fraction of a point,
/// and a test that fired on that would be a test about type rather than about
/// layout.
const SLACK: f64 = 1.0;

/// Every label the overlay would draw for a slide, in world coordinates.
///
/// The labels are the placements in the *overlay's own* scene — the boxes,
/// arrows and crosses are shapes, and only text is laid out and so only text
/// can wrap or be pushed.
fn labels(session: &Session, slide: usize) -> Vec<(Rect, String)> {
    let Some(scene) = session.deck.slide(slide) else { return Vec::new() };
    let Some(overlay) = session.outline_scene(&outline::everything(scene)) else {
        return Vec::new();
    };
    overlay
        .nodes()
        .iter()
        .filter(|node| node.placement.is_some())
        .map(|node| {
            // What the label says, gathered from the runs beneath it.
            let mut said = String::new();
            let mut stack = vec![node.id];
            while let Some(id) = stack.pop() {
                let Some(current) = overlay.get(id) else { continue };
                if let Some(run) = &current.text {
                    said.push_str(&run.text);
                    said.push(' ');
                }
                stack.extend(current.children.iter().copied());
            }
            (overlay.world_bounds(node.id), said.trim().to_string())
        })
        .filter(|(bounds, _)| bounds.width() > Abs::ZERO)
        .collect()
}

/// Walks a deck, checking every slide's labels.
fn check_every_slide(deck: &Deck, name: &str) {
    let compiled = deck.compile();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let slides = compiled.len();
    assert!(slides > 0, "{name} produced no slides");

    let mut session = Session::new(compiled);
    session.set_viewport(page);

    let mut checked = 0;
    for slide in 0..slides {
        let found = labels(&session, slide);
        checked += found.len();

        for (bounds, said) in &found {
            assert!(
                bounds.min.x >= Abs::pt(-SLACK)
                    && bounds.min.y >= Abs::pt(-SLACK)
                    && bounds.max.x <= page.width + Abs::pt(SLACK)
                    && bounds.max.y <= page.height + Abs::pt(SLACK),
                "{name} slide {}: the label {said:?} is off the page at {:.2},{:.2}..{:.2},{:.2} in",
                slide + 1,
                bounds.min.x.to_inches(),
                bounds.min.y.to_inches(),
                bounds.max.x.to_inches(),
                bounds.max.y.to_inches(),
            );
        }
    }
    assert!(checked > 0, "{name}: no labels were checked, so this asserted nothing");
    println!("{name}: {checked} label(s) over {slides} slide(s)");
}

/// Ninety slides of real material, and not one label off the page.
///
/// The radiometric deck names eleven things across forty-two slides; the
/// ergodic deck names **nothing** across forty-four. Both matter: the first
/// exercises the named path, and the second is the one every bug above was
/// found on, because with nothing named the overlay is nothing but the
/// per-placement path.
#[test]
fn no_label_falls_off_the_page_on_either_reference_deck() {
    check_every_slide(&deck_stress::deck(), "stress");
    check_every_slide(&deck_demo::deck(), "demo");
}

/// A label that wrapped is a label laid out in too little width.
///
/// Checked by its *shape* rather than by its text: every label the overlay
/// draws is one line, so one that is taller than a line has wrapped. That
/// catches the failure without this test having to know what any label says.
#[test]
fn no_label_wraps() {
    for (deck, name) in [(deck_stress::deck(), "stress"), (deck_demo::deck(), "demo")] {
        let compiled = deck.compile();
        let page = Size::new(compiled.page.width, compiled.page.height);
        let slides = compiled.len();
        let mut session = Session::new(compiled);
        session.set_viewport(page);

        for slide in 0..slides {
            for (bounds, said) in labels(&session, slide) {
                // Sixteen-point type with a plate: one line is about 24 pt, and
                // two would be past 40. Well clear of both.
                assert!(
                    bounds.height() <= Abs::pt(34.0),
                    "{name} slide {}: the label {said:?} is {:.0} pt tall, so it wrapped",
                    slide + 1,
                    bounds.height().to_pt(),
                );
            }
        }
    }
}

/// No two labels overlap, anywhere in either deck.
///
/// A label's plate is opaque, so an overlap does not merely look untidy — the
/// text underneath is *gone*. `spread` sweeps downwards and stops at the page's
/// bottom, which left one cluster it could never resolve: on nearly every slide
/// of both decks the page number's `dx` and `dy` labels sat on the floor an
/// eighth of an inch apart, overlapping. Seventy-seven pairs across the two
/// decks. A second sweep upwards settles exactly that, and this holds it there.
#[test]
fn no_two_labels_overlap_on_either_reference_deck() {
    for (deck, name) in [(deck_stress::deck(), "stress"), (deck_demo::deck(), "demo")] {
        let compiled = deck.compile();
        let page = Size::new(compiled.page.width, compiled.page.height);
        let slides = compiled.len();
        let mut session = Session::new(compiled);
        session.set_viewport(page);

        for slide in 0..slides {
            let found = labels(&session, slide);
            for (i, (a, at)) in found.iter().enumerate() {
                for (b, bt) in &found[i + 1..] {
                    let over = a.min.x < b.max.x
                        && b.min.x < a.max.x
                        && a.min.y < b.max.y
                        && b.min.y < a.max.y;
                    assert!(
                        !over,
                        "{name} slide {}: {at:?} and {bt:?} overlap, so one hides the other",
                        slide + 1,
                    );
                }
            }
        }
    }
}
