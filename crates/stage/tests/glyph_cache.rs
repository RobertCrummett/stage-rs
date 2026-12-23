//! The glyph cache must change speed and nothing else.
//!
//! `crates/render/tests/atlas_blit.rs` proves that for one synthetic outline
//! under controlled transforms. This proves it for **every slide of both
//! reference presentations**, which is where the awkward cases actually live:
//! rotated text, text inside a group with opacity, text under a clip, maths
//! glyphs from a second font, colour glyphs drawn as layers, text at whatever
//! sub-pixel offsets a real layout produces.
//!
//! The assertion is byte equality of the whole canvas, not a tolerance. §63
//! makes the cache bypassable by definition; if these two paths can differ at
//! all then turning the cache on is a visual change, and the user's standing
//! requirement is that it is not.
//!
//! Every comparison also asserts that glyphs were *actually* blitted. Two
//! renderings that both took the direct path are equal for the wrong reason,
//! and that is the shape of vacuous test this suite has been caught writing
//! before.

use stage_core::{Size, Transform};
use stage_render::scene_render::{self, Frame};
use stage_render::{Canvas, GlyphAtlas};
use stage_runtime::Session;

/// A deck, with the assets this repository commits beside it.
///
/// The assets live in `examples/assets` since ADR-0017. This probed
/// `examples/<deck>/` for a long time after they moved, found nothing, and
/// printed "figures are not here" -- so every assertion in this file passed
/// by skipping, and the identity claim §43 makes about the glyph cache was
/// checked by nothing.
///
/// **So it no longer returns an `Option`.** These figures are committed here;
/// a machine that lacks them has a bad checkout, not a missing capability, and
/// that is a failure rather than a skip. `stage_testkit::required_assets`
/// carries the general form of the rule and its guard.
fn deck(which: &str) -> stage::Deck {
    let root =
        std::path::PathBuf::from(format!("{}/../../examples/assets", env!("CARGO_MANIFEST_DIR")));
    let probe = if which == "demo" { "tiger.svg" } else { "earth.jpg" };
    assert!(
        root.join(probe).is_file(),
        "{} is missing; has the asset directory moved again?",
        root.join(probe).display()
    );
    match which {
        "demo" => deck_demo::deck().assets(root),
        _ => deck_stress::deck().assets(root),
    }
}

/// The fewest glyphs a comparison of `which` may have blitted and still be a
/// comparison of the cached path against the direct one.
///
/// The guard against passing for the wrong reason: two renderings that both
/// took the direct path are equal for the wrong reason, and this suite has
/// been caught writing that test before. The number is **per deck** because
/// the decks are nothing alike in size, and a single threshold tuned for the
/// larger one is what made this file fail the moment the assets were found
/// again. Measured at 960 pixels wide: the demonstration deck's five states
/// blit 445 glyphs on one thread and 768 across four (bands each blit their
/// own rows of a glyph, so the banded count is higher), the stress deck's
/// forty states 9786 and 14412. Each bound is a little under half of the
/// one-thread figure, so a cache that quietly stopped admitting most of a
/// deck's glyphs still fails here, and one that admits them all passes with
/// room for a layout change.
fn fewest_blits(which: &str) -> usize {
    match which {
        "demo" => 200,
        _ => 4500,
    }
}

/// What one comparison found.
#[derive(Default)]
struct Tally {
    states: usize,
    blitted: usize,
    /// One line per state that differed, so a failure names every one rather
    /// than only the first.
    differing: Vec<String>,
}

/// Renders every state of a deck twice and compares.
///
/// `threads` of one goes through `render_with`; more goes through
/// `render_across_with`, which is a different code path and the one a
/// presentation actually uses.
fn compare_deck(which: &str, threads: usize) -> Tally {
    let deck = deck(which);
    let mut compiled = deck.compile_lazily();
    compiled.finish_loading();
    let states = compiled.len();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let background = compiled.page.fill.unwrap_or(stage_core::Color::BLACK);
    // Small enough that ninety slides is quick, large enough that glyphs land
    // on varied sub-pixel offsets rather than a handful of tidy ones.
    let width = 960u32;
    let scale = f64::from(width) / page.width.to_pt();
    let height = (page.height.to_pt() * scale).round() as u32;
    let camera = Transform::uniform_scale(scale);

    let mut session = Session::new(compiled);
    session.set_viewport(page);

    let mut atlas = GlyphAtlas::new();
    let mut tally = Tally::default();

    for state in 0..states {
        let Some(scene) = session.deck.slide(state) else { continue };
        tally.states += 1;

        let mut plain = Canvas::filled(width, height, background);
        let textures = &session.deck.textures;
        if threads > 1 {
            scene_render::render_across(scene, &mut plain, camera, None, textures, threads);
        } else {
            scene_render::render(scene, &mut plain, camera, None, textures);
        }

        // Twice, because admission builds a mask on a key's *second* sighting.
        // A presenter's second look at a slide is the case being modelled, and
        // one pass would leave every glyph on the direct path -- which is to
        // say, would make this test compare the direct path with itself.
        let mut cached = Canvas::filled(width, height, background);
        let mut stats = Default::default();
        for _ in 0..2 {
            scene_render::prepare(scene, camera, cached.tolerance(), &mut atlas);
            cached = Canvas::filled(width, height, background);
            let frame = Frame::new(textures).with_glyphs(&atlas);
            stats = if threads > 1 {
                scene_render::render_across_with(scene, &mut cached, camera, None, &frame, threads)
            } else {
                scene_render::render_with(scene, &mut cached, camera, None, &frame)
            };
        }
        tally.blitted += stats.glyphs_blitted;

        let mut differing = 0usize;
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
        let mut worst = 0u8;
        for (i, (a, b)) in plain.pixels().iter().zip(cached.pixels()).enumerate() {
            if a == b {
                continue;
            }
            differing += 1;
            let (x, y) = ((i as u32) % width, (i as u32) / width);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            let (p, q) = (a.to_rgba8(), b.to_rgba8());
            worst = worst.max((0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap_or(0));
        }
        if differing > 0 {
            tally.differing.push(format!(
                "state {state}: {differing} of {} pixels differ, worst {worst}/255, within                  x {x0}..={x1} y {y0}..={y1} of {width}x{height} ({} glyphs blitted)",
                plain.pixels().len(),
                stats.glyphs_blitted,
            ));
        }
    }
    tally
}

#[test]
fn a_cached_frame_is_byte_identical_on_one_thread() {
    let mut checked = 0;
    for which in ["demo", "stress"] {
        let tally = compare_deck(which, 1);
        checked += 1;
        assert!(
            tally.differing.is_empty(),
            "{which}:
  {}",
            tally.differing.join(
                "
  "
            )
        );
        assert!(tally.states > 0, "{which} rendered no states");
        // The guard against passing for the wrong reason.
        assert!(
            tally.blitted >= fewest_blits(which),
            "{which} blitted only {} glyphs across {} states (fewer than {}), so this compared \
             two direct renders",
            tally.blitted,
            tally.states,
            fewest_blits(which)
        );
        eprintln!("{which}: {} states, {} glyphs blitted", tally.states, tally.blitted);
    }
    // Not a skip any more: both decks' assets are committed, so nothing can
    // legitimately have compared nothing.
    assert_eq!(checked, 2, "both decks must have been compared");
}

/// The banded path, which is what a presentation window actually runs. Bands
/// share the cache immutably and each recompute their own keys, so a transform
/// that differed by one bit between bands would show up here and nowhere else.
#[test]
fn a_cached_frame_is_byte_identical_across_threads() {
    let mut checked = 0;
    for which in ["demo", "stress"] {
        let tally = compare_deck(which, 4);
        checked += 1;
        assert!(
            tally.differing.is_empty(),
            "{which}:
  {}",
            tally.differing.join(
                "
  "
            )
        );
        assert!(
            tally.blitted >= fewest_blits(which),
            "{which} blitted only {} glyphs (fewer than {}), so this compared two direct renders",
            tally.blitted,
            fewest_blits(which)
        );
        eprintln!(
            "{which}: {} states, {} glyphs blitted across threads",
            tally.states, tally.blitted
        );
    }
    // Not a skip any more: both decks' assets are committed, so nothing can
    // legitimately have compared nothing.
    assert_eq!(checked, 2, "both decks must have been compared");
}

/// A moving picture must not accumulate masks it will never use again, and
/// must still draw exactly what it would have drawn without a cache.
#[test]
fn a_moving_camera_neither_grows_the_cache_nor_changes_the_picture() {
    let deck = deck("demo");
    let mut compiled = deck.compile_lazily();
    compiled.finish_loading();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let background = compiled.page.fill.unwrap_or(stage_core::Color::BLACK);
    let mut session = Session::new(compiled);
    session.set_viewport(page);
    // A deck with no first slide would silently pass a `return` here.
    let scene = session.deck.slide(0).expect("the deck has a first slide");

    let width = 960u32;
    let base = f64::from(width) / page.width.to_pt();
    let height = (page.height.to_pt() * base).round() as u32;

    let mut atlas = GlyphAtlas::new();
    let mut peak = 0usize;
    for step in 0..30 {
        // A zoom that lands on a different scale every frame, as a camera
        // flight does, so no key is ever sighted twice.
        let camera = Transform::uniform_scale(base * (1.0 + f64::from(step) * 0.004_37));
        let mut plain = Canvas::filled(width, height, background);
        let textures = &session.deck.textures;
        scene_render::render(scene, &mut plain, camera, None, textures);

        scene_render::prepare(scene, camera, plain.tolerance(), &mut atlas);
        let mut cached = Canvas::filled(width, height, background);
        let frame = Frame::new(textures).with_glyphs(&atlas);
        scene_render::render_with(scene, &mut cached, camera, None, &frame);

        assert_eq!(
            plain.pixels().iter().zip(cached.pixels()).filter(|(a, b)| a != b).count(),
            0,
            "frame {step} of a flight differs"
        );
        peak = peak.max(atlas.stats().bytes);
    }

    // Thirty frames of a flight, each sighting keys the next frame will not
    // want. Without per-frame eviction this grows without bound; the number
    // that matters is that it does not.
    eprintln!("peak residency during a 30-frame flight: {} KB", peak / 1024);
    assert!(
        peak < 4 * 1024 * 1024,
        "a camera flight retained {} KB of masks it can never reuse",
        peak / 1024
    );
}
