//! A crosshair matched across plots that show the same ground (§25).
//!
//! The pointer over the plotting area of a plot looked into with others
//! (`Plot::link`), or boxed by or boxing another (`Plot::locates`), is a
//! crosshair, and each of the others draws a cross at the same values in its
//! own units, drawn as the system's crosshair pointer is drawn and at its size.
//! The assertions are on those values and on where each cross falls in its own
//! plot, as fractions of that plot's area: which is what "the same place" means
//! when the plots are drawn at different sizes.

use std::time::Duration;

use stage_core::{Abs, Color, Point, Rect, Size, Transform};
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

/// Two linked strips of different widths, and one that is not linked.
fn slide_of_strips() -> Slide {
    Slide::new(content![
        place(Top + Left).at(inches(2.0), inches(0.5)).body(strip("a", 10.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(2.6)).body(strip("b", 6.0).link("ground")),
        place(Top + Left).at(inches(2.0), inches(4.7)).body(strip("d", 10.0)),
    ])
}

/// A hundred across and eighty up, a station every ten.
fn stations() -> Vec<[f64; 2]> {
    (0..=10)
        .flat_map(|i| (0..=8).map(move |j| [f64::from(i) * 10.0, f64::from(j) * 10.0]))
        .collect()
}

/// A whole survey boxing a close-up of twenty by twenty.
fn slide_of_survey() -> Slide {
    let whole = plot()
        .name("whole")
        .size(inches(7.0), inches(5.6))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &stations()))
        .locates("closeup");
    let close_up = plot()
        .name("closeup")
        .size(inches(5.0), inches(5.0))
        .size_is_area()
        .x_range(20.0, 40.0)
        .y_range(10.0, 30.0)
        .keep_aspect()
        .series(scatter("stations", &stations()));
    Slide::new(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(whole),
        place(Top + Left).at(inches(9.5), inches(1.0)).body(close_up),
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

/// Where a cross is, as fractions of its own plot's area.
fn where_in(session: &Session, key: &str, centre: Point) -> (f64, f64) {
    let plot = plot_of(session, key);
    let scene = session.deck.slide(session.slide()).expect("a slide");
    let to_local = scene.world_transform(plot.node).invert().expect("an invertible plot");
    plot.fractions(to_local.apply(centre))
}

/// The crosses as drawn, in viewport units taken for pixels at one to the
/// point: what is on the screen of a window at 100 %.
fn drawn(session: &Session) -> Rect {
    let crosses = session.crosshairs();
    session.crosshair_scene(&crosses, Transform::IDENTITY, 1.0).expect("a scene").bounds()
}

fn settle(session: &mut Session) {
    for _ in 0..40 {
        session.tick(Duration::from_millis(50));
    }
}

fn near(a: (f64, f64), b: (f64, f64), tolerance: f64) -> bool {
    (a.0 - b.0).abs() < tolerance && (a.1 - b.1).abs() < tolerance
}

#[test]
fn over_a_linked_plot_the_pointer_is_a_crosshair_and_its_partner_draws_a_cross() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    assert!(!session.wants_crosshair(), "no pointer yet, no crosshair");

    session.act(&Action::Pointer(over(&session, "a", 0.3, 0.6)));
    assert!(session.wants_crosshair(), "over a linked plot's area");
    let hover = session.hover().expect("a hover");
    assert_eq!(hover.plot, "a");
    // Thirty across from 450, three up from 4459.
    assert!(near(hover.at, (459.0, 4460.8), 1e-6), "the values under the pointer: {:?}", hover.at);

    let crosses = session.crosshairs();
    assert_eq!(crosses.len(), 1, "one partner, one cross: {crosses:?}");
    let cross = &crosses[0];
    assert_eq!(cross.plot, "b");
    assert!(near(cross.at, hover.at, 1e-9));
    let at = where_in(&session, "b", cross.centre);
    assert!(near(at, (0.3, 0.6), 1e-6), "the same place in the narrower plot: {at:?}");
}

#[test]
fn after_a_zoom_the_cross_still_lands_on_the_same_values() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 3.0, at: over(&session, "a", 0.4, 0.5) });
    settle(&mut session);

    session.act(&Action::Pointer(over(&session, "a", 0.25, 0.75)));
    let hover = session.hover().expect("a hover");
    let a = plot_of(&session, "a").drawn;
    let expected = (a.x.0 + 0.25 * (a.x.1 - a.x.0), a.y.0 + 0.75 * (a.y.1 - a.y.0));
    assert!(near(hover.at, expected, 1e-6), "{:?} against {expected:?}", hover.at);
    let cross = &session.crosshairs()[0];
    // The partner followed the zoom, so the same values are the same place in it.
    let at = where_in(&session, "b", cross.centre);
    assert!(near(at, (0.25, 0.75), 1e-6), "{at:?}");
}

#[test]
fn leaving_the_area_or_the_window_clears_the_crosshair() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    assert!(session.wants_crosshair());

    // Over the numbers beside it: on the plot, not in its plotting area.
    session.act(&Action::Pointer(over(&session, "a", -0.03, 0.5)));
    assert!(!session.wants_crosshair(), "beside the area");
    assert!(session.crosshairs().is_empty());

    // Away from every plot.
    session.act(&Action::Pointer(Point::new(Abs::inches(15.5), Abs::inches(8.5))));
    assert!(!session.wants_crosshair());

    // Back in, then out of the window altogether.
    session.act(&Action::Pointer(over(&session, "b", 0.5, 0.5)));
    assert!(session.wants_crosshair());
    session.act(&Action::PointerLeft);
    assert!(!session.wants_crosshair(), "the pointer has gone");
    assert!(session.crosshairs().is_empty());
    // And the same place again, when it comes back, is a crosshair again.
    session.act(&Action::Pointer(over(&session, "b", 0.5, 0.5)));
    assert!(session.wants_crosshair());
}

#[test]
fn a_plot_whose_pointer_the_slide_draws_has_no_crosshair_and_draws_no_cross() {
    // A live program marks the place on "b" its own way: over it the system
    // pointer is hidden and nothing is twinned; over "a" the pointer is a
    // crosshair, but "b" draws no cross. The two still look together.
    let slide = Slide::new(content![
        place(Top + Left).at(inches(2.0), inches(0.5)).body(strip("a", 10.0).link("ground")),
        place(Top + Left)
            .at(inches(2.0), inches(2.6))
            .body(strip("b", 6.0).link("ground").pointer_drawn()),
    ]);
    let Some(mut session) = session_of(vec![slide]) else { return };
    assert!(plot_of(&session, "b").pointer_drawn && !plot_of(&session, "a").pointer_drawn);

    session.act(&Action::Pointer(over(&session, "b", 0.4, 0.5)));
    assert!(!session.wants_crosshair(), "no crosshair over a plot whose pointer is drawn");
    assert!(session.crosshairs().is_empty(), "and no cross on its partner");
    assert!(session.hides_pointer(), "the system pointer is hidden there");

    session.act(&Action::Pointer(over(&session, "a", 0.4, 0.5)));
    assert!(session.crosshairs().is_empty(), "no cross on the plot whose pointer is drawn");
    assert!(!session.wants_crosshair(), "and so nothing to twin: the arrow");
    assert!(!session.hides_pointer(), "and the pointer shows");
}

#[test]
fn a_plot_that_is_not_linked_keeps_the_arrow() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(over(&session, "d", 0.5, 0.5)));
    assert!(!session.wants_crosshair(), "d shows its own ground");
    assert!(session.crosshairs().is_empty());
}

#[test]
fn a_survey_and_its_close_up_draw_crosses_on_each_other() {
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };

    // Over the middle of the close-up: 30 across, 20 up, on the survey.
    session.act(&Action::Pointer(over(&session, "closeup", 0.5, 0.5)));
    let crosses = session.crosshairs();
    assert_eq!(crosses.len(), 1, "{crosses:?}");
    assert_eq!(crosses[0].plot, "whole");
    let at = where_in(&session, "whole", crosses[0].centre);
    assert!(near(at, (0.3, 0.25), 1e-6), "30 of 100 across, 20 of 80 up: {at:?}");

    // Over the survey inside the box: a cross in the close-up.
    session.act(&Action::Pointer(over(&session, "whole", 0.35, 0.2)));
    let crosses = session.crosshairs();
    assert_eq!(crosses.len(), 1, "{crosses:?}");
    assert_eq!(crosses[0].plot, "closeup");
    let at = where_in(&session, "closeup", crosses[0].centre);
    assert!(near(at, (0.75, 0.3), 1e-6), "35 between 20 and 40, 16 between 10 and 30: {at:?}");

    // Over the survey outside the box: still a crosshair, but the close-up is
    // looking elsewhere and draws nothing.
    session.act(&Action::Pointer(over(&session, "whole", 0.9, 0.9)));
    assert!(session.wants_crosshair());
    assert!(session.crosshairs().is_empty(), "{:?}", session.crosshairs());
}

#[test]
fn a_cross_is_the_pointers_figure_cut_off_at_its_plots_edge() {
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    let crosses = session.crosshairs();
    let scene = session.crosshair_scene(&crosses, Transform::IDENTITY, 1.0).expect("a scene");
    // Per cross: a group cut off at the plot's edge, the outline's two bars
    // and the core's two over them.
    assert_eq!(scene.nodes().len(), 5 * crosses.len(), "{}", scene.nodes().len());
    // Windows' standard pointer until a window says otherwise: arms 8.5 from
    // the centre and a pixel of outline past them, so 19 pixels end to end.
    let size = drawn(&session);
    assert!((size.width().to_pt() - 19.0).abs() < 1e-9, "{size:?}");
    assert!((size.height().to_pt() - 19.0).abs() < 1e-9, "{size:?}");
    // At twice the scale, twice the pixels: the same size on that screen.
    let twice =
        session.crosshair_scene(&crosses, Transform::IDENTITY, 2.0).expect("a scene").bounds();
    assert!((twice.width().to_pt() - 38.0).abs() < 1e-9, "{twice:?}");
    assert!(
        session.crosshair_scene(&[], Transform::IDENTITY, 1.0).is_none(),
        "nothing to draw, nothing drawn"
    );

    // Cut off at the edge of the plotting area: a cross a hair from the
    // strip's top reaches past its partner's top, and is cut there.
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.999)));
    let crosses = session.crosshairs();
    let scene = session.crosshair_scene(&crosses, Transform::IDENTITY, 1.0).expect("a scene");
    let clip = scene.nodes()[0].clip.as_ref().expect("a clipped group");
    let cut = clip.tight_bounds(Transform::IDENTITY, 1e-6);
    let reach = scene.bounds();
    let top = over(&session, "b", 0.5, 1.0).y; // the cross is on the partner
    assert!(reach.min.y < cut.min.y, "the arm reaches past the edge: {reach:?} against {cut:?}");
    assert!((cut.min.y - top).to_pt().abs() < 1e-6, "and is cut there: {cut:?} against {top:?}");
}

#[test]
fn a_cross_stays_the_pointers_size_however_far_in_anything_has_gone() {
    // The crosses are the pointer's twins, and the pointer is the same size on
    // the screen whatever is under it: so is a cross, through a zoom of the
    // plots and a zoom of the camera both.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    let before = drawn(&session);

    session.act(&Action::ZoomBy { factor: 4.0, at: over(&session, "a", 0.5, 0.5) });
    settle(&mut session);
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    let plots_zoomed = drawn(&session);
    assert!(
        (plots_zoomed.width() - before.width()).to_pt().abs() < 1e-9
            && (plots_zoomed.height() - before.height()).to_pt().abs() < 1e-9,
        "the plots zoomed: {before:?} then {plots_zoomed:?}"
    );

    // The camera, by a wheel over the slide away from every plot.
    session
        .act(&Action::ZoomBy { factor: 2.0, at: Point::new(Abs::inches(15.5), Abs::inches(8.5)) });
    settle(&mut session);
    assert!(session.camera().zoom > 1.5, "the camera went in: {}", session.camera().zoom);
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    let camera_zoomed = drawn(&session);
    assert!(
        (camera_zoomed.width() - before.width()).to_pt().abs() < 1e-9,
        "the camera zoomed: {before:?} then {camera_zoomed:?}"
    );
}

#[test]
fn a_moving_cross_asks_for_a_frame_of_the_crosses_alone() {
    // The pointer moving over a joined plot changes nothing the crosses are
    // drawn over, so the frame it asks for is one the frame loop begins from
    // the frame the renderer kept (`Renderer::keep`) rather than drawing a
    // slide of a hundred thousand points again. What changes under them -- a
    // zoom -- asks for the whole frame, movement or not.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.drawn();

    assert!(!session.draws_from_the_pointer(), "nothing to keep a frame for yet");
    session.act(&Action::Pointer(over(&session, "a", 0.3, 0.6)));
    assert!(session.is_dirty(), "a cross appeared: a frame to draw");
    assert!(session.only_the_pointer_moved(), "and only the cross changed");
    assert!(session.draws_from_the_pointer(), "and the frame under it is worth keeping");
    session.drawn();
    assert!(!session.is_dirty() && !session.only_the_pointer_moved());

    session.act(&Action::Pointer(over(&session, "a", 0.35, 0.6)));
    assert!(session.only_the_pointer_moved(), "the cross moved");
    session.drawn();
    session.act(&Action::Pointer(over(&session, "a", 0.35, 0.6)));
    assert!(!session.is_dirty(), "the same place again is nothing to draw");

    // Away from every plot: the crosses go, and that too is a frame of the
    // crosses alone.
    session.act(&Action::Pointer(Point::new(Abs::inches(15.5), Abs::inches(8.5))));
    assert!(session.only_the_pointer_moved());
    assert!(!session.draws_from_the_pointer(), "nothing is drawn from it out here");
    session.drawn();

    // A zoom in the same batch as a movement moves what the crosses are drawn
    // over: the whole frame.
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "a", 0.5, 0.5) });
    assert!(session.is_dirty());
    assert!(!session.only_the_pointer_moved(), "the plot under the crosses moved");
}

#[test]
fn holding_the_key_leaves_the_pointer_alone_and_letting_go_brings_the_twins_back() {
    // "Sometimes I just want one cursor to make it clear what I am talking
    // about" (27 October 2026). With the key held (`Action::HideTwins`) the
    // pointer over a joined plot is still the crosshair -- the precise one --
    // and no partner draws a twin; letting go brings them back where they
    // belong, without the pointer having to move. Each is a frame of the
    // crosses alone, begun from the frame kept under them.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(over(&session, "a", 0.3, 0.6)));
    assert_eq!(session.crosshairs().len(), 1);
    session.drawn();

    session.act(&Action::HideTwins(true));
    assert!(session.crosshairs().is_empty(), "{:?}", session.crosshairs());
    assert!(session.wants_crosshair(), "the pointer is still the crosshair");
    assert!(!session.draws_twins());
    assert!(session.only_the_pointer_moved(), "the crosses went: a frame of them alone");
    assert!(session.draws_from_the_pointer(), "and the frame under them is still worth keeping");
    session.drawn();

    // Moving with it held: still the crosshair, still no twin, and nothing on
    // screen to draw again.
    session.act(&Action::Pointer(over(&session, "a", 0.6, 0.4)));
    assert!(session.wants_crosshair());
    assert!(session.crosshairs().is_empty());
    assert!(!session.is_dirty(), "nothing drawn from the pointer moved");
    assert_eq!(session.hover().expect("a hover").plot, "a");

    // Let go: the twin is back at the place the pointer now is, with no move.
    session.act(&Action::HideTwins(false));
    assert!(session.only_the_pointer_moved(), "the crosses came back: a frame of them alone");
    let crosses = session.crosshairs();
    assert_eq!(crosses.len(), 1, "{crosses:?}");
    assert_eq!(crosses[0].plot, "b");
    let at = where_in(&session, "b", crosses[0].centre);
    assert!(near(at, (0.6, 0.4), 1e-6), "where the pointer went while it was held: {at:?}");
    session.drawn();

    // Saying the same thing twice is nothing to draw.
    session.act(&Action::HideTwins(false));
    assert!(!session.is_dirty());
}

#[test]
fn with_the_key_held_the_gestures_over_a_joined_plot_are_as_they_were() {
    // A zoom with the key held is the zoom, and the twin it would have drawn
    // is where it would have been once the key is let go.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::HideTwins(true));
    session.act(&Action::ZoomBy { factor: 3.0, at: over(&session, "a", 0.4, 0.5) });
    settle(&mut session);
    let zoomed = plot_of(&session, "a").drawn;
    assert!(zoomed.x.1 - zoomed.x.0 < 15.0, "the plot zoomed: {zoomed:?}");
    assert!(plot_of(&session, "b").drawn.x == zoomed.x, "and its partner with it");

    session.act(&Action::Pointer(over(&session, "a", 0.25, 0.75)));
    assert!(session.wants_crosshair());
    assert!(session.crosshairs().is_empty());
    session.act(&Action::HideTwins(false));
    let cross = &session.crosshairs()[0];
    let at = where_in(&session, "b", cross.centre);
    assert!(near(at, (0.25, 0.75), 1e-6), "{at:?}");
}

#[test]
fn holding_the_key_away_from_joined_plots_does_nothing_at_all() {
    // Over a plot joined to nothing, over the empty slide, and with the
    // pointer outside the window: no crosses to take away, so no frame.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    for place in [over(&session, "d", 0.5, 0.5), Point::new(Abs::inches(15.5), Abs::inches(8.5))] {
        session.act(&Action::Pointer(place));
        session.drawn();
        session.act(&Action::HideTwins(true));
        assert!(!session.is_dirty(), "nothing on screen changed at {place:?}");
        assert!(!session.wants_crosshair());
        session.act(&Action::HideTwins(false));
        assert!(!session.is_dirty());
    }
    session.act(&Action::PointerLeft);
    session.drawn();
    session.act(&Action::HideTwins(true));
    session.act(&Action::HideTwins(false));
    assert!(!session.is_dirty(), "the pointer is not even here");

    // A survey's pointer outside its close-up's box has a crosshair and no
    // twin to hide: still nothing.
    let Some(mut session) = session_of(vec![slide_of_survey()]) else { return };
    session.act(&Action::Pointer(over(&session, "whole", 0.9, 0.9)));
    session.drawn();
    session.act(&Action::HideTwins(true));
    assert!(!session.is_dirty());
    assert!(session.wants_crosshair());
}

#[test]
fn going_into_a_joined_plot_with_the_key_held_keeps_the_frame_for_the_twins() {
    // The frame under the crosses is kept only while something is drawn from
    // the pointer. Going into a joined plot with the key held still asks for
    // a frame, so that one is kept for letting go to begin from; moving
    // inside it asks for none; leaving asks again, and lets it go.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::Pointer(Point::new(Abs::inches(15.5), Abs::inches(8.5))));
    session.act(&Action::HideTwins(true));
    session.drawn();
    assert!(!session.draws_from_the_pointer());

    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    assert!(session.only_the_pointer_moved(), "into a joined plot");
    assert!(session.draws_from_the_pointer());
    session.drawn();
    session.act(&Action::Pointer(over(&session, "a", 0.55, 0.5)));
    assert!(!session.is_dirty(), "inside it, nothing to draw");
    session.act(&Action::Pointer(Point::new(Abs::inches(15.5), Abs::inches(8.5))));
    assert!(session.only_the_pointer_moved(), "out of it");
    assert!(!session.draws_from_the_pointer());
}

#[test]
fn with_the_light_on_no_twin_is_drawn_and_putting_it_out_brings_them_back() {
    // "If I zoom and do the 's' feature, my main cursor disappears but the
    // other cursors on other figures do not. We should make all cursors
    // invisible" (27 October 2026). The light hides the pointer; its twins go
    // with it, and come back with it.
    let Some(mut session) = session_of(vec![slide_of_strips()]) else { return };
    session.act(&Action::ZoomBy { factor: 2.0, at: over(&session, "a", 0.5, 0.5) });
    settle(&mut session);
    session.act(&Action::Pointer(over(&session, "a", 0.3, 0.6)));
    assert_eq!(session.crosshairs().len(), 1);
    session.drawn();

    session.act(&Action::ToggleSpotlight);
    assert!(session.spotlight().is_on());
    assert!(session.is_dirty(), "the light came on");
    assert!(session.crosshairs().is_empty(), "no twin of a pointer nobody can see");
    assert!(!session.draws_twins());
    session.drawn();

    // Moving under the light: still none, and the light follows.
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    assert!(session.crosshairs().is_empty());
    session.drawn();

    // Off, by the key: the twin is back, where the pointer is.
    session.act(&Action::ToggleSpotlight);
    assert!(session.is_dirty());
    let crosses = session.crosshairs();
    assert_eq!(crosses.len(), 1, "{crosses:?}");
    let at = where_in(&session, "b", crosses[0].centre);
    assert!(near(at, (0.5, 0.5), 1e-6), "{at:?}");

    // And off by Escape, which puts the light out before it touches the view.
    session.act(&Action::ToggleSpotlight);
    assert!(session.crosshairs().is_empty());
    session.act(&Action::ResetCamera);
    assert!(!session.spotlight().is_on());
    assert_eq!(session.crosshairs().len(), 1, "back with the pointer");

    // The key held under the light changes nothing on screen, and letting go
    // of it with the light still on draws nothing either.
    session.act(&Action::ToggleSpotlight);
    session.drawn();
    session.act(&Action::HideTwins(true));
    assert!(!session.is_dirty());
    session.act(&Action::HideTwins(false));
    assert!(!session.is_dirty());
    assert!(session.crosshairs().is_empty());
}

#[test]
fn a_slide_change_says_again_what_the_pointer_is_over() {
    // What decides whether the frame under the crosses is kept is the hover
    // the session last noticed. It was noticed only when the pointer moved, so
    // a slide change with the hand still left it as the slide before had it.
    let plain = Slide::new(content![text("between")]);
    let Some(mut session) = session_of(vec![slide_of_strips(), plain]) else { return };
    session.act(&Action::Pointer(over(&session, "a", 0.5, 0.5)));
    assert!(session.draws_from_the_pointer());
    session.act(&Action::NextSlide);
    assert!(!session.draws_from_the_pointer(), "no joined plot under the hand here");
    session.act(&Action::PreviousSlide);
    assert!(session.draws_from_the_pointer(), "and back over one");
}

#[test]
fn the_pointers_own_picture_is_the_cross_its_twins_are_drawn_as() {
    // A deck's own crosshair (`Deck::crosshair`) is both the pointer and its twins: the pointer from the
    // picture `CrosshairLook::sprite` paints, the twins from the scene `crosshair_scene` makes. Both come from
    // `CrosshairLook::bars`, and here the renderer's twin, centred where the picture centres its cross, is the
    // picture laid over the same black, pixel for pixel.
    let pink = stage_platform::CrosshairLook {
        core_rgba: [255, 0, 191, 255],
        outline_rgba: [0, 0, 0, 255],
        ..stage_platform::CrosshairLook::default()
    };
    for (look, per_point) in [
        (stage_platform::CrosshairLook::default(), 1.0),
        (stage_platform::CrosshairLook::default(), 2.0),
        (pink, 1.0),
        (pink, 2.0),
    ] {
        let sprite = look.sprite(per_point);
        let n = sprite.size;
        let (hx, hy) = sprite.hotspot;
        let odd = look.snap(0.25, per_point) == 0.5;
        let (cx, cy) =
            if odd { (hx as f64 + 0.5, hy as f64 + 0.5) } else { (hx as f64, hy as f64) };
        let edge = Abs::pt(n as f64);
        let cross = stage_runtime::plots::Crosshair {
            plot: "p".into(),
            at: (0.0, 0.0),
            centre: Point::new(Abs::pt(cx), Abs::pt(cy)),
            area: [
                Point::new(Abs::ZERO, Abs::ZERO),
                Point::new(edge, Abs::ZERO),
                Point::new(edge, edge),
                Point::new(Abs::ZERO, edge),
            ],
        };
        let scene =
            stage_runtime::plots::crosshair_scene(&[cross], Transform::IDENTITY, &look, per_point);
        let mut canvas = stage_render::Canvas::filled(n as u32, n as u32, Color::BLACK);
        stage_render::scene_render::render(
            &scene,
            &mut canvas,
            Transform::IDENTITY,
            None,
            &stage_render::TextureCache::new(),
        );
        for (i, drawn) in canvas.pixels().iter().enumerate() {
            let drawn = drawn.to_rgba8();
            let p = &sprite.rgba[i * 4..i * 4 + 4];
            let over_black = |c: u8| (f64::from(c) * f64::from(p[3]) / 255.0).round() as i32;
            for k in 0..3 {
                assert!(
                    (i32::from(drawn[k]) - over_black(p[k])).abs() <= 1,
                    "at {per_point} px per point, pixel {}, {}: twin {drawn:?}, picture {p:?}",
                    i % n,
                    i / n,
                );
            }
        }
    }
}
