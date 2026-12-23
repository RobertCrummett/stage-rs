//! What a hand did to the plots on a slide, kept for coming back (§25).
//!
//! "If I zoom, then advance, then return, the zoom stays the same on the
//! original slide ... no reset unless I explicitly press ESC" (27 October
//! 2026). And for plots joined by one name on several slides: "if I zoom on
//! one, and quickly change slides, the zoom level is automatically set on
//! those interactive figures to the same scale" -- the two reconstructions of
//! the survey talk, a slide each, whose four maps share one link.
//!
//! The assertions are on each plot's own ranges, in its own units, as in
//! `linked_plots.rs`: that is what "the same view" means across plots drawn at
//! different sizes on different slides.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_runtime::plots::Window;
use stage_runtime::{Action, Compiled, FontRequest, Session};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle { size: Some(Abs::pt(28.0)), ..TextStyle::default() },
    }
}

fn viewport() -> Size {
    Size::new(Abs::inches(16.0), Abs::inches(9.0))
}

/// A strip of ground, thirty across and three up, as a curve along it.
fn strip(name: &str, width: f64) -> PlotBuilder {
    let ground: Vec<[f64; 2]> =
        (0..=30).map(|n| [450.0 + f64::from(n), 4459.0 + f64::from(n % 4)]).collect();
    plot()
        .name(name)
        .size(inches(width), inches(1.6))
        .size_is_area()
        .x_range(450.0, 480.0)
        .y_range(4459.0, 4462.0)
        .series(curve(name, &ground))
}

/// Two strips joined as `ground`, and one joined to nothing.
fn first_slide() -> Slide {
    Slide::new(content![
        place(Top + Left).at(inches(2.0), inches(0.5)).body(strip("a", 10.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(2.6)).body(strip("b", 8.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(4.7)).body(strip("d", 10.0)),
    ])
}

/// The same ground again on another slide, drawn at other sizes: two strips
/// joined as `ground`, one joined as `other`, and one joined to nothing --
/// named `d` as well, which is a different plot on a different slide.
fn second_slide() -> Slide {
    Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(0.5)).body(strip("p", 12.0).link("ground")),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(strip("q", 6.0).link("ground")),
        place(Top + Left).at(inches(1.0), inches(4.7)).body(strip("r", 9.0).link("other")),
        place(Top + Left).at(inches(1.0), inches(6.8)).body(strip("d", 7.0)),
    ])
}

/// A slide with no plot at all, to step across.
fn plain_slide() -> Slide {
    Slide::new(content![text("between")])
}

fn session_of(slides: Vec<Slide>) -> Option<Session> {
    let compiled = Compiled::compile_slides(
        &slides,
        page(),
        &std::path::PathBuf::from("."),
        &FontRequest::default(),
    );
    if compiled.is_empty() {
        stage_testkit::skip("no font on this machine to set a plot's numbers in");
        return None;
    }
    let mut session = Session::new(compiled);
    session.set_viewport(viewport());
    Some(session)
}

fn plot_of(session: &Session, key: &str) -> Window {
    session.plots().into_iter().find(|plot| plot.key == key).expect("a plot of that name")
}

/// The screen point over a place in a plot's data area, as fractions of it.
fn over(session: &Session, key: &str, across: f64, up: f64) -> Point {
    let plot = plot_of(session, key);
    let area = plot.drawn.area;
    let local = Point::new(area.min.x + area.width() * across, area.max.y - area.height() * up);
    let scene = session.deck.slide(session.slide()).expect("a slide");
    session.camera().view(viewport()).apply(scene.world_transform(plot.node).apply(local))
}

fn settle(session: &mut Session) {
    for _ in 0..40 {
        session.tick(Duration::from_millis(50));
    }
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

type Ranges = ((f64, f64), (f64, f64));

fn ranges(session: &Session, key: &str) -> Ranges {
    let drawn = plot_of(session, key).drawn;
    (drawn.x, drawn.y)
}

fn same(a: Ranges, b: Ranges) -> bool {
    near(a.0, b.0) && near(a.1, b.1)
}

const HOME: Ranges = ((450.0, 480.0), (4459.0, 4462.0));

fn at_home(session: &Session, key: &str) -> bool {
    same(ranges(session, key), HOME)
}

/// Zooms into a plot by the wheel and lets the ease arrive.
fn zoom(session: &mut Session, key: &str, factor: f64, across: f64, up: f64) {
    let at = over(session, key, across, up);
    session.act(&Action::ZoomBy { factor, at });
    settle(session);
}

/// Goes to a slide by its number from nought, as a jump would.
fn go(session: &mut Session, slide: usize) {
    session.act(&Action::GoToSlide(slide));
    settle(session);
    assert_eq!(session.slide(), slide);
}

#[test]
fn a_plot_zoomed_on_a_slide_is_as_it_was_left_when_the_slide_comes_back() {
    let Some(mut session) = session_of(vec![first_slide(), plain_slide(), second_slide()]) else {
        return;
    };
    zoom(&mut session, "d", 4.0, 0.3, 0.6);
    let left = ranges(&session, "d");
    assert!(!same(left, HOME), "the fixture is a zoom: {left:?}");

    // On, and on again, and back by the keys that step.
    session.act(&Action::NextSlide);
    settle(&mut session);
    session.act(&Action::NextSlide);
    settle(&mut session);
    assert!(
        at_home(&session, "d"),
        "another slide's `d` is its own plot: {:?}",
        ranges(&session, "d")
    );
    session.act(&Action::PreviousSlide);
    session.act(&Action::PreviousSlide);
    settle(&mut session);
    assert_eq!(session.slide(), 0);
    assert!(
        same(ranges(&session, "d"), left),
        "came back {:?}, left {left:?}",
        ranges(&session, "d")
    );
    // And it is still the hand's: it travels on a `resume:` line, from here.
    let looks = session.plot_looks();
    assert_eq!(looks.len(), 1, "{looks:?}");
    assert_eq!(looks[0].plot, "d");
    assert!(near(looks[0].x, left.0) && near(looks[0].y, left.1), "{looks:?}");
}

#[test]
fn escape_on_the_slide_puts_it_back_and_it_stays_back() {
    let Some(mut session) = session_of(vec![first_slide(), plain_slide()]) else { return };
    zoom(&mut session, "d", 3.0, 0.5, 0.5);
    go(&mut session, 1);
    go(&mut session, 0);
    assert!(!at_home(&session, "d"), "remembered");

    session.act(&Action::Pointer(over(&session, "d", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(at_home(&session, "d"), "Escape over it: {:?}", ranges(&session, "d"));
    go(&mut session, 1);
    go(&mut session, 0);
    assert!(at_home(&session, "d"), "and forgotten: {:?}", ranges(&session, "d"));
    assert!(session.plot_looks().is_empty(), "{:?}", session.plot_looks());

    // Escape away from every plot puts the whole slide back, plots and all.
    zoom(&mut session, "d", 3.0, 0.5, 0.5);
    go(&mut session, 1);
    go(&mut session, 0);
    session.act(&Action::Pointer(Point::new(Abs::inches(15.5), Abs::inches(8.5))));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    go(&mut session, 1);
    go(&mut session, 0);
    assert!(at_home(&session, "d"), "{:?}", ranges(&session, "d"));
}

#[test]
fn a_drag_is_remembered_as_a_zoom_is() {
    let Some(mut session) = session_of(vec![first_slide(), plain_slide()]) else { return };
    zoom(&mut session, "d", 3.0, 0.5, 0.5);
    let area = plot_of(&session, "d").drawn.area;
    let at = over(&session, "d", 0.5, 0.5);
    let (dx, dy) = (area.width() * 0.2, area.height() * 0.1);
    session.act(&Action::PanBy { dx, dy, at: Some(Point::new(at.x - dx, at.y - dy)) });
    let left = ranges(&session, "d");
    go(&mut session, 1);
    go(&mut session, 0);
    assert!(same(ranges(&session, "d"), left), "{:?} against {left:?}", ranges(&session, "d"));
}

#[test]
fn plots_joined_by_one_name_open_on_another_slide_where_the_hand_left_them() {
    let Some(mut session) = session_of(vec![first_slide(), plain_slide(), second_slide()]) else {
        return;
    };
    zoom(&mut session, "a", 4.0, 0.3, 0.6);
    let found = ranges(&session, "a");
    assert!(same(ranges(&session, "b"), found), "partners on the slide follow, as before");

    go(&mut session, 2);
    for key in ["p", "q"] {
        assert!(
            same(ranges(&session, key), found),
            "{key}: {:?} against {found:?}",
            ranges(&session, key)
        );
    }
    assert!(at_home(&session, "r"), "another name is another group: {:?}", ranges(&session, "r"));
    assert!(at_home(&session, "d"), "and a plot joined to nothing is its slide's own");
    // Here it is the hand's too, so a rebuild on this slide keeps it.
    let keys: Vec<String> = session.plot_looks().into_iter().map(|look| look.plot).collect();
    assert_eq!(keys, ["p", "q"]);

    // Moved again here, it is that view the first slide comes back to.
    zoom(&mut session, "q", 2.0, 0.7, 0.4);
    let moved = ranges(&session, "q");
    assert!(same(ranges(&session, "p"), moved));
    go(&mut session, 0);
    for key in ["a", "b"] {
        assert!(
            same(ranges(&session, key), moved),
            "{key}: {:?} against {moved:?}",
            ranges(&session, key)
        );
    }
    assert!(at_home(&session, "d"));
}

#[test]
fn escape_on_one_slide_puts_the_group_back_on_every_slide() {
    let Some(mut session) = session_of(vec![first_slide(), plain_slide(), second_slide()]) else {
        return;
    };
    zoom(&mut session, "b", 3.0, 0.4, 0.5);
    go(&mut session, 2);
    assert!(!at_home(&session, "p"), "the fixture carried the view");

    session.act(&Action::Pointer(over(&session, "p", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    assert!(at_home(&session, "p") && at_home(&session, "q"));
    go(&mut session, 0);
    assert!(at_home(&session, "a") && at_home(&session, "b"), "{:?}", ranges(&session, "a"));
    go(&mut session, 2);
    assert!(at_home(&session, "p"), "{:?}", ranges(&session, "p"));
}

#[test]
fn steps_within_a_slide_keep_the_views_and_a_step_that_names_a_plot_still_wins() {
    let stepped = first_slide().step(hold()).step(zoom_plot("d", (460.0, 465.0), (4460.0, 4460.5)));
    let Some(mut session) = session_of(vec![stepped, plain_slide()]) else { return };
    zoom(&mut session, "d", 3.0, 0.5, 0.5);
    zoom(&mut session, "a", 2.0, 0.5, 0.5);
    let (d, a) = (ranges(&session, "d"), ranges(&session, "a"));

    // A step about nothing in particular -- a pause -- leaves both.
    session.act(&Action::Advance);
    settle(&mut session);
    assert!(same(ranges(&session, "d"), d) && same(ranges(&session, "a"), a));

    // Away and back, onto the same step: both as they were.
    go(&mut session, 1);
    session.act(&Action::Retreat);
    settle(&mut session);
    assert_eq!(session.slide(), 0);
    assert_eq!(session.state(), 2, "the last step");
    // That step names `d`, so it is the step's view there; `a` it does not.
    let stepped = ranges(&session, "d");
    assert!(near(stepped.0, (460.0, 465.0)) && near(stepped.1, (4460.0, 4460.5)), "{stepped:?}");
    assert!(same(ranges(&session, "a"), a), "{:?} against {a:?}", ranges(&session, "a"));
}

/// A whole survey boxing a close-up of twenty by twenty, as `located_plots.rs`
/// draws it.
fn survey_slide() -> Slide {
    let stations: Vec<[f64; 2]> = (0..=10)
        .flat_map(|i| (0..=8).map(move |j| [f64::from(i) * 10.0, f64::from(j) * 10.0]))
        .collect();
    let whole = plot()
        .name("whole")
        .size(inches(7.0), inches(5.6))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &stations))
        .locates("closeup");
    let close_up = plot()
        .name("closeup")
        .size(inches(5.0), inches(5.0))
        .size_is_area()
        .x_range(20.0, 40.0)
        .y_range(10.0, 30.0)
        .keep_aspect()
        .series(scatter("stations", &stations));
    Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(whole),
        place(Top + Left).at(inches(9.5), inches(1.0)).body(close_up),
    ])
}

#[test]
fn a_close_up_moved_by_its_box_comes_back_where_the_box_left_it() {
    let Some(mut session) = session_of(vec![survey_slide(), plain_slide()]) else { return };
    // The box dragged a tenth of the survey right and a twentieth down.
    let from = over(&session, "whole", 0.3, 0.25);
    let to = over(&session, "whole", 0.4, 0.2);
    session.act(&Action::PanBy { dx: from.x - to.x, dy: from.y - to.y, at: Some(to) });
    let left = ranges(&session, "closeup");
    assert!(same(left, ((30.0, 50.0), (6.0, 26.0))), "the fixture: {left:?}");

    go(&mut session, 1);
    go(&mut session, 0);
    assert!(same(ranges(&session, "closeup"), left), "{:?}", ranges(&session, "closeup"));
    // And the box is drawn round it, not round where the deck put it.
    let boxed = session
        .deck
        .plots_on(0)
        .find(|slot| slot.plot.name.as_deref() == Some("whole"))
        .and_then(|slot| slot.plot.located)
        .expect("the survey boxes something");
    let want = [30.0, 50.0, 6.0, 26.0];
    assert!(boxed.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{boxed:?}");
    assert!(same(ranges(&session, "whole"), ((0.0, 100.0), (0.0, 80.0))), "the survey never moves");
}

#[test]
fn the_resume_line_is_about_the_slide_showing() {
    // A `resume:` line carries the views of the slide it reopens on: what a
    // hand left on another slide is not on it while that slide is away.
    let Some(mut session) = session_of(vec![first_slide(), plain_slide()]) else { return };
    zoom(&mut session, "d", 3.0, 0.5, 0.5);
    assert_eq!(session.plot_looks().len(), 1);
    go(&mut session, 1);
    assert!(session.plot_looks().is_empty(), "{:?}", session.plot_looks());
    go(&mut session, 0);
    assert_eq!(session.plot_looks().len(), 1, "{:?}", session.plot_looks());
}
