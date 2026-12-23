# ADR-0018 — Coordinate planes rather than georeferencing

**Status:** accepted
**Date:** 2026-09-02

## Context

The author gives talks comparing geophysical grids: two surveys of the same
ground, different measurements, shown side by side. The comparison an audience
has to make is between the same *place* in both pictures, and a slide cannot
help them make it — they are asked to hold one picture in their head while
looking at another.

What was wanted: zoom into one map and have the other follow, so both halves of
the screen show the same ground at the same magnification.

The author's own framing of the constraint, which turned out to be the right
one: *"I do not think that a projection library belongs in this viewer project.
This is a presentation creation software, not a geospatial software."*

## Decision

**A figure may declare that it depicts a stated region of a named plane.** The
engine holds a name and an affine map, and nothing else.

    image("magnetics.png")
        .width(inches(6.6))
        .plane("survey", extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0))

The name is an opaque token, matched between figures and never interpreted —
the same treatment a `tag` gets. Nothing parses an EPSG code, reprojects, or
knows what a datum is.

**A pane is a window with a view of its own**, and two panes whose figures name
the same plane track each other, matching centre and scale.

The test that keeps this honest: *does the engine ever need to know what a
projection means?* No. If it ever would, the answer is that the deck exports its
figures in one projection, which is what a person does anyway.

## The consequence, stated rather than discovered

If a deck declares two figures on one plane and they were exported in different
projections, they will zoom together and be wrong, and **no part of this system
can detect it**.

That is an authoring error of the same kind as a mislabelled axis. It is written
into `stage_core::plane`'s module documentation so that somebody later does not
close the gap by growing a CRS parser, which is the whole thing this decision
avoids.

## An extent calibrates; it does not bound

The design was originally proposed as "two images, same projection, same size,
coordinates relative to the upper-left corner". Two changes, both from the
author, both improvements:

**A stated extent instead of corner-relative pixels.** Corner-relative bakes in
a sign convention — image *y* goes down, northing goes up — at the wrong layer,
and it fails silently on a crop: two exports at 1200x900 satisfy "same size"
while one carries twenty pixels of padding, and nothing can detect the
misalignment. A stated extent costs four numbers every export tool already
prints, and in exchange the figures need not be the same pixel size, need not be
the same size on the page, and need not cover the same region.

**The extent must not limit the coordinate system.** *"I do not want zooming to
break if I zoom in on an edge, outside of the extent."* Two corners determine an
affine map and an affine map is total, so this needed no mechanism at all: the
map is valid west of the west edge and north of the north edge, with negative
and unbounded values, and never clamps.

That dissolved two fallbacks that had been under consideration — choosing a
plane by proximity to the cursor, and only starting a matched zoom while the
cursor is inside the data. Both would have been surprising in exactly the
situation they were meant to serve. Routing is by the pane's rectangle on
screen, which is a different question and one whose answer does not change with
the zoom.

## A pane is a clipped group, not a second camera

Considered and rejected: a second `Camera` with a viewport rectangle, rendered
in its own pass.

It is the more obvious model and it is honest to §18. It also touches every
consumer: the renderer grows multiple passes, input grows viewport routing, and
recording, PDF export and the scene inspector each grow a concept.

A pane instead lowers to a **clipped group with a transform under it**, which is
a shape the scene graph already has. Nothing below the runtime learns anything:
PDF export, recording, hit-testing and inspection all work unchanged. The only
new machinery is one hit-test.

Text stays sharp either way — a node transform is applied before rasterization
exactly like the camera's — so this gives up nothing §18 asks for.

Two nodes rather than one because a clip is expressed in the node's own
coordinates: a clip and a moving view on the same node would move together, and
a window whose frame slides about as its contents zoom is not a window.

## The bare wheel zooms the data; control-wheel zooms the slide

A pane is chosen by where the pointer is, which works while panes are small
islands on a slide and stops working the moment they are the point of it: a
split view fills the screen, so every wheel notch lands on a pane and the slide
becomes unreachable.

A modifier is needed, and it must select the *slide*. The alternative — plain
wheel for the slide, modified for the panes — puts the modifier on the gesture a
presenter makes constantly, since during a talk the wheel is over the data.

`Action::ZoomSlideBy` is a separate action rather than a flag on `ZoomBy`,
because §22 asks input to be mapped to what was *meant*: "closer to this data"
and "show me the whole slide" are two intentions, not one intention with a bit
set. That also means `PlatformEvent::MouseWheel` carries modifiers, unlike
`MouseInput` — a note there argued against adding them "for the sake of a
ruler", and this is not that: the state is already tracked in the same loop, and
a modified wheel is a different gesture rather than a variation on one.

## A window is not a figure

A pane is sized independently of what is in it, and the case that matters is a
pane **larger** than its figure: a whole half of the screen with the data
somewhere inside. That is the difference between a split view — where zooming
fills the half — and two picture frames, where it stops at the edge of an image.

Nothing may assume the two are the same size, and a test drives a 7.5-inch
window holding a 6.6-inch figure to keep that true.

## Centre and scale, not the visible rectangle

Two panes of different shapes cannot show the same rectangle without one of them
distorting. Matching the centre and the magnification means a wider window
simply sees more, which is what a person expects.

## Alternatives rejected

**Read georeferenced files (GeoTIFF, world files).** It moves the projection
problem into the engine without solving it — a GeoTIFF's CRS is only useful if
something can reproject — and it makes the feature unavailable to the common
case, which is a figure exported from a plotting script with no georeferencing
in it at all. The author knows the extent; the file often does not.

**Require identical pixel dimensions.** Simpler to implement and silently wrong
the first time a figure is re-exported with a different crop, with nothing to
notice. See above.

**Let the pane declare the plane instead of the figure.** Rejected on the
author's own reasoning: the figure is the thing that has an extent. A pane
holding a base map with an overlay on it then still works, and moving a figure
between panes does not move its calibration.

**A zoom factor on the step instead of an amount of ground.** A factor means
something different in each pane, because the figures are drawn at different
sizes — `across: 2.0` would put the two windows at different scales, which is
the one thing this feature exists to prevent. An amount of ground means the same
thing in both, and is the number an author knows.

**Warn when two figures share a plane name.** That is what a duplicate `tag`
does, and it would fire on precisely the case the feature exists for. Sharing is
the point.

## What it cost

One latent defect, found by introducing the first container in the engine that
carries a transform. `bounds_under` measured a box's contents in page
coordinates while the box's frame origin was in its container's; every previous
container laid out in page coordinates with an identity transform, so the two
agreed and nothing noticed. A box inside a pane came out as large as the pane
however small the figure in it was. It now maps its answer back through the
parent's world transform.

That is a no-op wherever the chain above is the identity, which is everywhere
except a `rotate`. There it is a real correction, and it moved one committed
image: the right border of a rotated bordered box holding an equation shifted
**0.08 px**, because the box had been sized partly from a rotated bounding box
and partly from an unrotated origin. Small enough that nobody would have found
it, and wrong in a way that had no bound — a box rotated further would have been
wrong by more.
