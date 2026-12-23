# Plotting

AGENTS.md §25 asks for native plotting of real numerical data, and §19d for a
plot that can be looked into. ADR-0021 records the decision that shaped most of
what is below, and what was rejected.

## What §25 is and is not asking for

Read the note in §25 itself before changing anything here, because this document
was first written against a misreading of it.

**Placing an exported figure is a supported workflow, not a defect.** Composing
a plot in whatever tool draws the science best, exporting it as a PNG or an SVG,
and dropping it into a slide is what the reference decks did for most of their
figures, on purpose. A directory full of exported figures is not evidence of a
missing feature and is not something for this engine to design away.

**What is forbidden is this system reaching for a bitmap as a shortcut.** When a
deck asks for a plot, it must become scene objects and be drawn directly — never
rasterised internally and blitted. That is §63 stated for plotting, and it is
what makes a plot zoom, export as vectors, and take new numbers while a talk
runs.

## A plot is a window onto data

What a plot shows is two ranges, and nothing else about it depends on how far in
anybody has gone. `stage_layout::plot::lower` takes a `View` — a range for
either axis in the plot's own units, or nothing — and everything it draws is a
function of the ranges that gives.

So "zoom into the knee of the curve" is the same lowering run again over a
narrower pair of ranges, and comes out with:

- **round ticks at a finer step.** `stage_doc::plot::marks` chooses an axis's
  ticks for whatever range it is showing: one, two or five times a power of ten,
  as many as were asked for. Asked about `2.2 .. 2.6` instead of `0 .. 6` it
  answers `2.2, 2.3, 2.4, 2.5, 2.6`. This is the page grid's behaviour under the
  camera (`Session::grid_step`), which is the comparison the feature was asked
  for in;
- **its axes on the edges of its frame**, which has not moved;
- **lines as thick as they were and markers as big**, because nothing was
  scaled. That is the difference between a plot and a picture of one, and it is
  why a plot does not borrow the slide's camera;
- **its key where it was**, since a key belongs to the frame.

`stage_scene::Plotted` on the plot's node records what was drawn — the frame,
the plotting area, the ranges, the scales, and the ranges the deck gave — and
layout writes it on every lowering. That is what lets the runtime turn a wheel
notch into "these values, under the pointer" without knowing how a plot is put
together, and zoom a zoomed plot from where it *is*.

### Who can move it

| | | arrives |
|---|---|---|
| the wheel, over the data | both ranges narrow about the value under the pointer | eased |
| the wheel, over an axis's numbers | that axis alone | eased |
| a drag | the ranges slide with the hand | at once |
| a step | `zoom_plot`, `zoom_plot_x`, `zoom_plot_y`, `whole_plot` | eased, or at once when a slide is entered |
| Escape | back to what the state showing says | eased |
| a `resume:` line | `--plot <key>,<x0>,<x1>,<y0>,<y1>` | before the first frame |

`stage_runtime::plots` holds the views. It is shaped like `panes::Views` and
answers the same questions the same way:

- **The step wins where it meets a hand, and a step about something else does
  not.** `State::plots` carries what every plot any step has named is showing,
  in every state, so stepping back lands where stepping forward did.
  `State::plots_said` is what *this* step named, and decides whether a view a
  hand found is overruled — a step that reveals a note beside a plot must not
  put the curve back under it. The line a blend draws (§19c).
- **Only what a hand found travels** on a `resume:` line. What a step set comes
  back because `--at` enters the state again.
- **A notch compounds from where the last was going**, not from where the easing
  has reached, so the same notches land in the same place however fast they
  arrive.
- **A drag belongs to what it began on** (`Session::pan_run`). A pan is a run of
  actions each carrying where the hand is; the first decides whose it is.
  Otherwise sliding a curve past the edge of its own frame lets go of the plot
  and takes hold of the slide.
- **What a hand found stays with its slide, and with its group.** Leaving a
  slide used to put its plots back whole, and coming back showed what the
  steps said and nothing a hand had done ("if I zoom, then advance, then
  return, the zoom stays the same on the original slide ... no reset unless I
  explicitly press ESC", 27 October 2026). Now `Session::remember_plots` puts
  by, as the slide is left, each plot a hand moved that is not whole: in
  `plots_left` by slide and key, or -- for a plot with a `link` -- in
  `linked_left` by the link's name, and `recall_plots` puts them back on
  arrival, as the hand's and at once, *before* the state is entered, so
  `plots_said` still lets a step about the plot overrule it. A link's view is
  what every plot of that name opens on, on every slide ("if I zoom on one,
  and quickly change slides, the zoom level is automatically set on those
  interactive figures to the same scale"): carried in data units, through
  `Window::span_of`, as `follow_plot` carries it between partners on one
  slide. Only Escape forgets: over a plot, it and its group; away from every
  plot, every plot on the slide and every group with one there. A step's view
  is never put by -- entering its state brings it back -- and nor is anything
  on the slides a rebuild does not reopen on, since a `resume:` line is about
  one slide.

A plot is known by its name if it has one — `plot().name("decay")`, which also
makes it a named object a step can frame or hide — and otherwise by its place
among its slide's plots, counting from one. A step may also use a tag put round
the plot.

**Control-wheel is the slide**, over a plot or not, and makes a plot bigger the
way it makes anything bigger. `PlotBuilder::fixed` keeps hands off a plot
altogether, for a figure whose framing is the point.

### A plot that boxes another

`PlotBuilder::locates("closeup")` is overview and detail: a whole survey beside
a close-up of part of it, the close-up's ground boxed on the survey. It is the
opposite relation to `link`, which makes plots show the *same* ranges.

- **The box is the close-up's view, drawn in the survey's units.** There is
  nothing of the box's own to keep. `Plot::located` holds it for the lowering,
  and is filled from what the close-up *drew* -- the ranges on its node -- by
  layout once a slide is laid out (`locate_plots`; the survey is as likely to
  come first on the slide as second) and by `Compiled::relocate` whenever the
  close-up is drawn again. Every way a plot comes to show other ranges passes
  through `Compiled::replot` -- a wheel, a drag, the ease after either, Escape,
  a step, a `resume:` line, a live update put back -- so the box follows all of
  them and none of them knows it exists. It is in the PDF for the same reason.
- **Every gesture over the survey is about the box.** A drag moves the box with
  the hand (`Window::steer`: the hand's movement as fractions of the survey's
  area, times the survey's ranges, is the close-up's slide); a drag that takes
  hold outside the box first centres it on the hand; the wheel zooms the
  close-up about its own middle, so the box grows or shrinks where it is; and
  Escape sends the close-up home. The survey is never looked into, and is
  always drawn whole: drawing it at some view it was once given would move the
  ground under the box.
- **The box is re-lowered with the survey**, not a scene node moved by a
  transform. Moving a node would have been cheaper per frame, but would draw
  the box in a second place by a second piece of arithmetic -- the scene's
  instead of the lowering's -- and the PDF and the screen could then disagree
  about where the close-up is looking. A survey is a few thousand markers at
  most; measured above, that is a few milliseconds.
- **A name that finds nothing is said** when the deck is laid out: "a plot
  locates `x`, and no plot on its slide is called that". The box is the whole
  of what the plot was asked to do beyond being a plot, and its absence says
  nothing by itself.

### Arithmetic along an axis

`Scale::flat` is where a value sits before the axis is stretched to fit: itself
on an even axis, its logarithm on a logarithmic one. Placing a point, zooming
about one, sliding and easing are all done on those numbers (`plots::Span`) and
come back through `Scale::lift`. So a zoom on a logarithmic axis is a zoom by
*ratio* — four decades halved about the middle is ten to a thousand — and none
of that code asks which kind of axis it is on.

A zoom that would leave a range narrower than its ticks can tell apart, or wider
than a million times what the deck gave, is refused whole for that axis rather
than clamped part of the way: a notch that half worked would move the value out
from under the pointer.

### What a view does to what is drawn

**The data is confined to the plotting area wherever somebody chose the range**
— the deck, by stating one, or a presenter, by looking at part of the plot. A
range fitted to the data holds every point by construction; a chosen one is a
promise about the axes, and nothing made the data keep it. Each series is a
group clipped to the area, let out by the line's own width and by a marker's so
that a curve lying exactly along an axis is not shaved by the clip that is there
for the ones that leave. A *marker* whose point is off the axes is not drawn at
all rather than drawn in part: half a dot on the frame says there is a value
where there is not.

**And the geometry is cut before it is a path.** Zoomed a million times, a point
two units away is two million areas away. `clip_segment` (Liang–Barsky) cuts
each segment of a series to a rectangle a little outside the clip, and
`clip_polygon` (Sutherland–Hodgman) cuts a fill to the area itself, so no
renderer is handed that coordinate. A segment wholly inside comes back bit for
bit, which is why stating the range the data already had changes no pixel
(`crates/layout/tests/plotting.rs` asserts it) and why no reference image of an
unzoomed plot moved when this was built.

A fill is cut to the area *as geometry* and not by a second clip: a clip there
would put its own soft edge on the very row of pixels the fill's edge is on, and
two soft edges multiply.

**A note goes when its place has left the view.** As the deck framed the plot it
is drawn wherever it was put, the margin included — a label just past the end of
a curve is how a curve is labelled.

### What it costs

Easing a plot is a lowering per frame. Measured by
`what_looking_into_a_plot_costs` in `crates/runtime/tests/plots.rs`, debug
profile:

| points | a curve | a scatter | a scatter, a twentieth of it in view |
|---|---|---|---|
| 100 | 0.06 ms | 0.07 ms | 0.08 ms |
| 10 000 | 0.33 ms | 2.6 ms | 0.28 ms |
| 100 000 | 2.7 ms | 32 ms | 3.2 ms |

A curve is one path however long. A marker is a scene node (§62), which is what
makes the whole view of a hundred thousand of them slow and a zoomed one fast: a
marker off the axes is not made. Batching a series' markers into one path is the
fix if a deck ever needs it.

**A line of far more points than the plot has columns is thinned as it is
drawn.** Past 32 768 points, a line whose x only increases keeps the first,
last, lowest and highest of each of 8192 columns, so a spike one sample wide is
still there. A million points took over 25 seconds and six gigabytes to draw
and take under four and 400 MB. It is chosen again for what is showing, so
zooming in brings every point back. A line that doubles back is left whole.

## The model

A `Plot` is two `Axis`es, a list of `Series`, `Note`s and `Guide`s, an optional
`Legend`, and how it is ruled and lettered.

A `Series` is points plus how to draw them:

| Field | What it decides |
|---|---|
| `points` | the data, in the order it is joined |
| `width`, `dash` | the line's thickness and whether it is broken; zero width draws none, which is a scatter |
| `marker`, `marker_size` | what is drawn at each point, if anything |
| `area` | a fill from the curve to a level |
| `spread` | each point's uncertainty, as a whisker or as a band |

One type rather than an enum of kinds, because the kinds are not disjoint: a
series can have a line *and* markers *and* a band. An enum would have to name
every combination.

An `Axis` is a label, an optional stated range, a `Scale` (even or logarithmic),
its `Ticks` (about so many, every so much, exactly here, or none), how many
minor ticks sit between two major ones, whether each has a grid line, a number
format, and how far a *fitted* range reaches past the data.

A `Guide` is a reference line at a value or a shaded span between two, across
the whole plot and behind the data: a threshold, a noise floor, the interval a
fit was made over.

### Every label is content

A title, an axis label, a series' name, a note, a guide's label, a tick an
author placed: each is `Content`, so each takes anything a slide can hold. A
string converts, and reads as one. An equation is `math("1/e")` — the same call
that writes one anywhere else.

There is **no `$..$`**. It was tried by the first person to want an equation on
a curve, and it is another system's notation: honouring it would make a dollar
sign in a label mean something and give mathematics a second spelling that only
works inside a plot. A test asserts that `"$1/e$"` is drawn as written.

The plotter reaches text through `plot::Pen`, a trait implemented in
`document.rs` by something that holds the layout engine. A label that is nothing
but words — every generated tick label, and most authored ones — is shaped and
drawn as one run, as a plot's lettering always was. Anything else is laid out as
content and put where its anchor says by its box: a line of text measures from
the top of its capitals to its baseline, so centring that box on a point puts
the middle of a digit there, where the short way round puts it too, and a
fraction is centred on its point rather than hung from it.

Labels are set at two fifths of the text around them unless `text_size` says
otherwise. Mathematics at that size is small — an exponent smaller still — so a
plot that is keyed by equations usually wants `.text_size(em(0.5))` or more.

### The key

`Plot::legend` is `Option<Legend>` and starts `None`. A plot of one curve under
a title that names it has no use for a key, and one drawn over the data unasked
is ink in the way of what the plot is for. A series is named for other reasons
too: it is how a reader of the source knows which curve is which.

Each entry is drawn *by the series it names*: `marker_shape` and the dash
pattern are shared between the data and the key. So a scatter is a marker with
no line through it — a line through it would be a statement that the points are
joined — a dashed curve is a length of the same dashes, a filled one has its
fill under its line.

It goes in any corner or against any edge of the plotting area
(`legend_at(Bottom + Left)`), or beside the area (`legend_outside`), which costs
the data some width and covers none of it.

### There is no `bars` series, deliberately

An earlier version of this file — and AGENTS.md §54 — described a `bars` field
on a series, drawn as one rectangle per point at a width stated in **data**
units. It was withdrawn in favour of [`shape`], and the
reasoning is worth keeping because it is the same reasoning as the binning
argument below, one level up.

A rectangle on a slide is a *drawing* capability. A plot is one thing that
happens to want rectangles; a callout box, a bracket, a connector and a legend
swatch are others. Reaching the rectangle through a plot series meant the same
picture arrived at from the wrong direction, and it put the engine in charge of
a question — how wide is a bar — that belongs to whoever is drawing the chart.
`Item::Path` says so in its own doc comment.

So a bar chart is written with `shape`, which takes a start point and a run of
straight or curved segments in its own coordinates:

```rust
fn column(x: Abs, width: Abs, height: Abs, colour: Color) -> Content {
    shape(x, Abs::ZERO)
        .to(x + width, Abs::ZERO)
        .to(x + width, height)
        .to(x, height)
        .close()
        .fill(colour)
}
```

Each column is its own item, which is the property the `bars` field also had and
the one §62 asks for: twenty bars are twenty scene objects, so a camera can
frame one, a live update can change one, and the inspector reports twenty
columns where a reader sees twenty columns.

Two consequences an author now owns rather than inherits. The columns must be
placed in the same coordinates as whatever they sit beside, since nothing maps
them through a plot's axes for them — and so they do not follow a plot that is
zoomed. And a zero-height column should be omitted rather than emitted.

## Ranges are fitted to what is drawn

An axis with no stated range fits the data: its points, the ends of their
whiskers, and the level a fill reaches. Stating one is what stops the axes
jumping while a live curve grows, which is the difference between watching a
solver converge and watching a plot rescale.

`pad` lets a *fitted* range reach a fraction of itself past the data, so the
first and last markers do not sit on the frame. A stated range is a promise and
is never moved by it.

**A stated range may run backwards, and that means a reversed axis.**
`.y_range(10.0, 0.0)` puts zero at the top: a depth axis, which is how a well
log and a seismic section are drawn. `Range::fraction` divides by a signed span,
so this needs nothing special anywhere downstream — and a reversed axis zooms
about the same place and stays the way up it was, which has a test.

A stated range that an axis **cannot show** is a different thing: not finite, or
reaching nought or below on a logarithmic axis. Nothing can be drawn from it,
and it is reported (§34) rather than leaving a blank rectangle. A *view* that
cannot be shown is ignored for that axis instead: the deck's own range is an
answer a presenter can recover from.

### Logarithmic axes

Only positive values have a place on one. A point that has none is left out and
counted apart from a non-finite one (`PlotStats::unplaceable`), because the
cause differs and so does what to do about it; a fitted range ignores it rather
than running to minus infinity.

Ticks are whole decades wherever the range holds at least two, with two to nine
of each decade as minor ticks whether or not any were asked for — those are what
make a logarithmic axis readable as one. Zoomed to under a decade there is
nothing of its own to rule by, and the ticks go back to round values in the
data's units, still *placed* logarithmically.

A column of decades is written one way from end to end: `0.001 .. 10000` in
full, anything wider with an exponent throughout. One tick reading `1e-5` under
another reading `0.0001` is a column a reader has to translate half of.

## Ticks

A number is written for a reader rather than for a program: a true minus sign,
not a hyphen, and a power of ten as one, with its exponent raised (`written`, in
`stage_doc::plot`). Below, `1e-12` is only how the value is said here. A title
or an axis label that is an equation and nothing else is set in display style,
since it has the line to itself.

Chosen at round values near the requested count, and written with as many
decimals as the interval needs. The one rule beyond formatting is that a tick
never reads **-0**: negative zero is a real float and an unreadable label, and
it appears wherever an axis is fitted to data straddling zero — which for
residuals, anomalies and differences is always.

As many decimals as the interval needs, **however many that is**. They were
capped at ten and the tick values rounded to the same ten, so on an axis whose
step was smaller than that every tick rounded to one value: a series in farads,
1e-12 to 5e-12, got five marks on one spot, each labelled `0.0000000000`. What
is capped is only how a label is *written* — past ten decimals it is `2e-12`.

Ticks that come out equal are one tick: far from zero, a step can be smaller
than the numbers there can tell apart. Past 1e15 a label is written with an
exponent.

A step an author chose (`x_tick_every(0.25)`) is written with the decimals *it*
needs, which is two: one would label four different ticks `0.2`, `0.5`, `0.8`,
`1.0`. A unit alone (`y_unit("%")`) leaves the digits to the interval, so a
column reads `0.0%`, `2.5%`, `5.0%` rather than raggedly. Ticks an author
*placed* (`x_ticks_at`) read as written, or as whatever content they were given
— `(PI / 2.0, math("pi/2"))` — and stay where they are when the plot is zoomed.

## Dashes are a path operation

`Path::dashed` in `stage-core` cuts an outline into dashes by length, carrying
a dash round a corner rather than restarting at it — so a curve drawn through
many points is dashed by its length and not by its vertices. It is a path
operation rather than a property of a stroke because a dashed line is a
different *outline*, and everything downstream of an outline already knows what
to do with one: both rasterizers stroke it and the exporter writes it as
vectors. A dash array on `Stroke` would have to be taught to each of those
separately, and to agree.

A pattern is in multiples of the line's thickness (`Dash::pattern`), so a
heavier line gets longer dashes and reads the same at any weight.

## Binning is not here, and that is the point

Counting samples into bins is **not** in the engine, and a first version of this
got that wrong.

§15b is explicit: *the engine should never need a feature for something the deck
can do in Rust.* Binning is arithmetic, and it is arithmetic with opinions in
it — how many bins, whether the last one is closed at both ends, whether a `NaN`
is dropped or clamped. Those are the author's opinions. An engine that owned
them would have to defend and version them forever, for no capability that was
not already there.

What a deck writes instead, in full:

```rust
fn binned(samples: &[f64], bins: usize) -> (Vec<[f64; 2]>, f64) {
    let lo = samples.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let width = (hi - lo) / bins as f64;
    let mut counts = vec![0.0; bins];
    for sample in samples {
        counts[(((sample - lo) / width) as usize).min(bins - 1)] += 1.0;
    }
    let points = counts.iter().enumerate()
        .map(|(n, c)| [lo + width * (n as f64 + 0.5), *c])
        .collect();
    (points, width)
}
```

Nine lines, every decision in them visible and changeable. The same goes for a
fit: `examples/19-plot-styles.rs` draws a least-squares line through its
readings, and the three lines that find it are in the deck.

The line between the two is the one this file's surface is drawn along. *How a
series is drawn* — its dashes, its markers, a band about it — is the plotter's,
and is broad on purpose, because a figure is read for its details. *What numbers
the series holds* is the deck's.

## What is not here yet

- **Linked axes.** Two plots of the same quantity zooming together: §19b's
  matched zoom, for plots. A named axis matched by name is the obvious model.
- **A readout under the pointer** — the value a hand is over, written beside it.
- **Colour-mapped grids with a colour bar.** The largest remaining category of
  figure that has to be exported rather than drawn.
- **A second y-axis.**
- **A plot that follows the camera** when the *slide* is zoomed. ADR-0021 has
  why this was not the design.

## Three ways a plot draws nothing, and all three say so

A rectangle of empty slide where a figure was placed is §34's exact failure: the
author has nothing to go on, and it looks the same whatever caused it.
`PlotStats` carries the reason back, and `document.rs` reports it.

- **A stated range the axis cannot show** (`bad_range`). Almost always a bound
  computed from a series that diverged. A *reversed* range is not a fault.
- **Every point not finite** (`Blank::NoFinitePoints`). The `skipped` count
  cannot report this one: there is no range to fit, so the loop that counts
  dropped points never runs. A plot with no points *at all* is a plot of nothing
  rather than a mistake, and stays quiet — a deck places one before its solver
  has said anything. It is still marked as a plot in the scene, so a step that
  names it finds one.
- **No room to draw in** (`Blank::NoRoom`). A size that came out negative, or
  margins that came to more than the plot was given.

Drawing a plot *again* says nothing. A view with no data in it is where
somebody looked, not a mistake in the deck.

## Tests

- `crates/doc/src/plot.rs` — ranges, views, scales and `marks`, with no font:
  the arithmetic that decides what an axis reads.
- `crates/core/src/path.rs` — dashing.
- `crates/layout/tests/plotting.rs` — that a plot is structure, and that data
  lands where the axes say.
- `crates/layout/tests/plot_features.rs` — the key, labels that are content,
  scales, ticks, line styles, uncertainty, guides, and what `replot` does and
  does not change: the frame is where it was, the line is as thick, the ticks
  are round, and going back is exact.
- `crates/runtime/tests/plots.rs` — what a hand and a step do, in the plot's own
  ranges rather than in pixels: a picture that merely got bigger would satisfy a
  pixel test while being the exact thing this is not.
- `crates/runtime/tests/opening_at.rs` — `--plot` on the `resume:` line.

The layout and runtime ones need Arial and stand down without it, saying so. The
mathematics font is this repository's own, so its absence is a failure.
