//! Plots, drawn.
//!
//! §25's requirement is that a plot be structure rather than a picture, so the
//! checks here are on what the scene contains — paths, glyphs, the right number
//! of them — and on where the data lands, which is the part a reader can be
//! wrong about without noticing.

use std::path::Path as FsPath;

use stage_core::{Abs, Color, Point, Size, Transform};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, Role};

const SIZE: u32 = 400;

/// The system's Arial, or `None` where there is not one.
fn faces() -> Option<Vec<Vec<u8>>> {
    let regular = stage_testkit::system_font("arial.ttf")?;
    Some(vec![regular])
}

/// Lays a slide out and draws it, or `None` without a font.
fn draw(content: Content) -> Option<(Scene, Canvas)> {
    let bytes = faces()?;
    let parsed: Vec<Font<'_>> = bytes.iter().filter_map(|b| Font::parse(b).ok()).collect();
    if parsed.is_empty() {
        return None;
    }
    let mut chain = FontChain::new();
    for font in &parsed {
        chain.push_cut(font.clone(), Role::Text, Cut::REGULAR);
    }

    let page = Page {
        width: Abs::pt(f64::from(SIZE)),
        height: Abs::pt(f64::from(SIZE)),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(24.0)),
            ..TextStyle::default()
        },
    };
    // A tick that is a power of ten is an equation.
    let bytes =
        std::fs::read(stage_testkit::required("assets/fonts/NewCMMath-Regular.otf")).ok()?;
    let math_font = Font::parse(&bytes).ok()?;
    let table = stage_text::MathTable::parse(math_font.directory())?;
    let math = stage_layout::MathFont { font: &math_font, table: &table };
    let fonts = Fonts { chain: &chain, math: Some(&math) };
    let out = render(&content, &page, &fonts, &mut NoAssets);
    let scene = out.slides.into_iter().next()?;

    let mut canvas = Canvas::filled(SIZE, SIZE, Color::BLACK);
    scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    Some((scene, canvas))
}

/// Says, on the way out, that a test stood down rather than passed.
///
/// A test that skips looks exactly like a test that passes, so every one of
/// these has to print. One of them did not, and a silent `return` in the middle
/// of a suite is indistinguishable from an assertion that held.
///
/// A legitimate stand-down: Arial is the *system's*, not this repository's, and
/// a machine without it is a real machine (§37). Delegated to
/// `stage_testkit::skip` so it prints in the one format every skip in this
/// workspace prints, which is what makes a run's skips countable:
/// `... -- --nocapture 2>&1 | grep -c '^SKIP: '`.
fn skip() {
    stage_testkit::skip("no Arial on this machine");
}

fn ink(canvas: &Canvas) -> usize {
    canvas.pixels().iter().filter(|c| c.to_rgba8()[..3] != [0, 0, 0]).count()
}

/// Whether any pixel near a point is the given colour.
fn coloured_near(canvas: &Canvas, at: (u32, u32), within: u32, want: [u8; 3]) -> bool {
    let (cx, cy) = at;
    for y in cy.saturating_sub(within)..=(cy + within).min(canvas.height() - 1) {
        for x in cx.saturating_sub(within)..=(cx + within).min(canvas.width() - 1) {
            let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
            if r.abs_diff(want[0]) < 60 && g.abs_diff(want[1]) < 60 && b.abs_diff(want[2]) < 60 {
                return true;
            }
        }
    }
    false
}

#[test]
fn a_plot_becomes_paths_and_glyphs_rather_than_a_picture() {
    // §25. A plot that had been rasterised would be one image node.
    let Some((scene, canvas)) = draw(content![
        place(Top + Left).at(Abs::pt(20.0), Abs::pt(20.0)).body(
            plot()
                .size(Abs::pt(340.0), Abs::pt(300.0))
                .x_label("iteration")
                .y_label("misfit")
                .series(curve("run", &[[0.0, 1.0], [1.0, 0.5], [2.0, 0.25], [3.0, 0.2]])),
        ),
    ]) else {
        skip();
        return;
    };

    let shapes =
        scene.nodes().iter().filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_))).count();
    let images =
        scene.nodes().iter().filter(|n| matches!(n.kind, stage_scene::NodeKind::Image(_))).count();
    assert_eq!(images, 0, "nothing about a plot is a raster");
    assert!(shapes > 30, "axes, ticks, labels and a curve should be many paths, not {shapes}");
    assert!(ink(&canvas) > 500, "and it should actually be drawn");

    // `DUMP=1` writes the picture, because a plot is a thing to look at.
    if std::env::var("DUMP").is_ok() {
        let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes)
            .expect("encode");
        std::fs::write(std::env::temp_dir().join("plot.png"), png).expect("write");
    }
}

#[test]
fn data_lands_where_the_axes_say_it_does() {
    // The part a reader can be wrong about without noticing. A curve from
    // (0,0) to (1,1) must run corner to corner of the plot area: bottom-left to
    // top-right, not top-left to bottom-right, which is what happens when the
    // y-axis is not inverted for a scene whose y runs down.
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(400.0))
                .no_legend()
                .series(line(&[[0.0, 0.0], [1.0, 1.0]]).colour(Color::RED).width(Abs::pt(4.0))),
        ),
    ]) else {
        skip();
        return;
    };

    // The plot area is inset by the axis labels, so the corners are found by
    // looking for red rather than at exact coordinates.
    let red: Vec<(u32, u32)> = (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
            r > 150 && g < 80 && b < 80
        })
        .collect();
    assert!(!red.is_empty(), "the curve should be drawn");

    let leftmost = red.iter().min_by_key(|(x, _)| *x).expect("some red");
    let rightmost = red.iter().max_by_key(|(x, _)| *x).expect("some red");
    assert!(
        leftmost.1 > rightmost.1,
        "an increasing curve must rise: left end at y={}, right end at y={}",
        leftmost.1,
        rightmost.1
    );
}

#[test]
fn several_series_are_drawn_in_their_own_colours() {
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(400.0))
                .y_range(0.0, 1.0)
                .no_legend()
                .series(line(&[[0.0, 0.9], [1.0, 0.9]]).colour(Color::RED).width(Abs::pt(4.0)))
                .series(line(&[[0.0, 0.1], [1.0, 0.1]]).colour(Color::BLUE).width(Abs::pt(4.0))),
        ),
    ]) else {
        skip();
        return;
    };

    let has = |want: [u8; 3]| {
        canvas.pixels().iter().any(|c| {
            let [r, g, b, _] = c.to_rgba8();
            r.abs_diff(want[0]) < 60 && g.abs_diff(want[1]) < 60 && b.abs_diff(want[2]) < 60
        })
    };
    assert!(has([255, 0, 0]), "the first series");
    assert!(has([0, 0, 255]), "the second");
}

#[test]
fn a_plot_of_nothing_draws_nothing_rather_than_empty_axes() {
    // Empty axes look like a plot of data that happened to be flat, which is a
    // worse lie than drawing nothing.
    let Some((_, canvas)) = draw(content![
        place(Top + Left)
            .at(Abs::ZERO, Abs::ZERO)
            .body(plot().size(Abs::pt(200.0), Abs::pt(200.0))),
    ]) else {
        skip();
        return;
    };
    assert_eq!(ink(&canvas), 0);
}

#[test]
fn markers_are_drawn_at_the_points() {
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot().size(Abs::pt(400.0), Abs::pt(400.0)).no_legend().series(
                scatter("readings", &[[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]])
                    .colour(Color::GREEN)
                    .marker_size(Abs::pt(12.0)),
            ),
        ),
    ]) else {
        skip();
        return;
    };
    let green = canvas
        .pixels()
        .iter()
        .filter(|c| {
            let [r, g, b, _] = c.to_rgba8();
            g > 150 && r < 90 && b < 90
        })
        .count();
    // Three dots of about twelve points across, and no line between them.
    assert!(green > 200, "the markers should be there: {green} pixels");
    assert!(green < 1200, "and there should be no line joining them: {green} pixels");
}

#[test]
fn a_legend_names_the_series_that_are_named() {
    let Some((scene, _)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(400.0))
                .legend()
                .series(curve("observed", &[[0.0, 0.0], [1.0, 1.0]]).colour(Color::RED))
                .series(line(&[[0.0, 1.0], [1.0, 0.0]]).colour(Color::BLUE)),
        ),
    ]) else {
        skip();
        return;
    };
    let with_legend = scene.nodes().len();

    let Some((scene, _)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(400.0))
                .no_legend()
                .series(curve("observed", &[[0.0, 0.0], [1.0, 1.0]]).colour(Color::RED))
                .series(line(&[[0.0, 1.0], [1.0, 0.0]]).colour(Color::BLUE)),
        ),
    ]) else {
        skip();
        return;
    };
    // One swatch and eight glyphs for the one named series.
    assert!(
        with_legend > scene.nodes().len() + 5,
        "the legend should add a swatch and a word: {with_legend} against {}",
        scene.nodes().len()
    );
}

#[test]
fn a_note_is_placed_in_the_plots_own_units() {
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::ZERO).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(400.0))
                .x_range(0.0, 1.0)
                .y_range(0.0, 1.0)
                .no_legend()
                .series(line(&[[0.0, 0.0], [1.0, 1.0]]))
                .coloured_note([0.5, 0.5], "here", Color::RED),
        ),
    ]) else {
        skip();
        return;
    };
    // The middle of the data is the middle of the plot area, give or take the
    // axis margins.
    assert!(
        coloured_near(&canvas, (SIZE / 2, SIZE / 2), 60, [255, 0, 0]),
        "the note should be near the centre"
    );
}

#[test]
fn a_diverged_solvers_infinities_are_left_out_and_reported() {
    // A curve that ran to a line across the whole plot to nowhere is the visible
    // form of this going wrong; a gap nobody can account for is the silent one.
    let Some(bytes) = faces() else {
        skip();
        return;
    };
    let parsed: Vec<Font<'_>> = bytes.iter().filter_map(|b| Font::parse(b).ok()).collect();
    let mut chain = FontChain::new();
    for font in &parsed {
        chain.push_cut(font.clone(), Role::Text, Cut::REGULAR);
    }
    let content = content![place(Top + Left).body(
        plot().size(Abs::pt(200.0), Abs::pt(200.0)).series(line(&[
            [0.0, 0.0],
            [1.0, f64::INFINITY],
            [2.0, 1.0]
        ])),
    ),];
    let page = Page {
        width: Abs::pt(f64::from(SIZE)),
        height: Abs::pt(f64::from(SIZE)),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle { size: Some(Abs::pt(24.0)), ..TextStyle::default() },
    };
    let out = render(&content, &page, &Fonts { chain: &chain, math: None }, &mut NoAssets);
    let said: String = out.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(said.contains("not finite"), "{said}");

    let _ = (Point::ZERO, Size::new(Abs::ZERO, Abs::ZERO), FsPath::new("."));
}

/// A tick just below zero is labelled `0`, not `-0`.
///
/// Found by looking at a residual plot, whose x axis began at a station
/// numbered minus nothing. Negative zero is a real float and an unreadable
/// label, and it turns up wherever an axis is fitted to data that straddles
/// zero — which for residuals, anomalies and differences is always.
#[test]
fn a_tick_at_zero_is_never_minus_zero() {
    let Some((scene, _)) = draw(content![
        place(Top + Left).at(Abs::pt(20.0), Abs::pt(20.0)).body(
            plot()
                .size(Abs::pt(340.0), Abs::pt(300.0))
                .no_legend()
                .series(curve("r", &[[0.0, 1.0], [1.0, -1.0]])),
        ),
    ]) else {
        skip();
        return;
    };

    let said: Vec<String> =
        scene.nodes().iter().filter_map(|n| n.text.as_ref().map(|r| r.text.clone())).collect();
    assert!(!said.is_empty(), "no tick labels at all, so this asserted nothing");
    for label in &said {
        // Only *minus nothing*. `-0.5` is a perfectly good label and starts the
        // same way, which the first version of this test did not allow for.
        let minus_zero = label
            .strip_prefix(['-', '\u{2212}'])
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c == '0' || c == '.'));
        assert!(!minus_zero, "a tick reads {label:?}, which is minus nothing");
    }
    // And there really is a zero tick, or the check above passed by finding
    // nothing to check. It is written with as many decimals as its neighbours,
    // so `0.0` rather than `0`.
    assert!(
        said.iter().any(|label| label.parse::<f64>() == Ok(0.0)),
        "no zero tick at all, so this asserted nothing: {said:?}"
    );
}

/// Lays a slide out with no font-dependent drawing and returns what was said.
///
/// The diagnostics, not the picture: the two range faults below are about what
/// an author is told, and one of them draws nothing at all.
fn diagnostics_of(content: Content) -> Option<String> {
    let bytes = faces()?;
    let parsed: Vec<Font<'_>> = bytes.iter().filter_map(|b| Font::parse(b).ok()).collect();
    let mut chain = FontChain::new();
    for font in &parsed {
        chain.push_cut(font.clone(), Role::Text, Cut::REGULAR);
    }
    let page = Page {
        width: Abs::pt(f64::from(SIZE)),
        height: Abs::pt(f64::from(SIZE)),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle { size: Some(Abs::pt(24.0)), ..TextStyle::default() },
    };
    let out = render(&content, &page, &Fonts { chain: &chain, math: None }, &mut NoAssets);
    Some(out.diagnostics.items().iter().map(|d| d.message.clone()).collect())
}

#[test]
fn a_depth_axis_runs_downwards_rather_than_erasing_the_plot() {
    // `.y_range(10.0, 0.0)` is how a well log, a seismic section and every
    // other depth plot is drawn. It failed `is_usable`, so `ranges()` returned
    // `None` and nothing was drawn or reported.
    let deep = plot()
        .size(Abs::pt(340.0), Abs::pt(340.0))
        .no_legend()
        .y_range(10.0, 0.0)
        .series(curve("log", &[[0.0, 0.0], [1.0, 10.0]]).colour(Color::RED));
    let Some((_, reversed)) =
        draw(content![place(Top + Left).at(Abs::pt(30.0), Abs::pt(20.0)).body(deep),])
    else {
        skip();
        return;
    };
    assert!(ink(&reversed) > 0, "a reversed axis drew nothing at all");

    // Shallow depths at the top: the point at y = 0 lands in the upper half and
    // the point at y = 10 in the lower one, which is the whole reason for
    // stating the range backwards.
    let upper = (0..SIZE / 2)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| reversed.pixel(x, y).to_rgba8()[..3] == [255, 0, 0])
        .count();
    let lower = (SIZE / 2..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| reversed.pixel(x, y).to_rgba8()[..3] == [255, 0, 0])
        .count();
    assert!(upper > 0 && lower > 0, "the curve should cross the plot: {upper} over {lower}");

    // And the ticks are still there, which they were not while `ticks` refused
    // a negative span.
    let said = diagnostics_of(content![
        place(Top + Left).at(Abs::pt(30.0), Abs::pt(20.0)).body(
            plot()
                .size(Abs::pt(340.0), Abs::pt(340.0))
                .y_range(10.0, 0.0)
                .series(curve("log", &[[0.0, 0.0], [1.0, 10.0]])),
        ),
    ])
    .unwrap_or_default();
    assert!(!said.contains("not finite"), "a reversed range is not a fault: {said}");
}

#[test]
fn a_non_finite_axis_range_is_reported_rather_than_leaving_a_blank_rectangle() {
    // Almost always a bound computed from a series that diverged. Nothing can
    // be drawn, so the only question is whether anybody is told (§34).
    let Some(said) = diagnostics_of(content![
        place(Top + Left).body(
            plot()
                .size(Abs::pt(200.0), Abs::pt(200.0))
                .y_range(0.0, f64::NAN)
                .series(curve("r", &[[0.0, 0.0], [1.0, 1.0]])),
        ),
    ]) else {
        skip();
        return;
    };
    assert!(said.contains("y axis range"), "{said}");
    assert!(said.contains("not finite"), "{said}");
}

#[test]
fn a_plot_whose_every_point_is_not_finite_says_so() {
    // A solver that diverges sends a column of NaNs, and the `skipped` count
    // cannot report it: there is no range to fit, so the drawing loop that
    // counts dropped points never runs and the count stays at zero. The slide
    // then showed a gap where a figure had been placed, with nothing said --
    // which is exactly the outcome §34 exists to prevent.
    let Some(said) = diagnostics_of(content![place(Top + Left).body(
        plot().size(Abs::pt(200.0), Abs::pt(200.0)).series(curve(
            "misfit",
            &[[f64::NAN, 1.0], [2.0, f64::INFINITY], [f64::NAN, f64::NAN]],
        )),
    ),]) else {
        skip();
        return;
    };
    assert!(said.contains("every point in a plot was not finite"), "{said}");
}

#[test]
fn a_line_broken_on_purpose_is_not_reported_and_still_breaks() {
    // Segments drawn as one series, each ended by a NaN: a planned station
    // joined to where it was delivered, three thousand times. Each NaN is a
    // break the deck asked for, and reporting it as a diverged solver would
    // put a warning on every build of a deck with nothing wrong in it.
    let segments = [
        [0.0, 0.0],
        [1.0, 1.0],
        [f64::NAN, f64::NAN],
        [2.0, 0.0],
        [3.0, 1.0],
        [f64::NAN, f64::NAN],
    ];
    let Some(quiet) = diagnostics_of(content![
        place(Top + Left)
            .body(plot().size(Abs::pt(200.0), Abs::pt(200.0)).series(line(&segments).gaps()),),
    ]) else {
        skip();
        return;
    };
    assert!(!quiet.contains("not finite"), "a break asked for was reported: {quiet}");
    // The same series without `gaps` is still reported: a NaN nobody asked
    // for is a solver that diverged.
    let said = diagnostics_of(content![
        place(Top + Left)
            .body(plot().size(Abs::pt(200.0), Abs::pt(200.0)).series(line(&segments)),),
    ])
    .unwrap_or_default();
    assert!(said.contains("2 point(s) in a plot were not finite"), "{said}");
}

#[test]
fn a_plot_with_no_points_at_all_is_not_complained_about() {
    // The other half. A plot of nothing is a plot of nothing rather than a
    // mistake -- a deck places one before its solver has said anything, and it
    // must not report that as a fault on every slide it is on.
    let Some(said) = diagnostics_of(content![
        place(Top + Left).body(plot().size(Abs::pt(200.0), Abs::pt(200.0)))
    ]) else {
        skip();
        return;
    };
    assert!(!said.contains("not finite"), "{said}");
}

#[test]
fn a_plot_with_no_room_to_draw_in_says_so() {
    // Two ways to arrive here and both were silent: a size that came out
    // negative, and margins -- the y tick labels, a rotated axis title -- that
    // came to more than the plot was given.
    for (width, height) in [(Abs::pt(-100.0), Abs::pt(100.0)), (Abs::pt(4.0), Abs::pt(4.0))] {
        let Some(said) = diagnostics_of(content![
            place(Top + Left)
                .body(plot().size(width, height).series(curve("r", &[[0.0, 0.0], [1.0, 1.0]]))),
        ]) else {
            skip();
            return;
        };
        assert!(
            said.contains("no room to draw in"),
            "nothing said about a {width:?} by {height:?} plot: {said}"
        );
    }
}

/// Every red pixel on the canvas, as `(x, y)`.
fn red_pixels(canvas: &Canvas) -> Vec<(u32, u32)> {
    (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
            r > 150 && g < 80 && b < 80
        })
        .collect()
}

#[test]
fn data_past_a_stated_range_stays_inside_the_axes() {
    // A stated range is a promise about the axes, and nothing made the data
    // keep it: a point outside maps outside the plot area and was stroked where
    // it landed. A solver that overshoots to five on an axis that stops at one
    // drew its curve four plot-heights up the slide, through the title.
    //
    // The plot is in the lower half of the page, so "above the axes" is a
    // region with nothing else in it.
    let overshoot = [[0.0, 0.2], [1.0, 5.0], [2.0, 0.4]];
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::pt(200.0)).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(200.0))
                .y_range(0.0, 1.0)
                .no_legend()
                .series(line(&overshoot).colour(Color::RED).width(Abs::pt(4.0))),
        ),
    ]) else {
        skip();
        return;
    };

    let red = red_pixels(&canvas);
    assert!(!red.is_empty(), "the part of the curve that is in range is still drawn");
    let highest = red.iter().map(|(_, y)| *y).min().expect("some red");
    // The area's top is the plot's own top, at 200; a 4pt line reaches two
    // above a point sitting exactly on it.
    assert!(highest >= 196, "the curve left its axes: red at y={highest}");
}

#[test]
fn a_marker_whose_point_is_off_the_axes_is_not_drawn() {
    // Not drawn in part at the edge, either: a marker says "a value, here",
    // and half a dot on the frame says it of a place the value is not.
    let Some((_, canvas)) = draw(content![
        place(Top + Left).at(Abs::ZERO, Abs::pt(200.0)).body(
            plot().size(Abs::pt(400.0), Abs::pt(200.0)).y_range(0.0, 1.0).no_legend().series(
                scatter("s", &[[0.0, 0.5], [1.0, 1.02], [2.0, 0.5]])
                    .colour(Color::RED)
                    .marker_size(Abs::pt(16.0)),
            ),
        ),
    ]) else {
        skip();
        return;
    };

    let red = red_pixels(&canvas);
    assert!(!red.is_empty(), "the two points in range are drawn");
    // The middle point is a fiftieth of the range above the top: its centre is
    // about three points over, so most of a 16pt dot would be inside the area
    // if it were drawn and clipped. Nothing red is anywhere near the top.
    let highest = red.iter().map(|(_, y)| *y).min().expect("some red");
    assert!(highest > 230, "a marker was drawn for a point off the axes: red at y={highest}");
}

#[test]
fn a_point_on_the_edge_of_a_stated_range_is_drawn_whole() {
    // The other side of the same rule. Confining a series must not shave the
    // ones that kept the promise: a curve from nought on an axis from nought
    // sits exactly on the frame, and a clip at the frame itself would take
    // half its line. Stating the range the data already has must change
    // nothing.
    let points = [[0.0, 0.0], [1.0, 0.0], [2.0, 1.0]];
    let with = |stated: bool| {
        let plot = plot().size(Abs::pt(400.0), Abs::pt(300.0)).no_legend();
        let plot = if stated { plot.x_range(0.0, 2.0).y_range(0.0, 1.0) } else { plot };
        draw(content![
            place(Top + Left)
                .body(plot.series(curve("c", &points).colour(Color::RED).width(Abs::pt(6.0))),),
        ])
    };
    let (Some((_, fitted)), Some((_, stated))) = (with(false), with(true)) else {
        skip();
        return;
    };
    assert_eq!(
        red_pixels(&fitted),
        red_pixels(&stated),
        "stating the range the data already had moved the curve's ink"
    );
}

#[test]
fn ticks_on_a_very_small_axis_are_told_apart() {
    // Farads, tesla: data whose whole range is far below one. Every tick
    // rounded to zero, so the axis had one label, repeated, and it read
    // `0.0000000000`. They are different values and are written as such.
    let Some((scene, _)) = draw(content![
        place(Top + Left).body(
            plot()
                .size(Abs::pt(400.0), Abs::pt(300.0))
                .no_legend()
                .series(line(&[[0.0, 1e-12], [1.0, 5e-12]])),
        ),
    ]) else {
        skip();
        return;
    };

    let said: Vec<String> = scene
        .nodes()
        .iter()
        .filter_map(|node| node.text.as_ref())
        .map(|t| t.text.clone())
        .collect();
    // Each is a power of ten, so an equation rather than a word: five of them,
    // of at least the four characters in `10` and its exponent.
    let set = scene.nodes().iter().filter(|node| matches!(&node.kind, stage_scene::NodeKind::Shape(shape) if shape.glyph.is_some())).count();
    let words: usize = said.iter().map(|label| label.chars().count()).sum();
    assert!(set >= words + 5 * 5, "{set} glyphs, {words} of them in {said:?}");
    assert!(!said.iter().any(|label| label.starts_with("0.00000")), "{said:?}");
}
