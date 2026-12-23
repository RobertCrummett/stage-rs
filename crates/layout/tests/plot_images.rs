//! A figure under a plot's data: a map with axes.
//!
//! The figure is placed by the ground it covers and the plot's ranges, so what
//! these check is *where its corners land* — on the data coordinates of its
//! extent, under the plot as the deck gave it and under a view somebody is
//! looking at — and that nothing of it reaches past the plotting area. And the
//! two things such a plot needs from its axes: an area that stays put while
//! the numbers change width, and rules that can be another colour from the
//! numbers.

use std::num::NonZeroU32;

use stage_core::{Abs, Color, Paint, Rect, ResourceId, Size, extent};
use stage_deck::prelude::*;
use stage_doc::plot::View;
use stage_doc::{Page, TextStyle};
use stage_layout::{Assets, Fonts, Rendered, ResolvedImage, render, replot};
use stage_scene::{NodeKind, Scene};
use stage_text::{Cut, Font, FontChain, Role};

/// One figure, `map.png`, three hundred pixels by thirty-two.
struct OneMap;

impl Assets for OneMap {
    fn image(&mut self, path: &str) -> Option<ResolvedImage> {
        (path == "map.png").then(|| ResolvedImage {
            resource: ResourceId::from_raw(NonZeroU32::new(1).expect("one")),
            pixels: Size::new(Abs::pt(300.0), Abs::pt(32.0)),
            dpi: None,
        })
    }
}

/// The system's Arial, or `None` where there is not one.
fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

fn skip() {
    stage_testkit::skip("no Arial on this machine");
}

fn page() -> Page {
    Page {
        width: Abs::pt(600.0),
        height: Abs::pt(400.0),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(24.0)),
            ..TextStyle::default()
        },
    }
}

/// Lays a slide out, and draws its first plot again under each view given,
/// handing each scene to `check`. `None` without a font.
fn with_views(
    content: Content,
    views: &[View],
    mut check: impl FnMut(&Scene, &View),
) -> Option<()> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let Rendered { slides, plots, diagnostics, .. } =
        render(&content, &page(), &fonts, &mut OneMap);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let mut scene = slides.into_iter().next()?;
    let slot = plots.first().expect("a plot");
    for view in views {
        replot(&mut scene, slot, view, &page(), &fonts, &mut OneMap);
        check(&scene, view);
    }
    Some(())
}

/// The map's ground: thirty across, from 450, and 3.2 up, from 4459.
const WEST: f64 = 450.0;
const EAST: f64 = 480.0;
const SOUTH: f64 = 4459.0;
const NORTH: f64 = 4462.2;

/// Where the plot was put, and how big its area was asked to be.
const AT: (f64, f64) = (120.0, 60.0);
const AREA: (f64, f64) = (300.0, 32.0);

fn a_map() -> Content {
    content![
        place(Top + Left).at(Abs::pt(AT.0), Abs::pt(AT.1)).body(
            plot()
                .size(Abs::pt(AREA.0), Abs::pt(AREA.1))
                .size_is_area()
                .ticks(6, 2)
                .image("map.png", extent(WEST, SOUTH, EAST, NORTH)),
        ),
    ]
}

/// The figure's node, and the rectangle it covers on the page.
fn the_figure(scene: &Scene) -> (stage_core::NodeId, Rect) {
    let node = scene
        .nodes()
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Image(_)))
        .expect("the figure was drawn");
    (node.id, scene.world_bounds(node.id))
}

/// The plot's area as layout recorded it.
fn area_of(scene: &Scene) -> Rect {
    scene.nodes().iter().find_map(|n| n.plot.as_ref().map(|p| p.area)).expect("a plot")
}

fn near(a: Abs, b: f64) -> bool {
    (a.to_pt() - b).abs() < 1e-6
}

#[test]
fn with_no_range_stated_the_plot_covers_its_figure_edge_to_edge() {
    let ran = with_views(a_map(), &[View::WHOLE], |scene, _| {
        let area = area_of(scene);
        let (_, drawn) = the_figure(scene);
        assert!(
            near(area.min.x, AT.0) && near(area.min.y, AT.1),
            "the area is where it was put: {area:?}"
        );
        assert!(near(area.width(), AREA.0) && near(area.height(), AREA.1), "and as big: {area:?}");
        for (got, want) in
            [(drawn.min.x, area.min.x), (drawn.max.x, area.max.x), (drawn.min.y, area.min.y)]
        {
            assert!(near(got, want.to_pt()), "the figure is the area: {drawn:?} against {area:?}");
        }
        assert!(near(drawn.max.y, area.max.y.to_pt()));
    });
    if ran.is_none() {
        skip();
    }
}

#[test]
fn under_a_view_its_corners_land_on_the_ground_they_cover() {
    // Somebody looking at 455 to 465 east and 4460 to 4461 north: the figure's
    // corners are where 450, 480, 4459 and 4462.2 fall on those ranges, which
    // is well outside the area -- and the numbers along its edges are true of
    // the part that shows.
    let views = [
        View { x: Some((455.0, 465.0)), y: Some((4460.0, 4461.0)) },
        View { x: Some((470.0, 471.5)), y: Some((4461.8, 4461.95)) },
    ];
    let ran = with_views(a_map(), &views, |scene, view| {
        let area = area_of(scene);
        let (x0, x1) = view.x.expect("a range");
        let (y0, y1) = view.y.expect("a range");
        let across = |v: f64| area.min.x.to_pt() + (v - x0) / (x1 - x0) * area.width().to_pt();
        let up = |v: f64| area.max.y.to_pt() - (v - y0) / (y1 - y0) * area.height().to_pt();
        let (_, drawn) = the_figure(scene);
        let tolerance = 1e-6 * drawn.width().to_pt().max(1.0);
        for (got, want, what) in [
            (drawn.min.x, across(WEST), "west"),
            (drawn.max.x, across(EAST), "east"),
            (drawn.min.y, up(NORTH), "north"),
            (drawn.max.y, up(SOUTH), "south"),
        ] {
            assert!(
                (got.to_pt() - want).abs() < tolerance,
                "{what} edge at {got:?}, wanted {want} under {view:?}"
            );
        }
        // The area stays where the plot was put while the numbers change.
        assert!(near(area.min.x, AT.0) && near(area.width(), AREA.0), "{area:?}");
    });
    if ran.is_none() {
        skip();
    }
}

#[test]
fn the_figure_is_cut_to_the_plotting_area() {
    // Zoomed in, the figure is many areas wide; what reaches past the area
    // would be drawn over the axes and their numbers.
    let view = View { x: Some((460.0, 461.0)), y: Some((4460.0, 4460.1)) };
    let ran = with_views(a_map(), &[view], |scene, _| {
        let area = area_of(scene);
        let (node, drawn) = the_figure(scene);
        assert!(
            drawn.width() > area.width() * 10.0,
            "the fixture is a figure far wider than the area"
        );
        let parent = scene.get(node).and_then(|n| n.parent).expect("under a group");
        let clip = scene.get(parent).and_then(|n| n.clip.clone()).expect("the group cuts it");
        let cut = clip.tight_bounds(scene.world_transform(parent), 1e-3);
        for (got, want) in [
            (cut.min.x, area.min.x),
            (cut.max.x, area.max.x),
            (cut.min.y, area.min.y),
            (cut.max.y, area.max.y),
        ] {
            assert!((got - want).to_pt().abs() < 1e-3, "cut at {cut:?}, the area is {area:?}");
        }
    });
    if ran.is_none() {
        skip();
    }
}

#[test]
fn without_size_is_area_the_area_moves_with_its_numbers() {
    // Why `size_is_area` exists: the margin for the numbers up the side is as
    // wide as they are, so zooming from `4460` to `4460.25` moves the area.
    let unstated = content![
        place(Top + Left).at(Abs::pt(AT.0), Abs::pt(AT.1)).body(
            plot()
                .size(Abs::pt(AREA.0), Abs::pt(AREA.1 + 60.0))
                .ticks(6, 2)
                .image("map.png", extent(WEST, SOUTH, EAST, NORTH)),
        ),
    ];
    let views = [View::WHOLE, View { x: Some((460.0, 461.0)), y: Some((4460.0, 4460.5)) }];
    let mut lefts = Vec::new();
    let ran = with_views(unstated, &views, |scene, _| lefts.push(area_of(scene).min.x));
    if ran.is_none() {
        skip();
        return;
    }
    assert!(lefts[1] > lefts[0], "the longer numbers pushed the area right: {lefts:?}");
}

#[test]
fn the_rules_take_their_own_colour_and_the_numbers_keep_theirs() {
    let grey = Color::rgb(195, 194, 183);
    let ruled = content![
        place(Top + Left).at(Abs::pt(AT.0), Abs::pt(AT.1)).body(
            plot()
                .size(Abs::pt(AREA.0), Abs::pt(AREA.1))
                .size_is_area()
                .framed()
                .ink(Color::WHITE)
                .rule_ink(grey)
                .tick_length(Abs::pt(8.0))
                .image("map.png", extent(WEST, SOUTH, EAST, NORTH)),
        ),
    ];
    let ran = with_views(ruled, &[View::WHOLE], |scene, _| {
        let (mut strokes_grey, mut strokes_white, mut fills_white) = (0, 0, 0);
        for node in scene.nodes() {
            let NodeKind::Shape(shape) = &node.kind else { continue };
            if let Some(stroke) = &shape.stroke {
                match stroke.paint.color {
                    c if c == grey => strokes_grey += 1,
                    c if c == Color::WHITE => strokes_white += 1,
                    _ => {}
                }
            }
            if shape.fill.as_ref().map(|paint: &Paint| paint.color) == Some(Color::WHITE) {
                fills_white += 1;
            }
        }
        assert!(strokes_grey > 0, "the frame and the ticks are ruled in grey");
        assert_eq!(strokes_white, 0, "and nothing is ruled in the numbers' white");
        assert!(fills_white > 0, "while the numbers are written in it");
    });
    if ran.is_none() {
        skip();
    }
}

#[test]
fn a_figure_that_will_not_load_is_said_and_the_plot_still_drawn() {
    let bytes = match faces() {
        Some(bytes) => bytes,
        None => return skip(),
    };
    let font = Font::parse(&bytes).expect("Arial parses");
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    let missing = content![
        place(Top + Left).at(Abs::pt(AT.0), Abs::pt(AT.1)).body(
            plot()
                .size(Abs::pt(AREA.0), Abs::pt(AREA.1))
                .size_is_area()
                .image("nowhere.png", extent(0.0, 0.0, 1.0, 1.0)),
        ),
    ];
    let out = render(&missing, &page(), &fonts, &mut OneMap);
    let said: Vec<String> = out.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert_eq!(said.iter().filter(|m| m.contains("nowhere.png")).count(), 1, "said once: {said:?}");
    let scene = out.slides.first().expect("a slide");
    assert!(
        scene.nodes().iter().any(|n| n.plot.as_ref().is_some_and(|p| p.is_drawn())),
        "the axes are still drawn"
    );
}

#[test]
fn a_strip_over_another_is_ticked_and_not_numbered() {
    // A column of maps of one ground ticks every one of them along the bottom
    // and numbers only the lowest: the numbers would otherwise be written
    // across the map under them.
    let strip = |numbered: bool| {
        let mut built = plot()
            .size(Abs::pt(AREA.0), Abs::pt(AREA.1))
            .size_is_area()
            .tick_length(Abs::pt(6.0))
            .ticks(6, 2)
            .image("map.png", extent(WEST, SOUTH, EAST, NORTH));
        if !numbered {
            built = built.hide_x_numbers();
        }
        content![place(Top + Left).at(Abs::pt(AT.0), Abs::pt(AT.1)).body(built)]
    };
    let glyphs = |scene: &Scene| {
        scene
            .nodes()
            .iter()
            .filter(|n| matches!(&n.kind, NodeKind::Shape(s) if s.glyph.is_some()))
            .count()
    };
    let frame_of = |scene: &Scene| {
        scene.nodes().iter().find_map(|n| n.plot.as_ref().map(|p| p.frame)).expect("a plot")
    };
    let (mut numbered, mut ticked) = (None, None);
    let ran = with_views(strip(true), &[View::WHOLE], |scene, _| {
        numbered = Some((glyphs(scene), frame_of(scene)))
    });
    if ran.is_none() {
        skip();
        return;
    }
    with_views(strip(false), &[View::WHOLE], |scene, _| {
        ticked = Some((glyphs(scene), frame_of(scene)))
    });
    let ((with, _), (without, frame)) = (numbered.expect("drawn"), ticked.expect("drawn"));
    assert!(
        without < with,
        "the numbers along the bottom were still written: {without} glyphs against {with}"
    );
    assert!(without > 0, "the numbers up the side are still there");
    assert!(
        near(frame.max.y, AT.1 + AREA.1 + 6.0),
        "below the area, the ticks and no more: {frame:?}"
    );
}

#[test]
fn a_curve_nobody_coloured_is_drawn_in_the_plots_ink() {
    // As its axes are: black on a white slide, white on a black one. It was
    // always white, which vanished the moment the default page turned white.
    let grey = Color::rgb(195, 194, 183);
    let strokes = |series: Content| {
        let mut seen = Vec::new();
        with_views(series, &[View::WHOLE], |scene, _| {
            for node in scene.nodes() {
                let NodeKind::Shape(shape) = &node.kind else { continue };
                if let Some(stroke) = &shape.stroke {
                    seen.push(stroke.paint.color);
                }
            }
        })
        .map(|()| seen)
    };
    let plotted = |colour: Option<Color>| -> Content {
        let mut line = curve("c", &[[WEST, SOUTH], [EAST, NORTH]]);
        if let Some(colour) = colour {
            line = line.colour(colour);
        }
        place(Top + Left).at(Abs::pt(60.0), Abs::pt(40.0)).body(
            plot()
                .size(Abs::pt(300.0), Abs::pt(150.0))
                .x_range(WEST, EAST)
                .y_range(SOUTH, NORTH)
                .ink(Color::RED)
                .rule_ink(grey)
                .series(line),
        )
    };
    let Some(inked) = strokes(plotted(None)) else { return skip() };
    assert!(inked.contains(&Color::RED), "the uncoloured curve takes the ink: {inked:?}");
    let Some(coloured) = strokes(plotted(Some(Color::GREEN))) else { return skip() };
    assert!(coloured.contains(&Color::GREEN), "a colour said is the colour drawn");
    assert!(!coloured.contains(&Color::RED), "and the ink is then only the numbers'");
}
