# Arranging a slide by hand

AGENTS.md §58b. Take hold of a thing, put it where it should be, and be told
which line of the deck to change and what it should now say.

## The problem

Where a figure sits is a number in a source file, and finding the right number
is a loop: change it, rebuild, look. A save is on screen in about a second
here, and it is still a loop — people stop going round it and settle for
nearly right.

The window already knows everything needed to break it. It knows which `place`
wrote each thing (§66), what the placement's arithmetic is, and where the
pointer is. So the number can be *found* by hand and *written* by its author,
which keeps the deck's text the only place a slide is defined.

**The deck is not edited.** Nothing here writes a file. What moves is the
scene, until the deck is rebuilt, and everything in this document is in
service of the list of changes that comes out.

## Using it

| | |
|---|---|
| ctrl-`E` | begin arranging, and again to stop |
| drag a placed thing | move it; it snaps to the page, to named objects, and to the grid if that is showing |
| drag the background, or middle-drag anywhere | pan |
| click | choose the thing under the pointer |
| click again in the same place | choose the one beneath it |
| arrows | nudge what is chosen by 0.05 in; with shift, 0.01 |
| drag a chosen thing's right or bottom edge | propose a size (a ghost; nothing is laid out again) |
| Escape | let go of what is chosen; again, the view as always |
| `u` or ctrl-`Z` | take back the last move |
| shift-`U` | put everything back where the deck put it |
| `y` | copy the line for what is chosen |
| shift-`Y` | copy every change, each with its place |

While it is on there is a frame round the window and a list in a corner:

```text
ARRANGING   2 moved   ctrl-e leaves
u undoes, shift-u puts all back, shift-y copies

talk.rs:99   figure
  place(Top + Left).at(inches(4.40), inches(2.60))
  was .at(inches(4.00), inches(2.80))   dx +0.40  dy -0.20

talk.rs:142
  place(Bottom + Right).at(inches(-0.50), inches(-0.90))
  was .at(inches(-0.50), inches(-0.40))   dy -0.50
  ! that line places 12 things across the deck: a change there moves them all by dy -0.50
```

and the terminal has one line for each thing let go of, with the place written
so an editor can open it:

```text
moved  C:\talks\talk.rs:99:13  place(Top + Left).at(inches(4.40), inches(2.60))   (was .at(inches(4.00), inches(2.80)), dx +0.40  dy -0.20)
```

Under `stage watch` the loop is: move things, change a line, save. The window
comes back with the mode still on and everything *not yet written* still where
it was dragged, and the list is shorter by the line just changed.

## The pieces

| | what it is | where it lives |
|---|---|---|
| **the switch** | whether the slide is being arranged | `Session::arranging`, behind `Action::ToggleArrange` |
| **the gesture** | which button means what | `Input::set_arranging`, told by the frame loop |
| **the pick** | which thing a hand is on | `arrange::stack_at` |
| **the choice** | what is selected, and what is under the last click | `Session::selected`, `clicked`, `stacked` |
| **the move** | the offset changed, in the right coordinates | `Session::drag_held`, `arrange::into_parent` |
| **the record** | what the deck said of each thing moved | `Session::moved` |
| **the list** | what the deck would have to say | `arrange::Change`, `ledger`, `report`, `told` |
| **the way back** | one gesture at a time | `Session::history` |
| **the rebuild** | a move in the form that outlives a window | `arrange::MovedLook` |

`crates/runtime/src/arrange.rs` holds everything that is not the session's
state: it can ask a scene questions and cannot change one.

## The rules that shape it

### Nothing moves outside the mode

`Session::take_hold` and `Session::nudge` return, saying where moving went,
unless `arranging` is set. That is the reverse of how it was: a middle-drag
moved a figure in any window not started with `--present`.

Three things stand between a talk and a moved figure, and ADR-0023 says why
each is there: `--present` removes the key and filters the gestures
(`Action::is_authoring`); the key needs control; and the mode draws a frame
round the window for as long as it is on.

### The input layer is told, and sends both

`Input` has no scene. It cannot know whether a press landed on anything, and it
is the layer that turns buttons into gestures.

So it is *told* whether the slide is being arranged — `Input::set_arranging`,
called by the frame loop after each batch of actions and once before the first,
the way it is told the scale — and while it is, the drag button sends its
movement **both ways**:

```text
press        Grab(at)
move         PanBy { .., at }      DragTo(at)
release      Drop                  Activate(at)   if it never travelled
```

The session acts on one of the two. `Session::act` drops a positioned `PanBy`
while `held` is set; `drag_held` does nothing while it is not. A press on the
background takes hold of nothing, so the pan is what happens.

Told rather than tracked, although this layer sees the key: the session can be
put into the mode by a `resume:` line with no key pressed, and the selection is
made by a hit test this layer cannot make. A second copy of either would be a
copy free to be wrong in the one mode where being wrong moves a figure.

The middle button (`Bindings::pan_button`) pans in or out of the mode and never
offers the session anything.

### What a hand takes

`arrange::stack_at(scene, world, reach)` returns every placement under a point,
the one a press takes first.

```text
1. the ink under the point, topmost first
     each piece names its placements, innermost first
2. placements whose box is under the point though no ink of theirs is,
     smallest first
```

**Ink, not boxes.** `Scene::drawn_at` answers by bounding box, and `inked` then
asks each shape properly: inside its fill by its own fill rule, or within reach
of its stroke. The box round an outlined rectangle is the whole of its inside,
so by boxes a border drawn round three figures is on top of all three. A run of
text is the exception the other way: it is solid from its first letter to its
last, because the gap between two letters is not a hole to whatever is behind.

**Drawn, and showing.** `Scene::drawn_at` and `Scene::placed_showing` both walk
what is *drawn*, with clips: a thing a step has hidden, one faded to nothing,
and the part of a figure panned out of a window are not there to be taken.

**The second tier** is the old rule — the smallest box containing the pointer —
kept for the hollow of an outlined box and the leading between two lines, where
the pointer is on the thing and on none of its ink.

`reach` is four points *on the screen*, divided by the zoom. Zooming in to pick
a hairline out from beside another makes the pick finer.

### What a press takes, and what a click chooses

Two rules, and the difference between them is the feature.

**A press** (`Session::press_target`) takes what is selected if the point is on
it, and otherwise the top of the stack. So a drag that begins inside the
selection moves the selection, whatever is drawn over it where the hand comes
down.

**A click** (`Session::click`) chooses the top of the stack — unless it lands
where the last click did and what is selected is in the stack, in which case it
chooses the next one down, and after the last, the first again.

Together: click down to the figure under the caption, then drag from anywhere
on it. Without the first rule the figure could be selected and never moved;
without the second it could not be selected.

"Where the last click did" is within five points. A click somewhere else starts
from the top of whatever is there. A click on the background lets go, and a
click on something drawn that no `place` put there says that content laid out
in flow has no offset to change — excluding the page's own fill, which is under
every point of every slide that has a background.

### The size handles are the selection's

An edge is a handle only on what is chosen, where the handles are drawn. It
used to resize whatever it belonged to, which made every press near any edge a
gamble.

### A move is in the parent's coordinates

`Placement::offset` is measured in the coordinates of the placement's *parent*.
Straight on a slide those are the page's. Inside a pane zoomed to twice (§19b)
an inch on the page is half an inch of offset; inside something rotated, a drag
to the right is an offset down.

`drag_held` therefore works in three steps:

```text
hand   = where the pointer is on the page  -  where it took hold
pull   = how much further the box has to go to line up with a guide
offset = original  +  into_parent(hand + pull)
```

`into_parent` carries a vector through the inverse of the parent's world
transform. Snapping stays on the page throughout, against the box as it was
when taken hold of (`Held::bounds`) carried as far as the hand has come, so a
drag is one movement measured from one place.

A nudge is a length *in the deck's numbers* and a direction *on the page*: the
arrow's direction goes through `into_parent` and is then scaled back to the
step. So inside a zoomed pane a press still changes the offset by a round
hundredth — which is what makes the result a number to type — and inside
something turned, right is still right.

### The record, and what is not a change

`Session::moved` holds, for each thing moved, what the deck *said*: its offset,
how many placements its line wrote, and which edges of the page it already ran
past. Noted once, the first time the thing moves (`note_moved`).

`settle` takes a thing off the record when it is back within half a hundredth
of an inch of where the deck put it, and puts it back *exactly* — offset and
transform — so a figure dragged away and home is not a change, and nobody is
asked to edit a line into itself.

### What the deck would have to say

A `Change` is derived, never stored: the record plus where the thing is now.

- **`line`** is the `place(..)` and nothing after it. A stated size is on the
  box inside the placement, which is another call and has not changed.
- **`was_call`** is the offset alone, as the call that states it.
- **`delta`** is how far, an axis at a time. This is the half of the answer
  that is still true when the line holds an expression: `inches(1.0 + 2.0 * n)`
  has no 4.00 on it to replace, and "0.40 further" is something to do to it.
- **`place` / `place_in_full`** are `talk.rs:99` for the slide and
  `path:line:column` for a terminal. The placement's own origin, not a tag's:
  a tag is nearer to what an author recognises and it is not where the number
  is.
- **`cautions`**: the line wrote several placements (`arrange::written_by`,
  counted over the whole deck), or the move took it past the page's right or
  bottom edge.

### Taking one thing back

`Session::history` is a stack of `Step { slide, carrier, before, nudge }`,
pushed before a gesture changes anything (`note_step`). A drag is one step. A
run of nudges of one thing is one step: holding an arrow down is one act.

`u` and ctrl-`Z` pop one. Shift-`U` puts everything back and empties the stack.
Both work outside the mode, because both only ever restore.

### The list keeps out of the way

It is a panel of words over the slide it is about. Two things keep it small and
elsewhere:

- it says only what is of use yet — how to move something until something has
  moved, then how to take it back and get the list out — and at most four
  changes in full;
- `Session::list_on_left` puts it on the side of the window the hand is not on,
  with give: it changes sides when the pointer is well into its own side
  (past 60% across, or short of 40%), so a hand working near the middle does
  not send it back and forth. Not while the developer overlay has the top-left
  corner.

Both came from the first look at a real window, where it sat on the figure in
the corner.

### Across a rebuild

`--arrange`, and one `--moved <slide>,<sides>,<x>,<y>,<nth>,<to x>,<to y>` for
each thing moved, whether or not the mode is still on.

`MovedLook::find` looks for *the nth placement on that slide anchored to those
sides with that offset*, in the order the deck wrote them (`arrange::
placements`, the tree and not the arena). `Session::rearrange` finds all of
them first, against the deck as it was just laid out, and then moves them:
putting one back changes what its slide's placements say, and the next is
counted against what they *said*.

The consequence is the point. A move that has been written into the deck
matches nothing and is dropped; one that has not is put back wherever its line
has got to. `run` does not call `rearrange` under `--present`.

## What it costs

A pointer movement while arranging asks `stack_at` once (through
`pointer_changes_the_picture`): one walk of the drawn scene for the ink, one
for the placements, and a flattening of each shape whose box is under the
pointer. A frame is drawn only when the answer changed.

| | |
|---|---|
| two photographs and the tiger (19 nodes, 240 contours) | 35 µs on average, 81 µs at worst |

Measured by `what_asking_what_is_under_the_pointer_costs` in
`crates/runtime/tests/arranging.rs` (`--ignored --nocapture`), on the AMD
desktop, two hundred places across the tiger, in the test profile. Against a
frame of twelve milliseconds that is nothing; it has not been measured on a
slide of thousands of nodes, where the two walks are what would grow.

## What is tested

- `arrange.rs`'s own tests: the order of the stack — top first, inner before
  outer, ink before boxes, a border only where its line is, a triangle only
  where its fill is — hidden and clipped things absent; a movement halved
  inside something at twice and turned inside something turned; every sentence
  a `Change` says; a `MovedLook` out and back, found by what the deck says and
  not found once the deck says something else.
- `crates/runtime/tests/arranging.rs`: the mode as a session sees it. Nothing
  moves with it off. A press takes the top; a second click the one beneath, and
  round; a drag from inside the selection moves the selection. The background
  pans and a held thing does not. A click chooses and does not follow a link.
  Escape lets go and leaves the view. Undo is one gesture; a run of nudges is
  one. Inside a zoomed pane a thing goes as far as the hand. Moves come back in
  a second session, and the one the deck was edited to make does not.
- `crates/runtime/tests/input.rs`: which button sends what, in and out of the
  mode; the arrows with and without a selection.
- `crates/runtime/tests/present_mode.rs`: none of it under `--present`, even
  if the input layer is told otherwise.
- `crates/stage/tests/dragging.rs` and `crates/runtime/tests/moving.rs`: what a
  move *is* — unchanged in substance, now with the mode on.
- `crates/stage/tests/overlay_look.rs`: `overlay_arranging`, a picture of the
  whole of it — the frame, a thing chosen from under another and moved, a thing
  a press would take, and the list.

And once in a real window on each renderer, opened with `--arrange` and two
`--moved`: the frame, the list and both things where they were sent. A window
cannot be clicked from a test, so **no hand has dragged anything in one**.

## Not built

Writing the change into the source; moving several things at once; snapping to
unnamed things; laying a moved thing out again to show how a rebuild would wrap
it. ADR-0023 has the reason for each.
