//! Plots that are looked into together (§25).
//!
//! Three maps of one ground, stacked to be compared, each with its axes: a
//! wheel, a drag, Escape or a step on any of them, and the others show the
//! same ranges — while a plot that is not linked stays as it was. The
//! assertions are on each plot's own ranges, in its own units, which is what
//! "the same ground" means; the plots are drawn at different sizes so that
//! nothing passes by the views merely being equal transforms.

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

/// Three linked strips of different widths, and one strip that is not linked.
fn slide_of_strips() -> Slide {
    Slide::new(content![
        place(Top + Left).at(inches(2.0), inches(0.5)).body(strip("a", 10.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(2.6)).body(strip("b", 8.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(4.7)).body(strip("c", 6.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(6.8)).body(strip("d", 10.0)),
    ])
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

/// Whether every linked plot shows what `source` shows.
fn all_as(session: &Session, source: &str) -> bool {
    let seen = plot_of(session, source).drawn;
    ["a", "b", "c"].iter().all(|key| {
        let drawn = plot_of(session, key).drawn;
        near(drawn.x, seen.x) && near(drawn.y, seen.y)
    })
}

const HOME: ((f64, f64), (f64, f64)) = ((450.0, 480.0), (4459.0, 4462.0));

fn at_home(session: &Session, key: &str) -> bool {
    let drawn = plot_of(session, key).drawn;
    near(drawn.x, HOME.0) && near(drawn.y, HOME.1)
}

#[test]
fn a_wheel_over_one_linked_plot_zooms_them_all_and_nothing_else() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "b", 0.3, 0.6) });
    // Eased together: part way there, they are part way there together.
    session.tick(Duration::from_millis(30));
    assert!(all_as(&session, "b"), "easing apart: {:?}", plot_of(&session, "a").drawn.x);
    settle(&mut session);

    let b = plot_of(&session, "b").drawn;
    assert!((b.x.1 - b.x.0 - 7.5).abs() < 1e-9, "a quarter as much ground: {:?}", b.x);
    assert!(
        all_as(&session, "b"),
        "a {:?}, c {:?}",
        plot_of(&session, "a").drawn.x,
        plot_of(&session, "c").drawn.x
    );
    assert!(
        at_home(&session, "d"),
        "the plot that is not linked moved: {:?}",
        plot_of(&session, "d").drawn
    );
}

#[test]
fn a_drag_on_one_slides_them_all() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 3.0, at: over(&session, "a", 0.5, 0.5) });
    settle(&mut session);
    let before = plot_of(&session, "c").drawn;

    let area = plot_of(&session, "c").drawn.area;
    let at = over(&session, "c", 0.5, 0.5);
    let (dx, dy) = (area.width() * 0.2, area.height() * 0.1);
    session.act(&Action::PanBy { dx, dy, at: Some(Point::new(at.x - dx, at.y - dy)) });

    let after = plot_of(&session, "c").drawn;
    assert!(after.x.0 > before.x.0, "the plot dragged moved: {:?} to {:?}", before.x, after.x);
    assert!(all_as(&session, "c"), "and the others with it, at once");
    assert!(at_home(&session, "d"));
}

#[test]
fn escape_over_one_puts_them_all_back() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 5.0, at: over(&session, "a", 0.7, 0.4) });
    settle(&mut session);
    assert!(!at_home(&session, "c"), "the fixture is a zoom the others followed");

    session.act(&Action::Pointer(over(&session, "c", 0.5, 0.5)));
    session.act(&Action::ResetCamera);
    settle(&mut session);
    for key in ["a", "b", "c", "d"] {
        assert!(at_home(&session, key), "{key} is not home: {:?}", plot_of(&session, key).drawn);
    }
}

#[test]
fn a_step_that_names_one_moves_its_partners_and_only_them() {
    let stepped = slide_of_strips()
        .step(zoom_plot("a", (460.0, 465.0), (4460.0, 4460.5)))
        .step(whole_plot("a"));
    let Some(mut session) = session_of(vec![stepped]) else { return };

    session.act(&Action::Advance);
    settle(&mut session);
    for key in ["a", "b", "c"] {
        let drawn = plot_of(&session, key).drawn;
        assert!(
            near(drawn.x, (460.0, 465.0)) && near(drawn.y, (4460.0, 4460.5)),
            "{key}: {drawn:?}"
        );
    }
    assert!(at_home(&session, "d"));
    // A step's, so it does not travel on a `resume:` line.
    assert!(session.plot_looks().is_empty(), "{:?}", session.plot_looks());

    session.act(&Action::Advance);
    settle(&mut session);
    for key in ["a", "b", "c"] {
        assert!(at_home(&session, key), "{key} did not come back with its partner");
    }
}

#[test]
fn a_hand_on_one_travels_for_them_all() {
    // What a hand found is what a rebuild puts back, for each plot it moved --
    // and moving one moved three.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "b", 0.5, 0.5) });
    settle(&mut session);
    let looks = session.plot_looks();
    let keys: Vec<&str> = looks.iter().map(|look| look.plot.as_str()).collect();
    assert_eq!(keys, ["a", "b", "c"], "{looks:?}");
    let first = &looks[0];
    assert!(looks.iter().all(|look| near(look.x, first.x) && near(look.y, first.y)), "{looks:?}");

    // Read back into a fresh run, each is where it was.
    let Some(mut next) = session_of(vec![slide_of_strips()]) else { return };
    next.look_plots_at(&looks);
    for key in ["a", "b", "c"] {
        let drawn = plot_of(&next, key).drawn;
        assert!(near(drawn.x, first.x) && near(drawn.y, first.y), "{key}: {drawn:?}");
    }
    assert!(at_home(&next, "d"));
}
