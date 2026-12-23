//! Lowering a plot into scene nodes.
//!
//! §25: a scientific plot must not be a screenshot. So a curve becomes a path,
//! a tick label becomes glyphs, and a legend becomes what a legend is made of —
//! all of it geometry the camera can move through and the exporter can write as
//! vectors.
//!
//! The same shape as `math` and `svg`: the model is pure data that can be
//! reasoned about without a scene, and this is the only place that knows both.
//!
//! # What decides the layout
//!
//! Tick labels have to be *measured* before the axes can be placed, because the
//! y-axis labels take whatever width they take and the plot area is what is
//! left. That is why this needs a font, and why it lives here rather than in
//! the document model (§64).
//!
//! # Zooming is a second call, not a transform
//!
//! [`lower`] takes a [`View`]: the part of the data somebody is looking at.
//! Everything is computed from the ranges that view gives — where the ticks
//! fall, what they read, where a point lands — so a zoomed plot is this same
//! function run again over a narrower range, and comes out with round ticks at
//! a finer step, its axes on the edges of its frame, lines as thick as they
//! were and markers the size they were. Scaling the nodes instead would
//! magnify the plot, which is what a picture of one does.
//!
//! What is *drawn* of a series is confined to the plotting area whenever its
//! range is one somebody chose — stated in the deck, or looked at through a
//! view — and the geometry is cut to that area before it becomes a path, so a
//! plot zoomed a million times does not hand the renderer coordinates a
//! million areas wide.

use std::borrow::Cow;

use stage_core::{
    Abs, Angle, Color, Corners, LineCap, LineJoin, NodeId, Paint, Path, Point, Rect, ResourceId,
    Size, Stroke, Transform,
};
use stage_doc::plot::{
    Area, BadRange, Border, Guide, GuideKind, Legend, Marker, Marks, Plot, Range, Scale, Series,
    View, marks,
};
use stage_doc::{Content, HAlign, Item, VAlign};
use stage_scene::{Image, Plotted, Scene, Shape};

/// What a lowering produced, for diagnostics.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct PlotStats {
    /// Line segments drawn across every series.
    pub segments: usize,
    /// Markers drawn.
    pub markers: usize,
    /// Tick labels placed.
    pub labels: usize,
    /// Points left out because they were not finite.
    pub skipped: usize,
    /// Points left out because a logarithmic axis has no place for them.
    ///
    /// Counted apart from [`Self::skipped`] because the cause is different and
    /// so is what to do about it: a NaN is a solver that diverged, and a
    /// nought on a logarithmic axis is data that axis cannot show.
    pub unplaceable: usize,
    /// An axis whose stated range was not a pair of numbers it can show.
    ///
    /// Reported rather than swallowed: nothing is drawn in that case, and a
    /// blank rectangle where a plot should be is the one outcome §34 rules out.
    pub bad_range: Option<BadRange>,
    /// Why a plot that was asked for drew nothing at all.
    ///
    /// [`Self::bad_range`] covers the one case that was already reported. These
    /// are the two that were not, and both leave exactly the blank rectangle
    /// §34 rules out: a plot whose every point was a NaN, and one whose drawing
    /// area came out with no room in it.
    pub blank: Option<Blank>,
    /// Where the data was drawn, when anything was.
    pub area: Option<Rect>,
    /// Figures drawn under the data.
    pub images: usize,
    /// The length of the scale bar drawn, in metres, when one was.
    pub scale_bar: Option<f64>,
}

/// Why a plot drew nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blank {
    /// There were points, and not one of them could be placed.
    ///
    /// A diverged solver sends a column of NaNs, and `skipped` cannot report it
    /// — there is no range to fit, so the drawing loop that counts skipped
    /// points is never reached and the count stays zero.
    NoFinitePoints,
    /// The area left to draw in had no width or no height.
    ///
    /// A negative stated size, or tick labels and axis titles whose margins came
    /// to more than the plot was given.
    NoRoom,
}

impl Blank {
    /// What to say about it, as a whole sentence.
    pub fn message(self) -> &'static str {
        match self {
            Self::NoFinitePoints => {
                "every point in a plot was not finite, so there was no range to draw"
            }
            Self::NoRoom => "a plot was given no room to draw in, so nothing was drawn",
        }
    }

    /// What to suggest.
    pub fn help(self) -> &'static str {
        match self {
            Self::NoFinitePoints => {
                "a solver that diverges sends NaNs; state a range to keep the axes still"
            }
            Self::NoRoom => {
                "give it a positive width and height, and enough of both for its tick labels"
            }
        }
    }
}

/// How a plot's words are set, so a caller can set them without this module
/// knowing what a font is.
///
/// The plotter owns where things go; whoever implements this owns the shaper.
/// A label is [`Content`], so what it can say is whatever a slide can: a word,
/// a styled run, an equation.
pub trait Pen {
    /// Measures a label without drawing it.
    fn measure(&mut self, label: &Content) -> Size;

    /// How tall a line of the plot's own lettering is.
    ///
    /// What the margins are reckoned in, so that they do not move with which
    /// digits an axis happens to be showing.
    fn line(&mut self) -> Abs;

    /// Draws a label so that the part of it `anchor` names lands on `at`, and
    /// reports what it measured.
    fn draw(
        &mut self,
        scene: &mut Scene,
        parent: NodeId,
        label: &Content,
        at: Point,
        anchor: TextAnchor,
        colour: Color,
    ) -> Size;
}

/// Which part of a label lands on the point it is given.
///
/// Two independent halves, because a tick label under an axis is centred on its
/// tick and hangs below it, one beside the y-axis is right-aligned against it
/// and level with it, and a note may sit in any of the nine places round the
/// point it is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextAnchor {
    /// Which part of it, across.
    pub x: HAlign,
    /// Which part of it, down. `Horizon` is level with the point.
    pub y: VAlign,
}

impl TextAnchor {
    /// The left edge, level with the point.
    pub const LEFT: Self = Self { x: HAlign::Left, y: VAlign::Horizon };
    /// The right edge, level with the point.
    pub const RIGHT: Self = Self { x: HAlign::Right, y: VAlign::Horizon };
    /// The horizontal centre, hanging below the point.
    pub const TOP_CENTRE: Self = Self { x: HAlign::Center, y: VAlign::Top };
    /// The horizontal centre, standing on the point.
    pub const BOTTOM_CENTRE: Self = Self { x: HAlign::Center, y: VAlign::Bottom };
}

/// Where data lands on the page.
///
/// One place that knows the two ranges, the two scales and the area, so that a
/// point, a tick, a note and a reference line cannot each map a value their own
/// way.
#[derive(Clone, Copy)]
struct Mapping {
    area: Rect,
    x: Range,
    y: Range,
    x_scale: Scale,
    y_scale: Scale,
}

impl Mapping {
    /// Where a horizontal value lands, if the axis has a place for it.
    fn across(&self, value: f64) -> Option<Abs> {
        let fraction = self.x.fraction_on(self.x_scale, value);
        fraction.is_finite().then(|| self.area.min.x + self.area.width() * fraction)
    }

    /// Where a vertical value lands. Inverted, because a scene's y runs down
    /// and a plot's runs up.
    fn up(&self, value: f64) -> Option<Abs> {
        let fraction = self.y.fraction_on(self.y_scale, value);
        fraction.is_finite().then(|| self.area.max.y - self.area.height() * fraction)
    }

    /// Where a data point lands.
    fn place(&self, x: f64, y: f64) -> Option<Point> {
        Some(Point::new(self.across(x)?, self.up(y)?))
    }
}

/// A title or an axis's label as it is set: an equation that is all of it is
/// displayed. It has the line to itself, and set as if it stood in a sentence
/// its fractions were half the size of the words on the axis beside it.
fn standing(label: &Content) -> Cow<'_, Content> {
    match label.items.as_slice() {
        [Item::Math { source, display: false }] => {
            Cow::Owned(Item::Math { source: source.clone(), display: true }.into())
        }
        _ => Cow::Borrowed(label),
    }
}

/// The gap between a tick, its label and whatever is beside that.
const GAP: Abs = Abs::pt(6.0);

/// Draws a plot into `parent`, filling a box of `size` at `origin`.
///
/// `view` is the part of the data to show; [`View::WHOLE`] is the plot as the
/// deck gave it. See the module note on why that is an argument here rather
/// than a transform applied afterwards.
///
/// `images` is the resource of each of [`Plot::images`], in order, as the
/// deck's own registry knows it, or `None` for one that is not drawn.
#[allow(clippy::too_many_arguments)]
pub fn lower(
    scene: &mut Scene,
    parent: NodeId,
    plot: &Plot,
    images: &[Option<ResourceId>],
    view: &View,
    origin: Point,
    size: Size,
    ink: Color,
    pen: &mut dyn Pen,
) -> PlotStats {
    // A series nobody coloured is drawn in the plot's ink, as its axes are.
    // Resolved here, once, so everything below reads one colour per series.
    let inked;
    let plot = if plot.series.iter().any(|series| series.colour.is_none()) {
        inked = Plot {
            series: plot
                .series
                .iter()
                .cloned()
                .map(|mut series| {
                    series.colour.get_or_insert(ink);
                    series
                })
                .collect(),
            ..plot.clone()
        };
        &inked
    } else {
        plot
    };
    let mut stats = PlotStats::default();
    // Marked as a plot before anything can send this home early: a plot with
    // nothing to draw yet is still a plot, and a step that names it must find
    // one. Overwritten below with what was actually drawn.
    let frame = Rect::from_origin_size(origin, size);
    scene.set_plot(parent, Plotted::nothing(frame, plot.fixed));
    // A view the plot cannot be shown at is the plot whole. Drawing nothing for
    // it left a plot no gesture could find again, for the rest of the talk.
    let ranges = plot.ranges_under(view).or_else(|| plot.ranges_under(&View::WHOLE));
    let Some((x_range, y_range)) = ranges else {
        // Nothing to draw and no range stated. Drawing empty axes would look
        // like a plot of data that happened to be flat.
        //
        // A *stated* range that is not finite is a different thing entirely --
        // an author's arithmetic went wrong -- and travels back as a
        // diagnostic rather than as an empty rectangle.
        stats.bad_range = plot.bad_range();
        // And so is a plot that was *given* data, all of which turned out to be
        // NaN. `skipped` cannot say it: there is no range, so the drawing loop
        // that counts dropped points never runs and the count stays zero -- a
        // diverged solver therefore produced a blank rectangle and silence.
        // A plot with no points at all is a plot of nothing rather than a
        // mistake, and stays quiet.
        if stats.bad_range.is_none() && plot.series.iter().any(|s| !s.points.is_empty()) {
            stats.blank = Some(Blank::NoFinitePoints);
        }
        return stats;
    };

    let x_marks = if plot.x.visible { marks(&plot.x, x_range) } else { Marks::default() };
    let y_marks = if plot.y.visible { marks(&plot.y, y_range) } else { Marks::default() };

    // The y labels take whatever width they take, and the plot area is what is
    // left. Measured before anything is placed, which is why this needs a font.
    let mut left = Abs::ZERO;
    if plot.y.numbered {
        for mark in &y_marks.major {
            left = left.max(pen.measure(&mark.label).width);
        }
    }
    let label_height = pen.line();
    // How far a tick reaches past the frame, which is nothing when it points
    // inwards. The margins were reckoned for the four points a tick has always
    // been, so only what is over that is added to them.
    let reach = if plot.ticks_inward { Abs::ZERO } else { plot.tick_length.max(Abs::ZERO) };
    let longer = (reach - Abs::pt(4.0)).max(Abs::ZERO);

    let x_label = plot.x.label.as_ref().map(standing);
    let y_label = plot.y.label.as_ref().map(standing);
    let title = plot.title.as_ref().map(standing);
    // An equation can be taller than a line of the plot's lettering.
    let mut tall = |label: &Option<Cow<'_, Content>>| {
        label.as_ref().map_or(Abs::ZERO, |label| pen.measure(label).height.max(label_height))
    };
    let (x_label_height, y_label_height) = (tall(&x_label), tall(&y_label));

    // An axis ticked and not numbered costs the ticks and no more.
    let mut bottom = Abs::ZERO;
    if plot.x.visible {
        bottom = match plot.x.numbered {
            true => label_height + GAP + longer,
            false => reach,
        };
    }
    if x_label.is_some() {
        bottom = bottom + x_label_height + GAP;
    }
    let mut left_margin = Abs::ZERO;
    if plot.y.visible {
        left_margin = match plot.y.numbered {
            true => left + GAP + longer,
            false => reach,
        };
    }
    if y_label.is_some() {
        // The y label is rotated a quarter turn, so it costs its *height*.
        left_margin = left_margin + y_label_height + GAP;
    }
    let mut top = Abs::ZERO;
    if let Some(title) = &title {
        top = pen.measure(title).height + GAP * 1.5;
    }

    // A key beside the data costs the data its width; one over the data costs
    // nothing here and is placed once the area is known.
    let key = plot.legend.as_ref().and_then(|legend| Key::measure(plot, legend, pen));
    let mut right = Abs::ZERO;
    if let Some(key) = &key
        && key.legend.outside
    {
        right = key.size.width + GAP * 2.0;
    }

    let area = match plot.size_is_area {
        // The size given is the area's, and the margins are outside it: the
        // data is where the plot was put, whatever width the numbers come to.
        true => Rect::from_origin_size(origin, size),
        false => Rect::from_origin_size(
            Point::new(origin.x + left_margin, origin.y + top),
            Size::new(
                (size.width - left_margin - right).max(Abs::ZERO),
                (size.height - bottom - top).max(Abs::ZERO),
            ),
        ),
    };
    // What a hand finds the plot by: the area and the margins its numbers are
    // written in. The box it was given, unless that box is only the area.
    let frame = match plot.size_is_area {
        true => Rect::from_corners(
            Point::new(area.min.x - left_margin, area.min.y - top),
            Point::new(area.max.x + right, area.max.y + bottom),
        ),
        false => frame,
    };
    if area.width() <= Abs::ZERO || area.height() <= Abs::ZERO {
        // Two ways to arrive here and both used to be silent: a negative or
        // zero stated size, and margins -- the y tick labels, a rotated axis
        // title -- that came to more than the plot was given. The slide then
        // shows a gap where a figure was placed, with nothing to go on.
        stats.blank = Some(Blank::NoRoom);
        return stats;
    }
    stats.area = Some(area);

    let map =
        Mapping { area, x: x_range, y: y_range, x_scale: plot.x.scale, y_scale: plot.y.scale };

    // What the runtime needs in order to turn a gesture over this plot into
    // ranges: where the data is, and what it is showing. Written every time,
    // so it is never a description of some earlier drawing.
    let home = plot.ranges().unwrap_or((x_range, y_range));
    scene.set_plot(
        parent,
        Plotted {
            frame,
            area,
            x: (x_range.lo, x_range.hi),
            y: (y_range.lo, y_range.hi),
            log: (plot.x.scale == Scale::Log, plot.y.scale == Scale::Log),
            home: ((home.0.lo, home.0.hi), (home.1.lo, home.1.hi)),
            fixed: plot.fixed,
        },
    );

    let stroke = |width: Abs| Stroke::new(width);
    let rule = |scene: &mut Scene, from: Point, to: Point, width: Abs, colour: Color| {
        scene.add_shape(
            Some(parent),
            Shape::stroked(Path::line(from, to), stroke(width), Paint::solid(colour)),
        );
    };

    // The rules -- the axes or the frame, the ticks and the grid -- in their own
    // colour where the plot gave them one, and the numbers' where it did not.
    let rules = plot.rule_ink.unwrap_or(ink);

    // Behind everything: the ground the data is drawn on, then the spans, so
    // that a grid line and a curve both read over a shaded interval.
    if let Some(fill) = plot.fill {
        scene.add_shape(Some(parent), Shape::filled(Path::rect(area), Paint::solid(fill)));
    }
    draw_images(scene, parent, plot, images, &map, &mut stats);
    for guide in &plot.guides {
        draw_span(scene, parent, guide, &map, ink);
    }

    // Grid next, so everything else is drawn over it. The minor one first and
    // fainter, so a major line is never cut by a minor one crossing it.
    let grid_ink = rules.fade(0.25);
    let minor_ink = rules.fade(0.12);
    if plot.x.minor_grid {
        for value in &x_marks.minor {
            let Some(at) = map.across(*value) else { continue };
            let (from, to) = (Point::new(at, area.min.y), Point::new(at, area.max.y));
            rule(scene, from, to, plot.rule / 3.0, minor_ink);
        }
    }
    if plot.y.minor_grid {
        for value in &y_marks.minor {
            let Some(at) = map.up(*value) else { continue };
            let (from, to) = (Point::new(area.min.x, at), Point::new(area.max.x, at));
            rule(scene, from, to, plot.rule / 3.0, minor_ink);
        }
    }
    if plot.x.grid {
        for mark in &x_marks.major {
            let Some(at) = map.across(mark.at) else { continue };
            let (from, to) = (Point::new(at, area.min.y), Point::new(at, area.max.y));
            rule(scene, from, to, plot.rule / 2.0, grid_ink);
        }
    }
    if plot.y.grid {
        for mark in &y_marks.major {
            let Some(at) = map.up(mark.at) else { continue };
            let (from, to) = (Point::new(area.min.x, at), Point::new(area.max.x, at));
            rule(scene, from, to, plot.rule / 2.0, grid_ink);
        }
    }

    // Reference lines over the grid and under the data: a threshold is part of
    // the axes' furniture, and a curve crossing it should be seen to cross.
    for guide in &plot.guides {
        draw_line_guide(scene, parent, guide, &map, ink, pen);
    }

    // The axes: two rules along the left and bottom of the area, which is what
    // a scientific plot uses rather than a full box — unless it asked for one.
    match plot.border {
        Border::Axes => {
            if plot.y.visible {
                rule(scene, area.min, Point::new(area.min.x, area.max.y), plot.rule, rules);
            }
            if plot.x.visible {
                rule(scene, Point::new(area.min.x, area.max.y), area.max, plot.rule, rules);
            }
        }
        Border::Box => {
            scene.add_shape(
                Some(parent),
                Shape::stroked(Path::rect(area), stroke(plot.rule), Paint::solid(rules)),
            );
        }
    }

    // Ticks and their labels. A tick points out of the area unless the plot
    // asked for it to point in; its label is outside either way.
    let tick = plot.tick_length.max(Abs::ZERO);
    let (out, into) = if plot.ticks_inward { (Abs::ZERO, tick) } else { (tick, Abs::ZERO) };
    for value in &x_marks.minor {
        let Some(at) = map.across(*value) else { continue };
        let from = Point::new(at, area.max.y - into / 2.0);
        rule(scene, from, Point::new(at, area.max.y + out / 2.0), plot.rule / 2.0, rules);
    }
    for mark in &x_marks.major {
        let Some(at) = map.across(mark.at) else { continue };
        if tick > Abs::ZERO {
            let from = Point::new(at, area.max.y - into);
            rule(scene, from, Point::new(at, area.max.y + out), plot.rule, rules);
        }
        if plot.x.numbered {
            pen.draw(
                scene,
                parent,
                &mark.label,
                Point::new(at, area.max.y + out + GAP / 2.0),
                TextAnchor::TOP_CENTRE,
                ink,
            );
            stats.labels += 1;
        }
    }
    for value in &y_marks.minor {
        let Some(at) = map.up(*value) else { continue };
        let from = Point::new(area.min.x - out / 2.0, at);
        rule(scene, from, Point::new(area.min.x + into / 2.0, at), plot.rule / 2.0, rules);
    }
    for mark in &y_marks.major {
        let Some(at) = map.up(mark.at) else { continue };
        if tick > Abs::ZERO {
            let from = Point::new(area.min.x - out, at);
            rule(scene, from, Point::new(area.min.x + into, at), plot.rule, rules);
        }
        if plot.y.numbered {
            pen.draw(
                scene,
                parent,
                &mark.label,
                Point::new(area.min.x - out - GAP / 2.0, at),
                TextAnchor::RIGHT,
                ink,
            );
            stats.labels += 1;
        }
    }

    // Axis labels.
    if let Some(label) = &x_label {
        // Under the tick labels where there are any, and under the frame where
        // there are not.
        let y = match (plot.x.visible, plot.x.numbered) {
            (true, true) => area.max.y + out + GAP / 2.0 + label_height + GAP,
            (true, false) => area.max.y + out + GAP,
            (false, _) => area.max.y + GAP,
        };
        pen.draw(
            scene,
            parent,
            label,
            Point::new(area.min.x + area.width() / 2.0, y),
            TextAnchor::TOP_CENTRE,
            ink,
        );
    }
    if let Some(label) = &y_label {
        // Rotated a quarter turn, about its own centre, then moved to the left
        // margin. Rotating a group is what §11's transforms are for; drawing
        // sideways glyphs would be a second text path.
        let group = scene.add_group(Some(parent));
        let size = pen.measure(label);
        pen.draw(scene, group, label, Point::ZERO, TextAnchor::LEFT, ink);
        let centre = Point::new(size.width / 2.0, Abs::ZERO);
        scene.set_transform(
            group,
            Transform::translate(
                // From the area rather than the box: the same place when the
                // box holds the margins, and outside the area when it is the
                // area (`size_is_area`).
                area.min.x - left_margin + y_label_height / 2.0 - centre.x,
                area.min.y + area.height() / 2.0,
            )
            .pre_concat(Transform::rotate_about(Angle::deg(-90.0), centre)),
        );
    }
    if let Some(title) = &title {
        pen.draw(
            scene,
            parent,
            title,
            Point::new(area.min.x + area.width() / 2.0, area.min.y - GAP),
            TextAnchor::BOTTOM_CENTRE,
            ink,
        );
    }

    // The data.
    //
    // Confined to the area wherever somebody *chose* the range: the deck, by
    // stating one, or a presenter, by looking at part of the plot. A range
    // fitted to the data holds every point by construction; a chosen one is a
    // promise about the axes -- "this plot shows nought to one" -- and nothing
    // made the data keep it. A solver that overshot to five before settling
    // drew its curve four plot-heights above the axes, through the title and
    // whatever else was up there, because a point outside the range maps
    // outside the area and was stroked where it landed.
    let chosen = plot.x.range.is_some() || plot.y.range.is_some() || !view.is_whole();
    let confine = chosen.then_some(area);
    // How many times the plot is magnified: along each axis, how much narrower
    // the range showing is than the deck's, and the two's geometric mean, since
    // a zoom along one axis alone stretches the data only one way. One at home.
    // Only a marker that asked to grow reads it (`Series::marker_growth`); the
    // key's keeps the deck's size, because the key is the frame's.
    let along = |home: Range, now: Range, scale: Scale| {
        let width = |range: Range| scale.flat(range.hi) - scale.flat(range.lo);
        let ratio = (width(home) / width(now)).abs();
        if ratio.is_finite() && ratio > 0.0 { ratio } else { 1.0 }
    };
    let magnification =
        (along(home.0, x_range, plot.x.scale) * along(home.1, y_range, plot.y.scale)).sqrt();
    for series in &plot.series {
        let grown;
        // No bigger than the plot: past that it is a wash of colour, and a
        // path for the renderer to cut that is as wide as the zoom is deep.
        let most = series.marker_size.max(area.width().max(area.height()));
        let size = series.marker_size_at(magnification).min(most);
        let series = match size == series.marker_size {
            true => series,
            false => {
                grown = Series { marker_size: size, ..series.clone() };
                &grown
            }
        };
        draw_series(scene, parent, series, &map, confine, &mut stats);
    }

    // The box around what another plot is showing (`Plot::locates`). Over the
    // data, because it says where the close-up is looking and has to read
    // whatever is under it; cut to the area -- let out by half the line, as a
    // series is, so a box along an edge keeps its whole width -- because a
    // close-up dragged half off the survey is half a box on it.
    if let Some([left, right, bottom, top]) = plot.located {
        let width = (plot.rule * 1.5).max(Abs::pt(2.0));
        // The located plot's view, in this plot's units: its own rectangle
        // when the two share them, and otherwise that rectangle carried
        // through the map (`Plot::locates_map`), which a turn makes a turned
        // box. A map that cannot be undone was refused when the slide was
        // laid out, and draws nothing here either.
        let outline = match plot.locates_map {
            None => match (map.place(left, bottom), map.place(right, top)) {
                (Some(a), Some(b)) => Some(Path::rect(Rect::from_corners(
                    Point::new(a.x.min(b.x), a.y.min(b.y)),
                    Point::new(a.x.max(b.x), a.y.max(b.y)),
                ))),
                _ => None,
            },
            Some(carry) if carry.is_invertible() => {
                let corners = [(left, bottom), (right, bottom), (right, top), (left, top)]
                    .map(|corner| carry.apply(corner))
                    .map(|(x, y)| map.place(x, y));
                corners.iter().all(Option::is_some).then(|| {
                    let mut path = Path::builder();
                    for (k, corner) in corners.iter().flatten().enumerate() {
                        match k {
                            0 => path.move_to(*corner),
                            _ => path.line_to(*corner),
                        };
                    }
                    path.close().finish()
                })
            }
            Some(_) => None,
        };
        if let Some(outline) = outline {
            let group = scene.add_group(Some(parent));
            scene.set_clip(group, Path::rect(area.inflate(width / 2.0)));
            scene.add_shape(
                Some(group),
                Shape::stroked(outline, Stroke::new(width), Paint::solid(ink)),
            );
        }
    }

    // A scale bar (`Plot::scale_bar`), measured on the view being drawn: a
    // round length about a fifth of the width showing, in the lower left
    // corner (or the lower right, `Plot::scale_bar_right`), in the plot's ink
    // over a halo and a translucent backing that contrast with it -- dark under
    // light ink, light under dark -- so it reads on any map. (It was always a
    // dark backing, and under a deck's dark ink the bar and its words were dark
    // on dark: "too hard to read", said of a talk's maps.)
    if let Some(per_unit) = plot.scale_bar
        && plot.x.scale != Scale::Log
        && per_unit.is_finite()
        && per_unit > 0.0
    {
        let showing = (x_range.hi - x_range.lo).abs() * per_unit;
        if let Some(metres) = round_length(showing / 5.0)
            && let (Some(a), Some(b)) = (
                map.across(x_range.lo),
                map.across(x_range.lo + metres / per_unit * (x_range.hi - x_range.lo).signum()),
            )
        {
            let length = (b - a).abs();
            let inset = Abs::pt(14.0);
            let left = match plot.scale_bar_right {
                true => area.max.x - inset - length,
                false => area.min.x + inset,
            };
            let base = area.max.y - inset;
            let bar = Path::line(Point::new(left, base), Point::new(left + length, base));
            let width = (plot.rule * 2.0).max(Abs::pt(3.0));
            let label = match metres >= 1000.0 {
                true => format!("{} km", trim(metres / 1000.0)),
                false => format!("{} m", trim(metres)),
            };
            let label = Content::from(label.as_str());
            let foot = Point::new(left + length / 2.0, base - width - Abs::pt(3.0));
            // Under the bar and its words, one translucent dark backing round
            // both: white over a bright map (a gravity high, a land-cover
            // class) read poorly with only the bar's halo, and the words had
            // none. Laid out with the bar, so it follows it from view to view.
            let size = pen.measure(&label);
            let pad = Abs::pt(4.0);
            let light_ink = 0.2126 * ink.r + 0.7152 * ink.g + 0.0722 * ink.b > 0.5;
            let (backing_paint, halo_paint) = match light_ink {
                true => (Color::BLACK.fade(0.55), Color::BLACK.fade(0.6)),
                false => (Color::WHITE.fade(0.8), Color::WHITE.fade(0.85)),
            };
            let half = (width + Abs::pt(3.0)) / 2.0;
            let backing = Rect::from_corners(
                Point::new(left.min(foot.x - size.width / 2.0) - pad, foot.y - size.height - pad),
                Point::new((left + length).max(foot.x + size.width / 2.0) + pad, base + half + pad),
            );
            scene.add_shape(
                Some(parent),
                Shape::filled(
                    Path::rounded_rect(backing, Corners::splat(Abs::pt(4.0))),
                    Paint::solid(backing_paint),
                ),
            );
            scene.add_shape(
                Some(parent),
                Shape::stroked(
                    bar.clone(),
                    Stroke::new(width + Abs::pt(3.0)),
                    Paint::solid(halo_paint),
                ),
            );
            scene.add_shape(
                Some(parent),
                Shape::stroked(bar, Stroke::new(width), Paint::solid(ink)),
            );
            pen.draw(scene, parent, &label, foot, TextAnchor::BOTTOM_CENTRE, ink);
            stats.scale_bar = Some(metres);
        }
    }

    for note in &plot.notes {
        let Some(at) = map.place(note.at[0], note.at[1]) else { continue };
        // A note is about a place, and once that place has been zoomed out of
        // sight the note is about nothing on screen. As the deck framed the
        // plot it is drawn wherever it was put, the margin included: a label
        // just past the end of a curve is how a curve is labelled.
        if !view.is_whole() && !area.inflate(Abs::pt(1e-6)).contains(at) {
            continue;
        }
        let (anchor, at) = beside(at, note.side, pen.line());
        pen.draw(scene, parent, &note.text, at, anchor, note.colour.unwrap_or(ink));
    }

    if let Some(key) = key {
        key.draw(scene, parent, plot, area, ink, pen);
    }

    stats
}

/// The largest round length -- 1, 2 or 5 times a power of ten -- not above
/// `most`, or `None` for nothing worth a bar.
fn round_length(most: f64) -> Option<f64> {
    if !(most.is_finite() && most > 0.0) {
        return None;
    }
    let decade = 10f64.powf(most.log10().floor());
    // Finer than 1-2-5, so the bar stays near a fifth of the view: with only
    // those a map 233 km across had a 20 km bar, under a tenth of its width,
    // and that was "too short" on a talk's maps.
    [5.0, 4.0, 3.0, 2.0, 1.5, 1.0]
        .into_iter()
        .map(|step| step * decade)
        .find(|length| *length <= most * (1.0 + 1e-9))
}

/// A length as a person writes it: no trailing zeros, no needless point.
fn trim(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Where a note's words go, given the point they are about and the side of it
/// they were asked to sit on.
///
/// An axis left unset is where a note has always been written — beginning at
/// the point and level with it, with nothing between the two. A side that was
/// *chosen* stands a little off the point, because words set against a marker
/// they were moved to avoid would be touching it.
fn beside(at: Point, side: stage_doc::Align, line: Abs) -> (TextAnchor, Point) {
    let off = line * 0.35;
    let (x, dx) = match side.x {
        None => (HAlign::Left, Abs::ZERO),
        Some(HAlign::Right) => (HAlign::Left, off),
        Some(HAlign::Left) => (HAlign::Right, -off),
        Some(HAlign::Center) => (HAlign::Center, Abs::ZERO),
    };
    let (y, dy) = match side.y {
        None | Some(VAlign::Horizon) => (VAlign::Horizon, Abs::ZERO),
        Some(VAlign::Top) => (VAlign::Bottom, -off),
        Some(VAlign::Bottom) => (VAlign::Top, off),
    };
    (TextAnchor { x, y }, Point::new(at.x + dx, at.y + dy))
}

/// Draws the figures a plot is drawn over, each where the ground it covers
/// falls under the ranges showing, cut to the plotting area.
///
/// Placed by its corners: on an even axis that is exactly where every pixel
/// between them belongs, and a figure is turned over where an axis runs the
/// other way to its extent. Cut by a clip rather than cropped, so the figure
/// stays one image however far in the plot is looked -- which is what lets the
/// renderer sharpen the part on screen as it would any figure (ADR-0014).
fn draw_images(
    scene: &mut Scene,
    parent: NodeId,
    plot: &Plot,
    images: &[Option<ResourceId>],
    map: &Mapping,
    stats: &mut PlotStats,
) {
    if plot.images.is_empty() {
        return;
    }
    let under = scene.add_group(Some(parent));
    scene.set_clip(under, Path::rect(map.area));
    for (underlay, resource) in plot.images.iter().zip(images) {
        let Some(resource) = *resource else { continue };
        let e = underlay.extent;
        let (Some(left), Some(right), Some(top), Some(bottom)) =
            (map.across(e.left), map.across(e.right), map.up(e.top), map.up(e.bottom))
        else {
            continue;
        };
        let size = Size::new((right - left).abs(), (bottom - top).abs());
        if size.width <= Abs::ZERO || size.height <= Abs::ZERO {
            continue;
        }
        let node = scene.add_image(Some(under), Image { resource, size, crop: None });
        // A plane declared for it, so the pointer over it is somewhere on that plane (§19b). The
        // figure's own coordinates run from its top-left corner, which is the extent's west and north
        // on an even axis; a name that cannot be one is left without, as an image's would be.
        if let Some(name) =
            underlay.plane.as_deref().and_then(|n| stage_core::Name::new(n.to_string()))
            && let Some(map) = stage_core::PlaneMap::new(name, e, size)
        {
            scene.set_plane(node, map);
        }
        let turned = |from: Abs, to: Abs| if to < from { -1.0 } else { 1.0 };
        scene.set_transform(
            node,
            Transform::new(turned(left, right), 0.0, 0.0, turned(top, bottom), left, top),
        );
        stats.images += 1;
    }
}

/// Draws a guide that is a shaded span, and nothing for one that is a line.
fn draw_span(scene: &mut Scene, parent: NodeId, guide: &Guide, map: &Mapping, ink: Color) {
    let area = map.area;
    let colour = guide.colour.unwrap_or_else(|| ink.fade(0.12));
    let rect = match guide.kind {
        GuideKind::SpanX(from, to) => {
            let (Some(a), Some(b)) = (map.across(from), map.across(to)) else { return };
            let (lo, hi) = (a.min(b).max(area.min.x), a.max(b).min(area.max.x));
            Rect::from_corners(Point::new(lo, area.min.y), Point::new(hi, area.max.y))
        }
        GuideKind::SpanY(from, to) => {
            let (Some(a), Some(b)) = (map.up(from), map.up(to)) else { return };
            let (lo, hi) = (a.min(b).max(area.min.y), a.max(b).min(area.max.y));
            Rect::from_corners(Point::new(area.min.x, lo), Point::new(area.max.x, hi))
        }
        GuideKind::AtX(_) | GuideKind::AtY(_) => return,
    };
    // Wholly off the axes, which clamping to the area turns inside out.
    if rect.width() <= Abs::ZERO || rect.height() <= Abs::ZERO {
        return;
    }
    scene.add_shape(Some(parent), Shape::filled(Path::rect(rect), Paint::solid(colour)));
}

/// Draws a guide that is a line, with what is written beside it.
fn draw_line_guide(
    scene: &mut Scene,
    parent: NodeId,
    guide: &Guide,
    map: &Mapping,
    ink: Color,
    pen: &mut dyn Pen,
) {
    let area = map.area;
    let colour = guide.colour.unwrap_or(ink);
    // A hair of slack: a line at the very end of the range gets there by
    // arithmetic.
    let on = |at: Abs, lo: Abs, hi: Abs| at >= lo - Abs::pt(1e-6) && at <= hi + Abs::pt(1e-6);
    let (path, label_at, anchor) = match guide.kind {
        GuideKind::AtX(value) => {
            let Some(at) = map.across(value) else { return };
            if !on(at, area.min.x, area.max.x) {
                return;
            }
            (
                Path::line(Point::new(at, area.min.y), Point::new(at, area.max.y)),
                Point::new(at + GAP / 2.0, area.min.y + GAP / 3.0),
                TextAnchor { x: HAlign::Left, y: VAlign::Top },
            )
        }
        GuideKind::AtY(value) => {
            let Some(at) = map.up(value) else { return };
            if !on(at, area.min.y, area.max.y) {
                return;
            }
            (
                Path::line(Point::new(area.min.x, at), Point::new(area.max.x, at)),
                Point::new(area.max.x - GAP / 2.0, at - GAP / 3.0),
                TextAnchor { x: HAlign::Right, y: VAlign::Bottom },
            )
        }
        GuideKind::SpanX(..) | GuideKind::SpanY(..) => return,
    };
    let path = match guide.dash.pattern(guide.width, false) {
        Some(pattern) => path.dashed(&pattern, Abs::ZERO),
        None => path,
    };
    if guide.width > Abs::ZERO {
        scene.add_shape(
            Some(parent),
            Shape::stroked(path, Stroke::new(guide.width), Paint::solid(colour)),
        );
    }
    if let Some(label) = &guide.label {
        pen.draw(scene, parent, label, label_at, anchor, colour);
    }
}

/// Draws one series: what is under its line, its line, then its markers.
fn draw_series(
    scene: &mut Scene,
    parent: NodeId,
    series: &Series,
    map: &Mapping,
    confine: Option<Rect>,
    stats: &mut PlotStats,
) {
    // A group of its own when the series is confined, carrying the clip.
    //
    // The clip is the area *let out* by what a point on its very edge draws
    // beyond it: half the line, and the whole of a marker. A plot from nought
    // whose first point is at nought sits exactly on the axis, and a clip at
    // the area itself would shave half its cap and half its dot -- a change to
    // every plot that already kept its promise, to fix the ones that did not.
    // And as much again for the line, so that the clip's own anti-aliased edge
    // never falls on the line's: two soft edges on one row of pixels multiply,
    // and the curve along the axis comes out a shade thinner than it was.
    let reach = match series.marker {
        Some(_) => series.marker_size / 2.0 + series.width.max(Abs::pt(1.0)),
        None => series.width,
    }
    .max(Abs::ZERO);
    let parent = match confine {
        Some(area) => {
            let group = scene.add_group(Some(parent));
            scene.set_clip(group, Path::rect(area.inflate(reach)));
            group
        }
        None => parent,
    };
    // How far the *geometry* is allowed to run, which is further than the clip
    // so that nothing cut here is ever seen: past the clip by the line's own
    // width and a little, where an end cap cannot reach back inside.
    let bound =
        confine.map(|area| area.inflate(reach + series.width.max(Abs::ZERO) + Abs::pt(4.0)));
    // Whether a point is on the plot at all. A marker is a statement that
    // there is a value *here*, so one whose centre is off the axes is not
    // drawn in part at the edge: it is not drawn. A hair of slack, because a
    // point at the end of the range lands on the edge by arithmetic.
    let on_plot = |at: Point| confine.is_none_or(|area| area.inflate(Abs::pt(1e-6)).contains(at));

    // Every run of consecutive points that can be placed, with which point of
    // the series each was. Breaking at one that cannot is what stops a
    // diverged solver drawing a line across the whole plot to nowhere.
    let mut runs: Vec<Vec<(usize, Point)>> = Vec::new();
    let mut open = false;
    for (index, [x, y]) in series.points.iter().enumerate() {
        if !x.is_finite() || !y.is_finite() {
            // A break the deck put there is not a point left out.
            if !series.gaps {
                stats.skipped += 1;
            }
            open = false;
            continue;
        }
        let Some(at) = map.place(*x, *y) else {
            stats.unplaceable += 1;
            open = false;
            continue;
        };
        if !open {
            runs.push(Vec::new());
            open = true;
        }
        if let Some(run) = runs.last_mut() {
            run.push((index, at));
        }
    }
    let drawn: usize = runs.iter().map(Vec::len).sum();
    // The line's own points: all of them, but where a run holds far more than
    // any screen has columns to show. See `thinned`.
    let lines: Vec<Vec<Point>> = match series.has_line() {
        true => runs.iter().map(|run| thinned(run, map.area)).collect(),
        false => Vec::new(),
    };

    // What is under the line: the fill down to a level, and the band of what
    // each point might have been.
    //
    // Cut to the plotting area itself, and not to the area let out for a line:
    // that allowance is for a stroke lying *along* an edge, which has half its
    // width on the far side of it by rights. A fill has no such claim, and one
    // that was given it showed as a sliver of colour outside the frame.
    //
    // Cut as geometry, and not by a second clip. A clip at the area would put
    // its own soft edge on the very row of pixels the fill's edge is on, and
    // two soft edges multiply: the fill would come out a shade lighter along
    // every side it was cut at.
    if let Some(area) = &series.area {
        fill_to(scene, parent, series, area, &runs, map, confine);
    }
    if let Some(spread) = &series.spread
        && spread.band
    {
        let colour = series.drawn_colour().fade(0.25);
        for run in &runs {
            let end = |index: usize, by: f64| {
                let [x, y] = series.points[index];
                map.place(x, y + by)
            };
            let upper = run.iter().filter_map(|(i, _)| end(*i, spread.above_at(*i)));
            let lower = run.iter().rev().filter_map(|(i, _)| end(*i, -spread.below_at(*i)));
            let outline: Vec<Point> = upper.chain(lower).collect();
            add_polygon(scene, parent, &outline, confine, colour);
        }
    }

    if series.has_line() && drawn > 1 {
        let mut builder = Path::builder();
        for run in &lines {
            // One subpath per run, exactly as the points give it, wherever the
            // whole of it is in bounds -- which is every plot nobody has zoomed
            // far into. Cut segment by segment only where it has to be.
            let within = bound.is_none_or(|bound| run.iter().all(|at| bound.contains(*at)));
            if within {
                for (n, at) in run.iter().enumerate() {
                    if n == 0 {
                        builder.move_to(*at);
                    } else {
                        builder.line_to(*at);
                        stats.segments += 1;
                    }
                }
            } else if let Some(bound) = bound {
                let mut pen_at: Option<Point> = None;
                for pair in run.windows(2) {
                    let Some((from, to)) = clip_segment(pair[0], pair[1], bound) else {
                        pen_at = None;
                        continue;
                    };
                    if pen_at != Some(from) {
                        builder.move_to(from);
                    }
                    builder.line_to(to);
                    pen_at = Some(to);
                    stats.segments += 1;
                }
            }
        }
        let path = builder.finish();
        let path = match series.dash.pattern(series.width, true) {
            Some(pattern) => path.dashed(&pattern, Abs::ZERO),
            None => path,
        };
        if !path.is_empty() {
            scene.add_shape(
                Some(parent),
                Shape::stroked(
                    path,
                    Stroke::new(series.width).with_join(LineJoin::Round).with_cap(LineCap::Round),
                    Paint::solid(series.drawn_colour()),
                ),
            );
        }
    }

    // A whisker at each point, over the line and under the marker.
    if let Some(spread) = &series.spread
        && !spread.band
    {
        let cap = (series.marker_size / 2.0).max(Abs::pt(3.0));
        let weight = (series.width / 2.0).max(Abs::pt(1.0));
        let mut builder = Path::builder();
        for (index, at) in runs.iter().flatten() {
            let (below, above) = (spread.below_at(*index), spread.above_at(*index));
            if !on_plot(*at) || (below == 0.0 && above == 0.0) {
                continue;
            }
            let [x, y] = series.points[*index];
            let (Some(low), Some(high)) = (map.place(x, y - below), map.place(x, y + above)) else {
                continue;
            };
            // An end that is off the plot is not capped: the cap says "the
            // uncertainty ends here", and it does not.
            let (low_y, high_y) = match bound {
                Some(bound) => (low.y.min(bound.max.y), high.y.max(bound.min.y)),
                None => (low.y, high.y),
            };
            builder.move_to(Point::new(at.x, low_y));
            builder.line_to(Point::new(at.x, high_y));
            for end in [low, high] {
                if on_plot(end) {
                    builder.move_to(Point::new(at.x - cap, end.y));
                    builder.line_to(Point::new(at.x + cap, end.y));
                }
            }
        }
        let path = builder.finish();
        if !path.is_empty() {
            scene.add_shape(
                Some(parent),
                Shape::stroked(path, Stroke::new(weight), Paint::solid(series.drawn_colour())),
            );
        }
    }

    let Some(marker) = series.marker else { return };
    for (_, at) in runs.iter().flatten() {
        if !on_plot(*at) {
            continue;
        }
        scene.add_shape(Some(parent), marker_shape(marker, *at, series));
        stats.markers += 1;
    }
}

/// The shape of one marker at a point.
///
/// Shared by the data and the legend, which is the whole of how a key comes to
/// show what the series draws: it is drawn by the same function.
fn marker_shape(marker: Marker, at: Point, series: &Series) -> Shape {
    let radius = series.marker_size / 2.0;
    let paint = Paint::solid(series.drawn_colour());
    // The strokes of a cross or a plus: the line's own width where there is a
    // line, so the two read as one series; on a scatter, which has none, in
    // proportion to the marker as a ring's are. A scatter's crosses were
    // drawn a point wide whatever their size, a hairline beside its dots.
    let weight = match series.has_line() {
        true => series.width,
        false => series.marker_size * 0.18,
    }
    .max(Abs::pt(1.0));
    let polygon = |corners: &[(f64, f64)]| {
        let mut builder = Path::builder();
        for (n, (dx, dy)) in corners.iter().enumerate() {
            let corner = Point::new(at.x + radius * *dx, at.y + radius * *dy);
            if n == 0 {
                builder.move_to(corner);
            } else {
                builder.line_to(corner);
            }
        }
        builder.close();
        builder.finish()
    };
    match marker {
        Marker::Dot => Shape::filled(Path::ellipse(at, Size::new(radius, radius)), paint),
        Marker::Ring => {
            // The ring's outside is where a dot's would be, so the two read as
            // the same size beside each other.
            let weight = (series.marker_size * 0.18).max(Abs::pt(1.0));
            let inner = (radius - weight / 2.0).max(Abs::ZERO);
            Shape::stroked(Path::ellipse(at, Size::new(inner, inner)), Stroke::new(weight), paint)
        }
        Marker::Square => Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(at.x - radius, at.y - radius),
                Size::new(radius * 2.0, radius * 2.0),
            )),
            paint,
        ),
        // Each a little larger than its radius: a diamond and a triangle of the
        // same extent as a square have half its ink, and read as smaller.
        Marker::Diamond => {
            Shape::filled(polygon(&[(0.0, -1.3), (1.3, 0.0), (0.0, 1.3), (-1.3, 0.0)]), paint)
        }
        Marker::Triangle => {
            Shape::filled(polygon(&[(0.0, -1.3), (1.126, 0.65), (-1.126, 0.65)]), paint)
        }
        Marker::Cross => {
            let mut builder = Path::builder();
            builder.move_to(Point::new(at.x - radius, at.y - radius));
            builder.line_to(Point::new(at.x + radius, at.y + radius));
            builder.move_to(Point::new(at.x - radius, at.y + radius));
            builder.line_to(Point::new(at.x + radius, at.y - radius));
            Shape::stroked(builder.finish(), Stroke::new(weight), paint)
        }
        Marker::Plus => {
            let mut builder = Path::builder();
            builder.move_to(Point::new(at.x - radius, at.y));
            builder.line_to(Point::new(at.x + radius, at.y));
            builder.move_to(Point::new(at.x, at.y - radius));
            builder.line_to(Point::new(at.x, at.y + radius));
            Shape::stroked(builder.finish(), Stroke::new(weight), paint)
        }
    }
}

/// Fills between a series and a level.
fn fill_to(
    scene: &mut Scene,
    parent: NodeId,
    series: &Series,
    area: &Area,
    runs: &[Vec<(usize, Point)>],
    map: &Mapping,
    bound: Option<Rect>,
) {
    // A level the axis has no place for -- nought, on a logarithmic one -- is
    // read as the start of the axis, which is where such a fill is always
    // meant to stop.
    let level = map.up(area.to).unwrap_or(map.area.max.y);
    let colour = area.colour.unwrap_or_else(|| series.drawn_colour().fade(0.25));
    for run in runs {
        let (Some((_, first)), Some((_, last))) = (run.first(), run.last()) else { continue };
        let mut outline: Vec<Point> = run.iter().map(|(_, at)| *at).collect();
        outline.push(Point::new(last.x, level));
        outline.push(Point::new(first.x, level));
        add_polygon(scene, parent, &outline, bound, colour);
    }
}

/// Adds a filled polygon, cut to a rectangle first if one is given.
fn add_polygon(
    scene: &mut Scene,
    parent: NodeId,
    outline: &[Point],
    bound: Option<Rect>,
    colour: Color,
) {
    let cut;
    let outline = match bound {
        Some(bound) if outline.iter().any(|at| !bound.contains(*at)) => {
            cut = clip_polygon(outline, bound);
            &cut
        }
        _ => outline,
    };
    if outline.len() < 3 {
        return;
    }
    let mut builder = Path::builder();
    for (n, at) in outline.iter().enumerate() {
        if n == 0 {
            builder.move_to(*at);
        } else {
            builder.line_to(*at);
        }
    }
    builder.close();
    scene.add_shape(Some(parent), Shape::filled(builder.finish(), Paint::solid(colour)));
}

/// How many columns a long line is thinned to, across the plotting area.
///
/// Twice what the widest screen shows across a whole slide, so that a plot on
/// part of one can be magnified by the camera and still have a point in every
/// column. Looking *into* the plot draws it again from all of its points.
const COLUMNS: usize = 8192;

/// A run's points, thinned when there are too many to see.
///
/// A line through a million points is stroked a million times over: forty
/// seconds and gigabytes, for a picture eight thousand columns can hold. Of the
/// points that fall in one column, the first, the last, the highest and the
/// lowest draw the same ink as all of them do, so those are kept, in order.
///
/// Only where `x` never turns back, which is what makes a column's points
/// neighbours along the line, and only past the count where it saves anything.
fn thinned(run: &[(usize, Point)], area: Rect) -> Vec<Point> {
    let whole = || run.iter().map(|(_, at)| *at).collect();
    let forward = run.windows(2).all(|pair| pair[0].1.x <= pair[1].1.x);
    let back = run.windows(2).all(|pair| pair[0].1.x >= pair[1].1.x);
    let width = area.width() / COLUMNS as f64;
    if run.len() <= COLUMNS * 4 || width <= Abs::ZERO || !(forward || back) {
        return whole();
    }
    let column = |at: Point| ((at.x - area.min.x) / width).floor();
    let mut kept = Vec::new();
    let mut from = 0;
    while from < run.len() {
        let here = column(run[from].1);
        let to = from + run[from..].iter().take_while(|(_, at)| column(*at) == here).count();
        let (mut low, mut high) = (from, from);
        for index in from..to {
            if run[index].1.y < run[low].1.y {
                low = index;
            }
            if run[index].1.y > run[high].1.y {
                high = index;
            }
        }
        let mut of_these = [from, low, high, to - 1];
        of_these.sort_unstable();
        for (n, index) in of_these.iter().enumerate() {
            if n == 0 || of_these[n - 1] != *index {
                kept.push(run[*index].1);
            }
        }
        from = to;
    }
    kept
}

/// The part of a segment inside a rectangle, or `None` if none of it is.
///
/// Liang and Barsky's method. An end already inside comes back as it was, bit
/// for bit, so a series that is wholly on the plot is the path it always was.
fn clip_segment(from: Point, to: Point, bound: Rect) -> Option<(Point, Point)> {
    if bound.contains(from) && bound.contains(to) {
        return Some((from, to));
    }
    let (x0, y0) = (from.x.to_pt(), from.y.to_pt());
    let (dx, dy) = (to.x.to_pt() - x0, to.y.to_pt() - y0);
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for (step, room) in [
        (-dx, x0 - bound.min.x.to_pt()),
        (dx, bound.max.x.to_pt() - x0),
        (-dy, y0 - bound.min.y.to_pt()),
        (dy, bound.max.y.to_pt() - y0),
    ] {
        if step == 0.0 {
            // Running along this edge: either wholly on the right side of it,
            // or wholly on the wrong one.
            if room < 0.0 {
                return None;
            }
            continue;
        }
        let t = room / step;
        if step < 0.0 {
            enter = enter.max(t);
        } else {
            leave = leave.min(t);
        }
    }
    // A coordinate that is not a number has no part inside anything. `max` and
    // `min` above step over a NaN rather than carry it, so it has to be asked
    // for here or a segment to nowhere would come back whole.
    if enter > leave || !(dx.is_finite() && dy.is_finite() && x0.is_finite() && y0.is_finite()) {
        return None;
    }
    let at = |t: f64| Point::new(Abs::pt(x0 + dx * t), Abs::pt(y0 + dy * t));
    Some((if enter > 0.0 { at(enter) } else { from }, if leave < 1.0 { at(leave) } else { to }))
}

/// A polygon cut to a rectangle, by Sutherland and Hodgman's method.
fn clip_polygon(outline: &[Point], bound: Rect) -> Vec<Point> {
    // Each edge of the rectangle in turn: which coordinate it tests, where it
    // is, and which side of it is inside.
    let edges: [(bool, f64, bool); 4] = [
        (true, bound.min.x.to_pt(), true),
        (true, bound.max.x.to_pt(), false),
        (false, bound.min.y.to_pt(), true),
        (false, bound.max.y.to_pt(), false),
    ];
    let mut points: Vec<[f64; 2]> = outline.iter().map(|p| [p.x.to_pt(), p.y.to_pt()]).collect();
    for (along_x, edge, keep_above) in edges {
        if points.is_empty() {
            break;
        }
        let coordinate = |p: [f64; 2]| if along_x { p[0] } else { p[1] };
        let inside = |p: [f64; 2]| {
            if keep_above { coordinate(p) >= edge } else { coordinate(p) <= edge }
        };
        let mut next = Vec::with_capacity(points.len() + 4);
        for (n, &current) in points.iter().enumerate() {
            let previous = points[(n + points.len() - 1) % points.len()];
            let crossing = || {
                let t =
                    (edge - coordinate(previous)) / (coordinate(current) - coordinate(previous));
                [
                    previous[0] + (current[0] - previous[0]) * t,
                    previous[1] + (current[1] - previous[1]) * t,
                ]
            };
            match (inside(previous), inside(current)) {
                (true, true) => next.push(current),
                (true, false) => next.push(crossing()),
                (false, true) => {
                    next.push(crossing());
                    next.push(current);
                }
                (false, false) => {}
            }
        }
        points = next;
    }
    points.into_iter().map(|p| Point::new(Abs::pt(p[0]), Abs::pt(p[1]))).collect()
}

/// A plot's key, measured: what it takes to say where it goes before any of it
/// is drawn.
struct Key<'a> {
    legend: &'a Legend,
    /// How big the whole key is, padding included.
    size: Size,
    /// How wide the column of samples is.
    sample: Abs,
    /// How tall each row is.
    row: Abs,
}

/// The space inside a key's edge, and between a sample and its name.
const KEY_GAP: Abs = Abs::pt(5.0);

impl<'a> Key<'a> {
    /// Measures a key for the series that are named, or `None` if none is.
    fn measure(plot: &Plot, legend: &'a Legend, pen: &mut dyn Pen) -> Option<Self> {
        let named: Vec<&Series> = plot.series.iter().filter(|s| s.name.is_some()).collect();
        if named.is_empty() {
            return None;
        }
        // One column of samples, as wide as the widest of them needs: a length
        // of line long enough to show how it is broken, or room for a marker.
        let widest_marker = named
            .iter()
            .filter(|s| s.marker.is_some())
            .map(|s| s.marker_size)
            .fold(Abs::ZERO, Abs::max);
        let sample = if named.iter().any(|s| s.has_line() || s.area.is_some()) {
            Abs::pt(22.0).max(widest_marker + Abs::pt(8.0))
        } else {
            (widest_marker + Abs::pt(4.0)).max(Abs::pt(10.0))
        };

        let mut widest = Abs::ZERO;
        let mut tallest = pen.line().max(widest_marker);
        for series in &named {
            if let Some(name) = &series.name {
                let size = pen.measure(name);
                widest = widest.max(size.width);
                tallest = tallest.max(size.height);
            }
        }
        let rows = named.len() as f64;
        Some(Self {
            legend,
            size: Size::new(
                KEY_GAP + sample + KEY_GAP + widest + KEY_GAP,
                KEY_GAP + tallest * rows + KEY_GAP * (rows - 1.0) + KEY_GAP,
            ),
            sample,
            row: tallest,
        })
    }

    /// Draws the key where the legend says it goes.
    fn draw(
        &self,
        scene: &mut Scene,
        parent: NodeId,
        plot: &Plot,
        area: Rect,
        ink: Color,
        pen: &mut dyn Pen,
    ) {
        // Across: against the named edge of the area, inside it or beside it.
        let x = match (self.legend.outside, self.legend.at.x) {
            (true, _) => area.max.x + GAP,
            (false, Some(HAlign::Left)) => area.min.x + KEY_GAP,
            (false, Some(HAlign::Center)) => area.min.x + (area.width() - self.size.width) / 2.0,
            (false, Some(HAlign::Right) | None) => area.max.x - KEY_GAP - self.size.width,
        };
        // Down: a key beside the data runs from its top edge, since there is no
        // curve there to keep clear of.
        let inset = if self.legend.outside { Abs::ZERO } else { KEY_GAP };
        let y = match self.legend.at.y {
            Some(VAlign::Top) | None => area.min.y + inset,
            Some(VAlign::Horizon) => area.min.y + (area.height() - self.size.height) / 2.0,
            Some(VAlign::Bottom) => area.max.y - inset - self.size.height,
        };
        let frame = Rect::from_origin_size(Point::new(x, y), self.size);

        let group = scene.add_group(Some(parent));
        if let Some(fill) = self.legend.fill {
            scene.add_shape(Some(group), Shape::filled(Path::rect(frame), Paint::solid(fill)));
        }
        if self.legend.boxed {
            scene.add_shape(
                Some(group),
                Shape::stroked(Path::rect(frame), Stroke::new(plot.rule / 2.0), Paint::solid(ink)),
            );
        }

        let mut top = y + KEY_GAP;
        for series in plot.series.iter().filter(|s| s.name.is_some()) {
            let Some(name) = &series.name else { continue };
            let middle = top + self.row / 2.0;
            let (from, to) = (x + KEY_GAP, x + KEY_GAP + self.sample);
            draw_sample(scene, group, series, from, to, middle, self.row);
            pen.draw(scene, group, name, Point::new(to + KEY_GAP, middle), TextAnchor::LEFT, ink);
            top = top + self.row + KEY_GAP;
        }
    }
}

/// Draws what a series looks like, small: the key's half of "this is that".
///
/// Whatever the series draws, and nothing it does not. A scatter is a marker
/// with no line through it, because a line through it would be a statement
/// that the points are joined; a dashed curve is a length of the same dashes.
fn draw_sample(
    scene: &mut Scene,
    parent: NodeId,
    series: &Series,
    from: Abs,
    to: Abs,
    middle: Abs,
    row: Abs,
) {
    if let Some(area) = &series.area {
        let colour = area.colour.unwrap_or_else(|| series.drawn_colour().fade(0.25));
        let half = (row / 2.0).min(Abs::pt(6.0));
        let swatch = Rect::from_corners(
            Point::new(from, if series.has_line() { middle } else { middle - half }),
            Point::new(to, middle + half),
        );
        scene.add_shape(Some(parent), Shape::filled(Path::rect(swatch), Paint::solid(colour)));
    }
    if series.has_line() {
        let path = Path::line(Point::new(from, middle), Point::new(to, middle));
        let path = match series.dash.pattern(series.width, true) {
            Some(pattern) => path.dashed(&pattern, Abs::ZERO),
            None => path,
        };
        scene.add_shape(
            Some(parent),
            Shape::stroked(
                path,
                Stroke::new(series.width).with_cap(LineCap::Round),
                Paint::solid(series.drawn_colour()),
            ),
        );
    }
    if let Some(marker) = series.marker {
        let centre = Point::new(from + (to - from) / 2.0, middle);
        scene.add_shape(Some(parent), marker_shape(marker, centre, series));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Point {
        Point::new(Abs::pt(x), Abs::pt(y))
    }

    fn square() -> Rect {
        Rect::from_corners(at(0.0, 0.0), at(10.0, 10.0))
    }

    #[test]
    fn a_segment_wholly_inside_comes_back_exactly_as_it_was() {
        // Bit for bit, which is what keeps a plot nobody has zoomed into the
        // path it always was.
        let (from, to) = (at(1.0 / 3.0, 2.0), at(7.0, 9.0 / 7.0));
        assert_eq!(clip_segment(from, to, square()), Some((from, to)));
    }

    #[test]
    fn a_segment_crossing_the_edge_is_cut_at_it() {
        let cut = clip_segment(at(5.0, 5.0), at(15.0, 5.0), square()).expect("part of it");
        assert_eq!(cut, (at(5.0, 5.0), at(10.0, 5.0)));
        // And from a long way off, which is the case this exists for: a point
        // a million areas away must not reach the renderer as one.
        let far = clip_segment(at(-1e9, 5.0), at(5.0, 5.0), square()).expect("part of it");
        assert_eq!(far, (at(0.0, 5.0), at(5.0, 5.0)));
    }

    #[test]
    fn a_segment_that_misses_is_not_drawn() {
        assert_eq!(clip_segment(at(-5.0, -5.0), at(-1.0, 20.0), square()), None);
        assert_eq!(clip_segment(at(-5.0, 12.0), at(20.0, 12.0), square()), None);
    }

    #[test]
    fn a_segment_through_two_edges_keeps_the_middle() {
        let cut = clip_segment(at(-5.0, 5.0), at(15.0, 5.0), square()).expect("the middle");
        assert_eq!(cut, (at(0.0, 5.0), at(10.0, 5.0)));
    }

    #[test]
    fn a_polygon_is_cut_to_the_rectangle() {
        let cut =
            clip_polygon(&[at(5.0, 5.0), at(20.0, 5.0), at(20.0, 8.0), at(5.0, 8.0)], square());
        let widest = cut.iter().map(|p| p.x.to_pt()).fold(f64::MIN, f64::max);
        assert_eq!(widest, 10.0);
        assert_eq!(cut.len(), 4);
        // And one that misses altogether leaves nothing to fill.
        let off = clip_polygon(&[at(20.0, 20.0), at(30.0, 20.0), at(30.0, 30.0)], square());
        assert!(off.is_empty(), "{off:?}");
    }

    #[test]
    fn a_note_with_no_side_begins_at_its_point_and_a_chosen_side_stands_off_it() {
        let point = at(100.0, 100.0);
        let (anchor, where_) = beside(point, stage_doc::Align::default(), Abs::pt(10.0));
        assert_eq!((anchor, where_), (TextAnchor::LEFT, point));

        let above_left = stage_doc::Align { x: Some(HAlign::Left), y: Some(VAlign::Top) };
        let (anchor, where_) = beside(point, above_left, Abs::pt(10.0));
        // Up and to the left of the point is the text's *bottom right* corner
        // on it, a little way off.
        assert_eq!(anchor, TextAnchor { x: HAlign::Right, y: VAlign::Bottom });
        assert!(where_.x < point.x && where_.y < point.y, "{where_:?}");
    }

    #[test]
    fn a_line_with_far_more_points_than_columns_keeps_its_shape() {
        let area = Rect::from_origin_size(Point::ZERO, Size::new(Abs::pt(100.0), Abs::pt(50.0)));
        let at = |n: usize, y: f64| (n, Point::new(Abs::pt(n as f64 / 10_000.0), Abs::pt(y)));
        let mut run: Vec<_> = (0..1_000_000).map(|n| at(n, 25.0)).collect();
        // One point of a million, which every-tenth-point would lose.
        run[123_457] = at(123_457, 1.0);
        let kept = thinned(&run, area);
        assert!(kept.len() <= COLUMNS * 4 + 4, "{}", kept.len());
        assert!(kept.contains(&run[123_457].1), "the spike is still there");
        assert_eq!((kept[0], kept[kept.len() - 1]), (run[0].1, run[999_999].1));
        assert!(kept.windows(2).all(|pair| pair[0].x <= pair[1].x), "in order");

        // A plot with no more points than it can show has every one of them.
        assert_eq!(thinned(&run[..5000], area).len(), 5000);
    }
}
