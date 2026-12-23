//! What a plot can be told, and what looking into one does.
//!
//! `plotting.rs` checks that a plot is structure and that data lands where the
//! axes say. This checks the rest of what an author can ask of one — a key that
//! shows what its series draws, labels that are content, scales, ticks, line
//! styles, uncertainty, reference lines — and the thing that makes a plot more
//! than a figure: drawn again over a narrower range it is the *same plot*,
//! with round ticks, its axes where they were, and nothing magnified.
//!
//! On what the scene contains wherever that settles it, because "the key is a
//! dot and not a line" is a statement about shapes, and a pixel count can be
//! satisfied by the wrong shape.

use stage_core::{Abs, Color, Point, Rect, Transform};
use stage_deck::prelude::*;
use stage_doc::plot::View;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, MathFont, NoAssets, PlotSlot, render, replot};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{NodeKind, Plotted, Scene, Shape};
use stage_text::{Cut, Font, FontChain, MathTable, Role};

const SIZE: u32 = 400;

/// The system's Arial, or `None` where there is not one.
fn text_face() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

/// The mathematics font, which travels with this project.
fn math_face() -> Option<Vec<u8>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    std::fs::read(path).ok()
}

fn page() -> Page {
    Page {
        width: Abs::pt(f64::from(SIZE)),
        height: Abs::pt(f64::from(SIZE)),
        fill: Some(Color::BLACK),
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(24.0)),
            ..TextStyle::default()
        },
    }
}

/// A slide laid out, and what it takes to draw one of its plots again.
struct Laid {
    scene: Scene,
    plots: Vec<PlotSlot>,
    said: String,
}

/// Lays a slide out and hands it, with the fonts still alive, to `then`.
///
/// A closure rather than a return value because drawing a plot again needs the
/// fonts, and a parsed font borrows the bytes it was parsed from.
fn with<R>(content: Content, then: impl FnOnce(&mut Laid, &Fonts<'_>) -> R) -> Option<R> {
    let text_bytes = text_face()?;
    let text_font = Font::parse(&text_bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(text_font, Role::Text, Cut::REGULAR);

    // The mathematics font is this repository's own, so its absence is a fault
    // rather than a reason to stand down; only Arial is the machine's.
    let math_bytes = math_face().expect("the bundled mathematics font");
    let math_font = Font::parse(&math_bytes).expect("it parses");
    let table = MathTable::parse(math_font.directory()).expect("it has a MATH table");
    let math = MathFont { font: &math_font, table: &table };
    let fonts = Fonts { chain: &chain, math: Some(&math) };

    let out = render(&content, &page(), &fonts, &mut NoAssets);
    let said = out.diagnostics.items().iter().map(|d| d.message.clone()).collect::<Vec<_>>();
    let mut laid =
        Laid { scene: out.slides.into_iter().next()?, plots: out.plots, said: said.join("\n") };
    Some(then(&mut laid, &fonts))
}

/// Lays out one plot at the page's corner.
fn laid(plot: PlotBuilder) -> Option<Laid> {
    with(content![place(Top + Left).body(plot)], |laid, _| Laid {
        scene: laid.scene.clone(),
        plots: laid.plots.clone(),
        said: laid.said.clone(),
    })
}

fn skip() {
    stage_testkit::skip("no Arial on this machine");
}

fn paint(scene: &Scene) -> Canvas {
    let mut canvas = Canvas::filled(SIZE, SIZE, Color::BLACK);
    scene_render::render(scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    canvas
}

/// Writes a picture to the temporary directory when `DUMP` is set, because a
/// plot is a thing to look at and an assertion about one is easier to believe
/// having seen it.
fn dump(name: &str, canvas: &Canvas) {
    if std::env::var("DUMP").is_err() {
        return;
    }
    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png =
        stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).expect("encode");
    std::fs::write(std::env::temp_dir().join(format!("plot-{name}.png")), png).expect("write");
}

/// Every shape in a scene.
fn shapes(scene: &Scene) -> Vec<&Shape> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Shape(shape) => Some(shape),
            _ => None,
        })
        .collect()
}

/// Shapes filled in a colour, and shapes stroked in it.
fn in_colour(scene: &Scene, colour: Color) -> (Vec<&Shape>, Vec<&Shape>) {
    let all = shapes(scene);
    let filled =
        all.iter().copied().filter(|s| s.fill.is_some_and(|p| p.color == colour)).collect();
    let stroked = all
        .iter()
        .copied()
        .filter(|s| s.stroke.as_ref().is_some_and(|st| st.paint.color == colour))
        .collect();
    (filled, stroked)
}

/// What a scene says in words: every run of text, in order.
fn words(scene: &Scene) -> Vec<String> {
    scene.nodes().iter().filter_map(|n| n.text.as_ref().map(|run| run.text.clone())).collect()
}

/// The one plot on a slide, as layout recorded drawing it.
fn drawn(scene: &Scene) -> Plotted {
    **scene
        .nodes()
        .iter()
        .find_map(|node| node.plot.as_ref())
        .expect("a plot was laid out, so a node says it is one")
}

/// Pixels of roughly a colour inside a rectangle of the canvas.
fn count_in(canvas: &Canvas, within: Rect, want: [u8; 3]) -> usize {
    let clamp = |v: Abs| v.to_pt().clamp(0.0, f64::from(SIZE) - 1.0) as u32;
    let mut found = 0;
    for y in clamp(within.min.y)..=clamp(within.max.y) {
        for x in clamp(within.min.x)..=clamp(within.max.x) {
            let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
            if r.abs_diff(want[0]) < 70 && g.abs_diff(want[1]) < 70 && b.abs_diff(want[2]) < 70 {
                found += 1;
            }
        }
    }
    found
}

fn a_plot() -> PlotBuilder {
    plot().size(Abs::pt(380.0), Abs::pt(360.0))
}

const RISING: [[f64; 2]; 3] = [[0.0, 0.0], [5.0, 5.0], [10.0, 10.0]];

// --- the key ------------------------------------------------------------------

#[test]
fn a_key_is_drawn_only_when_it_is_asked_for() {
    // A named series is not a request for one: a name is also what a live
    // update and a reader of the source know the curve by.
    let series = || curve("observed", &RISING).colour(Color::RED);
    let (Some(without), Some(with)) =
        (laid(a_plot().series(series())), laid(a_plot().series(series()).legend()))
    else {
        skip();
        return;
    };
    assert!(!words(&without.scene).iter().any(|w| w == "observed"), "{:?}", words(&without.scene));
    assert!(words(&with.scene).iter().any(|w| w == "observed"), "{:?}", words(&with.scene));
    // The curve, and then the curve and a length of it in the key.
    assert_eq!(in_colour(&without.scene, Color::RED).1.len(), 1);
    assert_eq!(in_colour(&with.scene, Color::RED).1.len(), 2);
}

#[test]
fn a_scatters_key_is_its_marker_and_never_a_line() {
    // The defect this was written for: a scatter drawn as dots and keyed by a
    // stroke, which says the points are joined when nobody joined them.
    let Some(laid) =
        laid(a_plot().series(scatter("readings", &RISING).colour(Color::RED)).legend())
    else {
        skip();
        return;
    };
    let (filled, stroked) = in_colour(&laid.scene, Color::RED);
    assert!(stroked.is_empty(), "something red is stroked, and a scatter has no line");
    assert_eq!(filled.len(), 4, "three points, and one dot in the key");
}

#[test]
fn a_line_with_markers_is_keyed_by_both() {
    let Some(laid) = laid(
        a_plot().series(curve("fit", &RISING).colour(Color::RED).marker(Marker::Square)).legend(),
    ) else {
        skip();
        return;
    };
    let (filled, stroked) = in_colour(&laid.scene, Color::RED);
    assert_eq!(stroked.len(), 2, "the line, and a length of it in the key");
    assert_eq!(filled.len(), 4, "three squares, and one in the key");
}

#[test]
fn a_key_goes_where_it_is_put() {
    let keyed = |at: Option<stage_doc::Align>, outside: bool| {
        let plot = a_plot().series(curve("observed", &RISING).colour(Color::RED));
        let plot = match at {
            Some(at) => plot.legend_at(at),
            None => plot.legend(),
        };
        laid(if outside { plot.legend_outside() } else { plot })
    };
    let (Some(top_right), Some(bottom_left), Some(beside)) =
        (keyed(None, false), keyed(Some(Bottom + Left), false), keyed(None, true))
    else {
        skip();
        return;
    };
    // The key's own stroke is the shorter of the two red ones.
    let key_of = |scene: &Scene| -> Rect {
        let (_, stroked) = in_colour(scene, Color::RED);
        stroked
            .iter()
            .map(|shape| shape.path.control_bounds())
            .min_by(|a, b| a.width().partial_cmp(&b.width()).expect("comparable"))
            .expect("a sample")
    };
    let area = drawn(&top_right.scene).area;
    let middle = area.center();

    let key = key_of(&top_right.scene);
    assert!(key.min.x > middle.x && key.max.y < middle.y, "top right by default: {key:?}");
    let key = key_of(&bottom_left.scene);
    assert!(key.max.x < middle.x && key.min.y > middle.y, "bottom left when asked: {key:?}");

    // Beside the data it costs the data some width, and covers none of it.
    let narrowed = drawn(&beside.scene).area;
    assert!(narrowed.width() < area.width(), "{narrowed:?} against {area:?}");
    let key = key_of(&beside.scene);
    assert!(key.min.x > narrowed.max.x, "the key is outside the plotting area: {key:?}");
}

// --- labels are content -------------------------------------------------------

#[test]
fn a_label_can_be_an_equation() {
    // "How do I label a curve with an equation?" With the call that writes one
    // anywhere else on a slide.
    // Lettered at the size of the prose, so that the fraction is big enough
    // to count the pixels of.
    let Some(laid) = laid(
        a_plot()
            .text_size(em(1.0))
            .x_label(text("offset, ") + math("x"))
            .series(curve(math("e^(-x/tau)"), &RISING).colour(Color::RED))
            .note([5.0, 5.0], math("1/e"))
            .legend(),
    ) else {
        skip();
        return;
    };
    assert!(laid.said.is_empty(), "the equations set without complaint: {}", laid.said);
    // The fraction is a fraction: a rule between a numerator and a
    // denominator, which no string of characters would have drawn.
    let said = words(&laid.scene).join(" ");
    assert!(said.contains("offset"), "the words beside the equation are still there: {said}");
    assert!(!said.contains('$'), "{said}");

    // And it is drawn in the plot's ink, at the plot's size, where the note
    // was put: the middle of the data is the middle of the area.
    let area = drawn(&laid.scene).area;
    let canvas = paint(&laid.scene);
    dump("equation", &canvas);
    let near = Rect::from_corners(
        Point::new(area.center().x, area.center().y - Abs::pt(24.0)),
        Point::new(area.center().x + Abs::pt(30.0), area.center().y + Abs::pt(24.0)),
    );
    // Anything lit and not red, since thin strokes at this size are mostly
    // grey once they are anti-aliased.
    let lit = |within: Rect| {
        let clamp = |v: Abs| v.to_pt().clamp(0.0, f64::from(SIZE) - 1.0) as u32;
        let mut found = 0;
        for y in clamp(within.min.y)..=clamp(within.max.y) {
            for x in clamp(within.min.x)..=clamp(within.max.x) {
                let [r, g, b, _] = canvas.pixel(x, y).to_rgba8();
                if r.min(g).min(b) > 60 {
                    found += 1;
                }
            }
        }
        found
    };
    let ink = lit(near);
    assert!(ink > 40, "the note is beside its point: {ink} pixels of it");
    // A fraction is taller than a line of text, and is centred on its point
    // rather than hung from it: there is as much of it above as below.
    let half = |from: f64, to: f64| {
        lit(Rect::from_corners(
            Point::new(near.min.x, area.center().y + Abs::pt(from)),
            Point::new(near.max.x, area.center().y + Abs::pt(to)),
        ))
    };
    let (above, below) = (half(-24.0, -1.0), half(1.0, 24.0));
    assert!(above > 10 && below > 10, "{above} above the point and {below} below it");
}

#[test]
fn a_string_with_dollar_signs_is_drawn_as_it_was_written() {
    // No second notation for mathematics hides in a string.
    let Some(laid) = laid(a_plot().series(line(&RISING)).note([5.0, 5.0], "$1/e$")) else {
        skip();
        return;
    };
    assert!(words(&laid.scene).iter().any(|w| w == "$1/e$"), "{:?}", words(&laid.scene));
}

#[test]
fn a_title_takes_room_from_the_data_and_sits_over_it() {
    let (Some(plain), Some(titled)) = (
        laid(a_plot().series(line(&RISING))),
        laid(a_plot().series(line(&RISING)).title("Convergence")),
    ) else {
        skip();
        return;
    };
    let (before, after) = (drawn(&plain.scene).area, drawn(&titled.scene).area);
    assert!(after.min.y > before.min.y, "the area did not make room: {after:?}");
    assert_eq!(after.max.y, before.max.y, "and gave it up from the top only");
    assert!(words(&titled.scene).iter().any(|w| w == "Convergence"));
}

// --- scales and ticks ---------------------------------------------------------

#[test]
fn a_logarithmic_axis_is_ruled_by_decades() {
    let spectrum: Vec<[f64; 2]> =
        (0..=30).map(|n| 10f64.powf(f64::from(n) / 10.0)).map(|f| [f, 1.0 / f]).collect();
    let Some(laid) = laid(a_plot().x_log().y_log().series(line(&spectrum))) else {
        skip();
        return;
    };
    let said = words(&laid.scene);
    for decade in ["1", "10", "100", "1000", "0.001", "0.01", "0.1"] {
        assert!(said.iter().any(|w| w == decade), "no tick reads {decade}: {said:?}");
    }
    // A power law is a straight line on it: the middle point of the series is
    // in the middle of the area, which on an even axis it is nowhere near.
    let seen = drawn(&laid.scene);
    assert_eq!(seen.log, (true, true));
    assert_eq!(seen.x, (1.0, 1000.0));
}

#[test]
fn what_a_logarithmic_axis_cannot_place_is_left_out_and_said() {
    let Some(laid) = laid(a_plot().y_log().series(line(&[[0.0, 1.0], [1.0, 0.0], [2.0, 100.0]])))
    else {
        skip();
        return;
    };
    assert!(laid.said.contains("logarithmic axis"), "{}", laid.said);
    assert_eq!(drawn(&laid.scene).y, (1.0, 100.0), "and the axis is fitted to what it can show");
}

#[test]
fn ticks_an_author_placed_read_what_they_were_told_to() {
    let Some(laid) = laid(
        a_plot()
            .x_range(0.0, 2.0)
            .x_ticks_at([(0.0, "none"), (1.0, "half"), (2.0, "all")])
            .y_tick_every(2.5)
            .y_unit("%")
            .series(line(&RISING)),
    ) else {
        skip();
        return;
    };
    let said = words(&laid.scene);
    for label in ["none", "half", "all", "0.0%", "2.5%", "10.0%"] {
        assert!(said.iter().any(|w| w == label), "no tick reads {label:?}: {said:?}");
    }
}

#[test]
fn an_axis_that_is_hidden_draws_no_rule_and_no_numbers() {
    let (Some(shown), Some(hidden)) = (
        laid(a_plot().series(line(&RISING))),
        laid(a_plot().hide_x_axis().hide_y_axis().series(line(&RISING))),
    ) else {
        skip();
        return;
    };
    assert!(!words(&shown.scene).is_empty());
    assert!(words(&hidden.scene).is_empty(), "{:?}", words(&hidden.scene));
    // And the data has the room the numbers would have taken.
    assert!(drawn(&hidden.scene).area.width() > drawn(&shown.scene).area.width());
}

#[test]
fn a_frame_rules_all_four_sides() {
    let (Some(open), Some(framed)) =
        (laid(a_plot().series(line(&RISING))), laid(a_plot().framed().series(line(&RISING))))
    else {
        skip();
        return;
    };
    // The top right corner of the area has ink only when there is a frame.
    let corner = |laid: &Laid| {
        let area = drawn(&laid.scene).area;
        let at = Point::new(area.max.x - Abs::pt(40.0), area.min.y);
        let around = Rect::from_corners(
            Point::new(at.x - Abs::pt(3.0), at.y - Abs::pt(3.0)),
            Point::new(at.x + Abs::pt(3.0), at.y + Abs::pt(3.0)),
        );
        count_in(&paint(&laid.scene), around, [255, 255, 255])
    };
    assert_eq!(corner(&open), 0, "two axes leave the top open");
    assert!(corner(&framed) > 0, "a frame closes it");
}

// --- how a series is drawn ----------------------------------------------------

#[test]
fn a_dashed_line_is_many_short_ones() {
    let subpaths = |dash: Dash| {
        let laid = laid(a_plot().series(line(&RISING).colour(Color::RED).dash(dash)))?;
        let (_, stroked) = in_colour(&laid.scene, Color::RED);
        Some(stroked[0].path.flatten(Transform::IDENTITY, 0.1).len())
    };
    let (Some(solid), Some(dashed), Some(dotted)) =
        (subpaths(Dash::Solid), subpaths(Dash::Dashed), subpaths(Dash::Dotted))
    else {
        skip();
        return;
    };
    assert_eq!(solid, 1);
    assert!(dashed > 10, "{dashed} dashes along a diagonal of the plot");
    assert!(dotted > dashed, "and dots are closer together: {dotted} against {dashed}");
}

#[test]
fn every_marker_draws_something_at_its_point() {
    for marker in [
        Marker::Dot,
        Marker::Ring,
        Marker::Square,
        Marker::Diamond,
        Marker::Triangle,
        Marker::Cross,
        Marker::Plus,
    ] {
        let Some(laid) = laid(
            a_plot().x_range(0.0, 10.0).y_range(0.0, 10.0).series(
                scatter("s", &[[5.0, 5.0]])
                    .colour(Color::RED)
                    .marker(marker)
                    .marker_size(Abs::pt(14.0)),
            ),
        ) else {
            skip();
            return;
        };
        let centre = drawn(&laid.scene).area.center();
        let around = Rect::from_corners(
            Point::new(centre.x - Abs::pt(12.0), centre.y - Abs::pt(12.0)),
            Point::new(centre.x + Abs::pt(12.0), centre.y + Abs::pt(12.0)),
        );
        let ink = count_in(&paint(&laid.scene), around, [255, 0, 0]);
        assert!(ink > 15, "{marker:?} drew {ink} pixels at its point");
    }
}

#[test]
fn a_scatter_of_crosses_is_stroked_in_proportion_to_its_size() {
    // A scatter has no line, and its crosses took their strokes from the line
    // width it does not have: a point wide, a hairline at any size. Now they
    // are stroked as a ring is, so a larger cross carries more ink, about in
    // proportion to its area.
    let ink_of = |size: f64| {
        let laid = laid(
            a_plot().x_range(0.0, 10.0).y_range(0.0, 10.0).series(
                scatter("s", &[[5.0, 5.0]])
                    .colour(Color::RED)
                    .marker(Marker::Cross)
                    .marker_size(Abs::pt(size)),
            ),
        )?;
        let centre = drawn(&laid.scene).area.center();
        let around = Rect::from_corners(
            Point::new(centre.x - Abs::pt(20.0), centre.y - Abs::pt(20.0)),
            Point::new(centre.x + Abs::pt(20.0), centre.y + Abs::pt(20.0)),
        );
        Some(count_in(&paint(&laid.scene), around, [255, 0, 0]))
    };
    let (Some(small), Some(large)) = (ink_of(8.0), ink_of(24.0)) else {
        skip();
        return;
    };
    assert!(large > small * 5, "three times the size, {large} pixels against {small}");
}

#[test]
fn an_uncertainty_is_a_whisker_or_a_band() {
    let points = [[2.0, 5.0], [5.0, 5.0], [8.0, 5.0]];
    let with = |series: SeriesBuilder| {
        laid(a_plot().x_range(0.0, 10.0).y_range(0.0, 10.0).series(series.colour(Color::RED)))
    };
    let (Some(bare), Some(barred), Some(banded)) = (
        with(scatter("s", &points)),
        with(scatter("s", &points).error(&[2.0])),
        with(line(&points).band(&[2.0])),
    ) else {
        skip();
        return;
    };
    // A whisker reaches two units either side of its point, which on this
    // plot is a fifth of the area's height.
    let reach = |laid: &Laid| {
        let (_, stroked) = in_colour(&laid.scene, Color::RED);
        stroked.iter().map(|s| s.path.control_bounds().height()).fold(Abs::ZERO, Abs::max)
    };
    assert_eq!(reach(&bare), Abs::ZERO, "a scatter alone strokes nothing");
    let area = drawn(&barred.scene).area;
    assert!((reach(&barred) - area.height() * 0.4).to_pt().abs() < 0.5, "{:?}", reach(&barred));

    // A band is one filled shape the same height, mostly transparent.
    let band = shapes(&banded.scene)
        .into_iter()
        .find(|s| s.fill.is_some_and(|p| p.color.a < 0.5 && p.color.r > 0.9))
        .expect("a translucent red fill");
    assert!((band.path.control_bounds().height() - area.height() * 0.4).to_pt().abs() < 0.5);
}

#[test]
fn a_fill_runs_from_the_curve_to_its_level() {
    let Some(laid) = laid(
        a_plot()
            .x_range(0.0, 10.0)
            .y_range(0.0, 10.0)
            .series(line(&[[0.0, 4.0], [10.0, 8.0]]).colour(Color::RED).fill_to(0.0)),
    ) else {
        skip();
        return;
    };
    let area = drawn(&laid.scene).area;
    let fill = shapes(&laid.scene)
        .into_iter()
        .find(|s| s.fill.is_some_and(|p| p.color.a < 0.5 && p.color.r > 0.9))
        .expect("a translucent red fill");
    let bounds = fill.path.control_bounds();
    assert!((bounds.max.y - area.max.y).to_pt().abs() < 1e-6, "down to nought: {bounds:?}");
    assert!((bounds.height() - area.height() * 0.8).to_pt().abs() < 1e-6, "up to eight");
}

// --- reference lines ----------------------------------------------------------

#[test]
fn a_reference_line_crosses_the_whole_plot_at_its_value() {
    let Some(laid) = laid(
        a_plot()
            .x_range(0.0, 10.0)
            .y_range(0.0, 10.0)
            .series(line(&RISING))
            .guide(yline(2.5).colour(Color::RED).label("floor"))
            .guide(xspan(4.0, 6.0).colour(Color::BLUE))
            .guide(yline(40.0).colour(Color::GREEN)),
    ) else {
        skip();
        return;
    };
    let area = drawn(&laid.scene).area;
    let (_, stroked) = in_colour(&laid.scene, Color::RED);
    let line = stroked[0].path.control_bounds();
    assert_eq!((line.min.x, line.max.x), (area.min.x, area.max.x), "edge to edge");
    assert!((line.min.y - (area.max.y - area.height() * 0.25)).to_pt().abs() < 1e-6);
    assert!(words(&laid.scene).iter().any(|w| w == "floor"));

    let (filled, _) = in_colour(&laid.scene, Color::BLUE);
    let span = filled[0].path.control_bounds();
    assert!((span.width() - area.width() * 0.2).to_pt().abs() < 1e-6, "from four to six");
    assert_eq!((span.min.y, span.max.y), (area.min.y, area.max.y), "top to bottom");

    // And one that is off the axes is not drawn across the slide looking for
    // them.
    assert!(in_colour(&laid.scene, Color::GREEN).1.is_empty());
}

// --- looking into one ---------------------------------------------------------

/// A plot with enough on it to tell what a view does to each part.
fn a_decay() -> PlotBuilder {
    let curve_points: Vec<[f64; 2]> =
        (0..=60).map(|n| f64::from(n) / 10.0).map(|x| [x, (-x / 2.4_f64).exp()]).collect();
    let sampled: Vec<[f64; 2]> = curve_points.iter().copied().step_by(10).collect();
    a_plot()
        .name("decay")
        .x_range(0.0, 6.0)
        .y_range(0.0, 1.0)
        .grid()
        .legend()
        .series(curve("modelled", &curve_points).colour(Color::RED).width(Abs::pt(3.0)))
        .series(scatter("observed", &sampled).colour(Color::GREEN).marker_size(Abs::pt(10.0)))
}

#[test]
fn a_plot_says_what_it_is_showing_and_where() {
    // What the runtime turns a wheel notch into ranges with. Written by layout
    // every time it draws one, so it is never a description of an earlier
    // drawing.
    let Some(laid) = laid(a_decay()) else {
        skip();
        return;
    };
    let seen = drawn(&laid.scene);
    assert_eq!((seen.x, seen.y), ((0.0, 6.0), (0.0, 1.0)));
    assert_eq!(seen.home, ((0.0, 6.0), (0.0, 1.0)));
    assert!(seen.is_drawn() && !seen.fixed);
    assert!(seen.frame.width() > seen.area.width(), "the frame holds the numbers too");
    // And a named plot is a named object like any other.
    let name = stage_core::Name::new("decay").expect("a name");
    assert_eq!(laid.scene.find(&name), Some(laid.plots[0].node));
}

#[test]
fn a_plot_with_nothing_to_draw_is_still_a_plot() {
    // A step that names one before its solver has spoken is not naming
    // something that is not a plot.
    let Some(laid) = laid(a_plot().name("waiting")) else {
        skip();
        return;
    };
    let seen = drawn(&laid.scene);
    assert!(!seen.is_drawn());
    assert_eq!(laid.plots.len(), 1);
}

#[test]
fn a_scale_bar_is_a_round_length_chosen_again_for_every_view() {
    // A map in kilometres: ten across shows a 2 km bar (a fifth is two), and
    // the same map looked into, two and a half across, a 500 m one. The bar is
    // measured on the view being drawn, so a zoom never leaves one that lies.
    let map = || {
        a_plot()
            .x_range(0.0, 10.0)
            .y_range(0.0, 10.0)
            .series(curve("r", &RISING))
            .scale_bar(1000.0)
            .hide_x_numbers()
    };
    let said = with(content![place(Top + Left).body(map())], |laid, fonts| {
        let whole = words(&laid.scene).join(" ");
        let slot = laid.plots[0].clone();
        let view = View { x: Some((2.0, 4.5)), y: Some((2.0, 4.5)) };
        let stats = replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
        (whole, words(&laid.scene).join(" "), stats.scale_bar)
    });
    let Some((whole, close, close_bar)) = said else {
        skip();
        return;
    };
    assert!(whole.contains("2 km"), "{whole}");
    assert!(close.contains("500 m"), "{close}");
    assert_eq!(close_bar, Some(500.0));
}

#[test]
fn a_scale_bar_sits_on_a_translucent_backing_round_its_bar_and_words() {
    // White over a bright map reads poorly, so the bar and its label share one
    // dark, see-through backing, drawn before them and covering both.
    let Some(laid) = laid(
        a_plot()
            .x_range(0.0, 10.0)
            .y_range(0.0, 10.0)
            .series(curve("r", &RISING))
            .scale_bar(1000.0)
            .hide_x_numbers(),
    ) else {
        skip();
        return;
    };
    let scene = &laid.scene;
    let nodes = scene.nodes();
    let backing = nodes
        .iter()
        .position(|n| match &n.kind {
            NodeKind::Shape(s) => s.fill.is_some_and(|p| p.color.a < 1.0 && p.color.a > 0.3),
            _ => false,
        })
        .expect("a translucent backing is drawn");
    let label = nodes
        .iter()
        .position(|n| n.text.as_ref().is_some_and(|run| run.text == "2 km"))
        .expect("the bar is labelled");
    assert!(backing < label, "the backing is drawn before the words, so under them");
    let under = scene.world_bounds(nodes[backing].id);
    let words = scene.world_bounds(nodes[label].id);
    assert!(
        under.contains(words.min) && under.contains(words.max),
        "the backing {under:?} covers the label {words:?}"
    );
    // and the bar, a straight line whose two ends it must hold: the first
    // stroked shape after the backing is its halo
    let bar = nodes[backing + 1..]
        .iter()
        .find(|n| matches!(&n.kind, NodeKind::Shape(s) if s.stroke.is_some()))
        .expect("the bar follows its backing");
    let NodeKind::Shape(line) = &bar.kind else { unreachable!() };
    let to_world = scene.world_transform(bar.id);
    for &end in line.path.points() {
        let end = to_world.apply(end);
        assert!(under.contains(end), "the backing {under:?} covers the bar's end {end:?}");
    }
}

#[test]
fn a_scale_bar_backing_contrasts_with_the_ink() {
    // Dark ink over a dark backing was unreadable: the backing is light under
    // dark ink and dark under light, and the words are in the ink either way.
    for (ink, light_backing) in [(Color::rgb(20, 44, 61), true), (Color::WHITE, false)] {
        let Some(laid) = laid(
            a_plot()
                .x_range(0.0, 10.0)
                .y_range(0.0, 10.0)
                .ink(ink)
                .series(curve("r", &RISING))
                .scale_bar(1000.0)
                .hide_x_numbers(),
        ) else {
            skip();
            return;
        };
        let backing = laid
            .scene
            .nodes()
            .iter()
            .find_map(|n| match &n.kind {
                NodeKind::Shape(s) => {
                    s.fill.filter(|p| p.color.a < 1.0 && p.color.a > 0.3).map(|p| p.color)
                }
                _ => None,
            })
            .expect("a translucent backing is drawn");
        let light = backing.r + backing.g + backing.b > 1.5;
        assert_eq!(light, light_backing, "ink {ink:?}: backing {backing:?}");
    }
}

#[test]
fn a_scale_bar_can_sit_in_the_lower_right_corner() {
    // A map whose lower left holds something else puts its bar on the right:
    // the same bar, its words as far right of the plot's middle as the usual
    // ones are left of it, and as low.
    let map = |right: bool| {
        let plot = a_plot()
            .x_range(0.0, 10.0)
            .y_range(0.0, 10.0)
            .series(curve("r", &RISING))
            .scale_bar(1000.0)
            .hide_x_numbers();
        if right { plot.scale_bar_right() } else { plot }
    };
    let label = |right: bool| {
        let laid = laid(map(right))?;
        let node = laid
            .scene
            .nodes()
            .iter()
            .find(|n| n.text.as_ref().is_some_and(|run| run.text == "2 km"))
            .map(|n| n.id)?;
        Some(laid.scene.world_bounds(node))
    };
    let (Some(left), Some(right)) = (label(false), label(true)) else {
        skip();
        return;
    };
    assert!(
        right.min.x > left.max.x,
        "the right bar's words {right:?} are right of the usual ones {left:?}"
    );
    assert!(
        (right.min.y - left.min.y).abs() < Abs::pt(1e-6),
        "and as low: {right:?} against {left:?}"
    );
}

#[test]
fn a_plot_without_a_scale_bar_draws_none() {
    let Some(laid) =
        laid(a_plot().x_range(0.0, 10.0).y_range(0.0, 10.0).series(curve("r", &RISING)))
    else {
        skip();
        return;
    };
    let said = words(&laid.scene).join(" ");
    assert!(!said.contains(" km") && !said.contains(" m "), "{said}");
}

#[test]
fn a_view_draws_the_same_plot_over_a_narrower_range() {
    let whole_and_close = with(content![place(Top + Left).body(a_decay())], |laid, fonts| {
        let whole = (words(&laid.scene), drawn(&laid.scene));
        let view = View { x: Some((2.2, 2.6)), y: Some((0.3, 0.5)) };
        let slot = laid.plots[0].clone();
        replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
        (whole, (words(&laid.scene), drawn(&laid.scene)), laid.scene.clone())
    });
    let Some(((whole_said, whole), (close_said, close), scene)) = whole_and_close else {
        skip();
        return;
    };

    // Round ticks, at a finer step: which is what "zooming rescales the grid"
    // means, and is the same thing the page's own grid does under the camera.
    for label in ["0", "1", "2", "3", "0.2", "0.4"] {
        assert!(whole_said.iter().any(|w| w == label), "{label:?} not in {whole_said:?}");
    }
    for label in ["2.2", "2.3", "2.4", "2.5", "2.6", "0.30", "0.35", "0.40", "0.45", "0.50"] {
        assert!(close_said.iter().any(|w| w == label), "{label:?} not in {close_said:?}");
    }
    assert_eq!((close.x, close.y), ((2.2, 2.6), (0.3, 0.5)));
    assert_eq!(close.home, whole.home, "and it still knows where home is");

    // The axes are on the edges of the frame, which has not moved: the plot
    // occupies the room it always did, and the area's far corner is where it
    // was. Its near edge moves only by what wider numbers cost.
    assert_eq!(close.frame, whole.frame);
    assert_eq!((close.area.max.x, close.area.max.y), (whole.area.max.x, whole.area.max.y));
    assert!((close.area.min.x - whole.area.min.x).to_pt().abs() < 12.0);

    // Nothing is magnified: the line is as thick as it was and a marker as
    // big, which is the difference between a plot and a picture of one.
    let (dots, strokes) = (in_colour(&scene, Color::GREEN).0, in_colour(&scene, Color::RED).1);
    let curve_stroke = strokes
        .iter()
        .map(|s| s.stroke.as_ref().expect("stroked").stroke.width)
        .fold(Abs::ZERO, Abs::max);
    assert_eq!(curve_stroke, Abs::pt(3.0));
    for dot in &dots {
        assert!((dot.path.control_bounds().width() - Abs::pt(10.0)).to_pt().abs() < 1e-6);
    }
    // The key is part of the frame rather than of the data, so it is still
    // there -- one dot -- and no observation happens to fall in this window.
    assert_eq!(dots.len(), 1, "the key's dot, and nothing else in view");
    assert!(close_said.iter().any(|w| w == "observed"), "the key did not go anywhere");
}

#[test]
fn a_marker_asked_to_grow_is_larger_the_closer_a_plot_is_looked_into() {
    // The exception to the rule above, and only where a series asks for it: a
    // map of stations, whose dots thin to specks once a presenter zooms in. Its
    // size times the magnification to the power it gave, so a half doubles a
    // dot at four times; zoomed out it is the size the deck gave it. The key's
    // dot is the frame's, and keeps the deck's size throughout.
    let plot = a_plot().x_range(0.0, 8.0).y_range(0.0, 8.0).legend().series(
        scatter("stations", &[[4.0, 4.0]])
            .colour(Color::RED)
            .marker_size(Abs::pt(6.0))
            .marker_grows(0.5),
    );
    let sizes = with(content![place(Top + Left).body(plot)], |laid, fonts| {
        // The data's dot, the larger, and the key's, the smaller.
        let size = |scene: &Scene| {
            let (dots, _) = in_colour(scene, Color::RED);
            let widths = dots.iter().map(|s| s.path.control_bounds().width()).collect::<Vec<_>>();
            assert_eq!(widths.len(), 2, "the point and the key's dot");
            let key = widths.iter().copied().fold(Abs::pt(1e9), Abs::min);
            assert!((key.to_pt() - 6.0).abs() < 1e-6, "the key keeps the deck's size, {key:?}");
            widths.iter().copied().fold(Abs::ZERO, Abs::max)
        };
        let home = size(&laid.scene);
        let slot = laid.plots[0].clone();
        let mut at = |view: View| {
            replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
            size(&laid.scene)
        };
        let close = at(View { x: Some((3.0, 5.0)), y: Some((3.0, 5.0)) });
        let along = at(View { x: Some((3.0, 5.0)), y: None });
        let far = at(View { x: Some((-8.0, 16.0)), y: Some((-8.0, 16.0)) });
        (home, close, along, far)
    });
    let Some((home, close, along, far)) = sizes else {
        skip();
        return;
    };
    let near = |a: Abs, b: f64| (a.to_pt() - b).abs() < 1e-6;
    assert!(near(home, 6.0), "at home the deck's size, {home:?}");
    assert!(near(close, 12.0), "four times closer, twice the size, {close:?}");
    // Four times along one axis only is twice by the geometric mean, and the
    // half power of that.
    assert!(near(along, 6.0 * 2_f64.sqrt()), "{along:?}");
    assert!(near(far, 6.0), "zoomed out, never smaller, {far:?}");
}

#[test]
fn the_whole_view_draws_the_plot_the_deck_drew() {
    // Going back is exact, not nearly: the scene is the same scene.
    let pair = with(content![place(Top + Left).body(a_decay())], |laid, fonts| {
        let before = paint(&laid.scene);
        let slot = laid.plots[0].clone();
        let view = View { x: Some((1.0, 2.0)), y: None };
        replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
        let moved = paint(&laid.scene);
        replot(&mut laid.scene, &slot, &View::WHOLE, &page(), fonts, &mut NoAssets);
        (before, moved, paint(&laid.scene))
    });
    let Some((before, moved, after)) = pair else {
        skip();
        return;
    };
    assert!(before.pixels() != moved.pixels(), "the view changed nothing");
    assert!(before.pixels() == after.pixels(), "going back did not come back");
}

#[test]
fn data_outside_a_view_is_confined_to_the_axes_and_cut_before_it_is_drawn() {
    // Zoomed a million times, a point two units off is two million areas off.
    // It must not be handed to a renderer as that coordinate, and nothing of
    // the curve may be drawn outside the frame.
    let result = with(
        content![place(Top + Left).at(Abs::pt(10.0), Abs::pt(10.0)).body(a_decay())],
        |laid, fonts| {
            let slot = laid.plots[0].clone();
            let view = View { x: Some((2.4, 2.400_001)), y: Some((0.367_879, 0.367_880)) };
            replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
            laid.scene.clone()
        },
    );
    let Some(scene) = result else {
        skip();
        return;
    };
    let seen = drawn(&scene);
    let allowed = seen.area.inflate(Abs::pt(40.0));
    let (_, strokes) = in_colour(&scene, Color::RED);
    // The curve in the plot, and the length of it in the key.
    for stroke in strokes {
        let bounds = stroke.path.control_bounds();
        assert!(
            bounds.min.x >= allowed.min.x
                && bounds.max.x <= allowed.max.x
                && bounds.min.y >= allowed.min.y
                && bounds.max.y <= allowed.max.y,
            "a stroke reaches {bounds:?}, far outside {allowed:?}"
        );
    }
    // And no observation is in a window a millionth of a unit wide.
    assert_eq!(in_colour(&scene, Color::GREEN).0.len(), 1, "only the key's dot");
}

#[test]
fn a_note_goes_when_the_place_it_is_about_has_left_the_view() {
    let plotted = || a_decay().note([2.4, 0.37], "knee").note([5.5, 0.9], "far");
    let result = with(content![place(Top + Left).body(plotted())], |laid, fonts| {
        let whole = words(&laid.scene);
        let slot = laid.plots[0].clone();
        let view = View { x: Some((2.0, 3.0)), y: Some((0.2, 0.5)) };
        replot(&mut laid.scene, &slot, &view, &page(), fonts, &mut NoAssets);
        (whole, words(&laid.scene))
    });
    let Some((whole, close)) = result else {
        skip();
        return;
    };
    assert!(whole.iter().any(|w| w == "knee") && whole.iter().any(|w| w == "far"));
    assert!(close.iter().any(|w| w == "knee"), "the note in view is still there");
    assert!(!close.iter().any(|w| w == "far"), "and the one about somewhere else is not");
}

// --- a plot that locates another ------------------------------------------------

/// A whole survey, and a close-up of part of it, side by side on one slide.
fn survey_and_close_up(locates: &str) -> Content {
    let ground: Vec<[f64; 2]> = (0..=10)
        .flat_map(|i| (0..=8).map(move |j| [f64::from(i) * 10.0, f64::from(j) * 10.0]))
        .collect();
    let whole = plot()
        .name("whole")
        .size(Abs::pt(180.0), Abs::pt(150.0))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &ground))
        .locates(locates);
    let close_up = plot()
        .name("closeup")
        .size(Abs::pt(150.0), Abs::pt(150.0))
        .size_is_area()
        .x_range(20.0, 40.0)
        .y_range(10.0, 30.0)
        .series(scatter("stations", &ground));
    content![
        place(Top + Left).at(Abs::pt(30.0), Abs::pt(30.0)).body(whole),
        place(Top + Left).at(Abs::pt(240.0), Abs::pt(30.0)).body(close_up),
    ]
}

/// A survey that boxes a close-up drawn in its own frame: the close-up's
/// coordinates turned by -39.3 degrees and moved to (50, 40) on the survey.
fn survey_and_turned_close_up(matrix: [[f64; 2]; 2]) -> Content {
    let ground: Vec<[f64; 2]> = (0..=10)
        .flat_map(|i| (0..=8).map(move |j| [f64::from(i) * 10.0, f64::from(j) * 10.0]))
        .collect();
    let whole = plot()
        .name("whole")
        .size(Abs::pt(180.0), Abs::pt(150.0))
        .size_is_area()
        .x_range(0.0, 100.0)
        .y_range(0.0, 80.0)
        .series(scatter("stations", &ground))
        .locates_mapped("closeup", matrix, [50.0, 40.0]);
    let close_up = plot()
        .name("closeup")
        .size(Abs::pt(150.0), Abs::pt(75.0))
        .size_is_area()
        .x_range(-4.0, 4.0)
        .y_range(-2.0, 2.0)
        .series(scatter("stations", &ground));
    content![
        place(Top + Left).at(Abs::pt(30.0), Abs::pt(30.0)).body(whole),
        place(Top + Left).at(Abs::pt(240.0), Abs::pt(30.0)).body(close_up),
    ]
}

fn turn(degrees: f64) -> [[f64; 2]; 2] {
    let (s, c) = degrees.to_radians().sin_cos();
    [[c, -s], [s, c]]
}

#[test]
fn a_box_through_a_map_is_the_close_ups_view_carried_through_it() {
    let rotation = turn(-39.3);
    let found = with(survey_and_turned_close_up(rotation), |laid, _| {
        let whole = laid.plots.iter().find(|s| s.plot.name.as_deref() == Some("whole")).cloned()?;
        let drawn = **laid.scene.get(whole.node)?.plot.as_ref()?;
        // The box: the one stroked shape of four corners under the survey.
        let boxes: Vec<Vec<Point>> = shapes(&laid.scene)
            .into_iter()
            .filter(|shape| shape.stroke.is_some() && shape.fill.is_none())
            .map(|shape| shape.path.points().to_vec())
            .filter(|points| points.len() == 4)
            .collect();
        Some((whole.plot.located, drawn, boxes, laid.said.clone()))
    });
    let Some(Some((located, drawn, boxes, said))) = found else {
        skip();
        return;
    };
    assert_eq!(
        located,
        Some([-4.0, 4.0, -2.0, 2.0]),
        "the close-up's own ranges, in its own units"
    );
    assert!(!said.contains("locates"), "nothing to say: {said}");
    // Where each corner of the close-up's view should land on the survey.
    let carry = stage_doc::LocateMap { matrix: rotation, offset: [50.0, 40.0] };
    let place = |(x, y): (f64, f64)| {
        let area = drawn.area;
        Point::new(
            area.min.x + area.width() * ((x - drawn.x.0) / (drawn.x.1 - drawn.x.0)),
            area.max.y - area.height() * ((y - drawn.y.0) / (drawn.y.1 - drawn.y.0)),
        )
    };
    let want = [(-4.0, -2.0), (4.0, -2.0), (4.0, 2.0), (-4.0, 2.0)].map(|c| place(carry.apply(c)));
    let close =
        |a: Point, b: Point| (a.x - b.x).to_pt().abs() < 1e-6 && (a.y - b.y).to_pt().abs() < 1e-6;
    let matching: Vec<&Vec<Point>> = boxes
        .iter()
        .filter(|points| points.iter().zip(want).all(|(&got, want)| close(got, want)))
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "one box, its corners the carried corners {want:?}; boxes drawn: {boxes:?}"
    );
    // Turned: not a rectangle along the axes.
    let corners = matching[0];
    assert!((corners[0].y - corners[1].y).to_pt().abs() > 1.0, "the bottom edge is tilted");
}

#[test]
fn a_map_that_cannot_be_undone_draws_no_box_and_says_why() {
    let found = with(survey_and_turned_close_up([[1.0, 2.0], [2.0, 4.0]]), |laid, _| {
        let boxes = shapes(&laid.scene)
            .into_iter()
            .filter(|shape| {
                shape.stroke.is_some() && shape.fill.is_none() && shape.path.points().len() == 4
            })
            .count();
        (boxes, laid.said.clone())
    });
    let Some((boxes, said)) = found else {
        skip();
        return;
    };
    assert_eq!(boxes, 0, "no box through a map that collapses the plane");
    assert!(said.contains("cannot be undone"), "and the reason is said: {said}");
}

#[test]
fn a_plot_that_locates_another_boxes_what_that_one_shows() {
    // Laid out together, the close-up second: the box is a fact about the
    // close-up, and has to be right whichever comes first on the slide.
    let found = with(survey_and_close_up("closeup"), |laid, _| {
        let whole = laid.plots.iter().find(|s| s.plot.name.as_deref() == Some("whole")).cloned();
        (whole.and_then(|s| s.plot.located), shapes(&laid.scene).len(), laid.said.clone())
    });
    let missing = with(survey_and_close_up("elsewhere"), |laid, _| {
        let whole = laid.plots.iter().find(|s| s.plot.name.as_deref() == Some("whole")).cloned();
        (whole.and_then(|s| s.plot.located), shapes(&laid.scene).len(), laid.said.clone())
    });
    let (Some((located, boxed, said)), Some((nothing, unboxed, complaint))) = (found, missing)
    else {
        skip();
        return;
    };
    assert_eq!(
        located,
        Some([20.0, 40.0, 10.0, 30.0]),
        "the close-up's ranges, in the survey's units"
    );
    assert_eq!(boxed, unboxed + 1, "one rectangle more than a survey that boxes nothing");
    assert!(
        !said.contains("locates"),
        "nothing to say about a plot that found what it locates: {said}"
    );
    assert_eq!(nothing, None, "no box around a plot that is not there");
    assert!(
        complaint.contains("a plot locates `elsewhere`, and no plot on its slide is called that"),
        "a name that finds nothing is said: {complaint}"
    );
}
