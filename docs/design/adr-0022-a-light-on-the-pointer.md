# ADR-0022 — A light on the pointer

**Status:** accepted
**Date:** 2026-10-11

## Context

The camera (§18) answers *where is the room looking?* A presenter standing in
front of a figure they have just zoomed into has the next question, and nothing
answered it: *which part of this do I mean?* A hand waved at a projection
screen does not reach the back of a room, and the pointer is twelve pixels.

The request, in the author's words:

> *"like Tsodings boomer project, our zoom should allow for a highlight mode,
> that effectively fixes the zoom level and shadows the screen around the
> cursor as it moves around a fixed portion of the screen. this would allow me
> to highlight features easily to an audience. design in an intuitive way. it
> should be an extra layer of functionality, on top of the zoom we already
> have"*

`boomer` is a screen zoomer; its flashlight (`f`) darkens the screen outside a
circle that follows the cursor, and control-wheel sizes the circle. §19 already
names it as the workflow this project's camera is modelled on.

Three phrases in the request are the specification:

- **"shadows the screen around the cursor"** — the screen, not the slide, and
  the cursor, not an object;
- **"effectively fixes the zoom level"** — while pointing, the view a presenter
  found must not be something a hand can knock;
- **"an extra layer … on top of the zoom we already have"** — nothing about
  the camera, the panes, the plots or the blends changes or learns of it.

## Decision

**`s` puts the screen in shadow around the pointer, and takes the shadow away.
While it is on, the bare wheel sizes the light instead of moving the view.**

`stage_runtime::spotlight` holds it: whether it is on, how far it has come in,
and how wide a hand has asked it to be. `Session::light(window)` gives the
frame loop what to draw — a middle, a radius and a darkness — and
`Light::scene` is two shapes: a black path over the whole window with a
circular hole in it, and a thin pale rim round the hole.

### It is screen space

The light is drawn through the device transform and **not** through the
camera, immediately after the slide and everything that belongs to it and
before the panels of words (the announcement, the help card, the developer
overlay). So:

- it is as wide on screen at six times as at one — a light in world space
  would be a hole in a *picture* of a shadow, and at six times it would be the
  whole screen;
- it does not move when the camera does, because it is where the hand is;
- it covers the **window**, bars and all, when the slide is fitted some way
  that leaves bars (`crate::fit`);
- and nothing below the runtime knows it exists. It is a filled path and a
  stroked one. A path with a hole wound against it is what a glyph with a
  counter is, and both renderers have been drawing those since the first word.

### The wheel is the light's while it is on

This is the one decision somebody could reasonably have made differently, so
it is the one argued.

`boomer` puts the radius on control-wheel and leaves the bare wheel zooming.
Here control-wheel already means *the slide, wherever the pointer is* (§19b)
and shift-wheel already dissolves a blend (§19c); neither can be given a second
meaning. But the stronger argument is the request's own: *"effectively fixes
the zoom level"*. With the light on a hand is **pointing**, not exploring. The
gesture that costs nothing is the bare wheel, and what it does must be the
thing a pointing hand can afford to do by accident. Resizing the light is that.
Changing the zoom that was found, or the ranges of the plot being pointed at
(§19d), is not.

So `Session::act` takes `ZoomBy` for the light *before* the plots and the panes
see it. Control-wheel is still the slide, so the zoom is **held rather than
locked**: the deliberate gesture still reaches it. A drag still pans — a button
held down is deliberate too — and the light goes with the hand. The chords
(`zi`, `zo`), `Tab` and stepping are untouched.

Wheel forward makes the light bigger: the way the same notch makes anything
else bigger. A notch is a factor (a tenth, the camera's own), eased over the
camera's own tenth of a second, and a run of notches compounds from where it is
heading and not from where the ease has got to — the rule `zoom_goal` follows,
for its reason.

### It irises in

Turning it on, the shadow deepens while the circle closes from past the
window's farthest corner down to its size, over a quarter of a second. Both at
once, because either alone is worse: a shadow that only faded up says
*something changed* and leaves the room to find the bright part, and a circle
that only closed is a hard black iris sweeping across a slide. Together they
tell a room where the light **is** before the presenter has moved it.

### Escape takes the top layer off

Escape already means *undo my fiddling* — the camera, a pane, a blend, a plot.
The light is the last thing a presenter put on, so it is the first thing the
key takes away, and **only** it: the view they found is still there, and the
key again resets that as it always did. One press, one layer. A shadow stuck on
a slide is the panic case, and the reflex key gets out of it without also
throwing away the zoom somebody spent ten seconds finding.

### It is for the room

`Action::ToggleSpotlight` is not `is_authoring`. `--present` removes everything
that is for building a deck; this is the one thing drawn over a slide that is
*meant* for the people watching. For the same reason it is not in `Overlays`,
which `--present` clears.

### It outlives a slide and a rebuild

It is a way of presenting, not a view of one slide — like how the slide is
fitted to the window — so a slide change leaves it on. Somebody walking through
three figures with it should not turn it on three times.

While it is on it travels on the `resume:` line as
`--spotlight <radius>,<x>,<y>`, in inches of viewport. The place travels with
the size because a deck rebuilt under `stage watch` opens a window the mouse
has not yet moved over, and a light that came back in the middle of the slide
would be a light that jumped. It comes back *arrived*: a rebuild is not a
reason for an iris to close.

### It has a rim, and that was found by looking

The first version was a shadow and a hole. On the light page the reference
image was drawn with, that was complete. Opened over `examples/09-plots.rs` in
a real window it was nearly invisible: **shadow over black is black**, so a
light held over an empty part of a dark slide could not be seen, and nor could
the wheel making it bigger — which is the first thing anybody does with it.
The decks this was built for are white on black.

So the circle has a point-and-a-half rim at a third of white. Faint enough to
read as the edge of the light and not as a ring drawn on the slide; the same on
every page.

## Rejected alternatives

**Control-wheel for the radius, as `boomer` has it.** Taken already (§19b), and
it would leave the bare wheel zooming under a pointing hand, which is the
opposite of "fixes the zoom level".

**Locking the view outright while the light is on** — refusing control-wheel,
the drag and the chords. It reads as the literal meaning of "fixes", and it
makes the mode a trap: a presenter who wants the next panel of the same figure
has to leave the mode, move, and come back. Held under the bare wheel and
reachable by the deliberate gestures gives the same protection without the
trap.

**A new modifier for the radius** (alt-wheel), leaving every existing gesture
alone. It adds a thing to remember to a mode whose whole point is that the
common gesture does the safe thing, and leaves the zoom knockable.

**Hold to show.** A light that is on only while a key is held needs a hand on
the keyboard for as long as something is being pointed at, and a presenter's
other hand is on the mouse.

**The light in world space**, on the slide rather than on the screen. It would
zoom with the camera and stay on the content when the view moved. That is a
*highlight of an object*, which is a different feature — see "Not done".

**A soft edge.** A feathered edge is a radial gradient and there is no gradient
paint (§10 has solid fills). Faked with rings it costs either a full-screen
translucent fill per ring, on every movement of the mouse, in a software
renderer whose full-screen fill is six milliseconds (§30) — or rings that meet
the shadow at a seam, since two abutting anti-aliased edges composite to less
than one. A hard anti-aliased edge is what `boomer` draws, and it says exactly
what is being pointed at. A gradient paint would be a renderer feature in three
places (software, Direct3D, PDF) and is worth having for SVG long before it is
worth having for this.

**Four rectangles and a corner piece** rather than one path, so the big fills
take the rectangle fast path. The same seam, where the pieces meet.

**A shadow colour taken from the page.** A lighter shadow on a black page would
make the lit part stand out without a rim. It would also make the light look
different on every deck, and wrong on a slide whose figure is not the page's
colour.

**Saying so when it is turned on**, as `zk` and the fit do. Those have no other
visible effect. The screen going dark around the pointer is the confirmation,
and a line of words under it is one more thing for a room to read.

**Deck-level configuration** — `Deck::spotlight(radius, shade)`. Nothing has
asked for it, the wheel sizes it in a notch, and the size is remembered while
it is off. A surface with no caller is a surface to keep true for nothing.

## Consequences

- **The bare wheel means three things now**, depending on where the pointer is
  and whether the light is on: the view, a pane or a plot under it, or the
  light. The help card and the developer overlay both say which while the light
  has it. That is the cost of the common gesture being the safe one.
- **`ResetCamera` no longer always resets the camera.** With the light on it
  puts the light out and stops. `0` and `zz` are bound to the same action and
  do the same.
- **Moving the mouse redraws the slide while the light is on.** A frame per
  movement, for as long as it is on, and no longer: `Session::act` marks the
  frame only while there is a light to draw. With it off a pointer movement is
  as free as it was (§68).
- **`Session::pointer` follows a drag.** `Input` sends `Pointer` only with no
  button held, so the light stayed where a drag began while the slide slid out
  from under it. The session now takes the hand's place from a positioned pan
  as well.
- **`docs/architecture/platform.md` said nothing is drawn from the pointer**,
  as part of the argument for not tracking the mouse leaving the window. Now
  something is. The argument still holds — the light stays where the hand was
  last seen, which is what was last pointed at — and the note is amended.
- **Two more reference images**, `overlay_spotlight` and
  `overlay_spotlight_zoomed`, and `overlay_crowded` regenerated because it
  prints its own source line numbers and lines were added above them.

## Not done

**A step cannot turn the light on.** `render`, `record` and `pdf` have no hand
and so no light, and a recording of a talk given with it will not show it. A
spotlight a *step* puts on a **named object** — `spotlight("anomaly")`, dimming
everything else, in world space so it follows the camera — is the authorable
half of this, the way `zoom_plot` is the authorable half of the wheel over a
plot (§19d). It shares the look and none of the state: its place comes from the
scene rather than from the pointer, and it would be a state property, exported
like one. Not built because it was not asked for; this ADR's shadow is
deliberately one function of a point, a radius and a window so that it can be.

**No hand has moved it in front of a room.** It has been drawn in a real window
on both renderers and driven through `Session::act`; how the notch size and the
quarter second of arrival *feel* is the author's to judge.
