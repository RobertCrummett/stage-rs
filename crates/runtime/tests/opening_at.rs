//! Opening a deck somewhere other than the beginning (§58).
//!
//! A deck is a program, so "source reload" is rebuild-and-replace: `rustc` does
//! the rebuild and this does the reopen. What it has to get right is the part
//! an author notices — coming back to the slide being worked on, and not
//! falling over when that slide has just been deleted.

use stage_core::{Abs, Color};
use stage_doc::{Content, Item, Page, TextStyle};
use stage_runtime::{Action, Compiled, FontRequest, Session};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle { fill: Some(Color::WHITE), ..TextStyle::default() },
    }
}

/// Four slides, the third of which has two steps.
fn deck() -> Compiled {
    use stage_deck::prelude::*;
    let plain = |n: usize| slide(content![text(format!("slide {n}"))]);
    let stepped =
        slide(content![tag("a", text("first")), tag("b", text("second")),]).step(show("b"));
    Compiled::compile_slides(
        &[plain(1), plain(2), stepped, plain(4)],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    )
}

#[test]
fn a_session_opens_where_it_is_told() {
    let mut session = Session::new(deck());
    session.open_at(2, 0);
    assert_eq!(session.slide(), 2);
    assert_eq!(session.state(), 0);
    assert_eq!(session.position(), (3, 1), "reported counting from one");
}

#[test]
fn it_opens_on_a_step_as_well_as_a_slide() {
    let mut session = Session::new(deck());
    session.open_at(2, 1);
    assert_eq!((session.slide(), session.state()), (2, 1));
    assert_eq!(session.position(), (3, 2));
}

#[test]
fn a_position_that_no_longer_exists_is_clamped_rather_than_refused() {
    // The case this is for: a slide deleted between one build and the next.
    // Landing on the last slide is what an author wants; an error is not.
    let mut session = Session::new(deck());
    session.open_at(99, 99);
    assert_eq!(session.slide(), 3, "clamped to the last slide");
    assert_eq!(session.state(), 0, "which has one state");

    session.open_at(2, 99);
    assert_eq!((session.slide(), session.state()), (2, 1), "clamped to the last step");
}

#[test]
fn where_it_was_left_is_where_it_reopens() {
    // The round trip the watch script depends on.
    let mut session = Session::new(deck());
    session.open_at(2, 1);
    let (slide, step) = session.position();

    let mut again = Session::new(deck());
    again.open_at(slide - 1, step - 1);
    assert_eq!(again.position(), (slide, step));
}

#[test]
fn a_deck_of_one_blank_slide_does_not_panic_when_told_to_open_at_a_slide() {
    // Not an empty deck, whatever it looks like: layout lays a document with
    // nothing in it out as one empty *page*, so this is a deck of one blank
    // slide. Worth keeping as the case it actually is — a deck whose slides are
    // all empty is what a deck under construction looks like.
    let compiled = Compiled::compile_content(
        &Content::from(vec![Item::Space]),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    assert_eq!(compiled.len(), 1, "an empty document is one empty page");
    let mut session = Session::new(compiled);
    session.open_at(5, 5);
    assert_eq!(session.slide(), 0);
}

/// A deck with no slides in it at all.
///
/// The state `driver::present` refuses to open a window on, and the one every
/// index into `Compiled` has to survive anyway: a `Session` is built before
/// anything asks how many slides there are, and a deck under construction is
/// briefly this.
fn nothing() -> Compiled {
    let mut compiled =
        Compiled::compile_slides(&[], page(), std::path::Path::new("."), &FontRequest::default());
    // Both are public, and clearing them is exactly what "no slides" means.
    // Going through `compile_slides(&[])` first rather than conjuring a
    // `Compiled` from nothing keeps every other field the shape a real deck
    // gives it.
    compiled.slides.clear();
    compiled.states.clear();
    compiled
}

#[test]
fn a_deck_with_no_slides_at_all_is_navigable_without_panicking() {
    // Every one of these indexes into a list that is empty. §34: a deck that
    // cannot be shown is a diagnostic, never a crash.
    let compiled = nothing();
    assert!(compiled.is_empty());
    assert_eq!(compiled.len(), 0);

    let mut session = Session::new(compiled);
    assert_eq!(session.slide(), 0);
    // One, not zero: `Session::states` floors at one so that nothing above it
    // has to special-case a slide with no steps, and a slide that is not there
    // takes the same answer.
    assert_eq!(session.states(), 1);
    session.open_at(0, 0);
    session.open_at(5, 5);
    assert_eq!((session.slide(), session.state()), (0, 0));

    for action in [
        Action::Advance,
        Action::Retreat,
        Action::NextSlide,
        Action::PreviousSlide,
        Action::FirstSlide,
        Action::LastSlide,
        Action::ResetCamera,
        Action::ToggleDebug,
        Action::ToggleBounds,
    ] {
        session.act(&action);
    }
    assert_eq!(session.slide(), 0);
    session.tick(std::time::Duration::from_millis(16));
    let _ = session.view(1.0);
    // And the developer overlay, which reads the deck to report on it.
    assert!(session.deck.slide(0).is_none());
    let _ = session.inspection();
}

#[test]
fn a_deck_with_no_slides_is_not_a_page_break_in_a_slide_body() {
    // Layout lays an empty document out as one page, so the deck describes no
    // slides and one came back -- which is exactly the shape of the "a slide
    // body contains a page break of its own" guard, and it fired. A deck with
    // nothing in it has one problem and `driver::present` already says what it
    // is; a warning about a page break nobody wrote is a false trail.
    let compiled =
        Compiled::compile_slides(&[], page(), std::path::Path::new("."), &FontRequest::default());
    let said: String = compiled
        .diagnostics
        .items()
        .iter()
        .map(|d| d.message.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!said.contains("page break"), "{said}");
    // One empty state per laid-out page, so nothing downstream has to ask
    // whether a slide has any.
    assert_eq!(compiled.states.len(), compiled.len());
    assert!(compiled.states.iter().all(|states| states.len() == 1));
}

/// A deck whose second step frames a named figure.
fn framed() -> Compiled {
    use stage_deck::prelude::*;
    let body = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("here", text("Here"))),
        place(Bottom + Right).at(inches(-1.0), inches(-1.0)).body(tag("there", text("There"))),
    ];
    Compiled::compile_slides(
        &[slide(body).step(look_at("there"))],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    )
}

/// Runs the clock out.
fn settle(session: &mut Session) {
    for _ in 0..600 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            return;
        }
    }
}

#[test]
fn resetting_returns_to_the_framing_the_step_established() {
    // The gap this closes: a step that says `look_at` establishes a view, and a
    // presenter who then zooms in wants *that* back — not the whole slide.
    // Escape used to go to the whole slide, so the only way back was to leave
    // the slide and return, which re-runs the step.
    let mut session = Session::new(framed());
    session.act(&stage_runtime::Action::Advance);
    settle(&mut session);
    let framing = session.camera();
    assert!(framing.zoom > 1.5, "the step should have framed something: {framing:?}");

    // Rummage about.
    session.act(&stage_runtime::Action::ZoomBy {
        factor: 3.0,
        at: stage_core::Point::new(Abs::inches(2.0), Abs::inches(2.0)),
    });
    session.act(&stage_runtime::Action::PanBy {
        dx: Abs::inches(2.0),
        dy: Abs::inches(1.0),
        at: None,
    });
    settle(&mut session);
    assert!(!session.camera().close_to(&framing, 1e-6), "the camera should have moved");

    session.act(&stage_runtime::Action::ResetCamera);
    settle(&mut session);
    assert!(
        session.camera().close_to(&framing, 1e-6),
        "reset must return to the step's own framing, not the whole slide: \
         wanted {framing:?}, got {:?}",
        session.camera()
    );
}

#[test]
fn a_step_that_frames_nothing_still_resets_to_the_whole_slide() {
    let mut session = Session::new(framed());
    let whole = session.camera();
    session.act(&stage_runtime::Action::ZoomBy {
        factor: 4.0,
        at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
    });
    settle(&mut session);
    session.act(&stage_runtime::Action::ResetCamera);
    settle(&mut session);
    assert!(session.camera().close_to(&whole, 1e-6), "the first state frames nothing");
}

#[test]
fn stepping_back_off_a_framed_state_takes_its_framing_with_it() {
    let mut session = Session::new(framed());
    session.act(&stage_runtime::Action::Advance);
    settle(&mut session);
    session.act(&stage_runtime::Action::Retreat);
    settle(&mut session);
    let whole =
        stage_runtime::Camera::framing(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&stage_runtime::Action::ZoomBy {
        factor: 4.0,
        at: stage_core::Point::new(Abs::inches(8.0), Abs::inches(4.5)),
    });
    settle(&mut session);
    session.act(&stage_runtime::Action::ResetCamera);
    settle(&mut session);
    assert!(
        session.camera().close_to(&whole, 1e-6),
        "going back to a state that frames nothing must take the whole slide with it"
    );
}

#[test]
fn resetting_twice_shows_the_whole_slide() {
    // Making a step's framing the resting view would otherwise leave a
    // presenter no way to see the whole slide, so reset is a toggle: back to
    // where the step put you, then out to everything.
    let mut session = Session::new(framed());
    session.act(&stage_runtime::Action::Advance);
    settle(&mut session);
    let framing = session.camera();

    session.act(&stage_runtime::Action::ResetCamera);
    settle(&mut session);
    let whole = session.camera();
    assert!(whole.zoom < framing.zoom, "the second press should pull out: {whole:?}");

    session.act(&stage_runtime::Action::ResetCamera);
    settle(&mut session);
    assert!(
        session.camera().close_to(&framing, 1e-6),
        "and the third should go back to the step's framing"
    );
}

/// A run says how to open it again, and those arguments do.
///
/// The loop this closes: rebuilding in the middle of nudging a figure used to
/// come back with the bounds off and the camera on the whole slide, so every
/// build cost a `B` and a re-zoom.
#[test]
fn a_run_says_the_arguments_that_would_resume_it() {
    use stage_runtime::{LeftAt, Overlays};

    // The plain case is short, because most of the time it is the plain case.
    let plain = LeftAt {
        slide: 3,
        step: 2,
        overlays: Overlays::default(),
        // The camera is where this state rests, which is the common case.
        camera: (1.0, 8.0, 4.5),
        home: (1.0, 8.0, 4.5),
        software: false,
        adapter: None,
        present: false,
        fit: None,
        keep_view: None,
        panes: Vec::new(),
        blends: Vec::new(),
        plots: Vec::new(),
        spotlight: None,
        moved: Vec::new(),
        window: None,
        focused: true,
        fullscreen: false,
        reload: false,
        failed: None,
    };
    assert_eq!(plain.arguments(), "--at 3.2");

    // Each overlay is worth carrying on its own, and they come out in a fixed
    // order so that the line a deck prints is the same line every time.
    let outlined =
        LeftAt { overlays: Overlays { bounds: true, ..Overlays::default() }, ..plain.clone() };
    assert_eq!(outlined.arguments(), "--at 3.2 --bounds");

    let everything = LeftAt {
        overlays: Overlays {
            bounds: true,
            grid: stage_runtime::Grid::Ruled,
            debug: true,
            keys: true,
            inspect: true,
            arrange: true,
        },
        ..plain.clone()
    };
    assert_eq!(
        everything.arguments(),
        "--at 3.2 --bounds --grid --debug --keys --inspect --arrange",
    );

    // And so is a camera that has been moved.
    let zoomed = LeftAt { camera: (2.4, 5.1, 3.2), ..outlined.clone() };
    assert_eq!(zoomed.arguments(), "--at 3.2 --bounds --camera 2.400,5.100,3.200");

    // A camera at rest is left out: the common case should be a line somebody
    // can read.
    let home = LeftAt { camera: outlined.home, ..outlined.clone() };
    assert_eq!(home.arguments(), "--at 3.2 --bounds");

    // A *pan* at 1x is a camera somebody moved, and is carried. Comparing the
    // magnification alone dropped it, so every save put the slide back in the
    // middle of the screen for anybody who had shifted it sideways.
    let panned = LeftAt { camera: (1.0, 5.1, 3.2), ..outlined.clone() };
    assert_eq!(panned.arguments(), "--at 3.2 --bounds --camera 1.000,5.100,3.200");

    // The window is carried whenever it is known, with no "where it starts" to
    // compare against: a reload that moved the window would make the eye find
    // it again after every save, which is most of what makes a reload feel
    // worse than pressing a key.
    let placed = LeftAt { window: Some((140, 96, 1280, 720)), ..plain.clone() };
    assert_eq!(placed.arguments(), "--at 3.2 --window 140,96,1280,720");

    // Focus is carried only when it is *missing*, which is the unusual case and
    // keeps the ordinary line short. It also means a line typed by hand opens a
    // window somebody can use — the flag has to be the negative one, or every
    // partial line would produce a presentation that ignores the keyboard.
    let aside = LeftAt { focused: false, ..plain.clone() };
    assert_eq!(aside.arguments(), "--at 3.2 --unfocused");

    // How the run was drawing travels too (ADR-0016). A reload that dropped
    // these moved the talk onto another card, or onto the software renderer,
    // or put the authoring keys back in front of an audience.
    let on_a_card =
        LeftAt { software: true, adapter: Some("9070".into()), present: true, ..plain.clone() };
    // The card is joined to its flag with `=`, because a `resume:` line is
    // split on whitespace by everything that reads one.
    assert_eq!(on_a_card.arguments(), "--at 3.2 --software --adapter=9070 --present");
}

/// A card named in two words cannot travel, and is left off rather than cut.
///
/// `adapter::find` matches any substring of an adapter's name, so half a name
/// still matches — and matches whatever it happens to match first, which on a
/// machine with two cards is how a talk quietly resumes on the wrong one. A
/// line without the flag resumes on the adapter the policy chooses, which is a
/// defensible answer; `--adapter RX` is not.
#[test]
fn an_adapter_named_in_two_words_is_left_off_the_line() {
    use stage_runtime::{LeftAt, Overlays, Resume};

    let left = LeftAt {
        slide: 1,
        step: 1,
        overlays: Overlays::default(),
        camera: (1.0, 8.0, 4.5),
        home: (1.0, 8.0, 4.5),
        software: false,
        adapter: Some("RX 9070".into()),
        present: false,
        fit: None,
        keep_view: None,
        panes: Vec::new(),
        blends: Vec::new(),
        plots: Vec::new(),
        spotlight: None,
        moved: Vec::new(),
        window: None,
        focused: true,
        fullscreen: false,
        reload: false,
        failed: None,
    };
    let spoken = left.arguments();
    assert_eq!(spoken, "--at 1.1", "a name that cannot survive the line is not written to it");
    let heard = Resume::parse(&spoken.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    assert_eq!(heard.adapter, None, "better no card than the wrong one");

    // And one word round-trips through the same pair, in both spellings.
    let one_word = LeftAt { adapter: Some("9070".into()), ..left };
    let spoken = one_word.arguments();
    let heard = Resume::parse(&spoken.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    assert_eq!(heard.adapter.as_deref(), Some("9070"));
    let typed = Resume::parse(&["--adapter".to_string(), "9070".to_string()]);
    assert_eq!(typed.adapter.as_deref(), Some("9070"), "what a person types still works");
}

/// Every developer overlay survives a rebuild, not just the outlines.
///
/// Reported from the watch loop: "if the background grid was on, this is not
/// restored with the rest of the debugging and development settings when
/// rebuilding". It was not, and neither were three others — `--bounds` was
/// simply the first anybody had wanted back, and the rest were never added.
///
/// This drives the whole loop the way `watch` does: switch things on, ask what
/// a run would print, feed that back through `Resume`, and switch a *fresh*
/// session on from it. Nothing here reads a field twice; each end goes through
/// the same pair of functions the reload uses.
#[test]
fn every_developer_overlay_survives_a_rebuild() {
    use stage_runtime::{Overlays, Resume};

    let keys = [
        Action::ToggleBounds,
        Action::ToggleGrid,
        Action::ToggleDebug,
        Action::ToggleHelp,
        Action::Inspect,
        Action::ToggleArrange,
    ];

    // One at a time, so a single one being dropped cannot hide behind another
    // being carried -- which is exactly the shape the bug had.
    for pressed in &keys {
        let mut before = Session::new(deck());
        before.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
        before.act(pressed);
        let showing = before.overlays();
        assert!(showing.any(), "{pressed:?} turned nothing on");

        let spoken = showing.arguments();
        let heard =
            Resume::parse(&spoken.split_whitespace().map(str::to_string).collect::<Vec<_>>());

        let mut after = Session::new(deck());
        after.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
        after.show(&heard.overlays);
        assert_eq!(
            after.overlays(),
            showing,
            "{pressed:?} was on, printed as `{spoken}`, and did not come back",
        );
    }

    // `shift-B` twice is the page's edge alone, which is its own flag: a
    // rebuild that brought back the whole grid, or nothing, would undo the
    // press that asked for less.
    let mut before = Session::new(deck());
    before.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    before.act(&Action::ToggleGrid);
    before.act(&Action::ToggleGrid);
    let showing = before.overlays();
    assert_eq!(showing.grid, stage_runtime::Grid::Edge);
    let spoken = showing.arguments();
    assert_eq!(spoken, " --page-edge");
    let heard = Resume::parse(&spoken.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    let mut after = Session::new(deck());
    after.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    after.show(&heard.overlays);
    assert_eq!(after.overlays(), showing, "the page's edge alone did not come back");

    // And all together, which is the state an author actually rebuilds from.
    let mut before = Session::new(deck());
    before.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    for pressed in &keys {
        before.act(pressed);
    }
    assert_eq!(
        before.overlays(),
        Overlays {
            bounds: true,
            grid: stage_runtime::Grid::Ruled,
            debug: true,
            keys: true,
            inspect: true,
            arrange: true,
        },
        "the six keys should turn on the six overlays",
    );
}

/// `--present` still overrules every one of them.
///
/// The rule was written for `--bounds` alone and has to hold for all five: a
/// resume line arrives with whatever was on screen, somebody adds `--present`
/// before walking to the podium, and the keys that would switch an overlay off
/// no longer exist. An overlay that survived that would be stuck on in front of
/// an audience.
#[test]
fn presenting_refuses_every_overlay_a_resume_line_asks_for() {
    use stage_runtime::Overlays;

    // The line a reload loop hands back, with `--present` added by hand on the
    // way to the podium.
    let asked = Overlays::parse(&[
        "--bounds".to_string(),
        "--grid".to_string(),
        "--debug".to_string(),
        "--keys".to_string(),
        "--inspect".to_string(),
        "--present".to_string(),
    ]);
    assert!(asked.any(), "the flags parse, or this test proves nothing");
    assert!(!asked.unless_presenting(true).any(), "an overlay reached a talk");
    assert_eq!(asked.unless_presenting(false), asked, "and authoring is unaffected");

    // And what `run` does with that: a session shown nothing shows nothing.
    let mut session = Session::new(deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.show(&asked.unless_presenting(true));
    assert!(!session.overlays().any(), "presenting must leave the screen clean");
}

/// And those arguments put a session back where it was.
#[test]
fn resuming_restores_the_camera_and_the_overlay() {
    let mut session = Session::new(deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    // As `run` applies them: the slide first, then the rest, because entering a
    // state sets the camera to that state's framing and would overwrite it.
    session.open_at(2, 0);
    session.act(&Action::ToggleBounds);
    session.look_at(stage_runtime::Camera::new(
        stage_core::Point::new(Abs::inches(5.1), Abs::inches(3.2)),
        2.4,
    ));

    assert_eq!(session.slide(), 2);
    assert!(session.outlining());
    assert!((session.camera().zoom - 2.4).abs() < 1e-9);
    assert!((session.camera().centre.x.to_inches() - 5.1).abs() < 1e-9);

    // And the camera is *there*, not easing towards it: a window that wobbles
    // into place while it opens is a wobble nobody asked for.
    let before = session.camera();
    session.tick(std::time::Duration::from_millis(500));
    assert!(session.camera().close_to(&before, 1e-9), "it should not have moved");
}

/// What a run prints to resume itself is what a run reads to resume.
///
/// `LeftAt::arguments` and `Resume::parse` are the reload loop: the deck prints
/// where it was, `stage watch` feeds it back, and the next window opens there.
/// They are only a loop if they agree, and nothing else checks that they do —
/// each was previously written and read in a different file, which is exactly
/// how a pair drifts.
#[test]
fn what_a_run_prints_to_resume_is_what_a_run_reads() {
    use stage_runtime::blends::BlendLook;
    use stage_runtime::panes::PaneLook;
    use stage_runtime::plots::PlotLook;
    use stage_runtime::{LeftAt, Overlays, Resume};

    // Every overlay on, because the defect this pair had was one of them
    // being carried and the rest silently dropped.
    let left = LeftAt {
        slide: 7,
        step: 3,
        overlays: Overlays {
            bounds: true,
            grid: stage_runtime::Grid::Ruled,
            debug: true,
            keys: true,
            inspect: true,
            arrange: true,
        },
        camera: (2.4, 5.1, 3.2),
        home: (1.0, 8.0, 4.5),
        software: true,
        adapter: Some("9070".into()),
        present: true,
        fit: None,
        keep_view: None,
        panes: vec![
            PaneLook { pane: "west".into(), view: (4.0, 1.25, 0.75) },
            PaneLook { pane: "east".into(), view: (2.5, 0.5, 0.5) },
        ],
        blends: vec![
            BlendLook { blend: "field".into(), mix: 0.6 },
            BlendLook { blend: "section".into(), mix: 2.0 },
        ],
        // One by name and one by its place on the slide, in units nothing here
        // can guess at: a range in farads has to come back as the same range.
        plots: vec![
            PlotLook { plot: "decay".into(), x: (2.2, 2.6), y: (0.31, 0.44) },
            PlotLook { plot: "2".into(), x: (1e-12, 5e-12), y: (10.0, -3.5) },
        ],
        // In a bar to the left of a fitted slide, so the place is negative.
        spotlight: Some(stage_runtime::SpotLook { radius: 1.65, at: (-0.5, 3.125) }),
        // Two things moved by hand: one anchored inward from the bottom right,
        // so its numbers are negative, and the second of two placements that
        // say the same thing.
        moved: vec![
            stage_runtime::MovedLook {
                slide: 7,
                from: (stage_scene::Side::End, stage_scene::Side::End),
                was: (-0.5, -0.4),
                nth: 0,
                to: (-0.5, -0.9),
            },
            stage_runtime::MovedLook {
                slide: 2,
                from: (stage_scene::Side::Start, stage_scene::Side::Start),
                was: (1.0, 2.6),
                nth: 1,
                to: (1.25, 2.6),
            },
        ],
        window: Some((140, 96, 1280, 720)),
        focused: false,
        fullscreen: false,
        reload: false,
        failed: None,
    };
    let spoken = left.arguments();
    let heard = Resume::parse(&spoken.split_whitespace().map(str::to_string).collect::<Vec<_>>());

    assert_eq!(heard.at, Some((7, 3)));
    assert_eq!(heard.overlays, left.overlays, "an overlay was spoken and not heard");
    assert_eq!(heard.window, left.window);
    let (zoom, x, y) = heard.camera.expect("the camera came through");
    // Three decimals out and back, so within a thousandth rather than exactly.
    assert!((zoom - 2.4).abs() < 1e-3 && (x - 5.1).abs() < 1e-3 && (y - 3.2).abs() < 1e-3);
    assert!(heard.unfocused, "the keyboard was somewhere else and the line did not say so");
    assert!(!heard.reload, "reload is asked for by the watcher, not carried in the line");
    assert!(heard.software, "the software renderer was asked for and the line did not say so");
    assert_eq!(heard.panes, left.panes, "a pane was spoken and not heard");
    assert_eq!(heard.blends, left.blends, "a blend was spoken and not heard");
    // Exactly, not to three places: a plot's ranges are in its own units.
    assert_eq!(heard.plots, left.plots, "a plot was spoken and not heard");
    assert_eq!(heard.spotlight, left.spotlight, "the light was on and the line did not say so");
    assert_eq!(heard.adapter.as_deref(), Some("9070"), "the card did not survive the line");
    assert!(heard.present, "a talk came back with the authoring keys switched on");
}

/// The light on the pointer travels only while it is on, and a value that is
/// not one leaves the deck as it opens (§18b).
#[test]
fn a_light_that_is_not_one_is_ignored_and_said() {
    use stage_runtime::{Resume, SpotLook};
    let words = |line: &str| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let parse = |line: &str| Resume::parse(&words(line));

    assert_eq!(parse("--at 2.1").spotlight, None, "nothing said, nothing lit");
    assert_eq!(
        parse("--at 2.1 --spotlight 1.5,5.25,3").spotlight,
        Some(SpotLook { radius: 1.5, at: (5.25, 3.0) })
    );
    for line in [
        "--spotlight",
        "--spotlight 1.5",
        "--spotlight 1.5,2",
        "--spotlight 1.5,2,3,4",
        "--spotlight wide,2,3",
        "--spotlight 0,2,3",
        "--spotlight inf,2,3",
        "--spotlight 1.5,NaN,3",
        "--spotlight --at 1.1",
    ] {
        assert_eq!(parse(line).spotlight, None, "{line:?} is not a light");
    }

    // Ignored is not the same as silent (§34): each of those is said.
    let notes = Resume::unread(&words("--spotlight 1.5,2"));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("`--spotlight` takes `radius,x,y` in inches"), "{notes:?}");
    assert!(Resume::unread(&words("--spotlight 1.5,-2,3")).is_empty(), "a bar is a place");
    let notes = Resume::unread(&words("--spotlight"));
    assert!(notes[0].contains("nothing followed it"), "{notes:?}");
}

/// A `--blend` this cannot read is dropped, not guessed at.
///
/// The same rule `--pane` follows, and for the same reason: a `resume:` line
/// arrives mixed in with a deck's own arguments, so an unreadable value is a
/// thing to leave alone rather than a thing to fail on.
#[test]
fn a_blend_mix_that_is_not_one_is_ignored() {
    use stage_runtime::Resume;

    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };
    assert!(parse("--blend field").blends.is_empty(), "a name is not a mix");
    assert!(parse("--blend field,0.6,1").blends.is_empty(), "a third field means something else");
    assert!(parse("--blend field,lots").blends.is_empty(), "a mix that is not a number");
    assert!(parse("--blend field,inf").blends.is_empty(), "`inf` parses and is not a mix");
    assert!(parse("--blend field,NaN").blends.is_empty(), "nor is `NaN`");
    assert!(parse("--blend 9field,0.6").blends.is_empty(), "no deck could name that blend");
    assert!(parse("--blend --at 1.1").blends.is_empty(), "a flag is not a mix");

    // A mix off the end of the *stack* is not refused here: how many layers
    // there are is a question about the rebuilt deck, which this line has never
    // seen. It is clamped where it is applied.
    let far = parse("--blend field,9.0");
    assert_eq!(far.blends.len(), 1, "an out-of-range mix is still a readable one");

    // And every `--blend`, not the first: a slide may have more than one.
    let both = parse("--at 2.1 --blend field,0.600 --blend section,2.000");
    assert_eq!(both.blends.len(), 2);
    assert_eq!(both.blends[1].blend, "section");
    assert_eq!(both.at, Some((2, 1)), "the flag that repeats did not eat the one that does not");
}

/// A `--plot` this cannot read is dropped, not guessed at.
///
/// The rule `--pane` and `--blend` follow, for their reason.
#[test]
fn a_plot_view_that_is_not_one_is_ignored() {
    use stage_runtime::Resume;

    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };
    assert!(parse("--plot decay").plots.is_empty(), "a name is not a view");
    assert!(parse("--plot decay,0,1,0").plots.is_empty(), "four fields is not five");
    assert!(parse("--plot decay,0,1,0,1,9").plots.is_empty(), "and six is not five either");
    assert!(parse("--plot decay,0,lots,0,1").plots.is_empty(), "an end that is not a number");
    assert!(parse("--plot decay,0,inf,0,1").plots.is_empty(), "`inf` parses and is not a range");
    assert!(parse("--plot decay,0,1,NaN,1").plots.is_empty(), "nor is `NaN`");
    assert!(parse("--plot decay,2,2,0,1").plots.is_empty(), "a range of no width shows nothing");
    assert!(parse("--plot 9lives,0,1,0,1").plots.is_empty(), "no deck could name that plot");
    assert!(parse("--plot 0,0,1,0,1").plots.is_empty(), "plots are counted from one");
    assert!(parse("--plot --at 1.1").plots.is_empty(), "a flag is not a view");

    // A plot with no name is known by its place on the slide, and a range may
    // run backwards: a depth axis does.
    let placed = parse("--plot 2,0,1,10,0");
    assert_eq!(placed.plots.len(), 1);
    assert_eq!((placed.plots[0].plot.as_str(), placed.plots[0].y), ("2", (10.0, 0.0)));

    // And every `--plot`, not the first: a slide may have several.
    let both = parse("--at 2.1 --plot decay,2.2,2.6,0.31,0.44 --plot 2,0,1,0,1");
    assert_eq!(both.plots.len(), 2);
    assert_eq!(both.at, Some((2, 1)), "the flag that repeats did not eat the one that does not");
}

/// A window nobody was typing in comes back the same way, and only that one.
///
/// The defect: an author writing a deck in an editor beside the presentation is
/// **typing**, and a rebuilt deck that takes the keyboard on every save makes
/// the editor unusable — the next keystroke lands in the presentation, and
/// getting back means reaching for the mouse.
///
/// Both directions matter. Somebody driving the deck with the arrow keys should
/// still be driving it after a save, so this cannot simply be "never take the
/// focus": it is carried across the handover like the slide and the camera.
#[test]
fn a_deck_that_did_not_have_the_keyboard_does_not_take_it_back() {
    use stage_runtime::{LeftAt, Options, Overlays, Resume};

    let was = LeftAt {
        slide: 1,
        step: 1,
        overlays: Overlays::default(),
        camera: (1.0, 8.0, 4.5),
        home: (1.0, 8.0, 4.5),
        software: false,
        adapter: None,
        present: false,
        fit: None,
        keep_view: None,
        panes: Vec::new(),
        blends: Vec::new(),
        plots: Vec::new(),
        spotlight: None,
        moved: Vec::new(),
        window: Some((0, 0, 1280, 720)),
        focused: false,
        fullscreen: false,
        reload: true,
        failed: None,
    };
    let asked = |left: &LeftAt| {
        let line = left.arguments();
        let resume =
            Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>());
        Options { focused: !resume.unfocused, ..Options::default() }
    };
    assert!(!asked(&was).focused, "the replacement would have stolen the keyboard");

    let had_it = LeftAt { focused: true, ..was.clone() };
    assert!(asked(&had_it).focused, "the replacement would have left the keyboard behind");

    // And a window nobody has said anything about takes it, because that is
    // what somebody who typed a command means.
    assert!(Options::default().focused);
    assert!(!Resume::parse(&["--at".to_string(), "1.1".to_string()]).unfocused);
}

/// A line typed by hand disturbs only what it names.
#[test]
fn a_partial_resume_line_leaves_everything_else_alone() {
    use stage_runtime::Resume;

    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };

    // A bare slide means its first step, which is what somebody typing one
    // means.
    let seven = parse("--at 7");
    assert_eq!(seven.at, Some((7, 1)));
    assert_eq!(seven.camera, None);
    assert_eq!(seven.window, None);
    assert!(!seven.overlays.any(), "a bare `--at` disturbs no overlay");

    // And an argument this knows nothing about is not an error: these arrive
    // mixed in with a deck's own.
    assert_eq!(parse("render s 1920 --at 4.2").at, Some((4, 2)));
    assert_eq!(parse("").at, None);
    assert!(parse("--reload").reload);
}

/// `--adapter` with nothing after it is a missing value, not a card called
/// `--software`.
///
/// The failure this prevents is quiet: a name nothing matches falls back to the
/// default adapter, so a mistyped line moves the talk onto the other card and
/// says nothing. ADR-0016 exists because that had already happened once,
/// measured on the wrong GPU for months.
#[test]
fn an_adapter_with_no_name_is_no_adapter() {
    use stage_runtime::Resume;
    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };

    assert_eq!(parse("--at 1.1 --adapter --software").adapter, None, "a flag is not a card's name");
    assert!(parse("--at 1.1 --adapter --software").software, "and the flag itself is still read");
    assert_eq!(parse("--at 1.1 --adapter").adapter, None, "nothing after it is nothing");
    assert_eq!(parse("--adapter 9070").adapter.as_deref(), Some("9070"), "a real one still lands");
}

/// A camera that is not a number is ignored rather than believed.
///
/// `inf` and `NaN` both parse as `f64`. An infinite zoom is clamped to the
/// maximum, which is a presentation opening at a thousand times magnification;
/// a `NaN` centre makes every transform below it a `NaN`, which draws an empty
/// window with nothing on screen to say why.
#[test]
fn a_camera_that_is_not_finite_is_not_a_camera() {
    use stage_runtime::Resume;
    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };

    assert_eq!(parse("--camera inf,0,0").camera, None);
    assert_eq!(parse("--camera 1,NaN,0").camera, None);
    assert_eq!(parse("--camera 1,0,-inf").camera, None);
    assert_eq!(parse("--camera --at").camera, None, "and a flag is not a camera either");
    assert_eq!(parse("--camera 2,3,4").camera, Some((2.0, 3.0, 4.0)), "a real one still lands");
}

/// Direct3D is the default, and software is the thing you ask for.
///
/// The flip this records (§30): `--gpu` was the opt-in and the software
/// rasterizer was the default, and the evidence says that is the wrong way
/// round — the GPU backend draws both example decks with nothing declined,
/// agrees with the software renderer within the multisample bound, is roughly
/// thirty times faster, presents through a swapchain and falls back by itself
/// when a device is lost.
///
/// `--gpu` is kept working rather than removed: stored `resume:` lines, the
/// watch loop, documentation and habits all carry it, and breaking them buys
/// nothing. It now names the default, so it asks for nothing in particular.
#[test]
fn direct3d_is_the_default_and_software_is_the_opt_out() {
    use stage_runtime::{Options, Resume};

    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };

    assert!(!Options::default().software, "a window nobody has said anything about is on the GPU");
    assert!(!parse("--at 3.2").software, "and so is a plain resume line");
    assert!(!parse("--at 3.2 --gpu").software, "--gpu still parses, and means the default");
    assert!(parse("--at 3.2 --software").software, "--software is the only way to ask");
    // Both at once is software: the opt-out is the more specific request, and
    // the run says which renderer it is on, so nothing about it is silent.
    assert!(parse("--gpu --software").software);
}

/// A `--pane` this cannot read is dropped, not guessed at.
///
/// These arrive mixed in with a deck's own arguments and are typed by hand as
/// often as they are printed, so the rule is the one `--camera` follows: a
/// value that is not a view leaves the pane where the slide put it, which is
/// somewhere the author can see.
#[test]
fn a_pane_view_that_is_not_one_is_ignored() {
    use stage_runtime::Resume;

    let parse = |line: &str| {
        Resume::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    };

    assert!(parse("--at 1.1").panes.is_empty(), "a line without one names no pane");
    assert!(parse("--pane west,4.0,1.5").panes.is_empty(), "three fields is not four");
    assert!(parse("--pane west,4.0,1.5,0.5,9").panes.is_empty(), "and five is not four either");
    assert!(parse("--pane west,lots,1.5,0.5").panes.is_empty(), "a zoom that is not a number");
    assert!(parse("--pane west,inf,1.5,0.5").panes.is_empty(), "`inf` parses and is not a view");
    assert!(parse("--pane west,4.0,NaN,0.5").panes.is_empty(), "nor is `NaN`");
    assert!(parse("--pane 9west,4.0,1.5,0.5").panes.is_empty(), "no deck could name that pane");
    assert!(parse("--pane --at 1.1").panes.is_empty(), "a flag is not a pane view");

    // And the one that works, twice over: this is the only flag on the line
    // that repeats, because a split view has two windows.
    let both = parse("--at 2.1 --pane west,4.000,1.500,0.500 --pane east,2.500,0.750,0.250");
    assert_eq!(both.panes.len(), 2);
    assert_eq!(both.panes[0].pane, "west");
    assert_eq!(both.panes[1].view, (2.5, 0.75, 0.25));
}
