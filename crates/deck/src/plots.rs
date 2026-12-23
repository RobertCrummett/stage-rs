//! Writing a plot.
//!
//! §25 wants native plotting — axes, labels, several series, real numbers and
//! live updates — and the API designed so it can grow. This is that API: the
//! same builder shape as everything else, over the model in `stage_doc::plot`.
//!
//! ```
//! use stage_deck::prelude::*;
//!
//! plot()
//!     .size(inches(7.0), inches(4.0))
//!     .x_label("iteration")
//!     .y_label(text("misfit, ") + math("chi^2"))
//!     .y_range(0.0, 1.0)
//!     .grid()
//!     .legend()
//!     .series(curve("observed", &[[0.0, 1.0], [1.0, 0.6], [2.0, 0.35]]).colour(Color::WHITE))
//!     .guide(yline(0.37).dashed().label(math("1/e")));
//! ```
//!
//! # Every label is content
//!
//! A title, an axis label, a curve's name in the key, a note, a tick an author
//! placed: each takes anything a slide can hold. A string is the common case
//! and reads as one. An equation is `math("1/e")`, the same call that writes
//! one anywhere else — there is no second notation for mathematics inside a
//! plot, and in particular no `$..$`: a dollar sign in a string is a dollar
//! sign.
//!
//! # Why a stated range matters
//!
//! `y_range` is the difference between watching a solver converge and watching
//! a plot rescale. With the range left to the data, every new point can move
//! the axis, and an audience sees the numbers change without the curve
//! appearing to move at all.
//!
//! # A plot can be looked into
//!
//! While it is on screen the wheel over a plot zooms its *ranges* and a drag
//! slides them: the frame stays where the deck put it, the ticks are chosen
//! again for what is showing, and nothing is magnified. A step can say the same
//! thing — see [`crate::zoom_plot`] — and [`PlotBuilder::fixed`] keeps a hand
//! off a plot whose framing is the point.

use stage_core::{Abs, Color};
use stage_doc::plot::{
    Area, Border, Dash, Guide, GuideKind, Legend, Note, Scale, Spread, Tick, Ticks,
};
use stage_doc::{Align, Content, Format, Item, Marker, Plot, Relative, Series};

use crate::IntoContent;

/// An empty plot.
pub fn plot() -> PlotBuilder {
    PlotBuilder { plot: Plot::default() }
}

/// A plot under construction.
#[derive(Clone, Debug)]
pub struct PlotBuilder {
    plot: Plot,
}

impl PlotBuilder {
    /// Names it, so a step can say which plot it means (§17).
    ///
    /// A named plot is a named object like any other: `look_at` frames it,
    /// `hide` hides it, and [`crate::zoom_plot`] says what part of it to show.
    /// One with no name still answers to the wheel.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.plot.name = Some(name.into());
        self
    }

    /// How large it is drawn.
    #[must_use]
    pub fn size(mut self, width: impl Into<Relative>, height: impl Into<Relative>) -> Self {
        self.plot.width = width.into();
        self.plot.height = height.into();
        self
    }

    /// Writes a title over it.
    #[must_use]
    pub fn title(mut self, title: impl IntoContent) -> Self {
        self.plot.title = Some(title.into());
        self
    }

    /// Names the horizontal axis.
    #[must_use]
    pub fn x_label(mut self, label: impl IntoContent) -> Self {
        self.plot.x.label = Some(label.into());
        self
    }

    /// Names the vertical axis.
    #[must_use]
    pub fn y_label(mut self, label: impl IntoContent) -> Self {
        self.plot.y.label = Some(label.into());
        self
    }

    /// Fixes the horizontal range instead of fitting the data.
    ///
    /// From a larger value to a smaller one draws the axis reversed.
    #[must_use]
    pub fn x_range(mut self, lo: f64, hi: f64) -> Self {
        self.plot.x.range = Some((lo, hi));
        self
    }

    /// Fixes the vertical range. See the module note on why this matters for a
    /// live curve.
    ///
    /// From a larger value to a smaller one draws the axis reversed, which is
    /// how a depth axis is drawn.
    #[must_use]
    pub fn y_range(mut self, lo: f64, hi: f64) -> Self {
        self.plot.y.range = Some((lo, hi));
        self
    }

    /// Spaces the horizontal axis by ratio rather than by difference.
    ///
    /// Only positive values have a place on a logarithmic axis; anything else
    /// is left out and reported.
    #[must_use]
    pub fn x_log(mut self) -> Self {
        self.plot.x.scale = Scale::Log;
        self
    }

    /// Spaces the vertical axis by ratio rather than by difference.
    #[must_use]
    pub fn y_log(mut self) -> Self {
        self.plot.y.scale = Scale::Log;
        self
    }

    /// Lets a fitted range reach a fraction of itself past the data at each
    /// end, so the first and last points do not sit on the frame.
    ///
    /// A twentieth is the usual amount. A stated range is never moved by it.
    #[must_use]
    pub fn pad(mut self, fraction: f64) -> Self {
        self.plot.x.pad = fraction;
        self.plot.y.pad = fraction;
        self
    }

    /// Roughly how many ticks each axis gets.
    ///
    /// Roughly, because they fall on round values, and are chosen again for
    /// whatever part of the plot is showing.
    #[must_use]
    pub fn ticks(mut self, x: usize, y: usize) -> Self {
        self.plot.x.ticks = Ticks::About(x);
        self.plot.y.ticks = Ticks::About(y);
        self
    }

    /// Puts a horizontal tick on every multiple of a step.
    #[must_use]
    pub fn x_tick_every(mut self, step: f64) -> Self {
        self.plot.x.ticks = Ticks::Every(step);
        self
    }

    /// Puts a vertical tick on every multiple of a step.
    #[must_use]
    pub fn y_tick_every(mut self, step: f64) -> Self {
        self.plot.y.ticks = Ticks::Every(step);
        self
    }

    /// Puts the horizontal ticks exactly where they are given.
    ///
    /// Each is a value, or a value and what it should read:
    ///
    /// ```
    /// # use stage_deck::prelude::*;
    /// use std::f64::consts::PI;
    /// plot()
    ///     .x_ticks_at([0.0, 1.0, 2.0])
    ///     .x_ticks_at([(0.0, math("0")), (PI / 2.0, math("pi/2")), (PI, math("pi"))]);
    /// ```
    ///
    /// None at all is how an axis is left unmarked.
    #[must_use]
    pub fn x_ticks_at<I, T>(mut self, ticks: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<Tick>,
    {
        self.plot.x.ticks = Ticks::At(ticks.into_iter().map(Into::into).collect());
        self
    }

    /// Puts the vertical ticks exactly where they are given. See
    /// [`Self::x_ticks_at`].
    #[must_use]
    pub fn y_ticks_at<I, T>(mut self, ticks: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<Tick>,
    {
        self.plot.y.ticks = Ticks::At(ticks.into_iter().map(Into::into).collect());
        self
    }

    /// Draws minor ticks between the major ones on both axes: this many in
    /// each gap.
    #[must_use]
    pub fn minor_ticks(mut self, between: usize) -> Self {
        self.plot.x.minor = between;
        self.plot.y.minor = between;
        self
    }

    /// Writes the horizontal ticks with a fixed number of decimals.
    #[must_use]
    pub fn x_decimals(mut self, places: usize) -> Self {
        self.plot.x.format.get_or_insert_with(Format::default).decimals = Some(places);
        self
    }

    /// Writes the vertical ticks with a fixed number of decimals.
    #[must_use]
    pub fn y_decimals(mut self, places: usize) -> Self {
        self.plot.y.format.get_or_insert_with(Format::default).decimals = Some(places);
        self
    }

    /// Writes something after every horizontal tick's number: a unit, a `%`.
    #[must_use]
    pub fn x_unit(mut self, suffix: impl Into<String>) -> Self {
        self.plot.x.format.get_or_insert_with(Format::default).suffix = suffix.into();
        self
    }

    /// Writes something after every vertical tick's number.
    #[must_use]
    pub fn y_unit(mut self, suffix: impl Into<String>) -> Self {
        self.plot.y.format.get_or_insert_with(Format::default).suffix = suffix.into();
        self
    }

    /// Draws a grid line at every major tick.
    #[must_use]
    pub fn grid(mut self) -> Self {
        self.plot.x.grid = true;
        self.plot.y.grid = true;
        self
    }

    /// Draws a grid line at every horizontal tick only: upright lines.
    #[must_use]
    pub fn x_grid(mut self) -> Self {
        self.plot.x.grid = true;
        self
    }

    /// Draws a grid line at every vertical tick only: level lines.
    #[must_use]
    pub fn y_grid(mut self) -> Self {
        self.plot.y.grid = true;
        self
    }

    /// Draws a fainter grid line at every minor tick as well.
    ///
    /// Nothing to draw unless the axis has minor ticks: ask for some with
    /// [`Self::minor_ticks`], or use a logarithmic axis, which has its own.
    #[must_use]
    pub fn minor_grid(mut self) -> Self {
        self.plot.x.minor_grid = true;
        self.plot.y.minor_grid = true;
        self
    }

    /// Rules all four sides of the plotting area rather than two.
    #[must_use]
    pub fn framed(mut self) -> Self {
        self.plot.border = Border::Box;
        self
    }

    /// Leaves the horizontal axis undrawn: no rule, no ticks, no numbers.
    #[must_use]
    pub fn hide_x_axis(mut self) -> Self {
        self.plot.x.visible = false;
        self
    }

    /// Leaves the vertical axis undrawn.
    #[must_use]
    pub fn hide_y_axis(mut self) -> Self {
        self.plot.y.visible = false;
        self
    }

    /// Ticks the horizontal axis without numbering it: a plot stacked over
    /// another of the same ground, whose numbers are the one below's.
    #[must_use]
    pub fn hide_x_numbers(mut self) -> Self {
        self.plot.x.numbered = false;
        self
    }

    /// Ticks the vertical axis without numbering it.
    #[must_use]
    pub fn hide_y_numbers(mut self) -> Self {
        self.plot.y.numbered = false;
        self
    }

    /// Sets the colour of the axes, ticks and their labels.
    ///
    /// Left alone it takes the text colour in force, which is what a deck
    /// usually wants: a plot on a dark slide should be light without being told.
    #[must_use]
    pub fn ink(mut self, colour: Color) -> Self {
        self.plot.ink = Some(colour);
        self
    }

    /// How thick the axes are ruled. The grid follows at half of it.
    #[must_use]
    pub fn rule(mut self, width: Abs) -> Self {
        self.plot.rule = width;
        self
    }

    /// Paints the plotting area, behind the grid and the data.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.plot.fill = Some(colour);
        self
    }

    /// The size its labels are set at.
    ///
    /// Left alone it is two fifths of the text around it; `em(0.5)` is half.
    #[must_use]
    pub fn text_size(mut self, size: impl Into<Relative>) -> Self {
        self.plot.text_size = Some(size.into());
        self
    }

    /// How long a tick mark is. Nothing draws none and keeps the numbers.
    #[must_use]
    pub fn tick_length(mut self, length: Abs) -> Self {
        self.plot.tick_length = length;
        self
    }

    /// Points the tick marks into the plotting area rather than out of it.
    #[must_use]
    pub fn ticks_inward(mut self) -> Self {
        self.plot.ticks_inward = true;
        self
    }

    /// Draws a key to the series that are named, in the top right corner.
    ///
    /// Asked for rather than assumed: a plot of one curve under a title that
    /// names it does not need one. Each entry shows what its series draws — a
    /// length of its line, its marker, or both.
    #[must_use]
    pub fn legend(mut self) -> Self {
        self.plot.legend.get_or_insert_with(Legend::default);
        self
    }

    /// Draws the key in a corner or against an edge of the plotting area:
    /// `Bottom + Left`, `Top + Center`.
    #[must_use]
    pub fn legend_at(mut self, at: impl Into<Align>) -> Self {
        self.plot.legend.get_or_insert_with(Legend::default).at = at.into();
        self
    }

    /// Draws the key beside the plotting area rather than over it.
    ///
    /// For a plot whose curves reach every corner: the data gives up some
    /// width and none of it is covered.
    #[must_use]
    pub fn legend_outside(mut self) -> Self {
        self.plot.legend.get_or_insert_with(Legend::default).outside = true;
        self
    }

    /// Rules a box round the key.
    #[must_use]
    pub fn legend_boxed(mut self) -> Self {
        self.plot.legend.get_or_insert_with(Legend::default).boxed = true;
        self
    }

    /// Paints behind the key, so it reads over a grid or a curve.
    #[must_use]
    pub fn legend_fill(mut self, colour: Color) -> Self {
        self.plot.legend.get_or_insert_with(Legend::default).fill = Some(colour);
        self
    }

    /// Leaves the key out, which is how a plot starts.
    #[must_use]
    pub fn no_legend(mut self) -> Self {
        self.plot.legend = None;
        self
    }

    /// Adds a curve or a scatter.
    #[must_use]
    pub fn series(mut self, series: impl Into<Series>) -> Self {
        self.plot.series.push(series.into());
        self
    }

    /// Adds many, from anything that iterates.
    #[must_use]
    pub fn all<I, S>(mut self, series: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Series>,
    {
        self.plot.series.extend(series.into_iter().map(Into::into));
        self
    }

    /// Writes a note at a point in the plot's own units (§54).
    ///
    /// The note begins at the point. [`Self::note_on`] puts it on another side.
    #[must_use]
    pub fn note(mut self, at: [f64; 2], text: impl IntoContent) -> Self {
        self.plot.notes.push(Note { at, text: text.into(), colour: None, side: Align::default() });
        self
    }

    /// Writes a note in a colour of its own.
    #[must_use]
    pub fn coloured_note(mut self, at: [f64; 2], text: impl IntoContent, colour: Color) -> Self {
        self.plot.notes.push(Note {
            at,
            text: text.into(),
            colour: Some(colour),
            side: Align::default(),
        });
        self
    }

    /// Writes a note on a chosen side of its point: `Top + Left` is up and to
    /// the left of it, `Bottom` is under it.
    ///
    /// For a note that would otherwise sit on the curve it is about.
    #[must_use]
    pub fn note_on(mut self, side: impl Into<Align>, at: [f64; 2], text: impl IntoContent) -> Self {
        self.plot.notes.push(Note { at, text: text.into(), colour: None, side: side.into() });
        self
    }

    /// Adds a reference line or a shaded span. See [`xline`], [`yline`],
    /// [`xspan`] and [`yspan`].
    #[must_use]
    pub fn guide(mut self, guide: impl Into<Guide>) -> Self {
        self.plot.guides.push(guide.into());
        self
    }

    /// Keeps the presenter's hand off it: the wheel and a drag go to the slide.
    ///
    /// For a figure whose framing is the point being made.
    #[must_use]
    pub fn fixed(mut self) -> Self {
        self.plot.fixed = true;
        self
    }

    /// Draws a figure in the plotting area, under everything else, over the
    /// ground it covers: `extent` takes west, south, east, north, as
    /// [`crate::Figure::plane`] does.
    ///
    /// A map with axes. Looking into the plot takes the figure with it while
    /// the ticks are chosen again for what is showing, so the numbers stay
    /// true however far in anybody goes. With no range stated, the plot covers
    /// the figure edge to edge.
    #[must_use]
    pub fn image(mut self, path: impl Into<String>, extent: stage_core::Extent) -> Self {
        self.plot.images.push(stage_doc::Underlay { path: path.into(), extent, plane: None });
        self
    }

    /// [`Self::image`], the figure declaring that it depicts `plane` over
    /// `extent` (§19b): the pointer over it is then somewhere on that plane, as
    /// over any figure that declared one -- which a program that follows the
    /// pointer is told, however far the plot has been looked into.
    #[must_use]
    pub fn image_on(
        mut self,
        path: impl Into<String>,
        extent: stage_core::Extent,
        plane: impl Into<String>,
    ) -> Self {
        self.plot.images.push(stage_doc::Underlay {
            path: path.into(),
            extent,
            plane: Some(plane.into()),
        });
        self
    }

    /// Looks into this plot together with every other plot given the same
    /// link: a wheel, a drag, Escape or a step on any one of them, and the
    /// others show the same ranges.
    ///
    /// Three maps of one ground stacked to be compared, each with its axes.
    #[must_use]
    pub fn link(mut self, link: impl Into<String>) -> Self {
        self.plot.link = Some(link.into());
        self
    }

    /// Says the pointer over this plot is drawn by the slide: a live program
    /// following it marks the place its own way (a window round it, say). The
    /// system pointer is hidden over the plotting area, and no crosshair or
    /// cross is drawn for it here or on the plots it is linked to; they still
    /// zoom together.
    #[must_use]
    pub fn pointer_drawn(mut self) -> Self {
        self.plot.pointer_drawn = true;
        self
    }

    /// Rules the axes, the frame and the ticks in a colour of their own, and
    /// leaves the numbers in [`Self::ink`]'s.
    #[must_use]
    pub fn rule_ink(mut self, colour: Color) -> Self {
        self.plot.rule_ink = Some(colour);
        self
    }

    /// Makes [`Self::size`] the plotting area's, with the numbers, the axis
    /// labels and the title drawn outside it.
    ///
    /// For plots that must meet something exactly — stacked to be read
    /// against each other, or laid over a figure — whatever their numbers
    /// say: by default the area is what the margins leave, and the margins
    /// widen as zooming lengthens the numbers.
    #[must_use]
    pub fn size_is_area(mut self) -> Self {
        self.plot.size_is_area = true;
        self
    }

    /// Keeps the two axes in proportion when the plot is zoomed: every zoom
    /// moves both by the same factor, over the numbers as well as the data.
    ///
    /// For a map, where a kilometre across must stay a kilometre up. By
    /// default a wheel over a plot's numbers zooms that axis alone, which is
    /// what a curve wants and what stretches a map out of shape.
    #[must_use]
    pub fn keep_aspect(mut self) -> Self {
        self.plot.keep_aspect = true;
        self
    }

    /// Draws a scale bar in the lower left corner of a map, given how many
    /// metres one unit of the horizontal axis is: `1000.0` for a map in
    /// kilometres.
    ///
    /// A close-up with its numbers hidden, where the size of what is shown is
    /// the point: the bar is a round length, about a fifth of the width
    /// showing, chosen and labelled again for every view, so a wheel that
    /// zooms the map changes "2 km" to "500 m" rather than leaving a bar that
    /// lies.
    #[must_use]
    pub fn scale_bar(mut self, metres_per_unit: f64) -> Self {
        self.plot.scale_bar = Some(metres_per_unit);
        self
    }

    /// Puts the scale bar ([`PlotBuilder::scale_bar`]) in the lower right
    /// corner instead of the lower left, for a map whose lower left holds
    /// something else: a mark on its frame, a key.
    #[must_use]
    pub fn scale_bar_right(mut self) -> Self {
        self.plot.scale_bar_right = true;
        self
    }

    /// Boxes, on this plot, what the plot named `name` on the same slide is
    /// showing: a drag here moves the box and that plot with it, the wheel
    /// here makes the box larger or smaller, and Escape here sends that plot
    /// back to where the deck put it. Looking into that plot moves the box.
    ///
    /// A whole survey beside a close-up of part of it: the close-up's ground
    /// is boxed on the whole, and dragging the box shows another part. This
    /// plot is never looked into itself, and its units must be the close-up's.
    #[must_use]
    pub fn locates(mut self, name: impl Into<String>) -> Self {
        self.plot.locates = Some(name.into());
        self
    }

    /// Boxes, on this plot, what the plot named `name` is showing, when that
    /// plot is drawn in other coordinates: a point `(x, y)` of it is at
    /// `(m[0][0] x + m[0][1] y + t[0], m[1][0] x + m[1][1] y + t[1])` here.
    ///
    /// [`Self::locates`] with a map between the two: a survey's lines drawn
    /// across a close-up in the survey's own frame -- along and across the
    /// lines, in kilometres -- boxed on a map in eastings and northings, where
    /// the box is the close-up's view turned to lie along the lines. Every
    /// gesture behaves as it does under `locates`: a drag here moves the box
    /// and the close-up with it, the movement taken back through the map; a
    /// drag that takes hold outside the box (outside the turned box itself,
    /// not its bounds) first brings the box to the hand. Crosses on the two
    /// are carried through the map. A matrix that cannot be undone (its
    /// determinant zero, or a number not finite) is refused when the deck is
    /// laid out, and the plot drawn without its box.
    ///
    /// ```
    /// # use stage_deck::prelude::*;
    /// // The close-up's x along lines at 129 degrees from north, y across them,
    /// // both in km from (570.9, 6739.3) on the map.
    /// let (s, c) = (129f64.to_radians().sin(), 129f64.to_radians().cos());
    /// plot().name("map").locates_mapped("closeup", [[s, c], [c, -s]], [570.9, 6739.3]);
    /// ```
    #[must_use]
    pub fn locates_mapped(
        mut self,
        name: impl Into<String>,
        matrix: [[f64; 2]; 2],
        offset: [f64; 2],
    ) -> Self {
        self.plot.locates = Some(name.into());
        self.plot.locates_map = Some(stage_doc::LocateMap { matrix, offset });
        self
    }
}

impl From<PlotBuilder> for Content {
    fn from(builder: PlotBuilder) -> Self {
        Self::single(Item::Plot(Box::new(builder.plot)))
    }
}

impl<T: Into<Content>> core::ops::Add<T> for PlotBuilder {
    type Output = Content;

    fn add(self, other: T) -> Content {
        Content::from(self) + other
    }
}

/// A named line through a set of points.
///
/// The name is what the key calls it, and is content: `curve(math("e^(-x)"),
/// &points)` keys a curve by its equation.
pub fn curve(name: impl IntoContent, points: &[[f64; 2]]) -> SeriesBuilder {
    SeriesBuilder {
        series: Series { name: Some(name.into()), points: points.to_vec(), ..Series::default() },
    }
}

/// A line with no name, and so no place in the legend.
pub fn line(points: &[[f64; 2]]) -> SeriesBuilder {
    SeriesBuilder { series: Series { points: points.to_vec(), ..Series::default() } }
}

/// Points with no line between them.
pub fn scatter(name: impl IntoContent, points: &[[f64; 2]]) -> SeriesBuilder {
    SeriesBuilder {
        series: Series {
            name: Some(name.into()),
            points: points.to_vec(),
            width: Abs::ZERO,
            marker: Some(Marker::Dot),
            ..Series::default()
        },
    }
}

/// A series under construction.
#[derive(Clone, Debug)]
pub struct SeriesBuilder {
    series: Series,
}

impl SeriesBuilder {
    /// What the key calls it, for a series made with [`line`].
    #[must_use]
    pub fn name(mut self, name: impl IntoContent) -> Self {
        self.series.name = Some(name.into());
        self
    }

    /// What colour it is drawn in.
    #[must_use]
    pub fn colour(mut self, colour: Color) -> Self {
        self.series.colour = Some(colour);
        self
    }

    /// How thick the line is. Zero draws none, which is a scatter.
    #[must_use]
    pub fn width(mut self, width: Abs) -> Self {
        self.series.width = width;
        self
    }

    /// Breaks the line into dashes.
    #[must_use]
    pub fn dashed(self) -> Self {
        self.dash(Dash::Dashed)
    }

    /// Breaks the line into dots.
    #[must_use]
    pub fn dotted(self) -> Self {
        self.dash(Dash::Dotted)
    }

    /// Breaks the line, or mends it.
    #[must_use]
    pub fn dash(mut self, dash: Dash) -> Self {
        self.series.dash = dash;
        self
    }

    /// What to draw at each point.
    #[must_use]
    pub fn marker(mut self, marker: Marker) -> Self {
        self.series.marker = Some(marker);
        self
    }

    /// How large a marker is.
    #[must_use]
    pub fn marker_size(mut self, size: Abs) -> Self {
        self.series.marker_size = size;
        self
    }

    /// Lets a marker grow as the plot is looked into: drawn at its size times
    /// the plot's magnification to this power, and never smaller than its size.
    ///
    /// Without it a marker is as big at any zoom (§19d), which is right for a
    /// curve's points and wrong for a map of stations, whose dots are specks
    /// between them once a presenter zooms in. A half doubles a marker at four
    /// times; one keeps it the same size against the data.
    #[must_use]
    pub fn marker_grows(mut self, power: f64) -> Self {
        self.series.marker_growth = power;
        self
    }

    /// Makes this the series a live series sent to the plot's region fills,
    /// rather than the first: so it can be drawn last, over the others.
    #[must_use]
    pub fn live(mut self) -> Self {
        self.series.live = true;
        self
    }

    /// Takes a point that is not a number for a break in the line, put there
    /// on purpose, and so not one to report.
    ///
    /// A set of segments as one series, each ended by a NaN: every planned
    /// station joined to where it was delivered. Without it a NaN is read as
    /// a solver that diverged, and the deck is told how many were left out.
    #[must_use]
    pub fn gaps(mut self) -> Self {
        self.series.gaps = true;
        self
    }

    /// Fills between the curve and a level, in the series' own colour, mostly
    /// transparent.
    #[must_use]
    pub fn fill_to(mut self, level: f64) -> Self {
        let colour = self.series.area.and_then(|area| area.colour);
        self.series.area = Some(Area { to: level, colour });
        self
    }

    /// Chooses the colour the fill is painted in.
    #[must_use]
    pub fn fill_colour(mut self, colour: Color) -> Self {
        let to = self.series.area.map_or(0.0, |area| area.to);
        self.series.area = Some(Area { to, colour: Some(colour) });
        self
    }

    /// Draws a whisker at each point: this far below it and this far above.
    ///
    /// One number per point. Fewer, and the last is used for the rest — so a
    /// single number is the same uncertainty throughout.
    #[must_use]
    pub fn error(self, either_side: &[f64]) -> Self {
        self.errors(either_side, either_side)
    }

    /// Draws a whisker at each point that reaches differently down and up.
    #[must_use]
    pub fn errors(mut self, below: &[f64], above: &[f64]) -> Self {
        self.series.spread =
            Some(Spread { below: below.to_vec(), above: above.to_vec(), band: false });
        self
    }

    /// Shades the region this far either side of the curve.
    ///
    /// The same numbers [`Self::error`] takes, drawn as a band rather than as
    /// a whisker at each point: what a curve sampled too finely for whiskers
    /// wants.
    #[must_use]
    pub fn band(self, either_side: &[f64]) -> Self {
        self.bands(either_side, either_side)
    }

    /// Shades a region that reaches differently below the curve and above it.
    #[must_use]
    pub fn bands(mut self, below: &[f64], above: &[f64]) -> Self {
        self.series.spread =
            Some(Spread { below: below.to_vec(), above: above.to_vec(), band: true });
        self
    }
}

impl From<SeriesBuilder> for Series {
    fn from(builder: SeriesBuilder) -> Self {
        builder.series
    }
}

/// An upright reference line at a horizontal value.
pub fn xline(at: f64) -> GuideBuilder {
    GuideBuilder::new(GuideKind::AtX(at))
}

/// A level reference line at a vertical value: a threshold, a noise floor.
pub fn yline(at: f64) -> GuideBuilder {
    GuideBuilder::new(GuideKind::AtY(at))
}

/// A shaded span between two horizontal values: the interval a fit was made
/// over, the window a filter passes.
pub fn xspan(from: f64, to: f64) -> GuideBuilder {
    GuideBuilder::new(GuideKind::SpanX(from, to))
}

/// A shaded span between two vertical values.
pub fn yspan(from: f64, to: f64) -> GuideBuilder {
    GuideBuilder::new(GuideKind::SpanY(from, to))
}

/// A reference line or span under construction.
#[derive(Clone, Debug)]
pub struct GuideBuilder {
    guide: Guide,
}

impl GuideBuilder {
    fn new(kind: GuideKind) -> Self {
        Self {
            guide: Guide {
                kind,
                colour: None,
                width: Abs::pt(1.0),
                dash: Dash::Solid,
                label: None,
            },
        }
    }

    /// What colour it is drawn in. Left alone, a line takes the plot's ink and
    /// a span a faint wash of it.
    #[must_use]
    pub fn colour(mut self, colour: Color) -> Self {
        self.guide.colour = Some(colour);
        self
    }

    /// How thick a line is.
    #[must_use]
    pub fn width(mut self, width: Abs) -> Self {
        self.guide.width = width;
        self
    }

    /// Breaks a line into dashes.
    #[must_use]
    pub fn dashed(self) -> Self {
        self.dash(Dash::Dashed)
    }

    /// Breaks a line into dots.
    #[must_use]
    pub fn dotted(self) -> Self {
        self.dash(Dash::Dotted)
    }

    /// Breaks a line, or mends it.
    #[must_use]
    pub fn dash(mut self, dash: Dash) -> Self {
        self.guide.dash = dash;
        self
    }

    /// Writes something beside a line.
    #[must_use]
    pub fn label(mut self, label: impl IntoContent) -> Self {
        self.guide.label = Some(label.into());
        self
    }
}

impl From<GuideBuilder> for Guide {
    fn from(builder: GuideBuilder) -> Self {
        builder.guide
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    fn built(builder: PlotBuilder) -> Plot {
        let Item::Plot(plot) = Content::from(builder).items.remove(0) else {
            panic!("expected a plot")
        };
        *plot
    }

    #[test]
    fn a_plot_is_content_and_goes_where_content_goes() {
        // Which is what makes it participate in placement, states, the camera
        // and PDF export without any of them knowing what a plot is.
        let slide = content![place(Top + Left).body(plot().series(line(&[[0.0, 0.0]])))];
        assert_eq!(slide.items.len(), 1);
    }

    #[test]
    fn a_series_keeps_the_points_it_was_given() {
        let plot = built(plot().series(curve("misfit", &[[0.0, 1.0], [1.0, 0.5]])));
        assert_eq!(plot.series.len(), 1);
        assert_eq!(plot.series[0].points, [[0.0, 1.0], [1.0, 0.5]]);
        assert_eq!(plot.series[0].name, Some(Content::from("misfit")));
    }

    #[test]
    fn a_scatter_has_markers_and_no_line() {
        let plot = built(plot().series(scatter("readings", &[[0.0, 1.0]])));
        assert_eq!(plot.series[0].width, Abs::ZERO);
        assert_eq!(plot.series[0].marker, Some(Marker::Dot));
        assert!(!plot.series[0].has_line());
    }

    #[test]
    fn an_unnamed_line_stays_out_of_the_legend() {
        let plot = built(plot().series(line(&[[0.0, 0.0], [1.0, 1.0]])));
        assert!(plot.series[0].name.is_none());
    }

    #[test]
    fn series_can_be_generated() {
        // A plot per column of a data file needs a loop, not a feature.
        let plot = built(plot().all((0..4).map(|n| {
            curve(format!("run {n}"), &[[0.0, f64::from(n)], [1.0, f64::from(n) * 2.0]])
        })));
        assert_eq!(plot.series.len(), 4);
    }

    #[test]
    fn a_stated_range_survives_into_the_model() {
        // The setting that stops the axes jumping while a live curve grows.
        let plot = built(plot().y_range(0.0, 1.0).x_range(0.0, 100.0));
        assert_eq!(plot.y.range, Some((0.0, 1.0)));
        assert_eq!(plot.x.range, Some((0.0, 100.0)));
    }

    #[test]
    fn notes_carry_their_own_colour_when_given_one() {
        let plot = built(plot().note([1.0, 2.0], "here").coloured_note(
            [3.0, 4.0],
            "and here",
            Color::RED,
        ));
        assert_eq!(plot.notes.len(), 2);
        assert!(plot.notes[0].colour.is_none());
        assert_eq!(plot.notes[1].colour, Some(Color::RED));
    }

    #[test]
    fn the_default_axis_is_left_to_fit_the_data() {
        let axis = stage_doc::plot::Axis::default();
        assert!(axis.range.is_none());
        assert!(!axis.grid);
    }

    #[test]
    fn a_legend_is_drawn_only_when_it_is_asked_for() {
        // Named series alone do not ask for one: a name is also what a live
        // update and a reader of the source know the curve by.
        let named = curve("observed", &[[0.0, 0.0], [1.0, 1.0]]);
        assert!(built(plot().series(named.clone())).legend.is_none());
        assert!(built(plot().series(named.clone()).legend()).legend.is_some());
        // And any of its settings is a way of asking.
        let placed = built(plot().series(named.clone()).legend_at(Bottom + Left));
        assert_eq!(placed.legend.map(|legend| legend.at), Some(Bottom + Left));
        // The last word wins, whichever way round.
        assert!(built(plot().series(named).legend().no_legend()).legend.is_none());
    }

    #[test]
    fn a_label_is_content_so_it_can_be_an_equation() {
        // The answer to "how do I label a curve with an equation": the same
        // call that writes one anywhere else.
        let plot = built(
            plot()
                .title(text("Decay").bold())
                .x_label(text("offset, ") + math("x"))
                .series(curve(math("e^(-x/tau)"), &[[0.0, 1.0]]))
                .note([2.4, 0.37], math("1/e")),
        );
        let is_maths =
            |content: &Content| content.items.iter().any(|item| matches!(item, Item::Math { .. }));
        assert!(is_maths(plot.series[0].name.as_ref().expect("a name")));
        assert!(is_maths(&plot.notes[0].text));
        assert!(is_maths(plot.x.label.as_ref().expect("a label")));
        assert!(plot.title.is_some());
    }

    #[test]
    fn a_string_label_is_words_and_a_dollar_sign_is_a_dollar_sign() {
        // No second notation for mathematics hides inside a string.
        let plot = built(plot().note([0.0, 0.0], "$1/e$"));
        assert_eq!(plot.notes[0].text, Content::from("$1/e$"));
    }

    #[test]
    fn ticks_can_be_placed_and_told_what_to_read() {
        let plot = built(
            plot().x_ticks_at([0.0, 0.5]).y_ticks_at([(0.0, "none"), (1.0, "all")]).minor_ticks(4),
        );
        let Ticks::At(x) = &plot.x.ticks else { panic!("placed ticks") };
        assert_eq!(x.len(), 2);
        assert!(x[0].label.is_none(), "a bare value reads as itself");
        let Ticks::At(y) = &plot.y.ticks else { panic!("placed ticks") };
        assert_eq!(y[1].label, Some(Content::from("all")));
        assert_eq!((plot.x.minor, plot.y.minor), (4, 4));
    }

    #[test]
    fn a_tick_format_is_built_up_a_setting_at_a_time() {
        let plot = built(plot().y_decimals(1).y_unit("%"));
        let format = plot.y.format.expect("a format");
        assert_eq!(format.apply(12.34), "12.3%");
        assert!(plot.x.format.is_none(), "the other axis was not asked about");
    }

    #[test]
    fn a_series_says_how_it_is_drawn() {
        let series: Series = curve("fit", &[[0.0, 1.0]])
            .dashed()
            .marker(Marker::Ring)
            .fill_to(0.0)
            .error(&[0.1])
            .into();
        assert_eq!(series.dash, Dash::Dashed);
        assert_eq!(series.marker, Some(Marker::Ring));
        assert_eq!(series.area.map(|area| area.to), Some(0.0));
        let spread = series.spread.expect("an uncertainty");
        assert!(!spread.band);
        assert_eq!(spread.above_at(5), 0.1, "one number is the same throughout");
    }

    #[test]
    fn a_fill_keeps_its_colour_and_its_level_whichever_is_said_first() {
        let one: Series = line(&[]).fill_to(2.0).fill_colour(Color::RED).into();
        let other: Series = line(&[]).fill_colour(Color::RED).fill_to(2.0).into();
        assert_eq!(one.area, other.area);
        assert_eq!(one.area, Some(Area { to: 2.0, colour: Some(Color::RED) }));
    }

    #[test]
    fn a_guide_is_a_line_or_a_span_with_a_label() {
        let plot =
            built(plot().guide(yline(0.37).dashed().label(math("1/e"))).guide(xspan(1.0, 2.0)));
        assert_eq!(plot.guides.len(), 2);
        assert_eq!(plot.guides[0].kind, GuideKind::AtY(0.37));
        assert_eq!(plot.guides[0].dash, Dash::Dashed);
        assert!(plot.guides[0].label.is_some());
        assert_eq!(plot.guides[1].kind, GuideKind::SpanX(1.0, 2.0));
    }

    #[test]
    fn a_plot_answers_to_a_hand_unless_it_is_fixed() {
        assert!(!built(plot()).fixed);
        assert!(built(plot().fixed()).fixed);
        assert_eq!(built(plot().name("decay")).name.as_deref(), Some("decay"));
    }
}
