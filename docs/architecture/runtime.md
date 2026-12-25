# The runtime

Required by AGENTS.md §69. Covers `crates/runtime`: the camera, the input and
action model, and the seam between them. Presentation state (§20) and the
animation timeline (§21) will be added to this document as they are built.

The runtime is the layer that turns *what the presenter did* into *what the
renderer is asked to draw*. Everything below it — scene, layout, text, render —
is unaware that a presenter exists.

## Shape

```
platform events            actions                   camera / deck
     │                        │                            │
     ▼                        ▼                            ▼
  input::Input  ────────►  Action  ────────►  control::apply  ─────►  Camera
  (state machine)         (semantics)         (the only seam)         (data)
```

Four modules, each of which can be tested without the one to its right:

| Module     | Knows about                          | Deliberately does not know about |
|------------|--------------------------------------|----------------------------------|
| `camera`   | geometry, `Transform`                | windows, input, actions, scenes  |
| `action`   | viewport coordinates, `Name`         | keys, buttons, cameras           |
| `input`    | platform events, bindings            | cameras, scenes, slides          |
| `control`  | `Action` and `Camera`                | windows, keys, the frame loop    |

## The camera is data

Per §62, a `Camera` is three numbers: a world-space `centre`, a `zoom`
magnification and a `rotation`. `view(viewport)` composes them into a
`Transform`, and the renderer receives that transform exactly as it receives
any other. **Nothing in `stage-render` knows a camera exists**, which is what
§18 requires: zoom is a different transform fed to the same rasteriser, never a
scaled screenshot.

`focus(rect, viewport, padding)` derives a framing from an object's bounds,
which is what makes §19's semantic targeting possible: the framing follows the
object when the object moves, because it was never written down as numbers.

`world_at` is the inverse of `view`, and everything that needs to go from the
screen back into the world goes through it — anchored zoom, drag panning, and
eventually link hit-testing. Deriving the inverse from `view` rather than
writing a second copy of the arithmetic is what stops the two drifting apart.

### Zoom interpolates geometrically

`lerp` moves `zoom` geometrically and `centre`/`rotation` linearly. Halfway
from 1× to 100× is 10×, not 50.5×. Linear zoom spends the first half of the
move already past the halfway magnification and reads as a lurch followed by a
crawl. Rotation takes the shortest turn, so 350° → 10° goes forward through
zero rather than backwards the long way.

### §18, measured rather than asserted

`cargo run --release -p stage-runtime --example zoom` renders one slide at four
zoom levels along a `lerp`, then produces the same four views the forbidden way
— one rasterisation, magnified — and measures both identically: the average
width of the antialiased fringe at glyph edges.

    framing      zoom    re-rasterised    scaled bitmap
    t=0          1.00             1.53             1.53
    t=0.34       1.53             1.56             2.32
    t=0.67       2.31             1.44             3.31
    t=1          3.48             1.61             5.06

The re-rasterised fringe stays near a pixel; the magnified one grows with the
zoom. At t=0, where the magnification is 1, the two agree exactly — the control
that says the metric is measuring magnification and nothing else.

## Actions

§22 requires an input/action abstraction rather than interaction handled in the
frame loop. `Action` is that vocabulary, and two properties of it are
deliberate:

**Actions carry viewport coordinates, never pixels.** The device scale is
divided out once, at the edge, in `Input`. A wheel notch over the same part of
the slide means the same thing on a 1080p laptop and a 4K projector (§32).

**No action names a key, a button or a window.** The same `Advance` can come
from the keyboard, a presenter remote, a recorded script or a test, and nothing
downstream can tell which. That is what will let §22's "trigger animation" and
§59's deterministic playback drive the identical code path.

`Action::FocusOn` carries a `Name`, not a `NodeId`. A `NodeId` is valid only
within one compilation, so a binding or a script holding one would silently
point at a different object after a reload — precisely what §17 exists to
prevent.

## Input is a state machine, and that is why it is not in the frame loop

`Input` maps platform events to actions. The frame loop's entire share of input
becomes:

```rust
for event in window.drain() { input.handle(event, &mut actions); }
```

Two things live in `Input` that look like the caller's business:

- **The device scale**, so that every action downstream is resolution-free.
- **Drag state.** Whether a pointer movement is a hover or a pan depends on
  what happened several events ago. A press that never travels further than
  `click_slack` is a click, and fires the link under it (§13); one that does is
  a drag, and does not — even if it returns to where it started. Losing window
  focus cancels a held drag, or a button released over another window would
  stay held and the next mouse movement would pan with no button down.

`Bindings` is data: a table of (key, modifiers) → action plus the wheel step,
the drag button and the slack. Rebinding is a table edit, not a code change.
Forward is bound four ways (Right, Space, PageDown, Enter) because presenters
and remotes disagree about which key means it and being wrong costs a visible
stumble on stage.

Auto-repeat is honoured per action: holding the right arrow keeps advancing,
because presenters do that; holding a toggle does not, because it would flicker
sixty times a second.

### The vim set, and two-key sequences

`h`/`l` step through states as `left`/`right` do, and `j`/`k` move a whole
slide, matching `down`/`up`. That is also how a vim hand reads a document:
sideways within a thing, up and down between them. `G` is the last slide.

`chords` is a second table, of (first, second, modifiers) → action, holding
`gg` (first slide), `zz` (reset the view), and `zi`/`zo` (zoom about the middle
of the viewport, because a key has no pointer to zoom toward). `Input.pending`
holds a key that might begin a sequence, and *whatever comes next clears it* —
a `g` followed by something meaningless is a `g` that meant nothing, and leaving
it pending would make the next `g` fire `gg`. Auto-repeat never completes a
sequence, so holding `g` does not walk to the first slide over and over.

A key that both starts a sequence and means something alone would be ambiguous
without a timeout, so none does.

**`g` and a number** (18 November 2026, asked for as "a quick jump command, like
gg or G, but to jump to a particular slide number. Like a buffer hop in vim").
`g` followed by a digit is a chord like the others (`GoToType`). After it, the
input layer routes keys to the number (`Input::going`) and not to the bindings.
Digits and `.` add to it, Backspace takes one back and Enter goes there. Escape,
or any other key, gives up *without that key doing its own thing*: one slip, one
key. A held digit adds nothing, and losing the keyboard gives up too. It is
navigation and not authoring, so it is kept under `--present`.

The number is the one a presenter can see. A deck that prints
`counter("page")` numbers every state, as its PDF does, so the session reads
the number as a page (`Compiled::numbers_pages`, `page_at`). In such a deck the
slide that says 34 can be the twenty-seventh, and a slide number would send the
presenter somewhere they did not mean. A deck that prints no pages goes by the
slide's place, and only there does a `.` and a step mean something (`g12.3`).
A number past the end goes nowhere and says how many there are: in front of a
room, a typo that lands on the last slide is worse than one that does nothing.
The jump is pushed onto the same stack a link within the deck uses, so ctrl-`O`
comes back to the slide and step it left. The number shows as it is typed,
where the finder's search does.

**And the first key does not wait for ever.** "Whatever comes next clears it"
was true and was not enough, because nothing may come next for minutes: a `z`
brushed by accident stayed armed, and the `h` a presenter later pressed for
"back" changed how the slide was fitted to the window instead, and `k` for
"previous slide" switched keeping the view. So the prefix expires after a second
(`Input::CHORD_WITHIN`), counted by `Input::elapse`, which the frame loop calls
with the time since the last frame — an argument rather than a clock, like every
other duration here (§59). And "whatever comes next" now includes the things
that are not keys: a turn of the wheel, and the window losing the keyboard.

### What losing the keyboard lets go of

`FocusChanged { focused: false }` ends whatever gesture was in progress, because
the button-up or the Escape that would have ended it is going to another
window. `Input` holds one half of each of those and the session the other — the
search box, the lines a drag snapped to, the object in the hand — so each is
*said* as well as cleared: `FinderCancel`, `ClearGuides`, `Drop`. Clearing them
in silence left the session's half standing: a search box on the slide that
Escape no longer closed, since the keys had stopped going to it.

### The keys say what they are

`F1` shows the list, and `debug::keys` builds it by **reading `Bindings`**
rather than by writing the keys out. A help screen maintained by hand is a help
screen that lies, and rebinding is a table edit — so the list has to come from
the table or it would drift the first time anyone edited one. Actions are
grouped by what they are *for*; the label column is sized from the labels
actually present.

## The developer overlay lives next door

`B`, `D`, `i`, `y`, ctrl-`F`, the ruler and dragging are a subsystem of their
own now, with three modules and their own reference images. They are described
in `developer-mode.md`; what stays here is the runtime they are built on.

## The spotlight is a layer over all of it

`S` puts the screen in shadow around the pointer (§18b). It is in this crate
and nowhere below it: a `Spotlight` on the session, a `Light` the frame loop
asks for, and a scene of two shapes drawn through the device transform after
the slide. While it is on, `Session::act` gives the bare wheel to the light
before a plot, a pane or the camera sees it, and `ResetCamera` puts the light
out and stops. `spotlight.md` has the design and ADR-0022 the argument.

## Arranging is a mode, and the one thing here that moves a slide

Ctrl-`E` puts a slide into a mode in which the left button moves what it lands
on and a list says what the deck would have to say (§58b). It is in this crate
and nowhere below it, like the light: a flag and a selection on the session, the
pure parts in `arrange.rs`, and two scenes the frame loop draws through the
device transform -- a frame round the window and the list.

It is the only part of the runtime where the *session tells the input layer*
something other than a scale. `Input::set_arranging` is called by the frame loop
after each batch of actions, because which gesture a button is depends on the
mode, and the mode -- which a `resume:` line can turn on with no key pressed --
is the session's. In the other direction the input layer sends a drag both as a
pan and as a move, and `Session::act` drops whichever does not apply. Nothing
moves outside the mode; `arrange.md` has the design and ADR-0023 the argument.

## `control` is the only place the two vocabularies meet

`apply(camera, action, viewport, home, bounds)` returns a new camera and an
`Applied` verdict. It is a free function in its own module rather than a method
on either side, because neither side should know the other exists.

`home` is a parameter rather than `Camera::framing` of the page, because §20
lets a slide state define its own resting view, and `ResetCamera` should return
to *that*.

`Applied::Ignored` and `Applied::Unresolved` are distinct on purpose. An
`Advance` arriving here is simply not this module's business. A `FocusOn`
naming an object that does not exist is an author error worth a diagnostic
(§34). Collapsing them would make the second invisible.

`is_camera()` on `Action` and the match in `apply` must agree about what a
camera action is; if they drift, an action is either applied twice or never. A
test walks every variant and asserts the two classifications match, so adding a
variant without deciding which half owns it fails the build's test step.

### Rejected: `Camera::panned` taking a drag

The first version of this put the drag conversion on the camera:
`panned(dx, dy)` took a *viewport-space* delta, negated it so content followed
the pointer, and divided by the zoom so a drag covered the same screen distance
at any magnification. Both behaviours are right. Neither belongs on the camera.

Two reasons it moved to `control`:

1. A method that knows which way a mouse ought to drag is an input concern
   wearing a geometry name (§62).
2. More concretely, it divided by the zoom but **ignored the rotation**, so
   dragging a rotated camera moved the view off at an angle to the hand. The
   bug was invisible from inside a function whose argument arrived already
   half-converted.

`Camera::translated` is now a bare world-space move. `control` converts a
viewport delta by asking the camera where the origin and the delta land:

```rust
let origin = camera.world_at(Point::ZERO, viewport);
let moved  = camera.world_at(Point::new(dx, dy), viewport);
(moved.x - origin.x, moved.y - origin.y)
```

This is correct under zoom and rotation together, and it cannot drift out of
step with `view` the way a second copy of the arithmetic did.

## What the tests actually assert

`crates/runtime/tests/input.rs` crosses all three modules on purpose. The
claims worth testing are not "a wheel event produces a zoom action" but:

- **Turning the wheel leaves the thing under the cursor under the cursor.**
- **Dragging carries the world under the hand**, including on a rotated camera.

Either is true only if the binding, the scale conversion, the sign convention
and the camera's inverse all agree. Tested separately, any two of them could be
wrong in opposite directions and every test would still pass. The rotated-drag
test is the one that found the `panned` bug above.

## The frame loop

§30 asks for `input -> update -> animation -> scene update -> render -> present`
early, and `app::run` is it. What the loop contains is almost nothing:

```rust
for event in window.poll_events() { input.handle(event, &mut actions); }
for action in &actions { session.act(action); }
if session.is_dirty() { render; surface.present()?; session.drawn(); }
```

`Session` holds the deck, the slide index, the camera and the dirty flag, and
**no window handle**. Every decision the loop makes is therefore testable
headlessly, and `crates/runtime/tests/session.rs` makes them so.

### Redrawing only when something changed

A presentation is still most of the time. Rasterising an unchanged slide sixty
times a second heats the room for nothing, so the loop redraws when the session
is dirty and sleeps otherwise.

This is not a shortcut to revisit when animation lands: an animation marks
itself dirty every frame, so the same rule produces continuous redraw exactly
while something moves. "Always redraw" cannot express *nothing is happening*.

The dirty flag is set by change, not by attempt — a zoom of exactly 1, or
`FirstSlide` while already on the first slide, leaves it clean. Both failure
modes are silent: always-dirty costs a core doing nothing, never-dirty shows a
stale slide.

### Drawing again only what the pointer moved

Some of what is drawn follows the pointer and nothing else: the crosses on
joined plots (§25) and the light (§18b), both drawn over the slide. A frame in
which only they changed used to be a frame like any other, and drew the slide
under them again. On the survey talk that was every movement of the mouse
over a map: a slide of a hundred thousand flown points re-flattened and
re-stroked, 64 to 80 ms of the GPU worker's time a frame, so the cross on the
other map ran at twelve frames a second and trailed the pointer by a tenth of
a second and more ("sometimes the cursor tracking in the two windows is a
little laggy", 27 October 2026).

So the session says which kind of frame it wants. `pointer_moved` is set
where `dirty` used to be for these two, `is_dirty` is either, and
`only_the_pointer_moved` is the first without the second. After drawing
everything under the crosses, the loop asks the renderer to keep that frame
(`Renderer::keep`) whenever something is drawn from the pointer
(`draws_from_the_pointer`: the pointer is over a joined plot, or the light is
on); a frame in which only the pointer moved then begins from it
(`Renderer::resume`) and draws the crosses, the light and the words over it.
What the kept frame's draws reported comes with it, so a frame that declined
something still declines. Anything that changes what is under them — a zoom, a
step, a resize, a renderer taking over — is `dirty` as before, and draws the
whole frame and keeps it again. A renderer that keeps nothing answers `false`
to `resume`, and the loop draws as it always did.

Measured on the development machine (the integrated Radeon, a 1916x2004
window at 59 Hz, a pointer moving the whole time), from reading the pointer to
the frame on screen, with frame latency one (`render-d3d11.md`):

| survey talk slide | before: frames/s | before: median / p90 | after: frames/s | after: median / p90 |
|---|---:|---:|---:|---:|
| 23, every line flown, over the plan | 12 | 122 / 148 ms | 59 | 33 / 50 ms |
| 25, two linked maps of flown lines | 12 | 116 / 167 ms | 57 | 33 / 50 ms |
| 14, two maps of 3,600 stations | 19 | 84 / 104 ms | 58 | 33 / 50 ms |
| 22, two linked pictures | 55 | 66 / 82 ms | 59 | 33 / 50 ms |

The frame thread's work for such a frame is now 0.06 ms; the GPU's is the copy
back and the crosses, 2 to 4 ms against 13 to 38 ms for the whole slide.

**The crosses can be put away, and come back over the same frame.** Holding
alt (`Bindings::hide_twins_with`, option on a Mac) leaves the pointer alone on
joined plots ("sometimes, I just want one cursor to make it clear what I am
talking about"): the input layer sends `HideTwins(true)` when the modifier goes
down and `HideTwins(false)` when it comes up or the window loses the keyboard,
and the session draws no crosses in between (`Session::draws_twins`). The light
does the same while it is on, because it hides the pointer, and twins of a
pointer nobody can see were crosses pointing at nothing ("my main cursor
disappears but the other cursors on other figures do not", same day). Neither
touches the hover: the pointer is still the system's crosshair over the plot,
and `draws_from_the_pointer` still keeps the frame under where the crosses
would be. So the key going down or up over a joined plot is `pointer_moved` --
a frame begun from the kept one, with the crosses drawn or not -- and letting
go brings them back at once, where the pointer now is, without a movement.
While they are hidden a movement inside the plot asks for no frame at all;
going into a joined plot or out of one still does, so that the frame is kept,
or let go, as it would be with them showing.

**The cross is the pointer's picture, or the deck's.** The twins copy the
crosshair pointer (`Session::set_crosshair_look`), so on Windows they are read
from the system's own (`GetIconInfo` on `IDC_CROSS`). One reading was no
cross: on a laptop with a pink pointer at a larger size and 125 % scale
the picture came back with its alpha lost, the mask then said every pixel
showed, and the twins were drawn as black squares ("the mirrored cursors are
all black squares, moving in sync", 28 October 2026). A reading is now kept
only if it is crosshair-shaped (`CrosshairLook::is_plausible`), and Windows'
standard look stands in otherwise. And a deck can bring its own
(`Deck::crosshair`, asked for the same day: "If we can ship our own sprite in
a cross platform way, that would be great"): `CrosshairLook::sprite` paints
it at the window's scale, the window makes that its crosshair pointer (an
`HCURSOR` from a 32-bit section with straight alpha on Windows, made again on
`WM_DPICHANGED`; an `NSCursor` from a premultiplied `CGImage` on a Mac, made
again when the backing scale changes) and answers `crosshair_look` with it,
and the twins are drawn from the same look through `CrosshairLook::bars`. So
the pointer and its twins are one picture, which
`runtime/tests/crosshair.rs` checks pixel by pixel against the sprite.

**The arrow can be the deck's too** (`Deck::pointer`, 11 November 2026: "bake
a hot pink regular pointer into the deck, so that wherever I point people can
see the pointer"). `PointerLook::sprite` paints the regular arrow -- Windows'
at 100 %, twelve logical pixels by nineteen, read off its picture as nine
lines, its tip on the hot spot at the picture's top left -- times the look's
`scale`, at the window's scale, sampled four by four in each pixel: a sample
inside the arrow is outline within `outline` of its edge and core further in.
The window makes it a cursor as it makes the crosshair, and again at a new
scale. Over the client area the order is: hidden (the light), then the
crosshair over a joined plot (the deck's or the system's), then the deck's
arrow, then the system's. Nothing else in the engine chooses a cursor -- there
is no hand over a link (`platform.md`). On Windows those are three
`WM_SETCURSOR` arms in that order, each for `HTCLIENT` alone, so the title bar
and the edges keep the system's cursors; an arrow that could not be made is no
arm, and the default procedure shows the class's `IDC_ARROW`. Made again on
`WM_DPICHANGED`, the new cursor is set before the old is destroyed, since unlike
the crosshair it is usually the one showing. On a Mac, where AppKit puts its
arrow back on its own, `crosshair_pointer(false)` -- called every frame -- sets
the deck's arrow every frame while the pointer is over the content and the
window has the keyboard, and puts AppKit's arrow back once when it leaves, only
if the deck's is still the cursor, so that a resize edge's cursor stands. A deck
that does not ask runs none of this: the pointer is the system's, as the
machine's accessibility settings make it. Tests: the picture in
`platform/src/pointer.rs`, the cursor holding it in `platform/src/window.rs`,
the order in `platform/tests/window.rs` (by `WM_SETCURSOR`), and the Mac's
cursor in `platform/tests/cocoa.rs`, which runs on a Mac.

**A pinch on a Windows touchpad is the wheel.** A precision touchpad reports
a pinch to a window that does not take the touchpad itself as `WM_MOUSEWHEEL`
with `MK_CONTROL` set, as if Control were held, and control-wheel is the
slide's, so a pinch over a plot zoomed the slide where on a Mac it zooms the
plot ("I cannot zoom into the windows of the shared grids. The entire window
zooms", same day). The window hears the keyboard raw (`RegisterRawInputDevices`
with `RIDEV_INPUTSINK`, so while another window has it too), and raw input
says which device a key came from and with what scan code. The first fix
counted any Control with a device as a keyboard's, and on that laptop the
pinch still zoomed the slide: its ELAN touchpad sends the pinch's Control
itself, through a keyboard collection of its own HID device
(`HID#VEN_04F3&Col02`), with scan code 0 and its key-up unflagged, where the
laptop's keyboard (`ACPI#DLLK0BEB`) sends scan code 0x1D. So a Control counts
as a keyboard's only with a device and a scan code (`from_a_keyboard`); a
program's has no device. A control-wheel with no keyboard's Control down is
taken as the bare wheel (`wheel_as_meant`); one with it is the slide's, as
before; a bare wheel lets go of a Control whose key-up was never heard. Where
the keyboard cannot be heard raw every control-wheel is taken at its word.

`STAGE_TRACE_WHEEL` is how that was found, and how to find the next one: `1`
writes to standard error, a path appends to that file. It records every wheel
and what was made of it, every modifier key (raw: device, name, scan code,
flags; and as the window's message), whether the touchpad was sending, and
any gesture, touch or pointer message -- modifiers only, so nothing typed is
written down. Replayed through `from_a_keyboard`, the laptop's record (three
pinches, two-finger scrolls, keyboard Control with each) put all 973 wheel
events where the hand meant them.

**A pinch on a Mac keeps to the fingers.** Twice as far apart is twice as large,
wherever in the pinch that happens, and back to where they were is the size it
was. It is read from where the fingers are (`touchesMatchingPhase:inView:`) and
passed on as that much wheel. It used to be `NSEvent.magnification` taken as a
rate, and was reported from a trackpad as too slow at the start of a zoom and too
fast at the end. Recorded beside the fingers' positions, that number is
proportional to how far the fingers have *moved*, about 0.01 a point (a straight
line fits with r² of 0.99 and better for nearly every pinch), so a rate made of it
runs behind them when they begin close together and ahead once they are wide. It
was not lag: every event was handled within 17 ms. The number is still used where
no fingers are reported.

### Slide changes keep the presenter's camera

Where the presenter put the camera, it stays: dragged aside or zoomed into, a
slide stays that way through a step that frames nothing and onto the next
slide, until Escape. It used to be the other way — every slide framed whole, on
the argument that a zoom carried across shows the next slide's corner at 4× —
but in a talk the jump back was what read as the bug ("We should only restore
to initial position when I press ESC", 26 October 2026). Only the presenter's
camera, though: a framing a step made, resting or still gliding there, belongs
to its slide and is not carried, and a state that frames something still takes
the camera. `zk`, `--view reset` and `Deck::reset_view` frame each slide whole,
as before.

The camera is one for the talk; what a hand did inside a plot is per slide, and
per group of plots joined by one name (`plotting.md`, "Who can move it"). The
two are different on purpose. A camera kept across a slide change is the
26 October request, and keeping one per slide would undo it: the next slide
would open framed whole. A plot's view is a question about *that* plot's data,
which no other slide's plot shares -- unless the deck says it does, by giving
the two the same link. Panes are not kept: a pane's view is a state's, set
again by every step (§19b). The light stays on across slides, as it did.

Navigation clamps rather than wrapping: pressing forward after the last slide
means the talk is over, not start again — wrapping puts the title slide up
during the questions.

Naming the slide already showing is not nothing, though. `Home` on the first
slide, `End` on the last and a search that lands where the presenter already is
all mean "take me to the top of this one", and all of them used to return
immediately because the index had not changed — so on a deck of one slide the
keys were indistinguishable from broken. `go_to` now applies the edge, and only
the edge: the panes, the blends, the videos, the figure queue and the framing
all belong to *leaving* a slide, and nothing is being left. It does not apply it
when the index was **clamped**, which is `Advance` or `NextSlide` past the end
of the deck: there the presenter means the talk is over, and stepping back to
the first state of the last slide is wrapping by another name.

## Compiling a deck

`deck::Deck::compile` is the boundary between what runs once and what runs sixty
times a second. Source, fonts and assets in; `Vec<Scene>` plus diagnostics out.

It never fails outright. A document that does not parse produces no slides and a
full diagnostic set, which is what §34 asks of every stage.

### Why the scenes outlive the fonts

`Fonts` borrows a `FontChain`, which borrows `Font`s, which borrow bytes read
from disk. A struct holding the bytes *and* the borrowers would be
self-referential, which this crate cannot express — it carries
`#![forbid(unsafe_code)]`.

It does not need to. A `Scene` is finished geometry: layout already consulted
the fonts and wrote down where every glyph goes. Compilation owns the bytes for
as long as it needs them and drops them on the way out. That the renderer needs
no font to draw a scene is a consequence of §63, and this is the first place it
pays.

## Measured frame times

Software renderer, this machine, the demo deck. §68: real measurements.

    resolution     zoom  frame (ms)   fps
    1280x720        1.0         4.9   202
    1920x1080       1.0         9.6   105
    2560x1440       1.0        15.9    63
    3840x2160       1.0        34.6    29

Compiling the two-slide demo takes 459 ms, nearly all of it font work and
parsing; it happens once.

Two things follow. The software renderer **is** a usable presentation path at
1080p with headroom, which is why the frame loop could be built and measured now
rather than after a GPU backend. And it runs out at 1440p and fails at 4K, which
is the concrete case for D3D11 — an argument from a measurement rather than from
the assumption that software rasterisation must be too slow.

Zooming in is consistently *faster*, because fewer objects survive clipping.

That case has since been made and acted on: **`run` builds a `GpuRenderer`
unless `Options::software` says otherwise**, and the table above is now what
`--software` gets rather than what a presentation does. The two are chosen in
one `match` and behind one trait, so nothing else in this file changes. What is
new is the announcement: a run that ends up in software prints one line saying
so and saying why — `backends::InSoftware`, which is a value rather than a
`println!` at the point of decision so that both the sentence and the stream it
belongs on can be tested without a GPU to fail. Asked for, it goes to stdout and
reads as a choice; anything else goes to stderr and is also handed to
`SoftwareRenderer::standing_in_for`, so the `D` overlay keeps saying it for the
whole session — the terminal is behind the presentation.

## Presenting a frame

`platform::Surface` copies a finished buffer to the window with `StretchDIBits`.
§1 forbids building on someone else's rendering engine and this does not: it is
a memory copy, an OS facility of the same kind as `CreateWindowExW`, and every
pixel it copies came from this project's rasteriser.

GDI's 32-bit `BI_RGB` bitmap is `0xAARRGGBB` in a little-endian word — B, G, R, A
in memory — while the project's canvases are RGBA. The swap happens in the
surface, so byte order stays a platform detail rather than a constraint on the
renderer. A negative `biHeight` selects top-down rows, as every rasteriser here
stores them; leaving it positive presents every frame upside down.

The D3D11 backend replaces the rasteriser and the present, not the loop around
them. It does so from **another thread**: `guard::GuardedGpu` records the scene
on the frame loop's thread, hands an owned copy to a worker that owns the
device, and waits for each reply with a deadline. A driver that stops answering
— which has happened, and once took a talk with it — costs the loop one hitch
of at most two seconds and the rest of the session in software, through the
same `surviving!` path a lost device takes. `docs/architecture/render-d3d11.md`
and ADR-0020 have the design.

### Glyph masks are sighted only where they will be drawn

`backends.rs` sights glyphs through `scene_render::prepare_within` with the
canvas rectangle, not `prepare`. A camera zoomed in far enough puts most of a
slide outside the canvas, and a glyph outside it is one the draw pass will never
ask about — so sighting it means building a mask for a letter nobody can see, at
whatever size the zoom has made it, which is precisely when the masks are
largest. The per-mask budget bounds the *allocation*; culling is what stops the
work. Every committed reference image is unchanged by it, which is the point:
what is off the canvas contributes nothing to what is on it.

### A frame that could not be drawn is a dropped frame

A renderer error used to end the run: the loop returned it, the driver printed
it, and the `resume:` line was never reached. But most of what a renderer
reports is neither fatal nor about the deck — `BitBlt` fails while the machine
is locking or a remote session reconnects, DXGI refuses a present in the middle
of a display topology change, a resize lands between two states of the desktop.
One of those in the ninth minute of a talk ended the talk.

A frame that cannot be drawn is a frame that was not drawn, which a presentation
already knows how to survive: say so once, mark the session dirty, wait about a
frame, and draw it again. `Persisting` counts the run of failures, and only a
run of `FAILING_FRAMES` — about a second, long enough to sit out a lock screen
and short enough not to pretend — gives up. A device that has been *lost* is not
counted here at all: that has its own recovery, which is to swap to the software
renderer and carry on.

**Giving up is on the renderer, not the talk** (18 November 2026). A run of
`FAILING_FRAMES` used to end the presentation: the window closed after a second
of failures. The 9 November audit put that first among what could stop a talk.
Now a GPU renderer that has been given up on hands over to the software
renderer, exactly as a lost device does. `backends::gave_up_note` makes that
decision and words it as the startup note words a fallback. The software
renderer has nothing below it, so it keeps the window and its last frame up,
says once that frames cannot be drawn, and tries again every `STILL_TRYING`
(100 ms). Its keys and its close button still answer. The worst a failing
renderer can do to a talk is now to hold a slide still.

A **band** that does not finish is the other half of the same rule and the
worse-looking one: a band is a thread, a thread that unwinds hands back no rows,
and `Bands::draw` re-seeds them so the worst case is a blank stripe rather than
half of the previous frame. A stripe of page colour across a slide reads as a
slide with a stripe on it — nobody in the room can tell it from design — so
`RenderStats::failed_bands` reaches the `D` overlay beside `declined` and the
frame loop says it once on stderr. Nonzero is a bug here, never in a deck.

A run that ended still reports where the presenter was. `run` returns `Ok(LeftAt)`
rather than an `Err`, because the position is still the answer: somebody who has
just lost their window wants the same `left at` and `resume:` they get every
other time. Since the change above, nothing sets `LeftAt::failed`. The field, and
the non-zero exit `driver::present` gives when it is set, are kept for whatever
next has a reason to end a run.

### When the presenting copy itself dies: the keeper

Everything above keeps a talk alive inside its own process. The process can
still die: a panic the frame loop does not catch, a driver that takes the
process down, the operating system ending it. So `<deck> present`, which is
what a double-click runs, starts a small keeper (`stage/src/keeper.rs`) that
watches the copy that presents. It uses the same `Running` and `where?` protocol
`stage watch` uses (`docs/architecture/cli.md`).

- Four times a second it asks the presenting copy `where?`, and keeps the
  `resume:` line it is given.
- If the copy exits and its window was not closed, the keeper opens a new copy
  with that line: the same slide and step, camera, window, fullscreen or not.
- The second stop runs the new copy in software (`--gpu` and `--adapter` are
  dropped), in case the card was the cause. From the third stop it keeps only
  the slide and step, the window, the fit, `--fullscreen`, `--present` and
  `--software`, in case something restored was the cause.
- A sixth stop within five minutes is not reopened, and the keeper prints the
  resume line instead. A window flashing at a room for ever is worse than a
  terminal saying what to type.
- A clean close prints `left at` and the resume line as before, and ends the
  keeper with the copy's status.

It stands aside where it would be in the way. Under `--reload` a watcher already
does this. `STAGE_UNKEPT` turns it off, and so does any platform but Windows and
macOS. It was crash-tested on the laptop a talk was given from, by killing
the presenting copy twice mid-talk. Each time the new copy opened at the same
step, the second time in software, and a clean close left nothing running.

## Animation

`anim.rs`. Time arrives as an argument; nothing here reads a clock. The same
sequence of `advance` calls always produces the same frames, which is what §59's
deterministic playback needs and what makes any of it testable.

An `Easing` is a function on the unit interval fixing 0 and 1. That is the whole
contract, so adding one is adding a function, and no easing can change where a
move starts or ends. Tests assert every easing fixes both ends, is monotonic —
a camera that goes briefly backwards mid-move looks broken — and that
ease-in-out is symmetric about its middle, since asymmetry reads as arriving
late.

`Tween` saturates at its duration rather than overshooting, so one enormous
frame delta (a stall, a breakpoint, a laptop waking) ends the move at its
destination.

**The frame loop does not hand over an enormous delta in the first place.** A
turn of the loop that took longer than a quarter of a second was not spent
drawing: Windows runs a loop of its own while a hand is on the title bar and
does not return until it is let go, a driver compiles shaders on the first
frame, a watchdog sits out its deadline. `app::lived` bounds what `tick` is
given to `LONGEST_FRAME`, so a stall is a *pause* — a film that froze for five
seconds carries on from where it was rather than jumping five seconds, which is
what it did. Only the windowed loop reads a clock, so only it is bounded;
`record` supplies its own steps and is untouched. `redirect` begins the new move from the *current* value, which is
what stops a redirected camera snapping back to where the first move began.

`Tween` is not generic. Interpolating a camera is not interpolating a number —
zoom moves geometrically, rotation takes the shortest turn — and a `Tween<T>`
would either lose that or need a trait with one implementor. A second animated
property can bring its own type, or a trait can be extracted from two real cases
instead of guessed at from one.

### Which moves animate

| Action | Behaviour | Why |
|---|---|---|
| `PanBy` | immediate | it tracks a hand; easing reads as lag |
| `ZoomBy`, `ZoomSlideBy` | eased, over `zoom_duration` | a notch is a discrete event with no hand to follow, and jumping between notches makes a staircase |
| `FocusOn`, `FocusNext`, `ResetCamera` | eased, over `move_duration` | they are destinations |
| slide change | cut | different scenes; a glide slides the new slide in from the old slide's zoom |

Both wheel actions compound from `zoom_goal` — where the camera is *heading* —
rather than from where the ease has reached, so a fast spin arrives where a slow
one would. The same comparison decides whether a notch is worth acting on at
all: a notch in and a notch out in one batch of events are compared against the
goal, net to nothing, and start no glide. Comparing against the *current* camera
instead read the second notch as a no-op, because a fraction of a frame into the
first one the camera had barely moved.

## Semantic camera targets

§19 asks that `camera.zoom_to(<figure>)` be possible. It is:

```
#tag("figure")[#image("Figures/ChargeabilityErgodicGrid.png", width: 6.5in)]
```

The source names a region, the scene records the name, and `Camera::focus`
derives the framing from that region's world bounds. **No coordinate is written
down**, so the framing follows the object when the object moves — which is the
difference between a semantic target and a hand-tuned one.

`Scene::named()` walks the node list rather than the name index, because a
`HashMap` has no order and nodes are created as the document is read. Node order
is document order, so tab visits a slide's targets in the order the presenter
wrote them, identically on every run.

`FocusNext` is resolved by the session rather than by `control`: "next" needs to
know which slide is showing, which `control` deliberately does not. An unnamed
slide lets the action fall through and be reported unresolved, because a
keystroke that does nothing and says nothing is how an author concludes the
feature is broken.

## States change how things are drawn, not how they are laid out

A state carries visibility, opacity and a transform — the properties the
renderer already reads (§24, §67). Applying one is a handful of writes into the
retained scene: nothing is measured, no glyph reshaped, no image decoded. That
is what makes stepping back cost exactly what stepping forward costs, and what
makes a slide with twenty steps no more expensive than a slide with none.

The price is a boundary worth stating plainly, because it decides which slides
can become states and which cannot: **hidden content still occupies its space.**

That boundary was drawn by trying it. Converting the reference decks' sequences
into states (§50) sorted them into three kinds:

**Additive, and it works.** A second figure appears over the first; labels
appear around a chart already on screen; a conclusion arrives under an argument
that does not move. Both radiometric conversions are this, and both render
pixel-identical to the pages they replaced.

**Mutually exclusive, and it does not.** Three pages of the pie-space
comparison differ by which of two boxes is in a flowed column — one line of text
in the second, two in the third. Showing the second and hiding the first would
leave the first's space behind, so the second would sit below where the page
puts it. These are genuinely three layouts, and they stay three slides.

**A refrain, and states are the wrong idea entirely.** The ergodic deck's
"Mission" list appears four times, each time with one more item answered — but
*not consecutively*. The talk goes somewhere else between each appearance and
comes back. A state sequence is something a presenter walks through; this is a
slide that recurs, and merging it would reorder the talk.

The temptation is to make `Hide` remove content from the flow. It should be
resisted: that is a re-layout, on a key press, in front of an audience, and it
would cost every property in the first paragraph. A deck that needs the layout
to change between two views writes two slides, which is what a page break is
for.

### A state carries what its own step said, not only what it changed

Two things a state records are about the **step** rather than about the scene,
and both exist because reading them back off `State::nodes` gives the wrong
answer.

`State::blends` is the blends that state's step named (§19c). A blend's mix
*is* its layers' visibility and opacity, and those layers are seeded into state
zero so that stepping back restores them — so, since each state carries the
final value of every node any step touches, the layers appear in **every**
state. Asking "does this state write the blend?" therefore always answered yes,
and one `blend_to` at the top of a slide turned every later step into a snap
back: a step that revealed a label dissolved the map underneath it, and threw
away the home Escape would have returned to. Entering a state now skips the
layers of any blend the hand has scrubbed that this step did not name, and
forgets only the hand mixes the step overrules.

`state::Resolved::named` is the name each `NodeId` in the states came from. A
`NodeId` is a handle into one scene and does not survive that scene's nodes
being replaced — and a live update replaces every node under its region
(`Scene::clear_children`), as does setting a page number. A step naming a tag
*inside* a live region therefore stopped working the moment the first value
arrived, silently, because writing a property through a stale handle is a no-op
rather than an error. `Compiled::re_resolve` runs after every such relayout,
looks up each name again, and rewrites the ids the slide's states hold. Motion
tracks holding an old id are left alone: the writes they make are discarded, a
freed slot is refused by generation rather than confused with its replacement,
and the track lands harmlessly a fraction of a second later.

### A figure is decided by reading it, which has to survive a byte-order mark

`FileAssets::vector` sniffs the bytes rather than the extension, because an
extension is a claim. Two things were being read as an absence of SVG-ness and
were neither:

- A **byte-order mark**. It is whitespace to a person and a character to
  `trim_start`, which leaves it where it is — so `<svg` was not the start of the
  string, the sniff said no, and a perfectly good figure was refused *before*
  `stage_svg`'s reader, which handles a mark, ever saw the text. Several editors
  and exporters write one. It is now stripped before the sniff.
- **UTF-16.** `String::from_utf8` refuses it, so the file became "not a figure"
  with nothing said. It still cannot be parsed — the reader takes a `&str` — but
  a sentence naming the encoding is a ten-second fix and `cannot load` is not.

Nothing is said about a file that is merely not an SVG, because *every* figure
is offered to this sniff before it is offered to the image reader and a PNG is
not an SVG. The refusal is kept and said only if the image reader then refuses
it too, which is the case layout reports as `cannot load` — true, and silent
about why.

### Diagnostics from a running talk are bounded

`number_pages` runs on every step and `set_live` on every value an external
program sends. Both lay text out again, and both can complain about the same
thing every time; `Diagnostics::extend` on that path is a leak with a
diagnostic attached, since the overlay that shows them grows with the list.
`Compiled::keep` drops a diagnostic whose severity and words are already there
— the span on these is always `DETACHED`, so there is nothing else to tell two
apart by — and past a thousand says once that the rest were not kept.

### What a program actually said

The `D` overlay used to show a program's status, its message count and how long
since the last one — which says a program is alive and cannot say that it has
been reporting the same failure for two minutes. Everything it *said* went to
`notes`, which the frame loop takes and prints, and during a talk that is a
terminal behind the window. §58 promises the diagnostics themselves rather than
a count of them.

So each attached program has a bounded ring of its last few lines
(`Session::said_by`), rendered under that program's own line, and a
`Message::Failed` additionally goes through `Session::announce` — it is the one
thing here a presenter has to know *now*. Bounded because a solver that prints
once a frame would otherwise own the screen, and because the earlier lines are
already in the terminal.

The same overlay carries two counts that are otherwise invisible because their
symptom is *absence*: figures whose decode never came back
(`Session::lost_figures`, from `stage_render::Loader::lost`) and video frames
that could not be decoded (`Player::failure`, reported once per distinct
failure). A figure that never arrives looks exactly like a figure still on its
way, and one bad frame in a five-hundred-frame sequence is a video that stutters
in silence.

### A video behaves differently in front of a room

`Session::for_presenting` is the windowed constructor and differs from
`Session::new` in exactly one thing: a frame the read-ahead worker has not
finished is dropped (`Frames::hold_when_behind`) instead of decoded on the frame
thread. A video a thirtieth of a second behind is invisible in a room; a frame
loop that stalls is not. It cannot be the default, because what comes out then
depends on whether a thread had finished — a property of the machine and the day
— and §59's recording is byte-identical only while nothing works that way. So
the reproducible one is the default and `run` is the only caller that asks for
the other; `record`, `render` and `pdf` need to know nothing about it.

### Only the newest value for a target is applied

An external program runs at whatever rate it likes (§23), so a frame that took
a little longer comes back to a queue of values for one curve. Applying all of
them sets the same region repeatedly, and a text or scalar update goes back
through the shaper (§24) — a burst of work to produce pictures nobody will see,
on the frame that was already slow. `poll_programs` keeps the **last** value
per target and drops the rest, applying it where the last one arrived rather
than at the end of the tick: the messages in between may include a failure, and
a value applied after its own program disowned it would be on screen with
nothing to say so. Nothing that is not an update is ever dropped.

## What the frame loop does that the session cannot

`Session` holds no window (§29), so anything that is a call on one is *reported*
by the session and made by the loop. There are four, and they are all the same
shape — the session works out **what**, and the loop does the operating-system
call:

| The session reports | The loop does |
|---|---|
| `take_yanked` | puts a line on the clipboard |
| `take_activated` | opens a URL |
| `take_fullscreens` | `Window::toggle_fullscreen`, once per press |
| `left_at` | prints the `resume:` line |

Fullscreen is counted rather than held as a flag, so two presses in one batch of
events are two toggles. The resize comes back as an ordinary `WM_SIZE`, which
means nothing below the loop — and nothing in either renderer — learns that
fullscreen exists.

It is part of where a run was left: `--fullscreen` on the `resume:` line, read
into `Options::fullscreen` and entered before the renderer is sized. Beside it,
`--window` is the rectangle the window had *before* it went fullscreen
(`Window::placement` answers with that while fullscreen), so leaving fullscreen
in the next run gives back the window this one had. Reporting the monitor's
rectangle instead reopened a framed window with the whole screen for a client
area, on every save.

### The `resume:` line

`LeftAt::arguments` and `Resume::parse` are a pair: the deck prints what would
reopen it, `stage watch` feeds that back verbatim, and a new thing worth
restoring is added in one place. What travels:

- the slide and step, always;
- each developer overlay that is on;
- `--software`, `--adapter=<name>` and `--present`, taken from the options the
  run was *asked* for rather than from what it ended up doing. A run that fell
  back to software has not asked for software, and the replacement tries the GPU
  again rather than inheriting what may have been a driver restart. ADR-0016
  requires the adapter to travel: a reload that dropped it would quietly move
  the talk onto the other card;
- `--camera` whenever the camera differs from **where this state rests**, which
  includes a pan at zoom 1. Comparing against zoom 1 alone was the first
  attempt, and it put the slide back in the middle of the screen after every
  save for anybody who had shifted it sideways;
- the window rectangle whenever it is known, and `--unfocused` when the deck did
  not have the keyboard.

- `--pane <name>,<zoom>,<x>,<y>`, once for each pane the presenter moved by
  hand (§19b). See below.

`Resume::parse` treats a value that begins with `--` as a **missing** value, so
`--adapter --software` and a trailing `--adapter` name no card rather than one
called `--software`. That matters because an adapter nothing matches falls back
to the default one in silence, which is the failure ADR-0016 exists to prevent
arriving by another door. `--camera` likewise refuses `inf` and `NaN`, which
parse as `f64` and are not cameras: an infinite zoom clamps to a thousand times
magnification, and a `NaN` centre makes every transform below it a `NaN` and
draws an empty window with nothing to say why. A `--pane` value is held to the
same rule and to two more: exactly four fields, and a name a deck could actually
have given a pane.

### The adapter is joined to its flag, and a two-word name cannot travel

Everything that reads a `resume:` line splits it on whitespace — `stage watch`
does (`toolchain::resume_from`), and so does a shell — so `--adapter 9070`
survives only because that value happens to have no space in it. The line is
written `--adapter=9070` instead, which is one token whatever is inside it;
`Resume::parse` reads both spellings, because the separated one is what a person
types.

A name with a space in it still cannot travel, and is **left off** rather than
cut down. `adapter::find` matches any substring of an adapter's name, so writing
`RX` for `RX 9070` would resume on whichever card matched first — on a machine
with two, silently the wrong one, which is the failure ADR-0016 is about. A line
without the flag resumes on the card the policy chooses, which is at least a
defensible answer. `run` says so on the way in, once, where somebody can fix it
by naming the card in one word.

### Pane views on the line

**Interactive pane views travel**, one `--pane` each. They did not for a while,
and the reason recorded here was real: a `Views` entry can only be written
through a `panes::Window` looked up from a scene, and the options are applied
before any scene exists. Both halves of that are now answered.

*The encoding* is the pane's name and its view as zoom and centre **in inches of
the pane's own coordinates** — the same three numbers `--camera` carries for the
slide, because a pane's view *is* a `Camera` over the pane's size. A name cannot
contain a comma (`Name::new` allows only alphanumerics, `_` and `-`), which is
what makes the four comma-separated fields unambiguous and the name safe to put
first, where a person reading the line finds it. Only moved panes are written,
so a deck with no panes and a deck whose panes are untouched both add nothing —
the same rule the camera follows — and they come out sorted by name, because a
`HashMap` iterates in whatever order it likes and a `resume:` line has to be the
same line every time.

*The plane-and-ground encoding a step uses* — `look_on("survey", (x, y), across)`
— was considered and rejected, and it is worth writing down why, because it is
shorter, is stated in the units an author knows, and would describe a matched
pair with one entry rather than two:

- **A pane need not be on a plane.** §19b's first use for one is exploring a
  single large figure, which declares nothing. That encoding could carry only
  some of the views and would need the per-pane one beside it anyway.
- **`across` is per pane; matching is per magnification.** `match_others`
  equalises the *scale* — "a differently-shaped window then simply sees more" —
  while `look_on` gives every pane the same ground across its own width. They
  agree only when the panes are the same width, which §19b is explicit they need
  not be, so reapplying a hand-zoomed pair through `look_on` would silently
  re-magnify the narrower window.

What the per-pane encoding gives up is meaning across an edit: move the figure
inside the pane between two builds and the same content coordinates point at
slightly different ground, where a plane-and-ground line would have followed it.
That loss is bounded by how far the figure moved; the alternative drops whole
categories of view.

*The point in startup* is `Session::look_panes_at`, called from `run` after
`open_at` and the camera. After, and not merely for tidiness: entering a state
sets **every** pane on the slide — to the state's own view, or back to whole —
so applying these first would be applying them to be thrown away. A name that
matches no pane on the rebuilt deck is skipped rather than reported, because it
names something the author has just renamed or deleted on purpose, and a
complaint on every save would be noise on the one window they are watching.
Nothing is matched across panes afterwards: every moved pane is on the line
already, so `match_others` could only overwrite one of a matched pair with a
view derived from the other.

**Nudged objects and a standing measurement still do not travel.**

## Not yet built

- Presentation state and state transitions (§20, Phase 13).
- The animation timeline that `lerp` is waiting for (§21, Phase 14).
- Link hit-testing: `Action::Activate` is emitted and nothing consumes it yet.
- Easing functions; `lerp` is linear in its parameter.
- Live reload: `Deck::compile_source` exists for it, nothing calls it yet.
- Asking the document which font families it uses, rather than compiling
  against a fixed list (`FontRequest`).


---

## Animation (§21, §51)

Two layers, and the split matters.

`anim::Tween<T>` is one value moving between two endpoints over a duration, with
an easing. It is generic over `Animate`, a trait with one method — `lerp` — which
was extracted from two real cases rather than guessed at from one: a `Camera`,
whose zoom moves geometrically and whose rotation takes the shortest turn, and
the plain numbers and transforms a slide state carries. Adding a third animated
kind needs no change to the tween, the timeline, or the renderer.

`motion::Timeline` is many of those at once: a set of `Track`s, each carrying one
node's opacity and transform. A track has a `delay`, which is the primitive
chaining is built from — a second track delayed by the first's duration runs
after it, on one clock, with no scheduler.

**Nothing in either layer touches a scene.** An animation is asked what a value
should be now; the caller writes it. That is what §21 means by adding animation
types without the renderer learning that animation exists, and it is why the
whole subsystem is testable with no graphics.

### Time arrives as an argument

Nothing reads a clock. A caller advances by a duration, so the same sequence of
calls always produces the same frames — which is what makes animations testable,
and what §59's deterministic recording will need.

### What is reported rather than called

Completion. §51 asks for callbacks; a closure held by the session would have to
capture the session to be useful, and a runtime that calls into its own caller
mid-frame is a re-entrancy problem nobody needs. `Session::just_finished` after
a tick is the same shape as `take_activated` and `take_unresolved`.

### Interruption

A new track on a node replaces any already running on it, starting from where
the node *is* rather than from where the last change began. Two animations of
one property fighting each other is not a feature; a presenter stepping quickly
never sees anything snap backwards.
