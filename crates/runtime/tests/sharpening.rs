//! Zooming into a real figure, end to end (ADR-0014).
//!
//! The unit tests check that the planner asks for the right window and that a
//! texture prefers one. This checks the thing those two are for: that a
//! presenter who zooms into a figure in an actual deck ends up looking at more
//! pixels than were stored, without any frame having waited for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use stage_core::Abs;
use stage_doc::{Page, TextStyle};
use stage_runtime::{Compiled, FontRequest, Session};

fn deck_root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"))
}

/// The figure these tests zoom into: 3000 pixels across, and a real file.
///
/// `Figures/Sponsors.png` was here until ADR-0017 removed the reference decks
/// with it, at which point every test in this file returned "skipped" — which
/// looks exactly like passing, and did for as long as nobody looked.
const FIGURE: &str = "earth.jpg";

/// How coarsely the figure is stored, in pixels across.
///
/// Below the file's own 3000, and deliberately: these tests are about a
/// presenter zooming past what was stored and getting the pixels the cap threw
/// away, so there has to *be* something thrown away. The default cap of 4096 is
/// above this file, so nothing would be.
const CAP: u32 = 1024;

/// How wide the figure is drawn, in inches.
///
/// Four rather than the full sixteen so that the whole-slide view is *not*
/// asking for more pixels than are stored: at rest the figure covers a quarter
/// of a 3840-pixel screen, which is 960 pixels against the 1024 texels held for
/// it. That is what makes "pull the camera back and the extra pixels are given
/// up" a claim about the camera rather than about the cap.
const WIDE: f64 = 4.0;

/// One slide holding one large figure, filling the page.
///
/// **Not an `Option`.** `earth.jpg` is committed to this repository, so a
/// checkout without it is broken rather than merely different, and every test
/// here returning "skipped" — which is what they all did after ADR-0017 —
/// hides that instead of reporting it. `stage_testkit::required_assets` lists
/// the file and `crates/testkit/tests/assets.rs` guards it.
fn one_figure() -> Compiled {
    let root = deck_root();
    assert!(
        root.join(FIGURE).is_file(),
        "{} is missing; has the asset directory moved again?",
        root.join(FIGURE).display()
    );
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle::default(),
    };
    let body = stage_deck::prelude::content![
        stage_deck::prelude::place(stage_deck::prelude::Horizon + stage_deck::prelude::Center)
            .body(stage_deck::prelude::image(FIGURE).width(Abs::inches(WIDE))),
    ];
    // Compiled without decoding, so the cache can be given its cap before the
    // figure goes into it: `TextureCache` fixes the cap at construction, and a
    // deck compiled the ordinary way has already decoded at the default one.
    let mut deck = Compiled::compile_content_with(
        &body,
        page,
        Path::new(&root),
        &FontRequest::default(),
        stage_runtime::deck::Figures::Skipped,
    );
    deck.textures = stage_render::TextureCache::with_max_dimension(CAP);
    deck.want(0);
    deck.finish_loading();
    deck
}

#[test]
fn zooming_into_a_real_figure_gets_pixels_the_cap_threw_away() {
    let deck = one_figure();
    let resource = deck.textures.iter_ids().next().expect("the figure is in the cache");
    let stored = deck.textures.get(resource).expect("cached").size().0;
    let source = deck.textures.get(resource).expect("cached").source_size().0;
    assert!(stored < source, "the figure is larger than the cap, so detail was dropped");

    let mut session = Session::new(deck);
    // Zoom well past what the stored texture can serve.
    for _ in 0..24 {
        session.act(&stage_runtime::Action::ZoomBy {
            factor: 1.2,
            at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
        });
    }
    session.tick(Duration::from_millis(600));

    // A device scale of 240 points per inch is a 3840-pixel-wide 16-inch page.
    let scale = 3840.0 / (16.0 * 72.0);
    let started = Instant::now();
    session.sharpen(scale);
    let asking = started.elapsed();
    assert!(
        asking < Duration::from_millis(50),
        "asking for a window must not block the frame: took {asking:?}"
    );

    // Wait for the worker, the way a presenter holding still would.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut factor = 1.0;
    while Instant::now() < deadline {
        session.sharpen(scale);
        let texture = session.deck.textures.get(resource).expect("cached");
        factor = texture.detail_factor();
        if factor > 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("stored {stored} of {source}; window is {factor:.2}x the stored resolution");
    assert!(
        factor > 1.2,
        "after zooming in, the figure should be held at more than its stored \
         resolution, but the window is {factor:.2}x"
    );
}

#[test]
fn a_deck_at_rest_never_asks_for_a_window() {
    let deck = one_figure();
    let resource = deck.textures.iter_ids().next().expect("the figure is in the cache");
    let mut session = Session::new(deck);
    // A whole-slide camera on a 1080p display: the figure covers a quarter of
    // the width, so it is drawn at about 480 device pixels from a texture with
    // 1024 texels across.
    let scale = 1920.0 / (16.0 * 72.0);
    for _ in 0..20 {
        session.sharpen(scale);
        std::thread::sleep(Duration::from_millis(10));
    }
    let texture = session.deck.textures.get(resource).expect("cached");
    assert!(
        texture.detail_region().is_none(),
        "a figure shown whole has texels to spare and must not be re-read"
    );
}

/// Waits for a detail window to land, and says how long it took.
fn time_a_window(session: &mut Session, scale: f64) -> Option<Duration> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(30);
    while Instant::now() < deadline {
        if session.sharpen(scale) {
            return Some(started.elapsed());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

#[test]
fn panning_after_a_zoom_does_not_decode_the_file_again() {
    let deck = one_figure();
    let mut session = Session::new(deck);
    let scale = 3840.0 / (16.0 * 72.0);

    for _ in 0..24 {
        session.act(&stage_runtime::Action::ZoomBy {
            factor: 1.2,
            at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
        });
    }
    session.tick(Duration::from_millis(600));

    let first = time_a_window(&mut session, scale).expect("the first window arrives");

    // Pan far enough to leave the window behind, which used to mean reading
    // the whole file again.
    for _ in 0..12 {
        session.act(&stage_runtime::Action::PanBy {
            dx: Abs::inches(0.4),
            dy: Abs::ZERO,
            at: None,
        });
    }
    session.tick(Duration::from_millis(200));
    let second = time_a_window(&mut session, scale).expect("the second window arrives");

    println!("first window {first:?}, second after panning {second:?}");
    assert!(
        second * 3 < first,
        "a window cut from pixels already in hand should be far quicker than the decode that produced them: {first:?} then {second:?}"
    );
}

#[test]
fn pulling_the_camera_back_gives_the_memory_back() {
    let deck = one_figure();
    let mut session = Session::new(deck);
    let scale = 3840.0 / (16.0 * 72.0);
    for _ in 0..24 {
        session.act(&stage_runtime::Action::ZoomBy {
            factor: 1.2,
            at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
        });
    }
    session.tick(Duration::from_millis(600));
    time_a_window(&mut session, scale).expect("a window arrives");
    assert!(session.examining().is_some(), "a figure being zoomed into is held");

    session.act(&stage_runtime::Action::ResetCamera);
    session.tick(Duration::from_millis(600));
    session.sharpen(scale);
    assert!(
        session.examining().is_none(),
        "the whole slide is in view again, so nothing is being examined"
    );
}
