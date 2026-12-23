# Panes and coordinate planes

AGENTS.md §19b. Two grids of the same ground, side by side, zooming together.

## The three pieces

| | what it is | where it lives |
|---|---|---|
| **plane** | a name and an affine map, declared by a figure | `stage_core::plane`, `stage_doc::Plane`, `stage_layout` |
| **pane** | a window with a view of its own | `stage_doc::Item::Pane`, `stage_scene::Pane`, `stage_runtime::panes` |
| **the link** | two panes on one plane, tracking | `stage_runtime::panes::match_others` |
| **the step** | a state that puts every pane on a plane at a place | `stage_doc::Change::LookOn`, `stage_runtime::panes::look_on` |

Each is useful without the others. A plane with no pane gives a pointer readout
in survey coordinates. A pane with no plane is a window onto a large figure that
a presenter can explore. Together they are matched zoom.

## An extent calibrates; it does not bound

The decision everything else follows from.

`extent(west, south, east, north)` says what plane coordinates the figure's
corners hold. Two corners determine an affine map, and an affine map is **total**
— it answers for every point, including points far outside the picture, with
negative and unbounded values.

So `PlaneMap::local` and `PlaneMap::plane` never clamp, never fail, and never
have a special case at the edge. Zooming into the corner of a figure and
continuing works because there is nothing there to stop it. A design that
treated the extent as a clip would break exactly where a presenter is most
likely to be looking, and would need a rule about the boundary that no rule
makes pleasant.

The corollary that surprises people: **nothing anywhere asks whether the pointer
is inside the data.** Routing an action to a pane is a question about the pane's
rectangle on screen, which is a different question with a different answer, and
one that does not change however far anything has been zoomed.

## Edges, not minima

`Extent` stores `left`, `top`, `right`, `bottom` — the value at each *edge* —
rather than minima and maxima. That is what makes a y-down plane free instead of
a flag:

| | `top` | `bottom` |
|---|---|---|
| a north-up map | 4 313 000 | 4 310 000 |
| a depth section | 0 s | 4 s |

Both are linear interpolation between the two, and neither is a special case.
`extent(west, south, east, north)` is a convenience for the first, taking the
four numbers in the order `gdalinfo`, `rasterio` and GeoJSON print them so they
need not be shuffled; `Extent::corners` is the general form.

## A window is not a figure

A pane is sized independently of what is in it, and the interesting case is a
pane **larger** than its figure: a whole half of the screen, with the data
somewhere inside. That is what makes this a split view rather than two picture
frames — zooming fills the half with data instead of stopping at the edge of an
image, which is what ArcGIS's split compare does and what a presenter expects.

Nothing may assume the two are the same size. `Camera::framing(pane.size)` rests
on the *pane*, `Linked::to_content` carries a place through whatever sits
between the pane and the figure, and `content_per_plane` is measured rather than
derived from the figure's dimensions. A test drives a 7.5-inch window holding a
6.6-inch figure for exactly this reason.

A mount or background drawn *inside* a pane is content and zooms with the data,
so its edge slides about under magnification. A window frame belongs **behind**
the pane, at the same position and size, where it stays put.

## Why a pane is two nodes

```
window   clip = the pane's rectangle, transform = where it sits    <- named
  view   transform = the view                                      <- driven
    …    the deck's content, in the pane's own coordinates
```

A clip is expressed in the node's own coordinates, so a clip and a moving view
on one node would move together — a window whose frame slides about as you zoom
is not a window. Splitting them makes the frame fixed and the contents free,
which is what a window is.

It also makes the hit-test independent of the view: `panes::under` inverts the
*window's* transform, which never changes.

## Why not a second camera

The obvious design is a `Camera` with a viewport rectangle, rendered in a second
pass. It is honest to §18 and it touches everything: the renderer grows multiple
passes, input grows viewport routing, recording and PDF export each grow a
concept.

A clipped group with a transform under it is a shape the scene graph already
has. So a pane exports to PDF, records, hit-tests and inspects with no consumer
below the runtime learning anything. The only genuinely new machinery is one
hit-test in `Session::act_on_pane`.

Text stays sharp either way: a node transform is applied before rasterization
exactly like the camera's, so §18's "do not implement zoom by scaling a
screenshot" is respected by construction.

## The view is a `Camera`

A pane's view is centre, zoom and rotation over the pane's own size — which is
exactly `Camera`. So anchored zoom, the zoom clamp, geometric interpolation and
the drag arithmetic are the tested implementations rather than second ones.
`Camera::framing(size)` is the identity view, which is where a pane starts.

Views are held in `panes::Views`, **keyed by name rather than by node**, because
a pane's identity is its name: a `Window` is looked up fresh from the scene on
every action and nothing holds one between them. Views are session state and
are cleared on leaving a slide, for the same reason the camera returns home.

## Four coordinate spaces

Every bug in a feature like this is a step taken in the wrong one:

```
content --[the pane's view]--> pane --[the window's transform]--> page
        --[the session's camera]--> screen
```

`panes::Aim` carries an action from screen back to pane coordinates by inverting
the transforms actually used to draw, rather than by dividing by a zoom —
dividing is right only while nothing is rotated, which is the same argument
`crate::control` makes for the session camera.

## Matching centre and scale

What is displayed per plane unit is `content_per_plane * zoom`, so equating two
panes gives

    zoom_target = zoom_source * source_scale / target_scale

A figure drawn *smaller* on the page is zoomed *further* to show the same
ground. Written the other way up it is the same expression with the same units
and is silently wrong — which is why the test that guards it compares metres per
inch rather than comparing the two zooms.

`content_per_plane` is measured by mapping two places rather than by
decomposing a matrix, so it stays right whatever sits between the pane and the
figure: a nested group, a scaled container, a placement.

**Centre and scale, not the visible rectangle.** Two panes of different shapes
cannot show the same rectangle without one distorting. Matching what is in the
middle and how magnified it is means a wider window simply sees more.

## What routes to a pane, and what does not

| action | goes to | arrives |
|---|---|---|
| `ZoomBy { at }` | the pane under `at`, else the session camera | eased |
| `PanBy { at: Some(..) }` — a drag | the pane under `at`, else the session camera | at once |
| `PanBy { at: None }` — a key, a tilt wheel | always the session camera | at once |
| `ResetCamera` | the pane under the pointer **if it has been moved**; otherwise the camera **and every pane** | eased |
| `ZoomSlideBy { at }` | always the session camera | eased |
| `ZoomView`, `FocusOn`, `FocusNext`… | always the session camera | eased |

A pane is chosen by where the hand is, so an action carrying no position has
nothing to choose with. That is why `PanBy` carries an `Option<Point>` rather
than being routed by the last known pointer: a drag says where the hand is, and
a control-arrow pan has no hand at all. Routing every pan by the pointer handed
keyboard pans to whichever window the mouse happened to be resting over.

`ResetCamera` is the one action that can reach both. Over a pane that has been
moved it puts that pane back; over a pane that is **already back**, and away
from every pane, it resets the camera and every pane together. Both halves are
needed: swallowing it over a resting pane left the session camera unreachable
from the keyboard on a deck whose panes fill the screen — after a control-wheel
zoom there is nowhere to put the pointer that is not a pane — and always sending
it to the slide would leave a window zoomed in with no way out. Either way round
on its own is a key that half works.

### Control-wheel, and which way round it goes

`ZoomSlideBy` is what a **control**-wheel produces, and it exists because a deck
whose panes fill the screen leaves nowhere to put the pointer that is not a
pane — so the bare wheel could never reach the slide again.

It is a separate *action* rather than a flag on `ZoomBy` because the two are
different intentions: "closer to this data" and "show me the whole slide" are
the questions a presenter is asking, and §22 asks input to be mapped to what was
meant rather than to which button produced it. The unmodified gesture is the
common one — during a talk the wheel is over the data — and the occasional one
carries the modifier. Inverting that is one line in `crate::input`.

### Easing

A wheel notch eases; a drag does not. `panes::Move` says which, and the reason
is the one the session camera has used since the wheel was wired up: a notch is
a discrete event with no hand position to follow, and jumping between notches
makes a staircase rather than a zoom, while a drag tracks the hand and easing it
would slide the content out from under the pointer.

Two consequences of easing that are easy to get wrong, and are tested:

- **A notch compounds from the destination**, not from wherever the ease has
  reached (`Views::goal`), so spinning the wheel quickly arrives where spinning
  it slowly would.
- **A partner matches the source's destination** for the same reason. Matching
  the current value would set the partner chasing a moving target, landing short
  by however far the source travelled after it was read.
- **A pane already heading where it is being sent is left alone.** A tween from
  rest to rest draws nothing and keeps the frame loop awake for its whole
  duration, which on a deck whose panes have not been touched is what every
  Escape and every state change cost.

## What this deliberately does not know

Whether two figures an author claimed are in the same projection actually are.
Nothing here parses an EPSG code, reprojects, or knows what a datum is. If a
deck says two figures are on the plane `survey` and they were exported
differently, they will zoom together and be wrong.

That is an authoring error of the same kind as a mislabelled axis, and it is the
price of a presentation system not becoming a geospatial one. The boundary is
written into `stage_core::plane`'s module documentation so that somebody later
does not "improve" it into a CRS parser.

## What it found

Introducing the first container in the engine with a **transform** exposed that
`bounds_under` measured a box's contents in page coordinates while the box's own
frame origin was in the container's. Every previous container laid out in page
coordinates with an identity transform, so the two agreed and nothing noticed. A
box inside a pane measured its contents as reaching from the page's origin and
came out as large as the pane however small the figure in it was.

`bounds_under` now maps its answer back through the parent's world transform.
That is exactly a no-op wherever the chain above is the identity, which is
everywhere except a `rotate` — and there it is a genuine, if tiny, correction:
the one committed image with maths in a rotated bordered box moved its right
border **0.08 px**, because the box had been sized partly from a rotated
bounding box and partly from an unrotated origin. Measured rather than waved
at, and the golden was accepted after looking at it.

## A step drives the panes

```rust
.step(look_on("survey", (515_100.0, 4_310_800.0), 1_500.0).label("the anomaly"))
```

Matched zoom, authorable rather than only interactive — §19's camera targeting
generalized from object *names* to *coordinates*, which is what a plane makes
possible. `Change::LookOn` is a state property like `Change::Look`, so stepping
back lands where stepping forward did however much wheel-spinning happened in
between.

**`across` is an amount of ground, not a zoom factor.** A factor would mean
something different in each pane, since the figures are drawn at different
sizes; an amount of ground means the same thing in both and is the number an
author actually knows. `None` moves the panes and leaves their magnification
alone.

**`whole_slide()` puts the panes back too.** "The whole slide" with two windows
still zoomed into a corner is not the whole of anything, and a step returning to
the overview would otherwise leave the presenter to undo the windows by hand.

A `look_on` naming a plane no pane on the slide is on is a diagnostic that lists
the planes that *are* there — the same treatment a step naming a missing tag
gets, and for the same reason: it would otherwise do nothing at all, in silence.

## A hand-driven view survives a rebuild

A pane driven by a **step** always came back after a `stage watch` rebuild,
because entering the state reapplies it. One somebody had zoomed with the wheel
did not, so an author adjusting a figure in a split view lost both windows on
every save while the slide camera returned — which is exactly the friction §58's
watch loop exists to remove, arriving through the one door nobody had closed.

Each pane **a hand has moved** now travels on the `resume:` line — and only
those. `Views` keeps a set of which panes the hand put where they are; a step's
`look_on` and a reset take a pane out of it, a gesture and the partner that
follows it put one in. A pane a step pointed is not on the line, for the reason
a blend a step dissolved is not: `--at` brings it back by entering the state,
and a line written before the rebuild would overrule the step the author had
just edited. It did, before the set existed — "moved" meant "not showing all of
itself", so `look_on(.., 1_500.0)` changed to `1_200.0` came back at fifteen
hundred.

The form is `--pane <name>,<zoom>,<x>,<y>`: the pane's name, and its view as zoom and centre
in **inches of the pane's own coordinates**. Those are the same three numbers
`--camera` carries for the slide, which is not a coincidence — a pane's view
*is* a `Camera` over the pane's size, and the two should read alike. A name
cannot contain a comma, so the four fields are unambiguous and the name goes
first, where a person reading the line finds it.

**Why not `--look <plane>,<x>,<y>,<across>`**, which the step already uses, is
shorter, is in the units an author knows, and would describe a matched pair with
one entry rather than two:

- **A pane need not be on a plane at all.** The first use for one, above, is
  exploring a single large figure, which declares nothing. That encoding could
  carry only some of the views and would need the per-pane one beside it anyway.
- **`across` is per pane; matching is per magnification.** `match_others`
  equalises the *scale* — the whole of "Matching centre and scale" above — while
  `look_on` gives every pane the same ground across its own width. The two
  coincide only when the panes are the same width, and "A window is not a
  figure" says they need not be. Reapplying a hand-zoomed pair through `look_on`
  would silently re-magnify the narrower window.

What is given up is meaning across an edit: move the figure inside the pane
between two builds and the same content coordinates point at slightly different
ground, where a plane-and-ground line would have followed it. That loss is
bounded by how far the figure moved; the alternative drops whole categories of
view.

The views are applied by `Session::look_panes_at`, **after** the slide and step
are opened — entering a state sets every pane on the slide, so applying them
first would be applying them to be thrown away — and at once rather than eased,
because a pane sliding into place while a window is opening is a wobble nobody
asked for. A name the rebuilt deck no longer has is skipped in silence: it names
something the author renamed or deleted on purpose a second ago.

## The neighbouring feature

A pane answers "two figures of the same ground, side by side, zooming
together". A **blend** answers the other half of the same question: two figures
of the same ground *in one rectangle*, dissolved into each other, so that
nothing moves at all. See `blend.md` — it shares this file's boundary about
projections and adds one of its own about registration, and the two compose: a
blend inside a pane zooms with it.

## Still open

- **PDF export writes the resting view.** A pane exports as a clipped
  transformed group, so whatever the view is at export time is what is written.
  That is right, and it means a handout cannot show two magnifications of one
  pane without two slides.
- **A pane holding figures on two different planes** takes the first in document
  order. Predictable, and nobody has needed anything else.
