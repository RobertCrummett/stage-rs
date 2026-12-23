//! Pointing at something and getting the line that produced it.
//!
//! `outline::expression` turns a placement back into the Rust that would put it
//! there. This is the guard against that drifting: every case here builds the
//! placement with the **real builders** and asserts the exact text that comes
//! back, so a renamed alignment variant or a changed builder signature fails
//! here rather than quietly producing an expression nobody can paste.

use stage::prelude::*;
use stage_runtime::outline;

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

/// The expression for a placement, built the way a deck builds one.
fn expression_for(content: Content) -> String {
    let scene = stage_runtime::Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    )
    .slides
    .into_iter()
    .next()
    .expect("one slide");

    let placement =
        scene.nodes().iter().find_map(|node| node.placement.as_ref()).expect("a placement");
    outline::expression(placement)
}

#[test]
fn every_anchor_comes_back_in_the_words_a_deck_writes() {
    let cases: Vec<(Content, &str)> = vec![
        (
            place(Top + Left).at(inches(0.9), inches(2.0)).body("x"),
            "place(Top + Left).at(inches(0.90), inches(2.00))",
        ),
        (
            place(Top + Center).at(inches(1.0), inches(1.0)).body("x"),
            "place(Top + Center).at(inches(1.00), inches(1.00))",
        ),
        (
            place(Top + Right).at(inches(-0.9), inches(2.0)).body("x"),
            "place(Top + Right).at(inches(-0.90), inches(2.00))",
        ),
        (
            place(Horizon + Left).at(inches(1.0), inches(1.0)).body("x"),
            "place(Horizon + Left).at(inches(1.00), inches(1.00))",
        ),
        (
            place(Horizon + Center).at(inches(1.0), inches(1.0)).body("x"),
            "place(Horizon + Center).at(inches(1.00), inches(1.00))",
        ),
        (
            place(Bottom + Right).at(inches(-0.6), inches(-0.5)).body("x"),
            "place(Bottom + Right).at(inches(-0.60), inches(-0.50))",
        ),
        (
            place(Bottom + Center).dy(inches(-1.9)).body("x"),
            "place(Bottom + Center).dy(inches(-1.90))",
        ),
    ];

    for (content, want) in cases {
        assert_eq!(expression_for(content), want);
    }
}

/// One axis at a time, because that is what an author would have written.
#[test]
fn a_single_axis_uses_the_single_axis_builder() {
    assert_eq!(
        expression_for(place(Top + Left).dx(inches(3.25)).body("x")),
        "place(Top + Left).dx(inches(3.25))"
    );
    assert_eq!(
        expression_for(place(Top + Left).dy(inches(3.25)).body("x")),
        "place(Top + Left).dy(inches(3.25))"
    );
}

/// No offset at all is `place(..)` and nothing else.
#[test]
fn no_offset_is_no_call() {
    assert_eq!(expression_for(place(Bottom + Center).body("x")), "place(Bottom + Center)");
}

/// The anchor point alone could not have produced this.
///
/// Why the sides are kept rather than derived. A right anchor on a 16-inch page
/// with a one-inch inset lands at the same *point* as a left anchor offset by
/// however far that is — so reconstructing the expression from the point would
/// give a line that lands correctly and is not the line anybody wrote, and
/// would move differently the moment the content changed size.
#[test]
fn two_placements_at_the_same_point_read_differently() {
    let right = place(Top + Right).at(inches(-1.0), inches(2.0)).body("word");
    let right_text = expression_for(right);
    assert!(right_text.starts_with("place(Top + Right)"), "{right_text}");

    // The same object, placed from the left instead. Its anchor point is the
    // page corner and its offset is large; the right-anchored one has a large
    // anchor and a small offset. Same pixels, different source.
    let left = place(Top + Left).at(inches(12.0), inches(2.0)).body("word");
    let left_text = expression_for(left);
    assert!(left_text.starts_with("place(Top + Left)"), "{left_text}");
    assert_ne!(right_text, left_text);
}

/// Pointing at an object is what puts its expression on the slide.
#[test]
fn the_expression_appears_only_for_the_object_under_the_pointer() {
    use stage_core::{Abs, Point, Size};

    let content = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("upper", "one")),
        place(Top + Left).at(inches(1.0), inches(5.0)).body(tag("lower", "two")),
    ];
    let mut session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&stage_runtime::Action::ToggleBounds);

    // Nothing pointed at: names and offsets, but no source line.
    let words = |session: &stage_runtime::Session| {
        session
            .outlines()
            .map(|scene| {
                scene
                    .nodes()
                    .iter()
                    .filter_map(|node| node.text.as_ref().map(|run| run.text.clone()))
                    .collect::<Vec<_>>()
                    // A space, because the overlay's labels reach the scene as
                    // one text run per word.
                    .join(" ")
            })
            .unwrap_or_default()
    };
    assert!(!words(&session).contains("place("), "{}", words(&session));

    // Pointing inside the upper one.
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let upper = stage_runtime::outline::survey(scene)
        .into_iter()
        .find(|o| o.name == "upper")
        .expect("the upper object");
    let middle = Point::new(
        (upper.bounds.min.x + upper.bounds.max.x) / 2.0,
        (upper.bounds.min.y + upper.bounds.max.y) / 2.0,
    );
    session.act(&stage_runtime::Action::Pointer(middle));

    let shown = words(&session);
    assert!(shown.contains("place(Top + Left).at(inches(1.00), inches(1.00))"), "{shown}");
    // And only one of them: six expressions on a slide that names six is a wall
    // of text, not a tool.
    assert_eq!(shown.matches("place(").count(), 1, "{shown}");
}

/// `y` copies what is under the pointer, and reports doing so.
///
/// The session works out *what*; the clipboard is an operating-system call
/// that belongs to the frame loop, so what is checked here is the string a
/// presenter would get rather than that Windows took it.
#[test]
fn yanking_reports_the_line_under_the_pointer() {
    use stage_core::{Abs, Point, Size};
    use stage_runtime::Action;

    let content =
        content![place(Top + Right).at(inches(-0.9), inches(2.0)).body(tag("ternary", "figure")),];
    let mut session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    // Nothing pointed at and nothing measured: it says so rather than doing
    // nothing, which would be indistinguishable from a key that is broken.
    session.act(&Action::Yank);
    assert!(session.take_yanked().is_none());
    let said = session.take_notes().join(" ");
    assert!(said.contains("nothing to copy"), "{said}");
    // And on the presentation, not only on standard output: a confirmation
    // behind the window is not a confirmation.
    assert!(session.announcement().is_some_and(|a| a.contains("nothing to copy")));

    let scene = session.deck.slide(session.slide()).expect("a slide");
    let object = outline::survey(scene).into_iter().next().expect("the object");
    session.act(&Action::Pointer(Point::new(
        (object.bounds.min.x + object.bounds.max.x) / 2.0,
        (object.bounds.min.y + object.bounds.max.y) / 2.0,
    )));
    session.act(&Action::Yank);

    let line = session.take_yanked().expect("something to copy");
    assert_eq!(line, "place(Top + Right).at(inches(-0.90), inches(2.00))");
    let said = session.take_notes().join(" ");
    assert!(said.contains("copied"), "{said}");
    assert!(session.announcement().is_some_and(|a| a.contains("place(Top + Right)")));

    // And it goes away on its own, so a key pressed by accident does not sit
    // over the slide during the point being made.
    session.tick(std::time::Duration::from_millis(1500));
    assert!(session.announcement().is_some(), "still up after a second and a half");
    session.tick(std::time::Duration::from_millis(2000));
    assert!(session.announcement().is_none(), "gone after three and a half");
}

/// With nothing under the pointer, a standing measurement is what gets copied.
///
/// As the offset it would be, not as a sentence: what a measurement is *for* is
/// going into a placement, and converting "dx +2.00, dy -4.00" into that by
/// hand is arithmetic somebody can get wrong.
#[test]
fn yanking_a_measurement_gives_an_offset_to_paste() {
    use stage_core::{Abs, Point, Size};
    use stage_runtime::Action;

    let mut session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
        &content![place(Top + Left).at(inches(1.0), inches(1.0)).body("x")],
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.act(&Action::MeasureFrom(Point::new(Abs::inches(6.0), Abs::inches(7.0))));
    session.act(&Action::MeasureTo(Point::new(Abs::inches(8.0), Abs::inches(3.0))));
    session.act(&Action::Yank);

    assert_eq!(session.take_yanked().as_deref(), Some(".at(inches(2.00), inches(-4.00))"));
}

/// A stated size comes back as the call that stated it.
///
/// The distinction the overlay could not draw before: a figure given
/// `.width(inches(6.20))` has a width somebody can edit, and one that fits its
/// contents has no width in the source at all. Reporting only the measured size
/// made the two look identical.
#[test]
fn a_stated_size_reads_as_the_call_that_stated_it() {
    use stage_core::{Abs, Point, Size};

    // Each has a body *and* a fill. Bounds are ink: a box stating only a width
    // still fits its contents vertically, and an unfilled box contributes no
    // ink of its own -- so without both there is nothing at the point to find.
    let cases = [
        (boxed().width(inches(6.2)).fill(Color::WHITE).body("x"), ".width(inches(6.20))"),
        (boxed().height(inches(2.5)).fill(Color::WHITE).body("x"), ".height(inches(2.50))"),
        (
            boxed().width(inches(4.0)).height(inches(3.0)).fill(Color::WHITE).body("x"),
            ".width(inches(4.00)).height(inches(3.00))",
        ),
    ];

    for (body, want) in cases {
        let content = place(Top + Left).at(inches(1.0), inches(1.0)).body(body);
        let mut session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
            &content,
            page(),
            std::path::Path::new("."),
            &stage_runtime::FontRequest::default(),
        ));
        session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));
        // Just inside the box's top-left corner, which is inside all three:
        // the one stating only a height is no wider than the "x" it holds.
        session
            .act(&stage_runtime::Action::Pointer(Point::new(Abs::inches(1.05), Abs::inches(1.15))));
        session.act(&stage_runtime::Action::Yank);
        let line = session.take_yanked().expect("something to copy");
        assert_eq!(line, format!("place(Top + Left).at(inches(1.00), inches(1.00)){want}"));
    }
}

/// A size that was never stated is not invented.
#[test]
fn a_fitted_size_states_nothing() {
    use stage_core::{Abs, Point, Size};

    let content = place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("caption", "words"));
    let mut session = stage_runtime::Session::new(stage_runtime::Compiled::compile_content(
        &content,
        page(),
        std::path::Path::new("."),
        &stage_runtime::FontRequest::default(),
    ));
    session.set_viewport(Size::new(Abs::inches(16.0), Abs::inches(9.0)));

    let scene = session.deck.slide(0).expect("a slide");
    let object = outline::survey(scene).into_iter().next().expect("the object");
    assert!(object.sizing.is_none(), "{:?}", object.sizing);
    assert_eq!(outline::size_expression(object.sizing.as_ref()), "");

    // ...but it still has a size, and the overlay still reports it.
    assert!(object.bounds.width() > Abs::ZERO);
    session.act(&stage_runtime::Action::ToggleBounds);
    session.act(&stage_runtime::Action::Pointer(Point::new(
        (object.bounds.min.x + object.bounds.max.x) / 2.0,
        (object.bounds.min.y + object.bounds.max.y) / 2.0,
    )));
    let words: String = session
        .outlines()
        .expect("an outline")
        .nodes()
        .iter()
        .filter_map(|node| node.text.as_ref().map(|run| run.text.clone()))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(words.contains("in)"), "the measured size is still shown: {words}");
    assert!(!words.contains(".width("), "nothing was stated: {words}");
}
