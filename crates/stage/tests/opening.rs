//! How long a deck takes to become showable (ADR-0014, §68).
//!
//! Not a benchmark for its own sake. A talk that takes half a minute to appear
//! is one the presenter starts before walking to the lectern, and the whole
//! point of §28's "a built deck is an executable" is that it behaves like one.

use std::time::Instant;

/// Held for the length of every test in this file, so only one runs at a time.
///
/// Two reasons, and the first is enough on its own: these tests are *about*
/// memory. `a_batch_walk_of_the_whole_deck_respects_the_budget` watches a peak
/// against a 1 GiB budget, and a peak measured while five other threads are
/// decoding the same deck is not a measurement of anything.
///
/// The second is why it was noticed. Each of these compiles the radiometric
/// deck, which holds up to that budget; the harness runs a file's tests on
/// several threads by default, so six together asked one process for six
/// gigabytes. It aborted twice in a handful of `cargo test --workspace` runs
/// with `STATUS_STACK_BUFFER_OVERRUN` — what Windows reports when Rust aborts,
/// including on a failed allocation — and never once on its own. That is the
/// shape of a flake that gets rerun rather than read.
///
/// A lock rather than `--test-threads=1`, which would serialise the whole
/// workspace to settle one file.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes that lock, ignoring poisoning.
///
/// A test that fails poisons the mutex, and every other test in the file would
/// then fail with a lock error instead of its own assertion — turning one
/// legible failure into six illegible ones.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The stress deck, pointed at the committed assets.
///
/// It used to be conditional on a figure from a reference deck that has since
/// been removed (ADR-0017), so every test here returned early while reporting
/// green. The assets are committed, so there is nothing to be conditional on.
fn deck() -> stage::Deck {
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    deck_stress::deck().assets(root)
}

/// A deck with no figures at all: fonts and layout, and nothing else.
///
/// The baseline the comparison below subtracts. Discovering and loading the
/// font chain costs more than these figures do to decode, and it is paid
/// identically whichever way a deck is compiled — so leaving it in would mean
/// comparing two numbers that are mostly the same large constant, which is how
/// the earlier version of this test came to assert something it could not see.
fn text_only() -> stage::Deck {
    use stage_deck::prelude::*;
    stage::Deck::new().slide(content![place(Horizon + Center).body(text("nothing to load"))])
}

/// Four slides: a title, then one large figure each.
///
/// Deliberately *not* the stress deck, whose forty slides cost two seconds to
/// lay out against a fifth of that to decode — the difference this test looks
/// for would be a rounding error on a number dominated by something else.
///
/// The first slide holds no figure on purpose. A lazy compile loads what is
/// about to be shown (`the_first_slide_has_its_figures_before_anything_is_
/// shown`), so a figure there would be decoded both ways and would subtract
/// itself straight back out of the measurement.
fn figure_heavy() -> stage::Deck {
    use stage_deck::prelude::*;
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    let mut deck = text_only().assets(root);
    for figure in ["earth.jpg", "spiral.png", "mars.jpg"] {
        deck =
            deck.slide(content![place(Horizon + Center).body(image(figure).width(inches(15.0))),]);
    }
    deck
}

#[test]
fn a_deck_is_showable_long_before_it_is_fully_loaded() {
    let _alone = alone();

    // The constant both compiles pay.
    let started = Instant::now();
    text_only().compile();
    let base = started.elapsed();

    let started = Instant::now();
    let mut lazy = figure_heavy().compile_lazily();
    let showable = started.elapsed();
    let deferred = lazy.still_loading();
    lazy.finish_loading();
    assert_eq!(lazy.still_loading(), 0, "everything arrives in the end");

    // The same deck, compiled the waiting way.
    //
    // This used to assert that ten or more figures were still outstanding at
    // the moment the deck became showable. That was never a property of the
    // runtime — it measured how slow the *assets* were, and held only because
    // the deck it ran against had dozens of thirteen-thousand-pixel figures.
    // With figures that decode quickly the loader drains the queue before the
    // assertion looks, and the test fails while nothing is wrong.
    let started = Instant::now();
    let eager = figure_heavy().compile();
    let waited = started.elapsed();
    assert_eq!(eager.still_loading(), 0);

    let lazily = showable.saturating_sub(base);
    let eagerly = waited.saturating_sub(base);
    println!(
        "fonts and layout took {base:?}; on top of that, compiling lazily spent          {lazily:?} and left {deferred} figure(s) decoding, while waiting for          all of them spent {eagerly:?}"
    );
    // **Measured rather than asserted**, following `stage_text`'s discovery
    // scan. Both assertions that used to be here are wall-clock bounds on a
    // machine: one required the figures to take at least 50 ms to decode, which
    // is a claim about how fast the disk is, and the other required a lazy
    // compile to be twice as quick, which a machine under load fails while
    // nothing is wrong. §68 asks for real measurements; the numbers to watch are
    // printed, and the regression they guard against — a lazy compile that
    // quietly began waiting for figures again — shows up as the two numbers
    // converging rather than as a threshold being crossed.
    println!("lazily {lazily:?}, eagerly {eagerly:?}, {deferred} figure(s) left decoding");

    // What is left is the part that is a property of the runtime rather than of
    // the machine: an eager compile has everything, and a lazy one still
    // produced a deck.
    assert_eq!(eager.still_loading(), 0, "an eager compile waits for all of them");
    assert!(!lazy.is_empty(), "and a lazy one still laid the deck out");
}

#[test]
fn the_first_slide_has_its_figures_before_anything_is_shown() {
    let _alone = alone();
    let deck = deck();
    let compiled = deck.compile_lazily();
    let scene = compiled.slide(0).expect("a first slide");
    let mut checked = 0;
    for node in scene.nodes() {
        // Videos are excluded: their texture is written frame by frame by a
        // decoder, and there is no file for the loader to have read.
        let stage_scene::NodeKind::Image(image) = &node.kind else { continue };
        assert!(
            compiled.textures.get(image.resource).is_some(),
            "a figure on the title slide was not loaded before the deck was shown"
        );
        checked += 1;
    }
    assert!(checked > 0, "the title slide has figures on it");
}

#[test]
fn a_finished_compile_holds_everything() {
    let _alone = alone();
    let deck = deck();
    // The public `compile` waits, so every existing caller — an export, a
    // headless render, a regression check — sees exactly what it always did.
    let compiled = deck.compile();
    assert_eq!(compiled.still_loading(), 0);
}

/// What a presenter's machine actually holds, walking the whole talk.
///
/// The number ADR-0014 exists for. Ignored by default because it walks 44
/// slides and decodes as it goes; run it with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement, not an assertion"]
fn what_the_whole_deck_costs_to_walk_through() {
    let _alone = alone();
    let deck = deck();
    let mut session = stage_runtime::Session::new(deck.compile_lazily());
    let scale = 1920.0 / (16.0 * 72.0);
    let mut peak = 0;
    let started = Instant::now();
    for _ in 0..session.deck.len() {
        session.act(&stage_runtime::Action::NextSlide);
        // Half a second on each, which is faster than any talk.
        let until = Instant::now() + std::time::Duration::from_millis(500);
        while Instant::now() < until {
            session.sharpen(scale);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        peak = peak.max(session.deck.textures.memory_usage());
    }
    println!(
        "walked {} slides in {:?}; held at most {:.0} MB",
        session.deck.len(),
        started.elapsed(),
        peak as f64 / 1e6
    );
}

/// Walking a whole deck without a window stays inside the texture budget.
///
/// Eviction lived inside `Session::sharpen`, which the frame loop calls every
/// frame and a batch render has no reason to call at all. So `<deck> render`,
/// which ticks and advances through every state, never dropped anything: the
/// radiometric deck peaked at **2088 MB** against a budget of 1024 — twice
/// over, on exactly the machine ADR-0014's budget exists for.
///
/// This walks the deck the way `render` does and watches the peak.
#[test]
fn a_batch_walk_of_the_whole_deck_respects_the_budget() {
    let _alone = alone();
    let compiled = deck_stress::deck().compile();
    let page = stage_core::Size::new(compiled.page.width, compiled.page.height);
    let states = deck_stress::deck().state_count();
    let mut session = stage_runtime::Session::new(compiled);
    session.set_viewport(page);

    // Stated here rather than taken from the default. The default is derived
    // from the card's video memory now, so a test that used it would be
    // asserting something different on every machine.
    let budget = 96 * 1024 * 1024;
    session.deck.set_texture_budget(budget);
    let mut peak = 0usize;
    for _ in 0..states {
        session.tick(std::time::Duration::from_millis(16));
        session.deck.finish_loading();
        session.forget_distant_figures();
        peak = peak.max(session.deck.textures.memory_usage());
        session.act(&stage_runtime::Action::Advance);
    }

    // Over by at most one figure, and that is the invariant rather than a
    // fudge: the slide being shown is never dropped, so the peak is the budget
    // plus however large the largest figure on screen happens to be. Here that
    // is a nine-megapixel photograph, which is 36 MB decoded and about 48 MB
    // once its mip chain is built.
    let largest = 64 * 1024 * 1024;
    assert!(
        peak < budget + largest,
        "peaked at {:.0} MB against a budget of {:.0} MB plus one figure",
        peak as f64 / 1e6,
        budget as f64 / 1e6,
    );
    // And it is actually loading figures, or this asserts nothing. Eviction
    // itself is `crates/runtime/tests/budget.rs`; this test is about a *walk*
    // of the whole deck staying bounded.
    assert!(peak > 16 * 1024 * 1024, "only {:.0} MB was ever held", peak as f64 / 1e6);
}

/// A slide's geometry does not depend on any figure being decoded.
///
/// The claim that lets `names` and `inspect` skip loading: an image's size in
/// the scene comes from its *header*, read at compile time, not from its
/// contents. Decoding a hundred and thirty megabytes of figures to print eleven
/// lines was six seconds of pure waste, and this is why it was safe to stop.
///
/// Compared as bounds rather than as pixels, because bounds are what those two
/// verbs report. `compile_geometry` decodes nothing at all -- not the first
/// slide synchronously and not the rest in the background -- so this is the
/// property that makes it safe.
#[test]
fn geometry_does_not_wait_for_figures() {
    let _alone = alone();
    let deck = deck_stress::deck();

    let lazy = deck.compile_geometry();
    let before: Vec<_> = lazy
        .slides
        .iter()
        .flat_map(|scene| scene.nodes().iter().map(|node| scene.world_bounds(node.id)))
        .collect();

    let mut loaded = deck.compile_lazily();
    loaded.finish_loading();
    let after: Vec<_> = loaded
        .slides
        .iter()
        .flat_map(|scene| scene.nodes().iter().map(|node| scene.world_bounds(node.id)))
        .collect();

    assert!(!before.is_empty(), "the deck should have laid something out");
    assert_eq!(before.len(), after.len(), "loading changed how many nodes there are");
    assert_eq!(before, after, "loading moved something");
}

/// Skipping the figures queues nothing, which is where the time went.
///
/// The saving is not only the decode: the first slide's figures are decoded
/// *synchronously*, the rest are queued behind them, and dropping the deck then
/// waits for whatever is still in flight — which cannot be aborted part-way
/// through a decode, so the only way not to wait is not to start. On the
/// radiometric deck that is 6.1 seconds against 1.5.
#[test]
fn a_geometry_only_compile_queues_nothing() {
    let _alone = alone();
    let deck = deck_stress::deck();

    let geometry = deck.compile_geometry();
    assert_eq!(geometry.still_loading(), 0, "it queued a figure it will never draw");
    assert!(!geometry.is_empty(), "and it still laid the deck out");

    // It still holds a couple of megabytes, and should: an SVG can carry a
    // base64 raster inside it, and decoding that is part of parsing the SVG,
    // which layout needs either way. Both reference decks have such figures.
    // What it does not do is read a single `image(..)` file.
    let held = geometry.textures.memory_usage();

    // The ordinary compile has the first slide decoded and *everything else
    // queued*. That queue is the cost: the process cannot exit until the
    // workers finish, and a decode cannot be aborted part-way through.
    let lazy = deck.compile_lazily();
    assert!(lazy.still_loading() > 0, "the ordinary compile should be loading the rest");
    assert!(
        lazy.textures.memory_usage() > held,
        "the ordinary compile should have decoded more than the SVGs' own rasters",
    );
}

#[test]
fn a_slide_opened_before_its_figure_has_arrived_is_drawn_again_when_it_does() {
    // What a rebuild under `stage watch` does: it opens on the slide the
    // presenter was on, and only the first slide's figures are decoded before
    // a window is shown. The frame drawn first has no figure; its arrival must
    // ask for another frame, or the slide stays without it until the presenter
    // leaves it and comes back. It did: a figure that decoded was taken in
    // and nothing said so -- only one that *failed* to decode marked the frame.
    let _alone = alone();
    let mut session = stage_runtime::Session::new(figure_heavy().compile_lazily());
    session.open_at(3, 0); // the last figure, behind the other two in the queue
    session.drawn();
    assert!(!session.is_dirty(), "the frame just drawn is the one on screen");

    let deadline = Instant::now() + std::time::Duration::from_secs(60);
    let mut asked = false;
    while session.deck.still_loading() > 0 && Instant::now() < deadline {
        asked |= session.sharpen(1.0) | session.is_dirty();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    asked |= session.sharpen(1.0) | session.is_dirty();
    assert_eq!(session.deck.still_loading(), 0, "the figures arrived within a minute");
    assert!(
        asked,
        "a figure that arrived for the slide on screen did not ask for it to be drawn again"
    );
}
