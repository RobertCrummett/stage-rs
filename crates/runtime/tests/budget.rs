//! Memory a presentation holds, and what happens when it runs out (ADR-0014).
//!
//! The failure this prevents is not subtle: a deck of large figures holds
//! gigabytes of decoded pixels with no budget, which is fine on a workstation
//! and is not fine on the laptop a talk is given from. The failure it must
//! *not* introduce is a presenter pressing forward and waiting.
//!
//! The six figures below are deliberately **unequal** in size — three big
//! rasters and three small frames. An eviction policy tested against six
//! identical figures is barely tested at all: every choice it could make costs
//! the same, so a policy that picks the worst candidate passes.

use std::time::Duration;

use stage_doc::Page;
use stage_runtime::{Action, Compiled, FontRequest, Session};

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

/// Six slides, each holding a different large figure.
fn deck() -> Compiled {
    use stage_deck::prelude::*;
    let figures = [
        "earth.jpg",
        "spiral.png",
        "mars.jpg",
        "frames/frame-000.png",
        "frames/frame-008.png",
        "frames/frame-016.png",
    ];
    // Every one of them, not just the first: this test loads all six, and a
    // probe that checks one name reports a machine without the assets when what
    // actually happened is that a figure was renamed.
    for name in figures {
        let path = root().join(name);
        assert!(path.is_file(), "{} is missing; has an asset been renamed?", path.display());
    }
    let mut body = Content::new();
    for (index, figure) in figures.iter().enumerate() {
        if index > 0 {
            body.push(stage_doc::Item::Pagebreak);
        }
        body.items.extend(
            content![place(Horizon + Center).body(image(*figure).width(Abs::inches(15.0))),].items,
        );
    }
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle::default(),
    };
    let mut compiled = Compiled::compile_content(&body, page, &root(), &FontRequest::default());
    compiled.finish_loading();
    compiled
}

#[test]
fn a_budget_is_kept_and_the_slide_being_shown_is_never_dropped() {
    let mut compiled = deck();
    let full = compiled.textures.memory_usage();
    assert!(full > 0);
    // Room for about two of the six figures.
    let budget = full / 3;
    compiled.set_texture_budget(budget);

    let mut session = Session::new(compiled);
    session.deck.set_texture_budget(budget);
    let scale = 1920.0 / (16.0 * 72.0);

    for _ in 0..5 {
        session.act(&Action::NextSlide);
        session.tick(Duration::from_millis(16));
        // Give the loader a moment, the way a presenter talking would.
        settle(&mut session, scale);

        let held = session.deck.textures.memory_usage();
        println!(
            "slide {}: holding {:.0} MB against a {:.0} MB budget",
            session.slide(),
            held as f64 / 1e6,
            budget as f64 / 1e6
        );
        // The budget bounds what is *evictable*. The slide being shown and the
        // ones either side are pinned, so what is held may exceed it by exactly
        // their cost and no more.
        //
        // That used to be written `budget + full / 2`, which held only while
        // every figure was about the same size. With figures that differ by two
        // orders of magnitude the fudge factor is meaningless in both
        // directions — far too tight when the big three are pinned, and so
        // slack when the small three are that an eviction policy doing nothing
        // at all would pass. Naming the pinned set says what is actually meant.
        let pinned: usize = pinned_slides(&session).map(|n| slide_cost(&session, n)).sum();
        assert!(
            held <= budget + pinned,
            "holding {held} bytes against a {budget}-byte budget with {pinned} bytes pinned",
        );
        assert!(
            resident(&session, session.slide()),
            "the slide being shown lost a figure to the budget"
        );
        // And the ones either side, which is what makes moving on free.
        for neighbour in pinned_slides(&session) {
            assert!(
                resident(&session, neighbour),
                "slide {neighbour}, next to the one being shown, lost its figure"
            );
        }
    }
}

/// The slides the budget may not evict: the one being shown and its neighbours.
fn pinned_slides(session: &Session) -> impl Iterator<Item = usize> + '_ {
    let last = session.deck.len() - 1;
    let shown = session.slide();
    [shown.saturating_sub(1), shown, (shown + 1).min(last)].into_iter()
}

/// What a slide's resident figures cost, in bytes.
fn slide_cost(session: &Session, slide: usize) -> usize {
    let Some(scene) = session.deck.slide(slide) else { return 0 };
    scene
        .nodes()
        .iter()
        .filter_map(|node| match &node.kind {
            stage_scene::NodeKind::Image(image) => session.deck.textures.get(image.resource),
            _ => None,
        })
        .map(|texture| texture.memory_usage())
        .sum()
}

/// Runs the frame loop's loading half until nothing is outstanding.
///
/// Generous, because it has to be: a 14-megapixel PNG takes about 1.7 s to
/// inflate and build a texture from, measured. That is the real cost of
/// evicting a figure, and the reason the slides either side of the presenter
/// are fetched ahead rather than on arrival.
fn settle(session: &mut Session, scale: f64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        session.sharpen(scale);
        if session.deck.still_loading() == 0 || std::time::Instant::now() > deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether every figure a slide draws is decoded and in hand.
fn resident(session: &Session, slide: usize) -> bool {
    let Some(scene) = session.deck.slide(slide) else { return true };
    scene.nodes().iter().all(|node| match &node.kind {
        stage_scene::NodeKind::Image(image) => session.deck.textures.get(image.resource).is_some(),
        _ => true,
    })
}

#[test]
fn without_a_budget_nothing_is_ever_dropped() {
    let compiled = deck();
    let full = compiled.textures.memory_usage();
    let mut session = Session::new(compiled);
    // What an export does: hold everything, drop nothing.
    session.deck.set_texture_budget(usize::MAX);
    let scale = 1920.0 / (16.0 * 72.0);
    for _ in 0..5 {
        session.act(&Action::NextSlide);
        session.sharpen(scale);
    }
    assert_eq!(
        session.deck.textures.memory_usage(),
        full,
        "with no budget every figure stays resident"
    );
}

#[test]
fn no_budget_however_small_leaves_a_slide_with_nothing_to_draw() {
    // The invariant, and the one worth stating loudest. A budget is a hint
    // about memory; it is not permission to show the audience a black
    // rectangle. Whatever number is set — including an absurd one — every
    // figure in the deck stays drawable, and a slide walked onto shows
    // something immediately and sharpens afterwards.
    let mut compiled = deck();
    // A megabyte, against a deck holding hundreds. Nothing can satisfy this,
    // and the point is what happens when nothing can.
    compiled.set_texture_budget(1024 * 1024);
    let every: Vec<_> = (0..compiled.len())
        .filter_map(|n| compiled.slide(n))
        .flat_map(|scene| {
            scene.nodes().iter().filter_map(|node| match &node.kind {
                stage_scene::NodeKind::Image(image) => Some(image.resource),
                _ => None,
            })
        })
        .collect();

    let mut session = Session::new(compiled);
    session.deck.set_texture_budget(1024 * 1024);
    let scale = 1920.0 / (16.0 * 72.0);
    for _ in 0..5 {
        session.act(&Action::NextSlide);
        settle(&mut session, scale);
        for id in &every {
            let texture =
                session.deck.textures.get(*id).expect("no budget may make a figure vanish");
            assert!(texture.size().0 >= 1 && texture.size().1 >= 1);
        }
    }

    // And going back restores the figure the presenter is now in front of.
    session.act(&Action::FirstSlide);
    settle(&mut session, scale);
    assert!(resident(&session, 0), "returning to a slide reads its figures again");
    assert!(
        session
            .deck
            .slide(0)
            .expect("a slide")
            .nodes()
            .iter()
            .filter_map(|node| match &node.kind {
                stage_scene::NodeKind::Image(image) => session.deck.textures.get(image.resource),
                _ => None,
            })
            .all(|texture| !texture.is_shed()),
        "and reads them back whole, not as thumbnails"
    );
}

#[test]
fn a_figure_over_budget_is_shed_to_a_thumbnail_rather_than_forgotten() {
    // The symptom this removes: a slide that draws *nothing* while its figure
    // is read again. A shed figure is soft, which reads as loading; an absent
    // one is a black rectangle, which reads as broken.
    let mut compiled = deck();
    let budget = compiled.textures.memory_usage() / 3;
    compiled.set_texture_budget(budget);
    let first: Vec<_> = compiled
        .slide(0)
        .expect("a slide")
        .nodes()
        .iter()
        .filter_map(|node| match &node.kind {
            stage_scene::NodeKind::Image(image) => Some(image.resource),
            _ => None,
        })
        .collect();
    let full = first
        .iter()
        .filter_map(|id| compiled.textures.get(*id))
        .map(|t| t.size().0)
        .max()
        .expect("a figure");

    let mut session = Session::new(compiled);
    session.deck.set_texture_budget(budget);
    let scale = 1920.0 / (16.0 * 72.0);
    for _ in 0..5 {
        session.act(&Action::NextSlide);
        settle(&mut session, scale);
    }

    for id in &first {
        let texture = session
            .deck
            .textures
            .get(*id)
            .expect("a figure over budget stays drawable rather than vanishing");
        assert!(texture.is_shed(), "it should have been shed to make room");
        assert!(
            texture.size().0 < full,
            "and shed means smaller: {} against {full}",
            texture.size().0
        );
        assert!(texture.size().0 >= 1, "but never to nothing");
    }

    // Going back reads it again, and it comes back whole.
    session.act(&Action::FirstSlide);
    settle(&mut session, scale);
    for id in &first {
        let texture = session.deck.textures.get(*id).expect("still there");
        assert_eq!(texture.size().0, full, "returning to a slide restores its figure");
    }
}
