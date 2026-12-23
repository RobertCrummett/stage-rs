# ADR-0023 — Arranging a slide by hand

**Status:** accepted
**Date:** 2026-10-12

## Context

A deck is a Rust program (§15b), so where a figure sits is a number in a
source file. Getting that number right has been a loop: change it, rebuild,
look, change it again. The loop is short here — a save is on screen in about a
second (§58) — and it is still a loop, and people stop going round it and
settle for nearly right.

The request, in the author's words:

> *"i have put off dragging and dropping elements in the executable window
> previously. the time has come to implement that. we should be able to take
> an executable window, drag and drop elements, and see the necessary changes
> that would need to be made to source code in order to recreate the result.
> that way, i do not do the classic tweak and peek method of trying to get
> placement right. this is one of thpse features i never want to accidentally
> enable during a talk, but is super useful during development. look into
> this, design something that is intuitive. check for edge cases --- how to
> handle overlapping elements, etc"*

### What was already there

More than the request assumes. Since 2026-08-29 a `place`d thing could be moved
with the **middle button**, snapping to the page and to named objects; nudged
with alt and an arrow; and read back — a three-second announcement of its new
line when let go, `y` to copy that, shift-`Y` for every moved thing with its
source line, `u` to put all of them back. `docs/architecture/developer-mode.md`
describes it and forty tests held it.

It had then been deliberately left alone. The author's
steer, made the same week:

> *"we should not invest too large in visual programming. seeing where in
> files certain elements correspond to is great. but doing visual editing is
> not the end goal of this project. I just want to simplify the development
> process more than ever before with text based presentation creation"*

and the note under it: *"The dragging, nudging and yanking are done and are
not to be extended."*

This ADR extends them, on the author's request, and the two steers are not in
conflict. The second asks to **see the changes that would need to be made to
the source**. That is the text workflow, shortened: the window is where the
number is *found*, and the deck is still where it is written.

### What was wrong with what was there

Read against the request, four things.

1. **It was always armed.** Any window not started with `--present` moved a
   figure on a middle-drag. The request asks for the reverse: something that
   has to be turned on.
2. **Nobody could find it.** The middle button is not where a hand goes to
   move something, and the feature's author-of-record did not know it existed.
3. **The change was said once and briefly.** A line on the slide for three
   seconds, and only the new line — not what it replaced, not how far, not
   which line of which file unless a key was pressed.
4. **Overlap was decided by size.** Of everything whose box contained the
   pointer, the smallest was taken. That is right for a caption inside a
   figure and wrong for a panel *over* a figure, and it offered no way to
   reach whichever was not chosen.

And three defects the request's "check for edge cases" turned up, all present
before this pass:

- a thing a step had **hidden** could be taken hold of and moved, unseen;
- a drag inside a zoomed pane or a rotated group moved the thing the **wrong
  distance or the wrong way**, because the hand's movement on the page was
  added to an offset written in the parent's coordinates;
- everything moved was **lost on the next save**, which under `stage watch` is
  the next thing that happens.

## Decision

**A mode.** Ctrl-`E` begins arranging the slide and ctrl-`E` again stops.
Nothing on a slide can be moved outside it — not by the middle button, not by
alt-arrows — and inside it the *left* button moves things, which is where a
hand goes.

Everything else follows from its being a mode that has to be entered, is
visibly on, and is about producing a list.

### Three things between a talk and a moved figure

The request is explicit that this must not happen by accident, so there are
three, each sufficient against a different mistake.

- **`--present` removes it**, with every other authoring action
  (`Action::is_authoring`): the key is unbound, the gestures are filtered, and
  a `resume:` line that asks for the mode or carries moves is overruled.
- **The key takes a modifier.** A window started *without* `--present` — which
  is a mistake, and a likely one — still needs control held. A bare letter is
  what a hand lands on.
- **It says that it is on, on every side.** A frame round the whole window, in
  a colour no slide is, for as long as the mode is; and a list in a corner
  whose first line is `ARRANGING` and how to leave. Entering the mode moves
  nothing by itself, so somebody who got here by accident sees it before a
  figure has moved.

### The left button, the middle button and the click

While arranging:

| | |
|---|---|
| press on a placed thing and drag | moves it, snapping as before |
| press on the background and drag | pans, as it always did |
| middle-drag, anywhere | pans — and outside the mode too |
| click | chooses the thing under it |
| arrows, with something chosen | nudge it; shift for a hundredth of an inch |
| Escape | lets go of what is chosen; again, the view as before |
| `u`, ctrl-`Z` | take back the last move |
| shift-`U` | put everything back |

The input layer has no scene, so it cannot know whether a press landed on
anything. It sends the movement **both ways** — as the pan it would otherwise
be and as a drag of whatever was taken — and the session acts on one of them:
the drag if it is holding something, the pan if it is not.

The middle button pans because a slide whose background is a full-bleed figure
leaves the left button nowhere to land that is not a thing. It is also the
button every program with a canvas uses for it.

A click does not follow a link while arranging. A linked figure would open a
browser every time it was picked up.

### Overlap

The part the request names.

**The first click takes what is drawn on top.** A hand takes hold of what the
eye is on, and the eye is on whatever was drawn last at that point (§12). Asked
of the *ink* there — a filled shape by its fill, a stroked one by its line, a
run of text by the box round the run, a picture by its rectangle — each piece
of which names the placement that put it there.

**Then its containers, then what is behind.** A `place` inside another is the
more particular of the two.

**A second click in the same place takes the next one down**, and so on, and
round to the top again. The list says `2 of 3 here: click again for the one
beneath`, and so does the label on the thing.

**A drag that begins inside what is chosen moves what is chosen**, whatever is
drawn over it there. This is the rule that makes the previous one useful:
without it the figure under a caption could be selected and never moved.

**A thing that cannot be seen cannot be taken**: hidden by a step, faded to
nothing, or clipped out of a window.

**Where the box is under the pointer and none of its ink is** — the hollow of
an outlined box, the leading between two lines — the smallest such box is
taken, after everything with ink there. The old rule, kept for the case it was
right about.

### What comes out

The list, in three places.

**On the slide**, while arranging: each change on the slide showing, as the
place, what the line should now say, what it said, and how far that is.

```text
ARRANGING   2 moved   ctrl-e leaves
u undoes, shift-u puts all back, shift-y copies

talk.rs:99   figure
  place(Top + Left).at(inches(4.40), inches(2.60))
  was .at(inches(4.00), inches(2.80))   dx +0.40  dy -0.20
```

**In the terminal**, one line as each thing is let go, with the place written
as `path:line:column` — the form `rustc` writes, so the form an editor's
terminal already makes a link.

**On the clipboard**, shift-`Y`: all of them.

Two cautions go with a change when they apply:

- **the line wrote several things.** A helper that is not `#[track_caller]`, or
  a loop, has an *expression* on that line rather than a number, and changing
  it moves everything it wrote. The caution says how many, and the amount —
  which is the half of the answer that still applies to an expression;
- **it now runs past the page's edge.** A placement is laid out in the room
  between its origin and the page's far edge, so text moved up against that
  edge wraps on a rebuild where it did not in the window.

### It outlives the window

`--arrange` and one `--moved` for each thing, on the `resume:` line (§58).

A moved thing is known across a rebuild as *the nth placement on this slide
anchored to these sides with this offset* — by what the deck says, not by where
it says it. Not by its line, because the edit being made moves every line below
it; not by a name, which most placements do not have.

That key has the property the loop needs. A move that has been **written into
the deck** matches nothing — the deck no longer says the old offset — and drops
off the list. One that has not still matches, and is put back. So the list
shrinks as the edits are made, and a typo in an edit shows as the thing landing
somewhere it was not dragged to.

Never under `--present`.

## Rejected alternatives

**Leaving it always armed, and only moving it to the left button.** The
smallest change that would have made it findable, and the opposite of what was
asked: a talk given without `--present` would move a figure on the gesture that
has always panned.

**A bare letter for the mode.** `e`, or `a`. Every other overlay has one. Every
other overlay also changes nothing, and can be taken down by the key that put
it up; this is the one that changes what the left button does.

**Only from the command line** (`--arrange`, with no key). The strongest
guarantee, and it would make the mode something to restart for. The flag exists
— it is how a rebuild puts the mode back — and the key exists beside it.

**Writing the change into the source.** The window knows the file, the line and
the column, and the obvious next step is a key that makes the edit. Not taken,
for three reasons. The request asks to *see* the changes. The author's earlier
steer is that visual editing is not where this project is going. And it cannot
be done honestly in general: `Location::caller` gives where `place(` is, not
what follows it, and what follows is as often a constant or an expression or a
helper's parameter as it is two literals — so the edit would be right for the
easy case and silently wrong for the rest. Showing the line, the old numbers
and the distance is right for all of them.

**Reading the source to show the real line.** Short of writing it: print the
text of line 99 with the numbers changed. Rejected with the above. `Origin` is
whatever path `rustc` was given at build time, which is not always where the
file is now, and a tool that sometimes shows the author's own line and
sometimes falls back to its own spelling is worse than one that always shows
the same thing.

**Smallest box wins, kept.** It was the rule, and for nesting it is right.
For overlap it picks the thing underneath whenever the thing on top is larger —
a panel over a figure, a border round three of them — which is a hand closing
on something the eye is not on.

**Topmost by bounding box.** The obvious replacement, and wrong in the other
direction: the box round an outlined rectangle is the whole of its inside, so a
border drawn round a group of figures was "on top of" every one of them. Found
by the first test written for it. Hence ink.

**A modifier to reach beneath** (alt-click, as several drawing programs have).
`PlatformEvent::MouseInput` carries no modifiers (the ruler's note in
`developer-mode.md` has why), and a second click in the same place needs none
and is on screen as an instruction.

**Arrows always navigate; alt-arrows nudge, as before.** Safer, and not what a
hand does with a selection in any program that has one. The arrows nudge only
while something is chosen, the thing chosen is lit up, and every other way
through the deck — space, `l`, `j`, Page Down — still goes through it.

**Dropping what was moved when the mode is left.** Tidy, and it would make
"look at the result without the frame over it" impossible, which is half of
why anybody leaves. What was moved stays; shift-`U` is the key that undoes it,
and leaving says how many things are still out of place.

**Snapping to every placement.** A drag snaps to the page, to *named* objects
and to the grid when it is showing, as it did. Unnamed placements are not
targets: a slide of fifteen placements is ninety lines to stick to, and a drag
that stops every few points is worse than one that stops at none. A deck that
names nothing has the grid.

## Consequences

- **Nothing moves outside the mode.** A middle-drag pans. Alt-arrows and the
  left button say where moving went. This is a change for anybody who had
  found the old gesture.
- **`u` is one step.** It was everything; that is shift-`U` now.
- **A click while arranging chooses**, and does not follow a link.
- **`Outlined` has three more fields** — what a press would take, which object
  gets the detail, and which of how many under the last click. The second used
  to be worked out again from the pointer by whatever drew a survey, so the
  survey was less than the whole of what its picture depended on.
- **`Scene` has two more questions**: everything drawn under a point, and every
  placement showing.
- **`Overlays` has a sixth**, and `Options`, `LeftAt` and `Resume` a `moved`.
- **The size handles are on what is chosen and nowhere else.** An edge used to
  resize whatever it belonged to.
- **A change is the `place(..)` and nothing after it.** The list used to carry
  `.width(..).height(..)` on the end, which made a line no deck could contain.
  Found by looking at the first picture of it.

## Not done

- **Writing the source**, above.
- **More than one thing at a time.** A figure and its caption move one after
  the other. Shift-click to add to a selection is the usual answer and was not
  asked for.
- **Changing the order things are drawn in**, their anchors, or their sizes.
  A size can still be *proposed* by dragging a handle, as before, and is still
  a ghost: a width is a layout input and this lays nothing out again.
- **Showing a rebuild's wrapping.** A thing moved against the page's edge is
  cautioned about, not laid out again.
- **Snapping to unnamed things**, above.
- **Nobody has arranged a slide with it.** Every gesture is under test at the
  session and at the input layer, and the frame, the list and two restored
  moves were looked at in a real window on both renderers — but a real window
  cannot be clicked from a test, so no hand has dragged anything in one.
