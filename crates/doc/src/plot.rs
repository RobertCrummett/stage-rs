//! Plots, as data.
//!
//! §25 is emphatic that a scientific plot must not become a screenshot: the
//! scene should understand axes, ticks, labels, curves, markers, legends and
//! annotations, so that a plot can be zoomed into, animated, and fed new
//! numbers while it is on screen.
//!
//! This is the document-level half of that — what a plot *is*. Turning it into
//! geometry needs a font to measure the tick labels, so it belongs to layout
//! (§64), the same way mathematics and SVG do.
//!
//! # A plot is a window onto data
//!
//! What a plot shows is two ranges, and nothing else about it depends on how
//! far in anybody has gone: [`Plot::ranges_under`] takes a [`View`] and answers
//! with the ranges to draw, and everything downstream — the ticks, the grid,
//! where a point lands — is a function of those. So "zoom into the knee of the
//! curve" is a different pair of ranges handed to the same lowering, the ticks
//! come out at round values for whatever is now showing, and the axes stay on
//! the edges of the frame because that is where an axis is drawn. Nothing is
//! magnified, which is the difference between a plot and a picture of one.
//!
//! # What is configurable, and what is not here
//!
//! The surface is deliberately broad — scales, ticks, grids, line styles,
//! markers, fills, uncertainty, reference lines, a legend that can be put
//! anywhere — because a figure is read for its details and the author is the
//! one who knows which matter. What stays out is anything that is *arithmetic
//! on the data*: binning, fitting, smoothing. A deck does those in Rust
//! (§15b), and an engine that owned them would own their opinions too.
//!
//! Every label is [`Content`] rather than a string, so an axis can be called
//! `math("rho_a")`, a curve can be keyed by its equation, and a tick can read
//! `math("pi/2")`. A string is still content, so a deck that wrote words wrote
//! nothing differently.

use stage_core::{Abs, Color};

use crate::{Align, Content, Format, HAlign, Item, Relative, VAlign};

/// A plot.
#[derive(Clone, PartialEq, Debug)]
pub struct Plot {
    /// What a step and a `resume:` line call it (§17).
    ///
    /// Optional: a plot with no name is still a plot, and still answers to the
    /// wheel. A name is what lets a *step* say which plot it means and what
    /// carries a view found by hand across a rebuild by more than its position
    /// on the slide.
    pub name: Option<String>,
    /// How wide it is drawn.
    pub width: Relative,
    /// How tall.
    pub height: Relative,
    /// What is written over it.
    pub title: Option<Content>,
    /// The horizontal axis.
    pub x: Axis,
    /// The vertical axis.
    pub y: Axis,
    /// What is drawn, back to front.
    pub series: Vec<Series>,
    /// Notes placed in data coordinates.
    pub notes: Vec<Note>,
    /// Reference lines and shaded spans, drawn behind the data.
    pub guides: Vec<Guide>,
    /// Colour of the axes, ticks and their labels.
    ///
    /// `None` takes the text colour in force, which is what a deck usually
    /// wants: a plot on a dark slide should be light without being told.
    pub ink: Option<Color>,
    /// Thickness of the axis lines.
    pub rule: Abs,
    /// The key to the series, if the deck asked for one.
    ///
    /// `None` by default. A plot of one curve under a title that names it does
    /// not need a key, and one drawn over the data unasked is ink in the way of
    /// the thing the plot is for.
    pub legend: Option<Legend>,
    /// Which edges of the plotting area are ruled.
    pub border: Border,
    /// What is painted behind the data, if anything.
    pub fill: Option<Color>,
    /// The size its labels are set at, where `1em` is the text around it.
    ///
    /// `None` is two fifths of that. Tick labels are set well down from the
    /// prose: a plot labelled at slide size is unreadable *as a plot*, because
    /// the numbers dominate the data they are there to explain.
    pub text_size: Option<Relative>,
    /// How long a tick mark is.
    pub tick_length: Abs,
    /// Whether tick marks point into the plotting area rather than out of it.
    pub ticks_inward: bool,
    /// Whether the presenter's hand is kept off it.
    ///
    /// A plot answers to the wheel and to a drag unless this is set. Set it for
    /// a figure whose framing is the point being made, where a stray gesture
    /// in front of a room would unmake it.
    pub fixed: bool,
    /// Figures drawn in the plotting area under everything else, each where
    /// the ground it covers falls under the ranges showing.
    ///
    /// A map with axes: the plot is zoomed and the figure goes with it, while
    /// the ticks are chosen again at round values for what is showing. That is
    /// what a picture of a map cannot do once somebody looks into it — its
    /// numbers stay where they were printed and stop being true.
    pub images: Vec<Underlay>,
    /// The name of the plots this one is looked into with, if any.
    ///
    /// Plots that share one show the same ranges: a wheel or a drag on any of
    /// them, Escape, or a step that names one, and the others follow — as
    /// windows on one coordinate plane do.
    pub link: Option<String>,
    /// Whether the pointer over its plotting area is drawn by the slide rather
    /// than by the system: a live program following the pointer (`Program::
    /// follows_pointer`) that marks where it is in its own way. The system
    /// pointer is hidden there, and neither it nor the plots this one is joined
    /// to draw a crosshair or a cross for it (§25) -- two marks for one place,
    /// one of them the wrong shape. Joined plots still look together.
    pub pointer_drawn: bool,
    /// Colour of the rules — the axes or frame, and the ticks — where it is not
    /// the numbers' own. `None` rules them in [`Plot::ink`].
    pub rule_ink: Option<Color>,
    /// Whether the size the plot is given is its plotting area's, with the
    /// ticks, their numbers, the axis labels and the title drawn outside it.
    ///
    /// By default the size is the whole plot and the area is what its margins
    /// leave, which moves when the numbers change width: zoom in and `4460`
    /// becomes `4460.5`, and the area steps right by the difference. Plots
    /// stacked to be read against each other, or a plot laid over a figure it
    /// has to meet, want the area where they were put whatever the numbers
    /// say — which is how MATLAB's axes position, among others, is meant.
    pub size_is_area: bool,
    /// Whether a zoom keeps the two axes in proportion, wherever the hand is.
    ///
    /// By default a wheel over a plot's numbers zooms that axis alone, which
    /// suits a curve and ruins a map: a kilometre across stops being a
    /// kilometre up. Set, every zoom moves both axes by the same factor, over
    /// the numbers too, and a zoom one axis cannot take is refused whole. A
    /// drag still slides one axis from its numbers; sliding changes no scale.
    pub keep_aspect: bool,
    /// The name of a plot on the same slide whose view this one marks, if any.
    ///
    /// A whole survey beside a close-up of part of it: the close-up's ground
    /// is boxed on the whole, a drag on the whole moves the box and the
    /// close-up with it, and the wheel there makes the box larger or smaller.
    /// The plot that marks is never looked into itself; every gesture over it
    /// is about the box. [`Plot::link`] is the other relation two plots can
    /// have, and the opposite one: linked plots show the *same* ranges.
    pub locates: Option<String>,
    /// How the located plot's coordinates sit in this plot's, when they are
    /// not the same (`PlotBuilder::locates_mapped`): a close-up drawn in a
    /// survey's own frame, its lines across it, boxed on a map in eastings and
    /// northings. `None` is the same units, which is what [`Plot::locates`]
    /// alone means.
    pub locates_map: Option<LocateMap>,
    /// What the located plot is showing: left, right, bottom, top, in that
    /// plot's units -- which are this plot's own unless
    /// [`Plot::locates_map`] says otherwise. The box drawn is this rectangle,
    /// through the map when there is one.
    ///
    /// Not the deck's to write. Layout fills it in from the located plot's own
    /// ranges when the deck is laid out, and the runtime again whenever that
    /// plot is drawn over new ones, so the box is where the close-up is
    /// looking in a PDF as on the screen. `None` draws no box.
    pub located: Option<[f64; 4]>,
    /// A scale bar in the plotting area's lower left corner, for a map: how
    /// many metres one unit of the horizontal axis is, or `None` for none.
    ///
    /// Its length is chosen again for every view, a round 1, 2 or 5 times a
    /// power of ten about a fifth of the width showing, and labelled in metres
    /// or kilometres, so it is true however far anybody has zoomed. A map whose
    /// numbers are hidden still says how big things are.
    pub scale_bar: Option<f64>,
    /// The scale bar in the lower right corner rather than the lower left: for
    /// a map whose lower left holds something else, a mark on its frame or a
    /// key.
    pub scale_bar_right: bool,
}

/// A figure drawn under a plot's data, placed by the ground it covers.
#[derive(Clone, PartialEq, Debug)]
pub struct Underlay {
    /// The figure, named as `image` names one.
    pub path: String,
    /// What its edges are, in the plot's own units: west, east, north and
    /// south of a map, or any extent of any figure.
    pub extent: stage_core::Extent,
    /// The plane it depicts (§19b), if the deck says so: a name, matched and
    /// never interpreted, so that what is under the pointer on it can be asked
    /// (and told to a program that follows the pointer) as for any figure.
    pub plane: Option<String>,
}

impl Default for Plot {
    fn default() -> Self {
        Self {
            name: None,
            width: Relative::absolute(Abs::inches(5.0)),
            height: Relative::absolute(Abs::inches(3.0)),
            title: None,
            x: Axis::default(),
            y: Axis::default(),
            series: Vec::new(),
            notes: Vec::new(),
            guides: Vec::new(),
            ink: None,
            rule: Abs::pt(1.5),
            legend: None,
            border: Border::Axes,
            fill: None,
            text_size: None,
            tick_length: Abs::pt(4.0),
            ticks_inward: false,
            fixed: false,
            images: Vec::new(),
            link: None,
            pointer_drawn: false,
            rule_ink: None,
            size_is_area: false,
            keep_aspect: false,
            locates: None,
            locates_map: None,
            located: None,
            scale_bar: None,
            scale_bar_right: false,
        }
    }
}

/// A fixed affine map from a located plot's coordinates to the coordinates of
/// the plot that boxes it ([`Plot::locates_map`]).
///
/// A point `(x, y)` of the located plot is at
/// `(m[0][0] x + m[0][1] y + t[0], m[1][0] x + m[1][1] y + t[1])` in the plot
/// that boxes it, so its view rectangle is drawn there as a parallelogram: a
/// rotated rectangle when `matrix` is a rotation. It applies to the values
/// themselves, which is what a map's even axes want.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LocateMap {
    /// The linear part, by rows.
    pub matrix: [[f64; 2]; 2],
    /// Where the located plot's origin lands.
    pub offset: [f64; 2],
}

impl LocateMap {
    /// The map that changes nothing.
    pub const IDENTITY: Self = Self { matrix: [[1.0, 0.0], [0.0, 1.0]], offset: [0.0, 0.0] };

    /// The determinant of the linear part.
    #[must_use]
    pub fn determinant(&self) -> f64 {
        let [[a, b], [c, d]] = self.matrix;
        a * d - b * c
    }

    /// Whether the map can be undone, which steering a box needs: every
    /// number finite and the linear part not collapsing the plane.
    #[must_use]
    pub fn is_invertible(&self) -> bool {
        let finite = self.matrix.iter().flatten().chain(self.offset.iter()).all(|v| v.is_finite());
        let [[a, b], [c, d]] = self.matrix;
        let scale = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
        finite && scale > 0.0 && self.determinant().abs() > 1e-12 * scale * scale
    }

    /// Where a point of the located plot is in the plot that boxes it.
    #[must_use]
    pub fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let [[a, b], [c, d]] = self.matrix;
        (a * x + b * y + self.offset[0], c * x + d * y + self.offset[1])
    }

    /// A movement in the plot that boxes, as the located plot sees it: the
    /// linear part undone, the offset playing no part.
    ///
    /// `None` when the map cannot be undone ([`Self::is_invertible`]).
    #[must_use]
    pub fn undo_delta(&self, (dx, dy): (f64, f64)) -> Option<(f64, f64)> {
        if !self.is_invertible() {
            return None;
        }
        let [[a, b], [c, d]] = self.matrix;
        let det = self.determinant();
        Some(((d * dx - b * dy) / det, (-c * dx + a * dy) / det))
    }

    /// Where a point of the plot that boxes is in the located plot.
    #[must_use]
    pub fn undo(&self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        self.undo_delta((x - self.offset[0], y - self.offset[1]))
    }
}

impl Plot {
    /// The data range each axis covers, fitting the data where it was not
    /// given.
    ///
    /// Returns `None` when there is nothing to draw and no range was stated,
    /// because an axis over no data has no meaning and inventing one would
    /// draw a plot of nothing that looked like a plot of something.
    pub fn ranges(&self) -> Option<(Range, Range)> {
        self.ranges_under(&View::default())
    }

    /// The ranges to draw when somebody is looking at part of the plot.
    ///
    /// A view's range wins over the axis's own on the axis it names and leaves
    /// the other alone, so a step can say "from two to three along x" without
    /// knowing or restating what y covers.
    ///
    /// A view that cannot be used on its axis — not finite, of no width, or
    /// reaching nought or below on a logarithmic one — is ignored for that
    /// axis rather than erasing the plot. The deck's own range is the answer a
    /// presenter can recover from; a blank rectangle is not.
    pub fn ranges_under(&self, view: &View) -> Option<(Range, Range)> {
        let (x, y) = self.home()?;
        let pick = |seen: Option<(f64, f64)>, axis: &Axis, own: Range| match seen {
            Some((lo, hi)) if axis.scale.can_show(lo, hi) && lo != hi => Range { lo, hi },
            _ => own,
        };
        Some((pick(view.x, &self.x, x), pick(view.y, &self.y, y)))
    }

    /// The ranges the deck gave it: stated where stated, fitted where not.
    fn home(&self) -> Option<(Range, Range)> {
        let mut x = Range::EMPTY;
        let mut y = Range::EMPTY;
        for series in &self.series {
            // Non-finite points are left out, or one diverged value would take
            // the whole axis with it. So is anything a logarithmic axis cannot
            // place: a nought on a log axis is not a small number, it is no
            // number, and fitting to it would send the axis to minus infinity.
            for (index, [px, py]) in series.points.iter().enumerate() {
                if !self.x.scale.places(*px) || !self.y.scale.places(*py) {
                    continue;
                }
                x.include(*px);
                y.include(*py);
                // A point's uncertainty is part of what is drawn at it, so the
                // axis has to reach the end of a whisker as well as its middle.
                if let Some(spread) = &series.spread {
                    for end in [py - spread.below_at(index), py + spread.above_at(index)] {
                        if self.y.scale.places(end) {
                            y.include(end);
                        }
                    }
                }
            }
            // And a fill reaches its baseline, which the data alone may not.
            if let Some(area) = &series.area
                && !series.points.is_empty()
                && self.y.scale.places(area.to)
            {
                y.include(area.to);
            }
        }
        // A figure under the data is data too: a map with axes and nothing
        // plotted on it covers its ground, edge to edge.
        for image in &self.images {
            let e = image.extent;
            for value in [e.left, e.right] {
                if self.x.scale.places(value) {
                    x.include(value);
                }
            }
            for value in [e.top, e.bottom] {
                if self.y.scale.places(value) {
                    y.include(value);
                }
            }
        }
        let x =
            self.x.range.map_or(x.spread(self.x.pad, self.x.scale), |(lo, hi)| Range { lo, hi });
        let y =
            self.y.range.map_or(y.spread(self.y.pad, self.y.scale), |(lo, hi)| Range { lo, hi });
        if !x.is_usable_on(self.x.scale) || !y.is_usable_on(self.y.scale) {
            return None;
        }
        Some((x.padded_on(self.x.scale), y.padded_on(self.y.scale)))
    }

    /// Everything a plot says in words, in no particular order.
    ///
    /// Its labels are content like any other, so whatever walks a document
    /// looking for something text can carry — a typeface to load, say — has to
    /// look here too, and should not have to know how a plot is put together to
    /// do it.
    pub fn labels(&self) -> impl Iterator<Item = &Content> {
        fn ticks(axis: &Axis) -> impl Iterator<Item = &Content> {
            let placed: &[Tick] = match &axis.ticks {
                Ticks::At(placed) => placed,
                _ => &[],
            };
            placed.iter().filter_map(|tick| tick.label.as_ref())
        }
        self.title
            .iter()
            .chain(self.x.label.iter())
            .chain(self.y.label.iter())
            .chain(ticks(&self.x))
            .chain(ticks(&self.y))
            .chain(self.series.iter().filter_map(|series| series.name.as_ref()))
            .chain(self.notes.iter().map(|note| &note.text))
            .chain(self.guides.iter().filter_map(|guide| guide.label.as_ref()))
    }

    /// Which stated range, if either, cannot be used.
    ///
    /// Only a *stated* one: an axis with no range fits the data, and a plot
    /// with no data is a plot of nothing rather than a mistake. A NaN or an
    /// infinity here is almost always a computed bound — `data.iter().fold(..)`
    /// over a series that diverged — and erasing the plot without a word is
    /// exactly what §34 forbids. Reversed is not a fault; see
    /// [`Range::is_usable`]. Nought or less on a logarithmic axis is one.
    pub fn bad_range(&self) -> Option<BadRange> {
        let bad = |axis: &Axis| axis.range.is_some_and(|(lo, hi)| !axis.scale.can_show(lo, hi));
        if bad(&self.x) {
            return Some(BadRange::X);
        }
        if bad(&self.y) {
            return Some(BadRange::Y);
        }
        None
    }
}

/// What part of a plot somebody is looking at.
///
/// The whole of what zooming a plot is: a range for either axis, in the plot's
/// own units, or `None` to show that axis as the deck gave it. Shared by the
/// three things that can set one — a step, a hand on the wheel, and a `resume:`
/// line — so that they cannot mean different things by it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct View {
    /// The horizontal range to show, or `None` for the plot's own.
    pub x: Option<(f64, f64)>,
    /// The vertical range to show, or `None` for the plot's own.
    pub y: Option<(f64, f64)>,
}

impl View {
    /// The plot as the deck gave it.
    pub const WHOLE: Self = Self { x: None, y: None };

    /// Whether this asks for nothing but the plot as the deck gave it.
    pub fn is_whole(&self) -> bool {
        self.x.is_none() && self.y.is_none()
    }
}

/// What a step says about one axis of a plot (§20).
///
/// Three things rather than two, because "say nothing" and "put it back" are
/// different sentences: a step that zooms along x has no opinion about y, and
/// one that returns to the whole plot has an opinion about both.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Reach {
    /// Leave this axis however it is.
    #[default]
    Keep,
    /// Show from one value to another.
    Show(f64, f64),
    /// Show it as the deck gave it.
    Whole,
}

impl Reach {
    /// What an axis's view becomes once this has been said about it.
    pub fn after(self, before: Option<(f64, f64)>) -> Option<(f64, f64)> {
        match self {
            Self::Keep => before,
            Self::Show(lo, hi) => Some((lo, hi)),
            Self::Whole => None,
        }
    }
}

/// An axis whose stated range is not a pair of numbers it can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BadRange {
    /// The horizontal axis.
    X,
    /// The vertical axis.
    Y,
}

impl BadRange {
    /// What to call it in a diagnostic.
    pub fn axis(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
        }
    }
}

/// How values are spaced along an axis.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scale {
    /// Evenly: equal differences are equal distances.
    #[default]
    Linear,
    /// By ratio: equal *factors* are equal distances.
    ///
    /// How a spectrum, a resistivity and a decay are read. Only positive
    /// values have a place on one.
    Log,
}

impl Scale {
    /// Where a value sits before the axis is stretched to fit: itself, or its
    /// logarithm.
    ///
    /// The one place the two scales differ. Everything that does arithmetic
    /// along an axis — placing a point, zooming about one, sliding the view —
    /// does it on these numbers and comes back through [`Scale::lift`], which
    /// is what makes a zoom on a logarithmic axis a zoom by *ratio* without any
    /// of that code knowing which kind of axis it is on.
    ///
    /// A value with no place on the axis comes back as a NaN.
    pub fn flat(self, value: f64) -> f64 {
        match self {
            Self::Linear => value,
            Self::Log if value > 0.0 => value.log10(),
            Self::Log => f64::NAN,
        }
    }

    /// The value at a position [`Scale::flat`] produced.
    pub fn lift(self, flat: f64) -> f64 {
        match self {
            Self::Linear => flat,
            Self::Log => 10f64.powf(flat),
        }
    }

    /// Whether a value has a place on this axis at all.
    pub fn places(self, value: f64) -> bool {
        value.is_finite() && self.flat(value).is_finite()
    }

    /// Whether a pair of ends is one this axis can run between.
    pub fn can_show(self, lo: f64, hi: f64) -> bool {
        self.places(lo) && self.places(hi)
    }
}

/// One axis.
#[derive(Clone, PartialEq, Debug)]
pub struct Axis {
    /// What it is called.
    pub label: Option<Content>,
    /// The range to cover, or `None` to fit the data.
    ///
    /// Stating one is what stops the axes jumping while a live curve grows,
    /// which is the difference between watching a solver converge and watching
    /// a plot rescale.
    pub range: Option<(f64, f64)>,
    /// How values are spaced along it.
    pub scale: Scale,
    /// Where its ticks go.
    pub ticks: Ticks,
    /// How many minor ticks sit between two neighbouring major ones.
    ///
    /// Nought draws none — except on a logarithmic axis whose major ticks are
    /// whole decades, which is ruled at two to nine regardless, because those
    /// are what make a logarithmic axis readable as one.
    pub minor: usize,
    /// Whether a grid line is drawn at each major tick.
    pub grid: bool,
    /// Whether a fainter one is drawn at each minor tick.
    pub minor_grid: bool,
    /// How a tick's number is written, or `None` to choose from the interval.
    pub format: Option<Format>,
    /// How far past the data a *fitted* range reaches, as a fraction of it.
    ///
    /// Nought by default, so a fitted axis ends exactly where its data does.
    /// A twentieth is what stops the first and last markers sitting on the
    /// frame. A stated range is a promise and is never moved by this.
    pub pad: f64,
    /// Whether the axis is drawn at all: its rule, its ticks and their labels.
    pub visible: bool,
    /// Whether its ticks are numbered. A column of plots of one ground ticks
    /// every one of them and numbers only the bottom one.
    pub numbered: bool,
}

impl Default for Axis {
    fn default() -> Self {
        Self {
            label: None,
            range: None,
            scale: Scale::Linear,
            ticks: Ticks::About(5),
            minor: 0,
            grid: false,
            minor_grid: false,
            format: None,
            pad: 0.0,
            visible: true,
            numbered: true,
        }
    }
}

/// Where an axis's major ticks go.
#[derive(Clone, PartialEq, Debug)]
pub enum Ticks {
    /// On round values, roughly this many of them.
    ///
    /// The actual number is whatever falls on values a reader can do
    /// arithmetic with, and it is chosen again for whatever range is showing —
    /// which is what makes a zoomed plot read as well as the whole one.
    About(usize),
    /// On every multiple of a step.
    Every(f64),
    /// Exactly here, each with what it reads.
    ///
    /// For an axis whose meaningful values are not round ones: multiples of
    /// pi, the months, the stations of a survey line.
    At(Vec<Tick>),
    /// Nowhere.
    None,
}

/// One tick an author placed.
#[derive(Clone, PartialEq, Debug)]
pub struct Tick {
    /// Where, in the axis's own units.
    pub at: f64,
    /// What it reads, or `None` for the number itself.
    pub label: Option<Content>,
}

/// A bare value is a tick that reads as itself.
impl From<f64> for Tick {
    fn from(at: f64) -> Self {
        Self { at, label: None }
    }
}

/// A value and what it should read.
impl<C: Into<Content>> From<(f64, C)> for Tick {
    fn from((at, label): (f64, C)) -> Self {
        Self { at, label: Some(label.into()) }
    }
}

/// One curve or scatter.
#[derive(Clone, PartialEq, Debug)]
pub struct Series {
    /// What the legend calls it. Unnamed series are left out of the legend.
    pub name: Option<Content>,
    /// The data, in the order it is joined.
    pub points: Vec<[f64; 2]>,
    /// What colour it is drawn in, or `None` for the plot's ink: the text
    /// colour in force unless the plot says otherwise, so a curve nobody
    /// coloured is black on a white slide and white on a black one, as its
    /// axes are.
    pub colour: Option<Color>,
    /// The line's thickness. Zero draws no line, which is a scatter.
    pub width: Abs,
    /// Whether the line is broken, and how.
    pub dash: Dash,
    /// What is drawn at each point, if anything.
    pub marker: Option<Marker>,
    /// How big a marker is drawn.
    pub marker_size: Abs,
    /// How much a marker grows as the plot is looked into: it is drawn at its
    /// size times the plot's magnification to this power, and never smaller
    /// than its size (`Series::marker_size_at`).
    ///
    /// Nought, the default, is §19d's rule: a marker as big at any zoom. The
    /// exception is a scatter that *is* the picture -- a map of stations, which
    /// at a few points across thins to specks once a presenter looks into part
    /// of it. A half doubles a marker at four times; one keeps it the same size
    /// against the data, as a picture of the plot would.
    pub marker_growth: f64,
    /// The region between the curve and a level, filled.
    pub area: Option<Area>,
    /// How uncertain each point is.
    pub spread: Option<Spread>,
    /// Whether a point that is not a number is a break the deck put there.
    ///
    /// A line always breaks at such a point. Set, it is not reported: many
    /// short lines drawn as one series, each ended by a NaN, the way a
    /// plotting script draws a set of segments. Unset, a NaN is a solver that
    /// diverged, and the deck is told how many were left out (§34).
    pub gaps: bool,
    /// Whether a live series sent to the plot's region is put here rather
    /// than into the first series (`stage_doc::put_series`). So the live line
    /// can be drawn last, over the deck's own -- a window a program moves over
    /// a map's markers -- where the first series is drawn under everything.
    pub live: bool,
}

impl Default for Series {
    fn default() -> Self {
        Self {
            name: None,
            points: Vec::new(),
            colour: None,
            width: Abs::pt(2.0),
            dash: Dash::Solid,
            marker: None,
            marker_size: Abs::pt(5.0),
            marker_growth: 0.0,
            area: None,
            spread: None,
            gaps: false,
            live: false,
        }
    }
}

impl Series {
    /// The colour it is drawn in, once layout has given an uncoloured series
    /// its plot's ink; black if asked before.
    pub fn drawn_colour(&self) -> Color {
        self.colour.unwrap_or(Color::BLACK)
    }

    /// How big a marker is drawn with the plot magnified this many times: its
    /// size, unless it was asked to grow (`marker_growth`) and the plot is
    /// looked into. Zoomed out it is its size, so the deck's drawing is the
    /// smallest it ever is; a growth or a magnification that is not a number
    /// is none.
    pub fn marker_size_at(&self, magnification: f64) -> Abs {
        let growth = self.marker_growth;
        if !(growth.is_finite() && growth > 0.0 && magnification.is_finite() && magnification > 1.0)
        {
            return self.marker_size;
        }
        self.marker_size * magnification.powf(growth)
    }

    /// Whether a line is drawn between its points.
    pub fn has_line(&self) -> bool {
        self.width > Abs::ZERO
    }
}

/// Whether a line is broken, and how.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dash {
    /// Unbroken.
    #[default]
    Solid,
    /// Dashes.
    Dashed,
    /// Dots.
    Dotted,
    /// A dash and a dot, in turn.
    DashDot,
}

impl Dash {
    /// The lengths to cut a line of a given thickness by, drawn and skipped in
    /// turn, or `None` for a line that is not cut.
    ///
    /// In multiples of the thickness, so a heavier line gets longer dashes and
    /// a pattern reads the same at any weight. `round` says whether the line's
    /// ends are rounded, which matters because a round end reaches half a
    /// thickness past where the line stops: a dotted line with round ends is a
    /// row of segments of almost no length, and with square ends a row of
    /// squares.
    pub fn pattern(self, width: Abs, round: bool) -> Option<Vec<Abs>> {
        let unit = width.max(Abs::pt(0.5));
        let of = |lengths: &[f64]| Some(lengths.iter().map(|n| unit * *n).collect());
        match (self, round) {
            (Self::Solid, _) => None,
            (Self::Dashed, true) => of(&[3.0, 3.0]),
            (Self::Dashed, false) => of(&[4.0, 2.5]),
            (Self::Dotted, true) => of(&[0.02, 2.2]),
            (Self::Dotted, false) => of(&[1.0, 1.6]),
            (Self::DashDot, true) => of(&[3.0, 2.6, 0.02, 2.6]),
            (Self::DashDot, false) => of(&[4.0, 2.0, 1.0, 2.0]),
        }
    }
}

/// What is drawn at a data point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Marker {
    /// A filled circle.
    Dot,
    /// A circle, open in the middle.
    Ring,
    /// A filled square.
    Square,
    /// A filled square stood on its corner.
    Diamond,
    /// A filled triangle, point up.
    Triangle,
    /// Two crossed strokes, as an x.
    Cross,
    /// Two crossed strokes, upright.
    Plus,
}

/// The region between a curve and a level.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area {
    /// The level it is filled to, in the vertical axis's units.
    pub to: f64,
    /// What colour, or `None` for the series' own, mostly transparent.
    pub colour: Option<Color>,
}

/// How uncertain each point of a series is, as a distance below and above it.
///
/// One entry per point. Where there are fewer entries than points the last is
/// used for the rest, so a single number is a constant uncertainty; where
/// there are none the point has none.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Spread {
    /// How far below each point.
    pub below: Vec<f64>,
    /// How far above.
    pub above: Vec<f64>,
    /// Whether it is drawn as a shaded band rather than a whisker at each
    /// point.
    pub band: bool,
}

impl Spread {
    /// How far below the point at `index`.
    pub fn below_at(&self, index: usize) -> f64 {
        amount(&self.below, index)
    }

    /// How far above the point at `index`.
    pub fn above_at(&self, index: usize) -> f64 {
        amount(&self.above, index)
    }
}

/// One point's share of a list of uncertainties. See [`Spread`].
fn amount(list: &[f64], index: usize) -> f64 {
    let value = list.get(index).or(list.last()).copied().unwrap_or(0.0);
    // A negative or non-finite uncertainty is no uncertainty: a whisker cannot
    // be drawn backwards, and a NaN would take the point's place on the axis
    // with it.
    if value.is_finite() && value > 0.0 { value } else { 0.0 }
}

/// A note placed in data coordinates (§54).
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    /// Where it points, in the plot's own units.
    pub at: [f64; 2],
    /// What it says.
    pub text: Content,
    /// What colour, or `None` for the ink colour.
    pub colour: Option<Color>,
    /// Which side of the point the words sit on.
    ///
    /// Read as the corner of the point they occupy: `Top + Left` puts them up
    /// and to the left of it. An axis left unset is the default for that axis —
    /// to the right of the point, and level with it — which is where a note has
    /// always been written.
    pub side: Align,
}

/// A reference line, or a shaded span, across the whole plot.
///
/// A threshold, a noise floor, the interval a fit was made over. Drawn behind
/// the data, and wherever the view goes: a line at a value is at that value
/// however far in anybody has zoomed.
#[derive(Clone, PartialEq, Debug)]
pub struct Guide {
    /// Where it is.
    pub kind: GuideKind,
    /// What colour, or `None` for the ink colour.
    pub colour: Option<Color>,
    /// How thick a line is. A span ignores it.
    pub width: Abs,
    /// Whether a line is broken, and how.
    pub dash: Dash,
    /// What is written beside it.
    pub label: Option<Content>,
}

/// Where a [`Guide`] is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GuideKind {
    /// An upright line at a horizontal value.
    AtX(f64),
    /// A level line at a vertical value.
    AtY(f64),
    /// Everything between two horizontal values.
    SpanX(f64, f64),
    /// Everything between two vertical values.
    SpanY(f64, f64),
}

/// The key to a plot's series.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Legend {
    /// Which corner or edge of the plotting area it sits in.
    pub at: Align,
    /// Whether it sits beside the plotting area rather than over it.
    ///
    /// Beside costs the data some width and never covers any of it, which is
    /// the trade for a plot whose curves reach every corner.
    pub outside: bool,
    /// Whether a rule is drawn around it.
    pub boxed: bool,
    /// What is painted behind it, so that it reads over a grid or a curve.
    pub fill: Option<Color>,
}

impl Default for Legend {
    fn default() -> Self {
        Self {
            at: Align { x: Some(HAlign::Right), y: Some(VAlign::Top) },
            outside: false,
            boxed: false,
            fill: None,
        }
    }
}

/// Which edges of the plotting area are ruled.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Border {
    /// The left and the bottom: two axes, and the data open to the top and
    /// right.
    #[default]
    Axes,
    /// All four.
    Box,
}

/// An interval of data values.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Range {
    /// The lower end.
    pub lo: f64,
    /// The upper end.
    pub hi: f64,
}

impl Range {
    /// A range that contains nothing yet.
    pub const EMPTY: Self = Self { lo: f64::INFINITY, hi: f64::NEG_INFINITY };

    /// Widens to contain a value.
    pub fn include(&mut self, value: f64) {
        self.lo = self.lo.min(value);
        self.hi = self.hi.max(value);
    }

    /// Whether it covers anything real.
    ///
    /// `lo > hi` is **usable and means reversed**, not broken. A depth axis
    /// runs downwards — `.y_range(10.0, 0.0)` puts zero at the top, which is
    /// how every well log and seismic section anybody would put on a slide is
    /// drawn — and rejecting it here made `ranges()` return `None`, so the plot
    /// was not drawn and nothing was reported. Everything downstream already
    /// worked: [`Range::fraction`] divides by a signed span, so a reversed
    /// range maps `lo` to 0 and `hi` to 1 exactly as an ordinary one does.
    ///
    /// Non-finite is still unusable, and now says so — see [`Plot::bad_range`].
    pub fn is_usable(&self) -> bool {
        self.lo.is_finite() && self.hi.is_finite()
    }

    /// Whether an axis of this scale can run between its ends.
    pub fn is_usable_on(&self, scale: Scale) -> bool {
        scale.can_show(self.lo, self.hi)
    }

    /// Whether it runs from a larger value to a smaller one.
    pub fn is_reversed(&self) -> bool {
        self.hi < self.lo
    }

    /// How wide it is.
    pub fn span(&self) -> f64 {
        self.hi - self.lo
    }

    /// The same range, widened if it has no width at all.
    ///
    /// A series of one point, or of a constant, gives `lo == hi`, and mapping
    /// data onto a plot then divides by zero. Widening by one leaves the value
    /// in the middle of a readable axis, which is what a reader expects to see.
    /// A reversed range has width too, so only a range of *no* width is
    /// widened; testing `span() > 0.0` would have padded every reversed one
    /// into nonsense.
    pub fn padded(self) -> Self {
        if self.span() != 0.0 {
            return self;
        }
        let pad = if self.lo.abs() > 0.0 { self.lo.abs() * 0.5 } else { 1.0 };
        Self { lo: self.lo - pad, hi: self.hi + pad }
    }

    /// [`Range::padded`], for an axis of a given scale.
    ///
    /// A logarithmic axis of one value is widened by a *factor* either side —
    /// half a decade — because subtracting from it could reach nought, which
    /// has no place on such an axis.
    pub fn padded_on(self, scale: Scale) -> Self {
        match scale {
            Scale::Linear => self.padded(),
            Scale::Log if self.span() != 0.0 => self,
            Scale::Log => Self { lo: self.lo / 10f64.sqrt(), hi: self.hi * 10f64.sqrt() },
        }
    }

    /// The same range reaching a fraction of itself further at both ends.
    ///
    /// Along the axis as it is *drawn*, so a logarithmic one grows by a factor
    /// rather than by an amount and stays positive. A range with nothing in it
    /// is returned as it is, for the caller to find unusable.
    pub fn spread(self, fraction: f64, scale: Scale) -> Self {
        if !(fraction.is_finite() && fraction > 0.0) || !self.is_usable_on(scale) {
            return self;
        }
        let (lo, hi) = (scale.flat(self.lo), scale.flat(self.hi));
        let by = (hi - lo) * fraction;
        Self { lo: scale.lift(lo - by), hi: scale.lift(hi + by) }
    }

    /// Where `value` falls, as a fraction from `lo` to `hi`.
    pub fn fraction(&self, value: f64) -> f64 {
        let span = self.span();
        if span == 0.0 { 0.5 } else { (value - self.lo) / span }
    }

    /// Where `value` falls along an axis of a given scale.
    ///
    /// A NaN for a value the axis has no place for, which is how a nought on a
    /// logarithmic axis is told apart from a small number.
    pub fn fraction_on(&self, scale: Scale, value: f64) -> f64 {
        match scale {
            Scale::Linear => self.fraction(value),
            Scale::Log => {
                let flat = Self { lo: scale.flat(self.lo), hi: scale.flat(self.hi) };
                flat.fraction(scale.flat(value))
            }
        }
    }
}

/// The most decimals a tick label is written out with in full.
///
/// A step that needs more than this is a number nobody reads digit by digit --
/// `0.000000000002` -- and is written as `2e-12` instead. The ticks themselves
/// are unaffected: this is about the label, and it is here rather than beside
/// the code that writes one so that [`ticks`] and its caller cannot disagree
/// about where the line is.
pub const PLAIN_DECIMALS: usize = 10;

/// Round values to put ticks on, and how many decimals to write them with.
///
/// The classic "nice numbers" choice: a step of 1, 2 or 5 times a power of ten,
/// which is what a reader can do arithmetic with. A step of 0.037 is technically
/// an even division of the range and useless on an axis.
pub fn ticks(range: Range, wanted: usize) -> (Vec<f64>, usize) {
    let wanted = wanted.max(2);
    // Ticks fall on round values between the two ends, and which end is which
    // is the *axis*'s business rather than the tick generator's: `place` maps a
    // value through `fraction`, which already knows. So work on the ordered
    // pair and let a reversed axis put the same ticks in the other order.
    let (lo, hi) = (range.lo.min(range.hi), range.lo.max(range.hi));
    let span = hi - lo;
    if !span.is_finite() || span <= 0.0 {
        return (Vec::new(), 0);
    }

    let rough = span / wanted as f64;
    let magnitude = 10f64.powf(rough.log10().floor());
    let normalised = rough / magnitude;
    let step = if normalised <= 1.5 {
        magnitude
    } else if normalised <= 3.0 {
        2.0 * magnitude
    } else if normalised <= 7.0 {
        5.0 * magnitude
    } else {
        10.0 * magnitude
    };
    every(lo, hi, step)
}

/// Every multiple of `step` between two ordered ends, and the decimals to
/// write them with.
fn every(lo: f64, hi: f64, step: f64) -> (Vec<f64>, usize) {
    if !(step.is_finite() && step > 0.0) || !(lo.is_finite() && hi.is_finite()) {
        return (Vec::new(), 0);
    }
    // Enough decimals to distinguish two neighbouring ticks, and no more: an
    // axis labelled 0.0000, 0.5000, 1.0000 is harder to read than 0, 0.5, 1.
    //
    // As many as the step needs, however many that is. This was capped at ten,
    // and the rounding below rounds to the same number -- so on an axis whose
    // step was smaller than that, every tick rounded to the *same value*. A
    // series in farads, 1e-12 to 5e-12, got five ticks all at zero, drawn on
    // top of each other off the end of the axis, each labelled 0.0000000000.
    // What is capped now is only how a label is *written*: past
    // [`PLAIN_DECIMALS`] it is set in scientific notation, which is what a
    // reader expects of a number that small. Three hundred is where `f64`
    // itself runs out.
    //
    // Of the step's *last* significant digit, not its first: a step of 0.25
    // needs two places to be told from 0.2, and one asked for by an author is
    // not always one, two or five times a power of ten.
    let mut decimals = (-step.log10().floor()).clamp(0.0, 300.0) as usize;
    while decimals < 300 {
        let scaled = step * 10f64.powi(decimals as i32);
        if (scaled - scaled.round()).abs() <= scaled.abs() * 1e-9 {
            break;
        }
        decimals += 1;
    }

    let first = (lo / step).ceil() * step;
    let mut out: Vec<f64> = Vec::new();
    // Bounded independently of the arithmetic, and counted rather than added
    // up: at 1e15 a step of a tenth is less than the gap between one number
    // and the next, and adding it for ever arrived nowhere -- a thousand ticks
    // on one spot.
    for index in 0..MAX_TICKS {
        let at = first + step * index as f64;
        if at > hi + step * 1e-9 {
            break;
        }
        // Rounded to the precision it will be *written* with, which is the
        // only rounding that makes the label and the value agree. Snapping to
        // the step instead is not enough: three times 0.2 is 0.6000000000000001
        // however it is arrived at, and an axis that reads 0.6 while the value
        // is not 0.6 puts a grid line a hair off its own label.
        let scale = 10f64.powi(decimals as i32);
        let rounded = (at * scale).round() / scale;
        // Where the scale itself overflows the rounding is not a number, and
        // the value as it stands is the best there is.
        let tick = if rounded.is_finite() { rounded } else { at };
        if out.last() != Some(&tick) {
            out.push(tick);
        }
    }
    (out, decimals)
}

/// A tick's value, written for a reader.
///
/// The only thing it does beyond `{:.n}` is refuse to print **-0**, which is
/// what a tick just below zero rounds to and what the residual plot in
/// `docs/architecture/plotting.md` showed on its x axis: a station numbered
/// minus nothing. Negative zero is a real float and an unreadable label.
///
/// And past [`PLAIN_DECIMALS`], or from 1e15 where an `f64` has no more digits
/// to give, it writes an exponent. A step of 1e-12 needs
/// twelve decimals to tell two ticks apart, and `0.000000000002` is a label
/// nobody counts the zeros of; `2e-12` is what the same reader would write.
pub fn tick_label(value: f64, decimals: usize) -> String {
    if decimals > PLAIN_DECIMALS || value.abs() >= 1e15 {
        // The shortest form that reads back as the value, which `ticks` has
        // already rounded to the step -- so no dust to print.
        return if value == 0.0 { "0".to_string() } else { format!("{value:e}") };
    }
    let said = format!("{value:.decimals$}");
    // Cheaper and more honest than testing the float: a value that *prints* as
    // some flavour of minus zero is exactly the case, whatever bit pattern got
    // it there.
    if said.starts_with('-') && said[1..].chars().all(|c| c == '0' || c == '.') {
        return said[1..].to_string();
    }
    said
}

/// What a power of ten reads on a logarithmic axis.
///
/// Written out where a reader would write it out — `0.01`, `1000` — and with
/// an exponent past that, because a decade axis from a picofarad to a farad is
/// otherwise a column of noughts to be counted.
///
/// `plain` says which, and is decided for the axis rather than for the tick
/// (see [`reads_plainly`]): one decade written `1e-5` under another written
/// `0.0001` is a column a reader has to translate half of.
fn decade_label(exponent: i32, plain: bool) -> String {
    if plain {
        tick_label(10f64.powi(exponent), usize::try_from(-exponent).unwrap_or(0))
    } else {
        format!("1e{exponent}")
    }
}

/// Whether every decade from `first` to `last` is one a reader would write out
/// in full.
fn reads_plainly(first: i32, last: i32) -> bool {
    first >= -4 && last <= 5
}

/// The ticks an axis draws over a range: where, and what each reads.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Marks {
    /// The major ticks, each with its label.
    pub major: Vec<Mark>,
    /// The minor ticks, which have none.
    pub minor: Vec<f64>,
}

/// One major tick.
#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    /// Where, in the axis's own units.
    pub at: f64,
    /// What it reads.
    pub label: Content,
}

/// The most ticks an axis is given, whatever it asked for.
///
/// An author's `Ticks::Every(0.001)` over a range of a thousand is a million
/// rules, each a scene node. Past this the axis is unreadable long before it is
/// slow, so the rest are left off.
const MAX_TICKS: usize = 1000;

/// Chooses an axis's ticks for the range it is showing.
///
/// Pure arithmetic and no font, so it lives here and can be asserted without
/// one. It is what makes a zoomed plot read as well as the whole one: called
/// again with a narrower range, [`Ticks::About`] answers with round values at
/// a finer step, which is the same thing the page's own grid does when the
/// camera moves in.
pub fn marks(axis: &Axis, range: Range) -> Marks {
    if !range.is_usable_on(axis.scale) {
        return Marks::default();
    }
    let (lo, hi) = (range.lo.min(range.hi), range.lo.max(range.hi));
    let numbered = |values: Vec<f64>, decimals: usize| -> Vec<Mark> {
        values.into_iter().map(|at| Mark { at, label: number(axis, at, decimals) }).collect()
    };
    // Whether a value is on the axis, with a hair of slack: a tick at the very
    // end of the range gets there by arithmetic.
    let slack = (hi - lo).abs() * 1e-9;
    let on_axis = |value: f64| value >= lo - slack && value <= hi + slack;

    let mut step = None;
    let mut decades = false;
    let mut major = match &axis.ticks {
        Ticks::None => Vec::new(),
        Ticks::At(placed) => placed
            .iter()
            .filter(|tick| axis.scale.places(tick.at) && on_axis(tick.at))
            .take(MAX_TICKS)
            .map(|tick| Mark {
                at: tick.at,
                label: tick.label.clone().unwrap_or_else(|| number(axis, tick.at, usize::MAX)),
            })
            .collect(),
        Ticks::Every(by) => {
            let (values, decimals) = every(lo, hi, by.abs());
            step = Some(by.abs());
            numbered(values, decimals)
        }
        Ticks::About(wanted) => match axis.scale {
            Scale::Linear => {
                let (values, decimals) = ticks(range, *wanted);
                step = values.windows(2).next().map(|pair| pair[1] - pair[0]);
                numbered(values, decimals)
            }
            Scale::Log => {
                // Whole decades, where the range holds at least two of them.
                // Under that a logarithmic axis has nothing of its own to rule
                // by, and round values in the data's own units are what a
                // reader can use -- they are still *placed* logarithmically.
                let first = lo.log10().ceil() as i32;
                let last = hi.log10().floor() as i32;
                if last > first {
                    // Every decade, or every second or third where there are
                    // more than anybody asked for.
                    let count = (last - first + 1) as usize;
                    let stride = count.div_ceil((*wanted).max(2) * 2).max(1) as i32;
                    decades = stride == 1;
                    let plain = reads_plainly(first, last);
                    (first..=last)
                        .filter(|k| (k - first) % stride == 0)
                        .map(|k| {
                            let at = 10f64.powi(k);
                            let label = match &axis.format {
                                Some(format) if format.decimals.is_some() => number(axis, at, 0),
                                _ => written(axis, &decade_label(k, plain)),
                            };
                            Mark { at, label }
                        })
                        .collect()
                } else {
                    let (values, decimals) = ticks(range, *wanted);
                    numbered(values.into_iter().filter(|v| *v > 0.0).collect(), decimals)
                }
            }
        },
    };
    major.truncate(MAX_TICKS);

    let mut minor = Vec::new();
    if decades {
        // Two to nine of every decade the axis touches, including the part
        // decades at either end, which is where most of a narrow axis is.
        let first = lo.log10().floor() as i32;
        let last = hi.log10().ceil() as i32;
        'decades: for k in first..last {
            for digit in 2..=9 {
                let at = f64::from(digit) * 10f64.powi(k);
                if on_axis(at) {
                    if minor.len() >= MAX_TICKS {
                        break 'decades;
                    }
                    minor.push(at);
                }
            }
        }
    } else if axis.minor > 0
        && let Some(step) = step
        && step > 0.0
        && let Some(first) = major.first().map(|mark| mark.at)
    {
        // Between the major ticks and on past the first and last of them, to
        // the ends of the axis: a range from 0.3 to 2.7 has minor ticks below
        // its first major one at 1.
        // More than an axis can hold is as many as it can: the count is the
        // deck's, and `usize::MAX` of them divided by nothing.
        let between = axis.minor.min(MAX_TICKS);
        let part = step / (between + 1) as f64;
        let start = ((lo - first) / part).ceil() as i64;
        // Bounded by a count as well as by the far end, for the reason `every`
        // is: a part too small to move the value it is added to never arrives.
        for index in start..start.saturating_add(MAX_TICKS as i64 * 4) {
            let at = first + part * index as f64;
            if at > hi + slack || minor.len() >= MAX_TICKS {
                break;
            }
            if index.rem_euclid(between as i64 + 1) != 0 && on_axis(at) {
                minor.push(at);
            }
        }
    }
    Marks { major, minor }
}

/// What a tick at a value reads, by the axis's own format or by the interval.
///
/// `decimals` of `usize::MAX` asks for the shortest form that reads back as
/// the value, which is what a tick an author placed by hand should say: they
/// wrote `0.25`, and `0.250000` is not what they wrote.
fn number(axis: &Axis, value: f64, decimals: usize) -> Content {
    let chosen = || match decimals {
        usize::MAX if value == 0.0 => "0".to_string(),
        usize::MAX => format!("{value}"),
        _ => tick_label(value, decimals),
    };
    // A format that states its decimals is taken at its word. One that only
    // adds a unit leaves the digits to the interval, so every tick on the axis
    // is written to the same place: `0.0%`, `2.5%`, `5.0%` rather than `0%`,
    // `2.5%`, `5%`.
    let stated = axis.format.as_ref().and_then(|format| format.decimals);
    let digits = match stated {
        Some(_) => crate::Format { decimals: stated, ..Default::default() }.apply(value),
        None => chosen(),
    };
    written(axis, &digits)
}

/// A number set for reading, between whatever the axis puts either side of it.
///
/// `digits` is as a program writes it. What is drawn has a minus sign for its
/// hyphen, and for `2e-12` the power of ten itself, its exponent raised, in the
/// plot's own font.
fn written(axis: &Axis, digits: &str) -> Content {
    let minus = |digits: &str| digits.replace('-', "\u{2212}");
    let (prefix, suffix) = match &axis.format {
        Some(format) => (format.prefix.as_str(), format.suffix.as_str()),
        None => ("", ""),
    };
    let Some((mantissa, exponent)) = digits.split_once('e') else {
        return Content::from(format!("{prefix}{}{suffix}", minus(digits)));
    };
    let base = match mantissa {
        "1" => "10".to_string(),
        "-1" => minus("-10"),
        other => format!("{}\u{d7}10", minus(other)),
    };
    let power = format!("\"{base}\"^\"{}\"", minus(exponent));
    let mut items = vec![Item::Math { source: power, display: false }];
    if !prefix.is_empty() {
        items.insert(0, Item::Text { text: prefix.to_string(), style: Default::default() });
    }
    if !suffix.is_empty() {
        items.push(Item::Text { text: suffix.to_string(), style: Default::default() });
    }
    Content { items }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(points: &[[f64; 2]]) -> Series {
        Series { points: points.to_vec(), ..Series::default() }
    }

    fn said(marks: &Marks) -> Vec<String> {
        marks
            .major
            .iter()
            .map(|mark| match mark.label.items.first() {
                Some(crate::Item::Text { text, .. }) => text.clone(),
                Some(crate::Item::Math { source, .. }) => source.replace('"', ""),
                other => panic!("a tick that reads {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_range_fits_the_data_when_none_was_given() {
        let plot = Plot {
            series: vec![series(&[[0.0, 1.0], [10.0, 5.0], [5.0, -2.0]])],
            ..Plot::default()
        };
        let (x, y) = plot.ranges().expect("a range");
        assert_eq!((x.lo, x.hi), (0.0, 10.0));
        assert_eq!((y.lo, y.hi), (-2.0, 5.0));
    }

    #[test]
    fn a_stated_range_is_not_moved_by_the_data() {
        // Which is what stops the axes jumping while a live curve grows, and
        // the difference between watching a solver converge and watching a plot
        // rescale.
        let plot = Plot {
            x: Axis { range: Some((0.0, 100.0)), ..Axis::default() },
            series: vec![series(&[[0.0, 0.0], [3.0, 1.0]])],
            ..Plot::default()
        };
        let (x, _) = plot.ranges().expect("a range");
        assert_eq!((x.lo, x.hi), (0.0, 100.0));
    }

    #[test]
    fn a_plot_of_nothing_has_no_range_rather_than_an_invented_one() {
        // Inventing one draws a plot of nothing that looks like a plot of
        // something, which is worse than drawing nothing.
        assert!(Plot::default().ranges().is_none());
        assert!(Plot { series: vec![series(&[])], ..Plot::default() }.ranges().is_none());
    }

    #[test]
    fn a_constant_series_still_gets_a_readable_axis() {
        // `lo == hi` divides by zero when data is mapped onto the plot, and a
        // solver whose residual has not moved yet is exactly that.
        let plot = Plot { series: vec![series(&[[0.0, 5.0], [1.0, 5.0]])], ..Plot::default() };
        let (_, y) = plot.ranges().expect("a range");
        assert!(y.span() > 0.0);
        assert!(y.lo < 5.0 && y.hi > 5.0, "the value should sit in the middle: {y:?}");
    }

    #[test]
    fn infinities_and_nans_are_left_out_of_the_range() {
        // A solver that diverges sends them, and one of them would take the
        // whole axis with it.
        let plot = Plot {
            series: vec![series(&[[0.0, 1.0], [1.0, f64::NAN], [2.0, f64::INFINITY], [3.0, 2.0]])],
            ..Plot::default()
        };
        let (x, y) = plot.ranges().expect("a range");
        assert_eq!((x.lo, x.hi), (0.0, 3.0));
        assert_eq!((y.lo, y.hi), (1.0, 2.0));
    }

    #[test]
    fn ticks_fall_on_values_a_reader_can_do_arithmetic_with() {
        let (values, decimals) = ticks(Range { lo: 0.0, hi: 10.0 }, 5);
        assert_eq!(values, [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        assert_eq!(decimals, 0);
    }

    #[test]
    fn ticks_do_not_accumulate_floating_point_dust() {
        // An axis that reads 0.30000000000000004 is the classic version of this
        // going wrong.
        let (values, decimals) = ticks(Range { lo: 0.0, hi: 1.0 }, 5);
        assert_eq!(decimals, 1);
        for value in &values {
            let text = format!("{value:.1}");
            assert_eq!(text.parse::<f64>().expect("a number"), *value, "{value:?}");
        }
    }

    #[test]
    fn ticks_are_chosen_for_a_range_that_does_not_start_at_zero() {
        let (values, _) = ticks(Range { lo: 1997.0, hi: 2024.0 }, 4);
        assert!(values.iter().all(|v| (v / 5.0).fract().abs() < 1e-9), "{values:?}");
        assert!(values.first().is_some_and(|v| *v >= 1997.0));
        assert!(values.last().is_some_and(|v| *v <= 2024.0));
    }

    #[test]
    fn ticks_on_a_very_small_range_are_still_different_values() {
        // Capacitance in farads, a field in tesla: data whose whole range is
        // far below one. The decimals were capped at ten and the ticks rounded
        // to the same ten, so every one of them came out as zero -- five marks
        // on one spot, off the end of the axis.
        let (values, decimals) = ticks(Range { lo: 1e-12, hi: 5e-12 }, 4);
        assert!(values.len() >= 4, "{values:?}");
        for pair in values.windows(2) {
            assert!(pair[1] > pair[0], "two ticks at one value: {values:?}");
        }
        assert!(values.iter().all(|v| (1e-12..=5.000_001e-12).contains(v)), "{values:?}");
        assert!(decimals > PLAIN_DECIMALS, "a label this small is written with an exponent");
    }

    #[test]
    fn ticks_far_from_nought_are_still_different_values() {
        let (at, decimals) = ticks(Range { lo: 1e15, hi: 1e15 + 1.0 }, 5);
        assert!((2..=6).contains(&at.len()), "{at:?}");
        assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}");
        let (at, _) = ticks(Range { lo: 0.0, hi: 5e22 }, 5);
        assert_eq!(tick_label(at[1], decimals), "1e22");
    }

    #[test]
    fn more_minor_ticks_than_there_are_numbers_do_not_stop_the_deck() {
        let axis = Axis { ticks: Ticks::Every(1.0), minor: usize::MAX, ..Axis::default() };
        assert!(marks(&axis, Range { lo: 0.0, hi: 2.0 }).minor.len() <= MAX_TICKS);
        let format =
            Format { decimals: Some(usize::MAX), prefix: String::new(), suffix: "m".into() };
        assert!(format.apply(0.5).starts_with("0.5"));
    }

    #[test]
    fn a_range_with_no_width_produces_no_ticks_rather_than_looping() {
        assert!(ticks(Range { lo: 1.0, hi: 1.0 }, 5).0.is_empty());
        assert!(ticks(Range::EMPTY, 5).0.is_empty());
    }

    #[test]
    fn a_fraction_places_a_value_between_the_ends() {
        let range = Range { lo: 10.0, hi: 20.0 };
        assert_eq!(range.fraction(10.0), 0.0);
        assert_eq!(range.fraction(15.0), 0.5);
        assert_eq!(range.fraction(20.0), 1.0);
    }

    #[test]
    fn a_stated_range_from_high_to_low_is_a_reversed_axis() {
        // A depth axis: zero at the top, ten at the bottom. `is_usable`
        // demanded `lo <= hi`, so `ranges()` returned `None` and the plot was
        // neither drawn nor reported.
        let plot = Plot {
            y: Axis { range: Some((10.0, 0.0)), ..Axis::default() },
            series: vec![series(&[[0.0, 1.0], [1.0, 9.0]])],
            ..Plot::default()
        };
        let (_, y) = plot.ranges().expect("a reversed range is usable");
        assert_eq!((y.lo, y.hi), (10.0, 0.0));
        assert!(y.is_reversed());
        // The end named first is still the start of the axis, which is what
        // puts zero at the top once `place` inverts for a scene's y.
        assert_eq!(y.fraction(10.0), 0.0);
        assert_eq!(y.fraction(0.0), 1.0);
        assert_eq!(y.fraction(5.0), 0.5);
        assert!(plot.bad_range().is_none());
    }

    #[test]
    fn a_reversed_range_gets_the_same_ticks_as_the_forward_one() {
        // The tick generator works on the ordered pair; which end is which is
        // the axis's business, and `fraction` already knows.
        let (forward, _) = ticks(Range { lo: 0.0, hi: 10.0 }, 5);
        let (reversed, _) = ticks(Range { lo: 10.0, hi: 0.0 }, 5);
        assert_eq!(forward, reversed);
        assert!(!forward.is_empty());
    }

    #[test]
    fn a_non_finite_stated_range_is_reported_rather_than_silently_erasing_the_plot() {
        // Almost always a computed bound over a series that diverged. Nothing
        // is drawn either way; the difference is whether anybody is told.
        for range in [(f64::NAN, 1.0), (0.0, f64::INFINITY)] {
            let plot = Plot {
                x: Axis { range: Some(range), ..Axis::default() },
                series: vec![series(&[[0.0, 0.0], [1.0, 1.0]])],
                ..Plot::default()
            };
            assert!(plot.ranges().is_none(), "{range:?}");
            assert_eq!(plot.bad_range(), Some(BadRange::X), "{range:?}");
        }

        // And an axis that merely has no data is not a fault: there is nothing
        // an author did wrong, so there is nothing to say.
        assert!(Plot::default().bad_range().is_none());
    }

    #[test]
    fn a_legend_is_asked_for_rather_than_assumed() {
        // A key drawn over the data unasked is ink in the way of what the plot
        // is for, and a plot of one curve under a title that names it has no
        // use for one.
        assert!(Plot::default().legend.is_none());
    }

    #[test]
    fn a_view_replaces_the_range_on_the_axis_it_names_and_no_other() {
        // Zooming is this and nothing else: a different pair of ranges handed
        // to the same lowering.
        let plot = Plot { series: vec![series(&[[0.0, 0.0], [10.0, 100.0]])], ..Plot::default() };
        let view = View { x: Some((2.0, 3.0)), y: None };
        let (x, y) = plot.ranges_under(&view).expect("a range");
        assert_eq!((x.lo, x.hi), (2.0, 3.0));
        assert_eq!((y.lo, y.hi), (0.0, 100.0), "y was not asked about");
        assert_eq!(plot.ranges_under(&View::WHOLE), plot.ranges());
    }

    #[test]
    fn a_view_that_cannot_be_shown_is_ignored_rather_than_erasing_the_plot() {
        // The deck's own range is an answer a presenter can recover from; a
        // blank rectangle is not.
        let plot = Plot { series: vec![series(&[[0.0, 0.0], [10.0, 100.0]])], ..Plot::default() };
        for bad in [(f64::NAN, 3.0), (2.0, f64::INFINITY), (4.0, 4.0)] {
            let (x, _) = plot.ranges_under(&View { x: Some(bad), y: None }).expect("a range");
            assert_eq!((x.lo, x.hi), (0.0, 10.0), "{bad:?}");
        }
    }

    #[test]
    fn a_view_does_not_bring_a_plot_of_nothing_into_being() {
        // An axis over no data has no meaning, however it is looked at.
        let view = View { x: Some((0.0, 1.0)), y: Some((0.0, 1.0)) };
        assert!(Plot::default().ranges_under(&view).is_none());
    }

    #[test]
    fn a_narrower_range_gets_round_ticks_at_a_finer_step() {
        // What "zooming rescales the grid" is: the same question asked of a
        // smaller range, answered with values a reader can still do arithmetic
        // with.
        let axis = Axis::default();
        let whole = marks(&axis, Range { lo: 0.0, hi: 6.0 });
        let close = marks(&axis, Range { lo: 2.2, hi: 2.6 });
        assert_eq!(said(&whole), ["0", "1", "2", "3", "4", "5", "6"]);
        assert_eq!(said(&close), ["2.2", "2.3", "2.4", "2.5", "2.6"]);
    }

    #[test]
    fn a_logarithmic_axis_is_ruled_by_decades_with_two_to_nine_between() {
        let axis = Axis { scale: Scale::Log, ..Axis::default() };
        let marks = marks(&axis, Range { lo: 0.5, hi: 2000.0 });
        assert_eq!(said(&marks), ["1", "10", "100", "1000"]);
        // The part decades at either end are ruled too: 0.5 to 1 and 1000 to
        // 2000 are where a narrow axis keeps most of itself.
        assert!(marks.minor.contains(&0.5), "{:?}", marks.minor);
        assert!(marks.minor.contains(&2000.0), "{:?}", marks.minor);
        assert!(marks.minor.contains(&30.0), "{:?}", marks.minor);
        assert!(!marks.minor.contains(&10.0), "a decade is a major tick: {:?}", marks.minor);
    }

    #[test]
    fn a_logarithmic_axis_is_written_one_way_from_end_to_end() {
        // One decade written `1e-5` under another written `0.0001` is a column
        // a reader has to translate half of.
        let axis = Axis { scale: Scale::Log, ticks: Ticks::About(8), ..Axis::default() };
        let wide = marks(&axis, Range { lo: 1e-6, hi: 10.0 });
        assert_eq!(
            said(&wide),
            [
                "10^\u{2212}6",
                "10^\u{2212}5",
                "10^\u{2212}4",
                "10^\u{2212}3",
                "10^\u{2212}2",
                "10^\u{2212}1",
                "10^0",
                "10^1"
            ]
        );
        let narrow = marks(&axis, Range { lo: 1e-3, hi: 1e4 });
        assert_eq!(said(&narrow), ["0.001", "0.01", "0.1", "1", "10", "100", "1000", "10000"]);
    }

    #[test]
    fn a_number_on_an_axis_is_set_for_reading() {
        let plain = marks(&Axis::default(), Range { lo: -1.0, hi: 1.0 });
        assert_eq!(said(&plain)[0], "\u{2212}1.0", "a minus sign, not a hyphen");
        let small = marks(&Axis::default(), Range { lo: -2e-12, hi: 2e-12 });
        assert_eq!(said(&small)[0], "\u{2212}2\u{d7}10^\u{2212}12");
        // A unit goes after the power, as text of its own.
        let format = Format { suffix: " Hz".into(), ..Format::default() };
        let axis = Axis { scale: Scale::Log, format: Some(format), ..Axis::default() };
        let label = &marks(&axis, Range { lo: 1e-7, hi: 1e3 }).major[0].label;
        assert_eq!(label.items.len(), 2, "{label:?}");
        assert!(matches!(&label.items[1], crate::Item::Text { text, .. } if text == " Hz"));
    }

    #[test]
    fn a_logarithmic_axis_under_a_decade_falls_back_to_round_values() {
        // Zoomed far enough in, there is no decade to rule by, and an axis
        // with no ticks at all is the one thing it must not become.
        let axis = Axis { scale: Scale::Log, ..Axis::default() };
        let marks = marks(&axis, Range { lo: 2.0, hi: 6.0 });
        assert!(marks.major.len() >= 3, "{:?}", said(&marks));
        assert!(marks.major.iter().all(|mark| mark.at >= 2.0 && mark.at <= 6.0));
    }

    #[test]
    fn a_logarithmic_axis_places_by_ratio() {
        let range = Range { lo: 1.0, hi: 100.0 };
        assert!((range.fraction_on(Scale::Log, 10.0) - 0.5).abs() < 1e-12);
        assert!(range.fraction_on(Scale::Log, 0.0).is_nan(), "nought has no place on it");
        assert!(range.fraction_on(Scale::Log, -3.0).is_nan());
    }

    #[test]
    fn a_logarithmic_axis_is_fitted_to_what_it_can_place() {
        // A nought on a log axis is not a small number, it is no number, and
        // fitting to it would send the axis to minus infinity.
        let plot = Plot {
            y: Axis { scale: Scale::Log, ..Axis::default() },
            series: vec![series(&[[0.0, 0.0], [1.0, 10.0], [2.0, 1000.0], [3.0, -5.0]])],
            ..Plot::default()
        };
        let (_, y) = plot.ranges().expect("a range");
        assert_eq!((y.lo, y.hi), (10.0, 1000.0));
    }

    #[test]
    fn a_stated_range_a_logarithmic_axis_cannot_show_is_a_bad_range() {
        let plot = Plot {
            y: Axis { scale: Scale::Log, range: Some((0.0, 100.0)), ..Axis::default() },
            series: vec![series(&[[0.0, 1.0], [1.0, 10.0]])],
            ..Plot::default()
        };
        assert!(plot.ranges().is_none());
        assert_eq!(plot.bad_range(), Some(BadRange::Y));
    }

    #[test]
    fn ticks_an_author_placed_read_as_written_and_stay_where_they_are() {
        let axis = Axis {
            ticks: Ticks::At(vec![
                Tick { at: 0.0, label: None },
                Tick { at: 0.25, label: None },
                Tick { at: 1.0, label: Some(Content::from("one")) },
                Tick { at: 9.0, label: None },
            ]),
            ..Axis::default()
        };
        let marks = marks(&axis, Range { lo: 0.0, hi: 2.0 });
        assert_eq!(said(&marks), ["0", "0.25", "one"], "and the one off the axis is left out");
    }

    #[test]
    fn a_step_an_author_chose_is_written_with_the_decimals_it_needs() {
        // 0.25 is not one, two or five times a power of ten, and one decimal
        // would label four different ticks 0.2, 0.5, 0.8, 1.0.
        let axis = Axis { ticks: Ticks::Every(0.25), ..Axis::default() };
        let marks = marks(&axis, Range { lo: 0.0, hi: 1.0 });
        assert_eq!(said(&marks), ["0.00", "0.25", "0.50", "0.75", "1.00"]);
    }

    #[test]
    fn minor_ticks_run_to_the_ends_of_the_axis_and_skip_the_major_ones() {
        let axis = Axis { ticks: Ticks::Every(1.0), minor: 1, ..Axis::default() };
        let marks = marks(&axis, Range { lo: 0.4, hi: 2.6 });
        assert_eq!(said(&marks), ["1", "2"]);
        assert_eq!(marks.minor, [0.5, 1.5, 2.5]);
    }

    #[test]
    fn a_tick_format_is_the_decks_to_choose() {
        let axis = Axis {
            ticks: Ticks::Every(25.0),
            format: Some(Format { decimals: Some(0), prefix: String::new(), suffix: "%".into() }),
            ..Axis::default()
        };
        let marks = marks(&axis, Range { lo: 0.0, hi: 100.0 });
        assert_eq!(said(&marks), ["0%", "25%", "50%", "75%", "100%"]);
    }

    #[test]
    fn a_unit_alone_leaves_the_digits_to_the_interval() {
        // Every tick on an axis is written to the same place, or the column of
        // them is ragged: `0%`, `2.5%`, `5%`.
        let axis = Axis {
            ticks: Ticks::Every(2.5),
            format: Some(Format { decimals: None, prefix: String::new(), suffix: "%".into() }),
            ..Axis::default()
        };
        let marks = marks(&axis, Range { lo: 0.0, hi: 5.0 });
        assert_eq!(said(&marks), ["0.0%", "2.5%", "5.0%"]);
    }

    #[test]
    fn a_fitted_range_can_be_given_room_and_a_stated_one_cannot() {
        let room = Axis { pad: 0.1, ..Axis::default() };
        let plot = Plot {
            x: room.clone(),
            y: Axis { range: Some((0.0, 1.0)), ..room },
            series: vec![series(&[[0.0, 0.0], [10.0, 1.0]])],
            ..Plot::default()
        };
        let (x, y) = plot.ranges().expect("a range");
        assert_eq!((x.lo, x.hi), (-1.0, 11.0));
        assert_eq!((y.lo, y.hi), (0.0, 1.0), "a stated range is a promise");
    }

    #[test]
    fn an_uncertainty_reaches_the_axis_it_is_drawn_against() {
        let plot = Plot {
            series: vec![Series {
                spread: Some(Spread { below: vec![1.0], above: vec![2.0, 4.0], band: false }),
                ..series(&[[0.0, 10.0], [1.0, 20.0]])
            }],
            ..Plot::default()
        };
        let (_, y) = plot.ranges().expect("a range");
        // One below for both points; two above the first and four above the
        // second.
        assert_eq!((y.lo, y.hi), (9.0, 24.0));
    }

    #[test]
    fn an_uncertainty_that_is_not_a_distance_is_none() {
        let spread = Spread { below: vec![-1.0, f64::NAN], above: vec![], band: false };
        assert_eq!(spread.below_at(0), 0.0);
        assert_eq!(spread.below_at(1), 0.0);
        assert_eq!(spread.above_at(7), 0.0);
    }

    #[test]
    fn a_marker_grows_only_when_asked_and_only_looking_in() {
        let size = Abs::pt(4.0);
        let fixed = Series { marker_size: size, ..series(&[[0.0, 0.0]]) };
        assert_eq!(fixed.marker_size_at(16.0), size, "§19d: as big at any zoom");
        let growing = Series { marker_growth: 0.5, ..fixed.clone() };
        assert!((growing.marker_size_at(4.0) - Abs::pt(8.0)).to_pt().abs() < 1e-9);
        assert_eq!(growing.marker_size_at(1.0), size, "at home, the deck's size");
        assert_eq!(growing.marker_size_at(0.25), size, "never smaller than the deck drew it");
        assert_eq!(growing.marker_size_at(f64::NAN), size);
        for growth in [-1.0, f64::NAN, f64::INFINITY] {
            let odd = Series { marker_growth: growth, ..fixed.clone() };
            assert_eq!(odd.marker_size_at(4.0), size, "a growth of {growth} is none");
        }
    }

    #[test]
    fn a_fill_reaches_the_level_it_is_filled_to() {
        let plot = Plot {
            series: vec![Series {
                area: Some(Area { to: 0.0, colour: None }),
                ..series(&[[0.0, 3.0], [1.0, 5.0]])
            }],
            ..Plot::default()
        };
        let (_, y) = plot.ranges().expect("a range");
        assert_eq!((y.lo, y.hi), (0.0, 5.0));
    }

    #[test]
    fn a_solid_line_has_no_pattern_and_a_broken_one_scales_with_its_weight() {
        assert!(Dash::Solid.pattern(Abs::pt(2.0), true).is_none());
        let thin = Dash::Dashed.pattern(Abs::pt(1.0), false).expect("a pattern");
        let thick = Dash::Dashed.pattern(Abs::pt(3.0), false).expect("a pattern");
        assert_eq!(thick[0], thin[0] * 3.0);
    }

    #[test]
    fn a_tick_at_zero_is_never_written_as_minus_nothing() {
        assert_eq!(tick_label(-0.0, 1), "0.0");
        assert_eq!(tick_label(-0.04, 1), "0.0");
        assert_eq!(tick_label(-0.5, 1), "-0.5");
    }
}
