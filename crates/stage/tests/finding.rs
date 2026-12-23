//! Finding a named object anywhere in the deck (§58).
//!
//! Every other key works on the slide in front of you. This is the one question
//! none of them can answer — *where is `ternary`?* — across forty slides, whose
//! answer is a list rather than a movement.

use stage::prelude::*;
use stage_core::{Abs, Size};
use stage_platform::{Key, Modifiers, PlatformEvent};
use stage_runtime::{Action, Bindings, Compiled, FontRequest, Input, Session, finder};

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: None,
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            size: Some(pt(40.0)),
            font: Some("Arial".into()),
            ..stage_doc::TextStyle::default()
        },
    }
}

fn block(name: &str, dy: f64) -> Content {
    place(Top + Left)
        .at(inches(1.0), inches(dy))
        .body(tag(name, boxed().width(inches(3.0)).height(inches(1.0)).fill(Color::WHITE)))
}

/// Three slides, six named things, on purpose spread across them.
fn deck() -> Session {
    let slides = [
        stage_doc::Slide::from(content![block("ratio-map", 1.0), block("legend", 3.0)]),
        stage_doc::Slide::from(content![block("ternary", 1.0), block("ternary-legend", 3.0)]),
        stage_doc::Slide::from(content![block("residual", 1.0), block("misfit", 3.0)]),
    ];
    let mut session = Session::new(Compiled::compile_slides(
        &slides,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session
}

fn type_into(session: &mut Session, text: &str) {
    session.act(&Action::OpenFinder);
    for c in text.chars() {
        session.act(&Action::FinderType(c));
    }
}

/// It searches the whole deck, not the slide in front of you.
#[test]
fn it_finds_things_on_other_slides() {
    let mut session = deck();
    assert_eq!(session.slide(), 0);

    type_into(&mut session, "ternary");
    let (_, matches) = session.finding().expect("a search");
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().all(|found| found.slide == 1));
    assert_eq!(matches[0].name, "ternary");
    assert_eq!(matches[1].name, "ternary-legend");
}

/// A substring, not a prefix.
///
/// Names run `ratio-map` and `ternary-legend`, and the half anybody remembers
/// is as often the end as the beginning.
#[test]
fn a_search_matches_anywhere_in_a_name() {
    let mut session = deck();
    type_into(&mut session, "legend");
    let (_, matches) = session.finding().expect("a search");
    let names: Vec<&str> = matches.iter().map(|found| found.name.as_str()).collect();
    assert_eq!(names, vec!["legend", "ternary-legend"]);
}

/// Case does not matter, in either direction.
#[test]
fn a_search_ignores_case() {
    let mut session = deck();
    // `Finder::push` lower-cases what is typed, and the search lower-cases the
    // names, so a capital typed against a lower-case name still matches.
    type_into(&mut session, "RATIO");
    let (_, matches) = session.finding().expect("a search");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].name, "ratio-map");
}

/// In deck order, so the list reads the way the talk does.
#[test]
fn matches_come_back_in_deck_order() {
    let mut session = deck();
    type_into(&mut session, "e");
    let (_, matches) = session.finding().expect("a search");
    let slides: Vec<usize> = matches.iter().map(|found| found.slide).collect();
    let mut sorted = slides.clone();
    sorted.sort_unstable();
    assert_eq!(slides, sorted, "{matches:?}");
}

/// The same search twice gives the same list.
///
/// A guard rather than a fix: `Scene::named` walks the node list, so this holds
/// today. It is worth asserting because a list that shuffled between runs would
/// be one nobody could point at, and the thing that guarantees it — an index
/// that is a `HashMap` being deliberately not iterated — is exactly the kind of
/// detail a later change can lose without noticing.
#[test]
fn the_same_search_gives_the_same_order() {
    let session = deck();
    let once: Vec<String> =
        finder::search(&session.deck, "e").into_iter().map(|f| f.name).collect();
    for _ in 0..8 {
        let again: Vec<String> =
            finder::search(&session.deck, "e").into_iter().map(|f| f.name).collect();
        assert_eq!(once, again);
    }
}

/// Enter goes to the first match's slide and frames it.
#[test]
fn accepting_goes_to_the_slide_and_frames_it() {
    let mut session = deck();
    let before = session.camera();

    type_into(&mut session, "misfit");
    session.act(&Action::FinderAccept);

    assert_eq!(session.slide(), 2, "it should have walked to the third slide");
    assert!(session.finding().is_none(), "and closed the search");
    assert!(session.announcement().is_some_and(|a| a.contains("misfit")), "and said so");

    // Framing is a camera *move*, not a jump, so it takes a moment of clock to
    // arrive -- the same easing every other `FocusOn` gets.
    for _ in 0..90 {
        session.tick(std::time::Duration::from_millis(16));
    }
    assert!(!session.camera().close_to(&before, 1e-6), "and framed the thing");
}

/// Accepting nothing stays put and says why.
#[test]
fn accepting_a_search_that_matches_nothing_stays_put() {
    let mut session = deck();
    type_into(&mut session, "zzz");
    session.act(&Action::FinderAccept);

    assert_eq!(session.slide(), 0);
    assert!(session.finding().is_some(), "the search stays open to be corrected");
    assert!(session.announcement().is_some_and(|a| a.contains("nothing in the deck")));
}

/// Escape gives up and changes nothing.
#[test]
fn cancelling_leaves_everything_alone() {
    let mut session = deck();
    let before = (session.slide(), session.camera());

    type_into(&mut session, "misfit");
    session.act(&Action::FinderCancel);

    assert!(session.finding().is_none());
    assert_eq!(session.slide(), before.0);
    assert!(session.camera().close_to(&before.1, 1e-12));
}

/// **Typing a name must not drive the presentation.**
///
/// The whole difficulty of a text field in a program driven by single letters:
/// `ternary` contains `t`, `e`, `r`, `n`, `a`, `y` — and without a typing mode
/// those would cycle the focus, advance a slide, toggle the bounds and copy to
/// the clipboard on the way past.
#[test]
fn typing_a_name_does_not_fire_the_ordinary_bindings() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    let press = |input: &mut Input, key: Key, out: &mut Vec<Action>| {
        input
            .handle(PlatformEvent::KeyDown { key, repeat: false, modifiers: Modifiers::NONE }, out);
    };

    // Ctrl-F opens it.
    input.handle(
        PlatformEvent::KeyDown {
            key: Key::Letter('F'),
            repeat: false,
            modifiers: Modifiers { ctrl: true, ..Modifiers::NONE },
        },
        &mut out,
    );
    assert_eq!(out, vec![Action::OpenFinder]);
    assert!(input.is_typing());

    out.clear();
    for c in "ternary".chars() {
        press(&mut input, Key::Letter(c.to_ascii_uppercase()), &mut out);
    }
    let typed: Vec<char> = out
        .iter()
        .filter_map(|action| match action {
            Action::FinderType(c) => Some(*c),
            _ => None,
        })
        .collect();
    assert_eq!(typed.len(), "ternary".len(), "every letter should have been typed");
    assert!(
        out.iter().all(|action| matches!(action, Action::FinderType(_))),
        "nothing but typing should have come out: {out:?}"
    );
}

/// And the ordinary bindings come back afterwards.
#[test]
fn the_keys_work_again_once_the_search_closes() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown {
            key: Key::Letter('F'),
            repeat: false,
            modifiers: Modifiers { ctrl: true, ..Modifiers::NONE },
        },
        &mut out,
    );
    out.clear();

    input.handle(
        PlatformEvent::KeyDown { key: Key::Escape, repeat: false, modifiers: Modifiers::NONE },
        &mut out,
    );
    assert_eq!(out, vec![Action::FinderCancel]);
    assert!(!input.is_typing());

    out.clear();
    input.handle(
        PlatformEvent::KeyDown { key: Key::Letter('L'), repeat: false, modifiers: Modifiers::NONE },
        &mut out,
    );
    assert_eq!(out, vec![Action::Advance], "`l` should advance again");
}

/// Losing the window while typing ends it.
///
/// Otherwise the next key after coming back would vanish into a field nobody
/// can see.
#[test]
fn losing_focus_ends_typing() {
    let mut input = Input::new(Bindings::default());
    let mut out = Vec::new();
    input.handle(
        PlatformEvent::KeyDown {
            key: Key::Letter('F'),
            repeat: false,
            modifiers: Modifiers { ctrl: true, ..Modifiers::NONE },
        },
        &mut out,
    );
    input.handle(PlatformEvent::FocusChanged { focused: false }, &mut out);
    assert!(!input.is_typing());
}

/// The list names the slide and the line, which is what makes it actionable.
#[test]
fn the_list_says_where_each_match_is() {
    let mut session = deck();
    type_into(&mut session, "ternary");
    let (found, matches) = session.finding().expect("a search");
    let lines = finder::lines(found, &matches, true).join("\n");
    assert!(lines.contains("find  ternary_"), "{lines}");
    assert!(lines.contains("slide 2  ternary"), "{lines}");
}

/// `names` and ctrl-F answer the same question from the same search.
///
/// Deliberately one implementation: two would be two things to keep true, and
/// a shell verb that disagreed with the window about what a deck contains would
/// be worse than not having one.
#[test]
fn the_shell_verb_and_the_finder_search_the_same_way() {
    let session = deck();

    // Everything, which is what `names` with no argument asks for.
    let all = finder::search(&session.deck, "");
    assert_eq!(all.len(), 6, "{all:?}");
    assert!(all.iter().all(|found| found.origin.is_some()), "each should know its line");

    // And the same filter the window applies.
    let some = finder::search(&session.deck, "legend");
    let names: Vec<&str> = some.iter().map(|found| found.name.as_str()).collect();
    assert_eq!(names, vec!["legend", "ternary-legend"]);
}

/// Every match knows a node that its slide can still resolve.
///
/// `names` prints each object's size by asking its slide for the node's world
/// bounds, and a `NodeId` only means anything in the scene it came from. A
/// search that returned a node without its slide would print sizes for
/// whichever node happened to occupy that slot elsewhere.
#[test]
fn every_match_carries_a_node_its_own_slide_can_resolve() {
    let session = deck();
    for found in finder::search(&session.deck, "") {
        let scene = session.deck.slide(found.slide).expect("the slide it named");
        let node = scene.get(found.node).expect("a node on that slide");
        assert_eq!(
            node.name.as_ref().map(|n| n.as_str()),
            Some(found.name.as_str()),
            "the node should be the one that was found"
        );
        assert!(scene.world_bounds(found.node).width() > stage_core::Abs::ZERO);
    }
}

/// The audit fires on a mistake, and stays quiet on the reference decks.
///
/// Both halves matter. A check that never fires is worth nothing, and a check
/// that fires on correct work is worse than nothing — it teaches people to
/// ignore the ones that matter.
#[test]
fn the_audit_catches_a_placement_pushed_off_the_page() {
    use stage_runtime::audit;

    // An offset with the wrong sign, which is the usual way this happens.
    let wrong = Compiled::compile_content(
        &place(Top + Left)
            .at(inches(-9.0), inches(1.0))
            .body(boxed().width(inches(3.0)).height(inches(2.0)).fill(Color::WHITE)),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    let notes = audit::look(&wrong.slides, Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].message.contains("off the left edge"), "{}", notes[0].message);
    assert!(notes[0].origin.is_some(), "and it should say which line");

    // The same thing, placed correctly, says nothing.
    let right = Compiled::compile_content(
        &place(Top + Left)
            .at(inches(9.0), inches(1.0))
            .body(boxed().width(inches(3.0)).height(inches(2.0)).fill(Color::WHITE)),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    assert!(audit::look(&right.slides, Size::new(Abs::inches(16.0), Abs::inches(9.0))).is_empty());
}

/// And it stays quiet on a whole real deck.
#[test]
fn the_audit_is_silent_on_the_reference_deck() {
    use stage_runtime::audit;

    let compiled = deck_stress::deck().compile();
    let page = Size::new(compiled.page.width, compiled.page.height);
    let notes = audit::look(&compiled.slides, page);
    assert!(notes.is_empty(), "the radiometric deck should be clean: {notes:?}");
}

/// A helper used several times reports one line, and the listing says so.
///
/// Not a mistake — writing a helper is the point of a deck being a program —
/// but it is a limit of what `names` can tell you, with a one-word fix. A tool
/// that knows its own limits should say so rather than leave somebody wondering
/// why three things share a line.
#[test]
fn several_objects_sharing_a_line_is_worth_saying() {
    fn row(name: &str, dy: f64) -> Content {
        place(Top + Left)
            .at(inches(1.0), inches(dy))
            .body(tag(name, boxed().width(inches(2.0)).height(inches(1.0)).fill(Color::WHITE)))
    }

    let compiled = Compiled::compile_content(
        &content![row("a", 1.0), row("b", 3.0), row("c", 5.0)],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    let found = finder::search(&compiled, "");
    assert_eq!(found.len(), 3);

    // All three from one line, because `row` is not `#[track_caller]`.
    let lines: Vec<String> = found.iter().filter_map(|f| f.origin.map(|o| o.to_string())).collect();
    assert_eq!(lines[0], lines[1]);
    assert_eq!(lines[1], lines[2]);

    // And with the attribute, three lines. This is the difference the note
    // tells an author about.
    #[track_caller]
    fn tracked(name: &str, dy: f64) -> Content {
        place(Top + Left)
            .at(inches(1.0), inches(dy))
            .body(tag(name, boxed().width(inches(2.0)).height(inches(1.0)).fill(Color::WHITE)))
    }
    // Separate bindings, one per line. `#[track_caller]` reports the line of
    // the *call*, so three calls on one line are one line -- correctly. This
    // test first failed on that, and again after `cargo fmt` joined a
    // `content![a, b, c]` back onto one line however it was written.
    let d = tracked("d", 1.0);
    let e = tracked("e", 3.0);
    let f = tracked("f", 5.0);
    let compiled = Compiled::compile_content(
        &content![d, e, f],
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    let mut lines: Vec<String> = finder::search(&compiled, "")
        .iter()
        .filter_map(|f| f.origin.map(|o| o.to_string()))
        .collect();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), 3, "each call should report its own line: {lines:?}");
}
