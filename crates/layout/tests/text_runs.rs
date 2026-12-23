//! What the scene remembers about the text it drew.
//!
//! A run of text reaches the scene as filled outlines, because that is what a
//! rasterizer draws. §16 asks for semantic metadata beside the geometry and
//! ADR-0008 names the consumer: an exported handout can only be searched if the
//! file knows which glyphs of which font are on the page. These check that what
//! is recorded says what was written.

use stage_core::{Abs, Color};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_scene::{NodeKind, Scene, TextRun};
use stage_text::{Cut, Font, FontChain, Role};

/// The system's Arial, or `None` where there is not one.
fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// Lays a slide out, or `None` without a font.
fn scene_of(content: Content) -> Option<Scene> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);

    let page = Page {
        width: Abs::pt(400.0),
        height: Abs::pt(400.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(24.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: None };
    render(&content, &page, &fonts, &mut NoAssets).slides.into_iter().next()
}

/// Every text run in a scene, in the order the nodes were made.
fn runs(scene: &Scene) -> Vec<&TextRun> {
    scene.nodes().iter().filter_map(|node| node.text.as_deref()).collect()
}

#[test]
fn what_was_written_is_what_the_scene_remembers() {
    let Some(scene) = scene_of(content![
        place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(text("Ergodic")),
    ]) else {
        return;
    };
    let runs = runs(&scene);
    assert_eq!(runs.len(), 1, "one word, one run");
    assert_eq!(runs[0].text, "Ergodic");
    assert_eq!(runs[0].glyphs.len(), 7, "seven letters, seven glyphs");
    assert_eq!(runs[0].size, 24.0);
    assert_eq!(runs[0].fill, Color::WHITE);
}

#[test]
fn a_run_records_where_each_glyph_sits() {
    let Some(scene) =
        scene_of(content![place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(text("iiii")),])
    else {
        return;
    };
    let runs = runs(&scene);
    let glyphs = &runs[0].glyphs;
    assert_eq!(glyphs[0].x, 0.0, "the first glyph is at the run's origin");
    // Four of the same letter, so the advances are equal and increasing.
    let step = glyphs[1].x - glyphs[0].x;
    assert!(step > 0.0, "advances go forward: {glyphs:?}");
    for pair in glyphs.windows(2) {
        assert!((pair[1].x - pair[0].x - step).abs() < 0.01, "equal letters advance equally");
    }
    // And each says which character it came from.
    assert_eq!(glyphs.iter().map(|g| g.cluster).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
}

#[test]
fn a_style_said_after_a_block_reaches_every_run_in_it() {
    // The postfix form of a style scope (`Styling`). It is a scope like any
    // other, so what it sets has to arrive at each run inside it -- and at the
    // rules under them, which is the setting `styled()` did not have until the
    // two sides were made to offer the same eleven.
    const RED: Color = hex("#FF0000");
    let block = || text("one") + space() + text("two");
    let Some(plain) = scene_of(content![
        place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(block().fill(RED)),
    ]) else {
        return;
    };
    let runs = runs(&plain);
    assert_eq!(runs.len(), 2, "two words, two runs");
    assert!(runs.iter().all(|run| run.fill == RED), "the scope reached both: {runs:?}");

    let shapes = |scene: &Scene| {
        scene
            .nodes()
            .iter()
            .filter(|node| node.text.is_none() && matches!(node.kind, NodeKind::Shape(_)))
            .count()
    };
    let Some(underlined) = scene_of(content![
        place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(block().fill(RED).underline()),
    ]) else {
        return;
    };
    assert!(
        shapes(&underlined) > shapes(&plain),
        "underlining a block draws rules under it: {} against {}",
        shapes(&underlined),
        shapes(&plain)
    );
}

#[test]
fn colour_is_the_colour_the_words_were_set_in() {
    const RED: Color = hex("#FF0000");
    let Some(scene) = scene_of(content![
        place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(text("red").fill(RED)),
    ]) else {
        return;
    };
    assert_eq!(runs(&scene)[0].fill, RED);
}

#[test]
fn the_outlines_are_still_there_under_the_run() {
    // The metadata is beside the geometry, not instead of it: the live renderer
    // needs no fonts and must not have to grow any. A consumer that wants the
    // shapes descends into the children and never notices the run.
    let Some(scene) = scene_of(content![
        place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(text("Ergodic")),
    ]) else {
        return;
    };
    let node = scene.nodes().iter().find(|n| n.text.is_some()).expect("a run");
    assert_eq!(node.children.len(), 7, "one filled outline per letter");
    assert!(
        node.children.iter().all(|id| matches!(
            scene.get(*id).map(|c| &c.kind),
            Some(stage_scene::NodeKind::Shape(_))
        )),
        "the children are shapes"
    );
}

#[test]
fn a_run_stops_where_the_style_changes() {
    // Two runs, because they are set at different sizes and a reader's text
    // operator selects one size at a time.
    let Some(scene) = scene_of(content![
        place(Top + Left)
            .at(Abs::pt(10.0), Abs::pt(10.0))
            .body(text("big").size(Abs::pt(40.0)) + text("small").size(Abs::pt(12.0))),
    ]) else {
        return;
    };
    let runs = runs(&scene);
    assert_eq!(runs.len(), 2, "two sizes, two runs: {runs:?}");
    assert_eq!(runs[0].text, "big");
    assert_eq!(runs[1].text, "small");
    assert_eq!(runs[0].size, 40.0);
    assert_eq!(runs[1].size, 12.0);
}

/// Line breaking measures the text that is actually drawn.
///
/// Shaping applies GSUB `liga`, so `ffi` is one glyph and **narrower** than the
/// three letters it replaces. Layout has to break lines on that narrower width,
/// or a line that fits will wrap.
///
/// Today it does, because measuring and drawing are the same `shape_in` call
/// with the same arguments. This guards the day somebody adds a faster path for
/// one of them: the divergence would be invisible in every other test, since
/// both halves would still be internally consistent.
///
/// Two words, because a single one has no break opportunity and stays on one
/// line however narrow the box — which is how the first version of this test
/// managed to pass with the box at sixty per cent of the width it was checking.
#[test]
fn a_line_breaks_on_the_ligated_width() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let Some(face) = ["calibri.ttf", "constan.ttf"]
        .into_iter()
        .find_map(|name| std::fs::read(format!("{windir}/Fonts/{name}")).ok())
    else {
        stage_testkit::skip("no font with Latin ligatures on this machine");
        return;
    };
    let Ok(font) = Font::parse(&face) else { return };
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);

    let size = 40.0;
    let words = "affix affix";
    let ligated = stage_text::shape_in(&chain, words, size, Role::Text, Cut::REGULAR, None).width;

    // The face has to actually ligate, or this proves nothing.
    let Some(f) = chain.font(0).and_then(|font| font.glyph('f')) else { return };
    let Some(i) = chain.font(0).and_then(|font| font.glyph('i')) else { return };
    if chain.font(0).and_then(|font| font.ligature(&[f, f, i])).is_none() {
        stage_testkit::skip("this face does not ligate ffi");
        return;
    }

    let lines_in = |width: Abs| {
        let page = Page {
            width,
            height: Abs::pt(300.0),
            fill: None,
            margin: Abs::ZERO,
            text: TextStyle {
                size: Some(Abs::pt(size)),
                fill: Some(Color::WHITE),
                ..TextStyle::default()
            },
        };
        let fonts = Fonts { chain: &chain, math: None };
        let out = render(&Content::from(words.to_string()), &page, &fonts, &mut NoAssets);
        let scene = out.slides.into_iter().next().expect("a slide");
        let mut baselines: Vec<i64> = scene
            .nodes()
            .iter()
            .filter(|node| node.text.is_some())
            .map(|node| (scene.world_bounds(node.id).min.y.to_pt() * 10.0).round() as i64)
            .collect();
        baselines.sort_unstable();
        baselines.dedup();
        baselines.len()
    };

    // A hair wider than what the ligated text measures: it must stay on one
    // line. Measuring anything wider than what is drawn -- the unligated
    // letters, say -- wraps it.
    assert_eq!(
        lines_in(Abs::pt(ligated + 2.0)),
        1,
        "{words} wrapped in a box wider than its own measured width of {ligated:.1}pt"
    );

    // And the check that the check works: narrower than one word plus a space
    // and it has to break.
    assert_eq!(
        lines_in(Abs::pt(ligated * 0.7)),
        2,
        "{words} did not wrap even in a box at seventy per cent of its width, so this test cannot detect wrapping at all"
    );
}
