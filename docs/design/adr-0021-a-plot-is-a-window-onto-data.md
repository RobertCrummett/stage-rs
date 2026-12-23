# ADR-0021 — A plot is a window onto data

**Status:** accepted
**Date:** 2026-10-11

## Context

`examples/09-plots.rs` said, in its own header, *"Try: zoom into the curve. It
is geometry, not a picture of geometry."* The author tried it, and reported what
that actually did:

> *"Zooming on plots should scale the grid and put axis on edges, similar to how
> zooming with the 'B' option on in the interactive viewer scales the B axis.
> The plot legend should be optional, and not included by default. If legend is
> included, it can move with the zoom if the zoom clips it. Make the figure
> intuitive. How to label curve with equation in stead of just string? That
> would be useful to put in the example, because I tried "$1/e$" and that did
> not work. Also, if the scatter uses the dots marker, the legend should
> reflect this. It should not use the orange line when all we have are dots. So
> plots should be living dynamic ways to interact with data. Make plots highly
> configurable, like matlab is. This will add more surface area to the program,
> but it is worth if for good plots I think."*

The wheel over a plot moved the slide's *camera*. So the plot got bigger, the
way a photograph does: its axes left the screen, its grid lines stayed where
they were and grew sparse, its tick labels became headlines, its line became a
band, and the key went off the top right corner. Every word of the example's
claim was true and none of it was what somebody zooming into data wants.

The comparison the author reached for is exact. With the page grid on
(shift-`B`), zooming the camera makes the grid *finer* — an inch, then a half,
then a quarter — and keeps its numbers on the visible edge
(`Session::grid_step`, `grid_numbers_within`). The grid is not magnified; it is
chosen again for what is showing. A plot's axes should do that.

## Decision

**A plot's view is two ranges, and looking into a plot is lowering it again
over different ones.**

`stage_layout::plot::lower` takes a `stage_doc::plot::View` — a range for
either axis, in the plot's own units, or nothing to mean "as the deck gave it".
Everything it draws is a function of the ranges that view gives: where the
ticks fall and what they read (`stage_doc::plot::marks`), where a grid line is,
where a point lands. So a zoomed plot is the same function run again:

- **the ticks are round values at a finer step**, because `marks` is asked
  about a narrower range and answers with one, two or five times a power of ten
  as it always did;
- **the axes are on the edges of the frame**, because that is where an axis is
  drawn and the frame is where the deck put it;
- **nothing is magnified** — a line is as thick as it was and a marker as big —
  because nothing was scaled;
- **the key is still there**, because it belongs to the frame and not to the
  data. That is the answer to "it can move with the zoom if the zoom clips it":
  under this design the zoom cannot clip it.

Three things can set a view, and they share the one type so they cannot mean
different things by it:

| | |
|---|---|
| a hand | the wheel over a plot narrows its ranges about the value under the pointer; a drag slides them; over the numbers along an axis, that axis alone |
| a step | `zoom_plot("decay", (2.0, 3.0), (0.2, 0.5))`, `zoom_plot_x`, `zoom_plot_y`, `whole_plot` |
| a `resume:` line | `--plot <key>,<x0>,<x1>,<y0>,<y1>` |

Control-wheel is still the slide, as it is over a pane (§19b), and for the same
reason: a plot can fill the screen, and the gesture that should cost nothing is
the one about the data.

### What had to exist for that to be true

- **Layout records each plot** (`PlotSlot`: the model, the space, the style) the
  way it records a live region, and `stage_layout::replot` draws one again in
  the place it occupies. `Compiled::replot` is the runtime's door to it.
- **The scene says what a plot is showing** (`stage_scene::Plotted`: frame,
  area, ranges, scales, home). Layout writes it every time it draws one, so a
  wheel notch is turned into ranges from what is *on screen* rather than from
  what the deck said, and a plot is found under the pointer from the scene
  alone.
- **`stage_runtime::plots`** holds the views, shaped like `panes::Views` because
  every question about *who* moved a view has the same answer there: a hand and
  a step are both drivers, the step wins where they meet, a notch eases and a
  drag does not, Escape puts it back, and only what a hand found travels (§58).
- **Arithmetic is along the axis, not on its values.** `Scale::flat` is the
  value on an even axis and its logarithm on a logarithmic one; zooming, sliding
  and easing are done on those, so a zoom on a logarithmic axis is by ratio and
  no code asks which kind of axis it is on.
- **Geometry is cut before it is a path.** A series seen through a chosen range
  is confined to the plotting area, and its polyline is clipped segment by
  segment (Liang–Barsky) to a little outside that — so a plot zoomed a million
  times does not hand a rasterizer, or a GPU's stencil pass, a coordinate a
  million areas wide. A segment wholly inside comes back bit for bit, which is
  why no reference image of an unzoomed plot moved.

### And the rest of what was asked

- **A legend is asked for.** `Plot::legend` is `Option<Legend>` and starts
  `None`; `.legend()` and each of its settings is a way of asking.
- **A key is drawn by its series.** `marker_shape` and the dash pattern are
  shared by the data and the key, so a scatter is keyed by its marker with no
  line through it, and a dashed curve by a length of the same dashes.
- **Every label is `Content`.** A title, an axis label, a series' name, a note,
  a guide's label, a tick an author placed. `math("1/e")` is the answer to "how
  do I label a curve with an equation", and is the same call that writes one
  anywhere else. The plotter reaches text through a `Pen` *trait* now rather
  than a pair of closures, implemented by something that holds the layout
  engine, so a label is laid out the way content on a slide is.
- **The surface is broad**: logarithmic scales, placed and stepped ticks with
  formats, minor ticks and grids, a frame, hidden axes, line dashes, seven
  markers, fills to a level, whiskers and bands, reference lines and spans with
  labels, a key that can go in any corner or beside the data. `Path::dashed` is
  the one new capability below the plotter, and is general: a dashed line is a
  different outline, which every consumer of an outline already draws.

## Rejected alternatives

**Coupling the lowering to the camera.** The most literal reading of the grid
comparison: keep one zoom, and have a plot notice how far the camera has gone
and re-choose its ticks, pinning its axes to the visible edge of the *screen*.
Rejected because it makes layout read the camera (§18: "the camera must be
independent of slide layout"), relays out on every frame of every pan, and
gives one plot's behaviour to the whole slide — the title and the caption
beside the plot would still be magnified off screen. A plot having a view of
its own is §19b's argument for a pane, and the grid overlay gets away with
following the camera only because it is an overlay.

**Zooming the data with a transform, as a pane does.** A pane's view is a
transform under a clip, which the renderer already reads; a plot could put its
series under one and scale them. It is cheaper — no relayout — and wrong in
three visible ways: a line zoomed four times across and once up is four times
thicker where it runs vertically, a dot becomes an ellipse, and the ticks do
not change. A plot is *defined* by the things a transform spoils.

**`$..$` inside a string.** It is what the author typed, and it is another
system's notation (§1, §15). Parsing it would make a dollar sign in a label
mean something, give the engine a second way to write mathematics that only
works inside a plot, and need an escape for the string that is meant literally.
The type is the fix: a label takes content, and `math(..)` is content.

**A legend by default, with `no_legend()` to remove it.** What there was. It
drew a key over the data of every plot that named its series, and a series is
named for other reasons — it is how a reader of the source and a live update
know which curve is which.

**A dash array on `Stroke`.** Each consumer of a stroke — two rasterizers and
the PDF exporter — would have to learn it separately and agree. As a path
operation it is taught to nobody.

**Requiring a name for a plot to be zoomable.** A pane needs one. A plot does
not: it is known by its name if it has one and otherwise by its place among its
slide's plots, counting from one — which a name can never be mistaken for,
since a name cannot begin with a digit. Reorder the plots between two builds
and a `resume:` line points at a different one; that is the cost `--blend`
already pays for a mix, and it is smaller than a plot that ignores the wheel
until somebody names it.

## Consequences

- **The bare wheel over a plot no longer zooms the slide.** That is the feature,
  and it is a change to every deck with a plot in it. Control-wheel is the
  slide; `PlotBuilder::fixed` gives a plot back to the slide entirely.
- **A deck that relied on the default legend loses it** and says `.legend()`.
  `examples/stress` did and does; `examples/demo`, `13-live` and the
  combinations test each drew one curve under a title that named it, and are
  better without.
- **Easing a plot costs a lowering per frame.** Measured
  (`crates/runtime/tests/plots.rs`, `what_looking_into_a_plot_costs`, debug
  profile): 0.07 ms for a hundred points, 0.33 ms for ten thousand, 2.7 ms for a
  hundred thousand on a curve. A *scatter* of a hundred thousand is 32 ms,
  because a marker is a scene node and that is a hundred thousand of them — and
  0.3 ms once zoomed to a twentieth of it, since a marker off the axes is not
  made. The whole view of a very large scatter is the case that would want
  batching; nothing has asked for it.
- **A drag belongs to what it began on** (`Session::pan_run`). Sliding a curve
  past the edge of its own frame used to be impossible to get wrong because a
  plot could not be slid; with the pane's rule — whatever the pointer is over,
  at each moment — it would have let go of the plot and taken hold of the
  slide.
- **The left edge of the plotting area can move by a few points during a zoom**,
  when the numbers up the side change width. The frame does not move and the
  far corner of the area does not; this is what MATLAB's default does too, and
  the alternative is numbers that overflow the plot's own box.

## Not done

- **Linked axes.** Two plots of the same quantity zooming together is §19b's
  matched zoom for plots, and the plane machinery is the obvious model: a named
  axis, matched by name. Nothing has asked for it yet.
- **A readout under the pointer.** The value the hand is over, written beside
  it. It is the next thing "a living way to interact with data" would mean, and
  wants deciding whether it is a presenter's tool or an author's.
- **Following the camera.** A plot under a control-wheel zoom is magnified like
  any figure, key and all. Pinning its axes to the screen then is the rejected
  alternative above; it is recorded here because it is the remaining half of
  what "it can move with the zoom" could have meant.
- **Colour-mapped grids, a second y-axis, and SVG's `stroke-dasharray`** — the
  last of which `Path::dashed` now makes a parse-and-call rather than a feature.

## Amended 2026-10-28: a marker may ask to grow

"Nothing is magnified" was right for every plot it was written against and
wrong for the first map of stations it met. The GMRC 2026 survey talk draws
3,711 gravity stations, four kilometres apart, as 1.6 pt dots over a picture of
the gridded field; looked into, the ground between them opens up and the dots
stay specks. The author: *"grid points need to get
slightly bigger when I zoom in."*

So a series can ask (`SeriesBuilder::marker_grows(power)`,
`Series::marker_growth`): its markers are drawn at their size times the plot's
**magnification** to that power, and never smaller than their size. The
magnification is how much narrower the range showing is than the deck's,
along each axis (on a logarithmic axis, in decades), and the geometric mean of
the two, since a zoom along one axis alone stretches the data only one way.

- **Opt in, nought by default.** Every plot that does not ask keeps the rule
  above, and every reference image is unchanged.
- **A power, not a factor.** One would keep a marker the same size against the
  data — a picture of the plot, which this ADR rejected for good reasons that
  still hold for a curve's points. A half doubles it at four times, which is
  "slightly bigger" and still a dot at a hundred times.
- **Never smaller than the deck drew it.** Zoomed out, a marker that shrank
  would vanish into the map it marks; the deck's drawing is the smallest it is.
- **The key keeps the deck's size**, because the key is the frame's and not the
  data's.
- **Layout reads the view, not the camera**: a control-wheel zoom still
  magnifies everything, these markers included, by the camera's rule.

`crates/layout/tests/plot_features.rs`,
`a_marker_asked_to_grow_is_larger_the_closer_a_plot_is_looked_into`.
