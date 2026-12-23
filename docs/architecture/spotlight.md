# The spotlight

AGENTS.md §18b. The screen in shadow, and a circle of it left lit around the
pointer.

## The problem

The camera answers *where is the room looking?* Zoom into a figure and the
answer is "this figure". The next thing a presenter says is "and you can see
*here* that…", and nothing answered *where is here*. A hand waved at a
projection screen does not reach the back of a room; the pointer is twelve
pixels and the same colour as half the slide.

Zooming further is the wrong answer. It throws away the context that made the
feature mean something, and it has to be undone to point at the next one.

The light is the right one. The view stays exactly where it was found, and the
part that is meant is the only part still at full strength.

## The three pieces

| | what it is | where it lives |
|---|---|---|
| **the state** | on or off, how far it has come in, how wide a hand asked | `stage_runtime::spotlight::Spotlight`, on the `Session` |
| **the picture** | a middle, a radius, a darkness, a window | `spotlight::Light`, from `Session::light(window)` |
| **the drawing** | a path with a hole in it, and a rim | `Light::scene`, drawn by the frame loop |

Nothing below the runtime has a concept for it. There is no node kind, no
layout item, no renderer command.

## Using it

| | |
|---|---|
| `s` | the light on, and again off |
| wheel, while it is on | bigger and smaller |
| ctrl-wheel | the slide's zoom, as always |
| drag | the slide (or the pane or plot the drag began on), as always |
| escape | the light out; again, the view back |

It stays on from slide to slide, it is there under `--present`, and `stage
watch` brings it back where it was pointing.

## The rules that shape it

### Screen space

The scene `Light::scene` builds is in **viewport** units and the frame loop
draws it through the device transform alone:

```text
slide, outlines, grid, guides, ruler      through the camera
the light                                 through the device transform   <- here
report, search, announcement, keys, D     through the device transform
```

So it is as wide on screen at any zoom, it is under the hand when the camera
moves, and it sits over everything that belongs to the slide and under
everything that is words for the person at the keyboard — an announcement or
the help card stays readable through it.

It is drawn over the **window**, which is the page only while the window is
the page's shape. `Session::light` takes the rectangle the frame loop calls
`seen`, the same one the grid's numbers hang from, so the bars beside a fitted
slide go dark with the rest.

### One path, wound two ways

The shadow is a single filled path: the window (and eight points more on every
side, so its own outer edge is never on screen), and a circle inside it going
round the other way. Under the non-zero rule the two cancel inside the circle;
under even-odd they would too. The hole does not depend on which rule a
backend was handed.

One path rather than four rectangles and a corner piece, because two abutting
anti-aliased edges each cover half a pixel and composite to *less* than a
whole one. That is a seam, and it would be exactly where the eye is.

A circle is four cubics, which is right to three parts in ten thousand of the
radius.

### The rim

A point and a half, at a third of white, on the circle.

Shadow over black is black. On a dark slide — which is most of the slides this
was built for — a light held over an empty part of the page could not be seen
at all without it, and nor could the wheel sizing it. This was found by opening
`examples/09-plots.rs` in a window, not by reasoning, and the first reference
image was drawn on a light page where the problem does not exist.

### The wheel

`Session::act` looks at whether the light is on before it looks at anything
else about a wheel notch:

```text
ZoomBy (the bare wheel)
    light on?  -> size the light, and stop
    over a plot?  -> its ranges      (§19d)
    over a pane?  -> that pane       (§19b)
    otherwise     -> the slide's camera
ZoomSlideBy (ctrl-wheel)  -> the slide's camera, whatever is on
```

The light comes first, ahead of the plot and the pane, because with it on a
hand is pointing rather than exploring: a wheel brushed while pointing at a
curve must not change what the curve's axes say. ADR-0022 has the argument and
what was rejected, including doing it the way `boomer` does.

A notch multiplies the radius by the factor the notch would have multiplied the
zoom by, eased over the same tenth of a second, and a run of notches compounds
from where it is heading. The radius is held between a quarter of an inch and
half the page's shorter side — a circle as tall as the page. Past that there
are places to hold the pointer from which nothing is in shadow, and the mode
would be on, holding the wheel, and invisible.

### Arriving

`Spotlight::arrived` is plain progress from 0 to 1 over 260 ms, eased where it
is used. Coming on, the shadow deepens while the circle closes from past the
window's farthest corner; going, the reverse. Kept as progress rather than as a
`Tween` so that turning it off half way goes back from there.

`Session::tick` reports it as movement, which keeps the frame loop drawing for
exactly that long. It is **not** part of `Session::is_transitioning`: that is
the question `record` asks to know a state has been arrived at (§59), and the
light is a hand's.

### The pointer

`Session::pointer` is where the light is. Three things about it changed or had
to be decided:

- **A drag moves it.** `Input` sends `Action::Pointer` only with no button
  held, so the light stayed where a drag began while the slide slid out from
  under it. The session now takes the hand's place from a positioned `PanBy`.
- **Before any pointer, the middle of the page.** The key can be pressed before
  the mouse has moved over the window, and a screen gone dark with no light in
  it would look like a fault.
- **After the pointer leaves the window, where it left.** `WM_MOUSELEAVE` is
  not tracked (`platform.md`), so the light stays at the last place it was
  seen. That is the last thing pointed at, which is the right thing to leave
  lit while a presenter reaches for their notes.

A movement of the pointer marks a frame only while there is a light to draw.
With it off the mouse is as free as it was (§68).

**The pointer is hidden while it is on, and so are its twins.** Over plots
joined to each other the pointer is a crosshair and the others draw crosses at
the same values (§25). Under the light the system's pointer is hidden -- the
light is the pointing -- and the crosses went on being drawn, three marks of a
fourth nobody could see ("my main cursor disappears but the other cursors on
other figures do not. We should make all cursors invisible", 27 October 2026).
`Session::draws_twins` is false while the light `is_on`, the same test that
hides the pointer, so the crosses go and come back with it.

### Across a rebuild

`--spotlight <radius>,<x>,<y>` on the `resume:` line, in inches of viewport,
while the light is on. `Session::light_up` puts it back *arrived* and sets the
pointer, because the window that replaces this one under `stage watch` opens
before the mouse has moved over it. The place may be negative: a pointer in the
bar to the left of a fitted slide is left of the page's corner.

## What it costs

Building the scene is five microseconds. Drawing it is the cost:

| | |
|---|---|
| software, 1920x1080, 16 threads | 8.6 – 9.2 ms |
| Direct3D | two stencil-and-cover passes |

Measured by `what_the_shadow_costs` in `crates/runtime/tests/spotlight.rs`
(`--ignored --nocapture`), on the AMD desktop, best of forty at a new place
each time. In software that is a translucent fill of every pixel on screen, on
every movement of the mouse, on top of the slide being drawn again under it —
most of a second frame's worth. It is the renderer a talk falls back to rather
than the one it runs on, and it is the cost of the shadow being one seamless
path; the alternatives that would be cheaper are the ones with seams.

## What is tested

- `spotlight.rs`'s own tests: arriving and leaving, notches compounding, the
  limits, and the picture — the circle untouched, every corner and both bars in
  shadow, the rim present on black — by rendering the scene and reading pixels.
- `crates/runtime/tests/spotlight.rs`: what the key and the wheel do to a
  session. Mostly what does *not* happen: the camera where it was, a plot with
  the ranges it had, a slide change with the light still on.
- `crates/runtime/tests/switching.rs`: both renderers draw it, the GPU declines
  none of it, and they put the circle's edge in the same place (the lit pixels
  are the circle, so their count is its area).
- `crates/runtime/tests/opening_at.rs`: out on a `resume:` line and back, and
  a value that is not one said rather than swallowed.
- `crates/stage/tests/overlay_look.rs`: two reference images, at rest and with
  the view taken in.

And once in a real window on each renderer, opened with `--spotlight` and
closed by being asked to: the software one was photographed, which is how the
rim came to exist.

## Not built

A light a **step** puts on a named object. `render`, `record` and `pdf` have no
pointer, so none of them draws this, and a recording of a talk given with it
will not show it. ADR-0022 says what the authorable half would be and why this
one is shaped so that it can be added.
