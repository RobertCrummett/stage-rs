//! What a `link` does to what it makes clickable (§13).
//!
//! The claim is the same one `tags.rs` makes about a tag: making a thing
//! clickable must not move it. A link was the last of the three wrappers — tag,
//! fade, link — that layout still measured and drew as an inline block, and the
//! symptom was the same one a tag used to have, in a shape that is harder to
//! notice: the clickable region is invisible, so a link that has run off the
//! page looks exactly like a link that is not being clicked hard enough.

use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, Rendered, render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, Role};

fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// Lays a document out, or `None` without a font.
fn laid_out(content: Content) -> Option<Rendered> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: None };
    Some(render(&content, &page, &fonts, &mut NoAssets))
}

/// Lays one slide out, or `None` without a font.
fn scene_of(content: Content) -> Option<Scene> {
    laid_out(content)?.slides.into_iter().next()
}

/// Every clickable region on the slide, by url.
fn links(scene: &Scene) -> Vec<(String, stage_core::Rect)> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| {
            node.link.as_ref().map(|url| (url.to_string(), scene.world_bounds(node.id)))
        })
        .collect()
}

#[test]
fn a_second_linked_placement_is_on_the_page() {
    // The one `tags.rs` asks of a tag. A linked placement was measured as an
    // inline block, so the second started at the pen the first had already
    // advanced -- and with a bottom-right anchor it landed below the page
    // entirely, still clickable and no longer visible.
    let Some(scene) = scene_of(content![
        link("https://example.invalid/a", place(Bottom + Right).body(text("AAAA"))),
        link("https://example.invalid/b", place(Bottom + Right).body(text("BBBB"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let found = links(&scene);
    assert_eq!(found.len(), 2, "two links: {found:?}");
    for (url, bounds) in &found {
        assert!(
            bounds.max.y <= Abs::inches(9.0),
            "`{url}` reaches {:?}, past the bottom of a nine-inch page",
            bounds.max.y
        );
    }
}

#[test]
fn a_link_does_not_move_what_it_makes_clickable() {
    let bare = content![
        place(Bottom + Right).body(text("AAAA")),
        place(Bottom + Right).body(text("BBBB")),
    ];
    let linked = content![
        link("https://example.invalid/a", place(Bottom + Right).body(text("AAAA"))),
        link("https://example.invalid/b", place(Bottom + Right).body(text("BBBB"))),
    ];
    let (Some(bare), Some(linked)) = (scene_of(bare), scene_of(linked)) else {
        stage_testkit::skip("no Arial here");
        return;
    };

    // Every mark on the page, wherever it sits in the tree.
    let ink = |scene: &Scene| {
        let mut out: Vec<(i64, i64)> = scene
            .nodes()
            .iter()
            .filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_)))
            .map(|n| {
                let b = scene.world_bounds(n.id);
                (b.min.x.to_pt().round() as i64, b.min.y.to_pt().round() as i64)
            })
            .collect();
        out.sort_unstable();
        out
    };
    assert_eq!(ink(&bare), ink(&linked), "making the placements clickable moved them");
}

#[test]
fn a_link_around_words_in_a_sentence_still_sits_on_the_line() {
    // The other side of the rule, and the reason this is a *condition* on the
    // wrapper rather than a change to it: a link whose body is ordinary text is
    // part of the flow and must stay there, on the line, after the words before
    // it.
    let Some(scene) = scene_of(content![place(Top + Left).at(inches(1.0), inches(1.0)).body(
        text("see ") + link("https://example.invalid/", text("the paper")) + text(" for more"),
    ),]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let found = links(&scene);
    assert_eq!(found.len(), 1);
    let (_, bounds) = &found[0];
    assert!(
        bounds.min.x > Abs::inches(1.0),
        "the link starts at {:?}, which is where `see ` starts rather than after it",
        bounds.min.x
    );
    assert!(bounds.max.x < Abs::inches(16.0), "and it stays on the page");
}

#[test]
fn a_link_within_the_deck_leads_to_a_name() {
    // §13. The scene carries the name itself rather than a string standing for
    // it, so the runtime, the exporter and the audit cannot read it three ways.
    let Some(scene) = scene_of(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(link_to("references", text("see"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let names: Vec<_> = scene
        .nodes()
        .iter()
        .filter_map(|node| node.link.as_deref().and_then(stage_core::Link::name))
        .map(|name| name.as_str().to_string())
        .collect();
    assert_eq!(names, ["references"]);
}

#[test]
fn a_link_to_something_that_cannot_be_a_name_is_a_diagnostic() {
    // Said when the deck is built, at the link, rather than left for a click
    // in front of a room to find: no name like it can ever be carried.
    let Some(laid) = laid_out(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(link_to("2nd map", text("see"))),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let said: Vec<_> = laid.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(
        said.iter().any(|message| message.contains("`2nd map`") && message.contains("link")),
        "{said:?}"
    );
    let links = laid.slides[0].nodes().iter().filter(|node| node.link.is_some()).count();
    assert_eq!(links, 0, "a link to an unusable name should not be clickable at all");
}
