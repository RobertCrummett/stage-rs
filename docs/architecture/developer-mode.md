# Developer mode

What §58 asks for, and what §41's "why is this object here?" turned into once
it was answered in the window rather than in a shell.

Everything here reads and never writes. A diagnostic that could perturb the
thing it diagnoses is worse than none, and a presenter who pressed a key by
accident should see the same talk afterwards. The one exception is a mode that
has to be entered and says that it is on: **arranging** a slide by hand, which
moves things. It has a document of its own, `arrange.md`, and this one says
only what the two share.

The runtime itself is `runtime.md`; this is the tooling built on top of it, in
`crates/runtime/src/outline.rs`, `debug.rs`, `finder.rs` and `arrange.rs`.

## The keys

`F1` lists them, and that list is built by **reading `Bindings`** rather than
written out, so it cannot drift: rebinding is a table edit, and a list
maintained by hand would be wrong the first time anyone made one. The same list
appears in `<deck> help`.

| | |
|---|---|
| `B` | outline named objects, with anchors, offsets and source lines |
| shift-`B` | the inch grid; again, the page's edge alone; again, off |
| `D` | what the presentation is doing: slide, camera, frames, figures, programs, input |
| `i` | the scene report for whatever is under the pointer |
| `y` | copy what is under the pointer, as a line of Rust |
| ctrl-`F` | find a named object anywhere in the deck |
| right-drag | measure, snapping |
| ctrl-`E` | arrange the slide by hand: drag things, and read the changes (`arrange.md`) |
| `u`, shift-`U` | take back the last move; put everything back |
| shift-`Y` | copy every change, each with its place |

## Bounds: where a named object is, and why

`B` outlines every named object on the slide. The rectangle answers *where* and
the name answers *which*; `crates/runtime/src/outline.rs` answers the third
question, **why is it there?**

A placement is arithmetic: an anchor, and an offset from it. Layout computed
both and kept only their sum, so the scene knew the answer but not the sum. It
now records `stage_scene::Placement { anchor, offset }` on a group of its own,
and the overlay draws it — a cross at the anchor, a thin arrow across for `dx`
and one down for `dy`, each labelled with its own length in inches. The picture
is the line of source that produced it, which turns nudging a figure into
reading rather than guessing and rebuilding.

Decisions worth keeping:

- **An L, not a diagonal.** `dx` and `dy` are two numbers an author wrote
  separately, and one diagonal arrow shows neither.
- **The anchor is marked because nothing else marks it.** It has no ink and no
  bounds. `place(bottom + right)` anchors at the page corner, and seeing that is
  most of understanding why a negative `dy` moves a thing *up*.
- **Colour carries identity.** Each name hashes (FNV-1a, written out here) into
  a fixed palette of eight, so an object is the same colour on every frame and
  in every run, and its box, label and arrows read as one thing on a slide that
  names six.
- **A tag over several placements gets no arrow.** Drawing the first would say
  an author wrote a number they did not, and a wrong arrow is worse than none.
- **The arrow tip and the box corner need not coincide exactly.** An anchor is
  computed from the content's *advance* width; the box is drawn around its
  **ink**. For a centred or right anchor the two differ by the side bearings —
  a couple of points at 60pt. That is a fact about type, not a defect.
- **A leg shorter than 6pt is not drawn.** Below that the arrowhead is bigger
  than the arrow, and `place(top + left)` with no offset would grow two stubs
  labelled "0.00 in".

The extra group per placement is what makes the arithmetic addressable, and it
is transparent: all 90 reference slides rendered byte-for-byte as before. (That
count is history — those decks were retired by ADR-0017, and 28 committed images
remain.)

### And which line wrote it

Beside each name is `talk.rs:99`. §66 asked for a mapping from source location
to scene node and `Span` was the mechanism — byte offsets into a parsed file,
the shape a markup front end produces. Nothing parses a deck; it is a Rust
program. So no span was ever set on any node, and the mapping was a dead wire
for as long as it existed.

`stage_core::Origin` is the live one: `#[track_caller]` on `place` and `tag`,
which is what §15b said it would be. A `&'static str` and two numbers, straight
from `Location::caller`, needing no table of file names. `inspect` reports it
too, so the same question can be asked from a shell.

`#[track_caller]` propagates only through functions that also carry it, so a
deck's own helper reports its own line unless the author adds the attribute.
That is not worked around: both readings are useful, the engine cannot know
which is wanted, and `docs/writing-a-deck.md` tells an author how to choose.

**What it immediately caught.** `Scene::set_name` has always returned the node
that *lost* the name — a name addresses one object — and layout dropped it.
Reusing a name silently unnamed the earlier object, and the symptom was a step
that reveals nothing or a camera that frames the wrong figure. It is a warning
now, and because a tag knows its line the warning names *both*, which is what
makes it actionable rather than merely true. Neither reference deck trips it.

### Point at a thing, get the line

Move the pointer over a named object with bounds on and its **source
expression** appears under it:

```text
place(Top + Right).at(inches(-0.90), inches(2.00))
```

Not a description of the placement — the placement, ready to paste. This is
what §41's "why is this object here?" looks like when the answer is given in
the language the question was asked in.

- **One object, the one under the pointer.** Six expressions on a slide that
  names six is a wall of text rather than a tool. The *smallest* object
  containing the pointer wins: a caption inside a figure is what you meant when
  you pointed at the caption, and the figure is what you meant everywhere else
  in it.
- **`Placement::from` keeps the sides**, because the anchor *point* cannot be
  turned back into the expression that produced it. An anchor at (7.1, 0) is a
  right anchor, or a left one with a 7.1-inch offset; both land in the same
  place now and move differently the moment the content changes size.
- **The words come from `stage_doc`'s own alignment enums**, formatted with
  `Debug`, not from string literals — `Top`, `Horizon`, `Bottom`, `Left`,
  `Center`, `Right` are those variants' names, and a second copy here would be
  free to drift. `stage-scene` sits below the document model and cannot see it,
  so it stores a neutral `Side`; the runtime, which can, does the naming.
  `crates/stage/tests/expression.rs` builds each case with the **real builders**
  and asserts the exact text, so a rename fails there.
- **A mouse movement is only dirty while the overlay is using it.** A talk
  spends most of its life with the overlay off, and redrawing on every mouse
  movement would rasterise the slide sixty times a second for nothing.

### `y` yanks it

Reading a line off a screen and retyping it is a line that can be retyped
wrong, and the whole point of showing the expression is that it is exact. `y`
puts it on the clipboard: the expression under the pointer, or — with nothing
under the pointer — a standing measurement as the offset it would be,
`.at(inches(2.00), inches(-4.00))`. As an offset rather than a sentence, because
what a measurement is *for* is going into a placement, and converting
"dx +2.00, dy -4.00" by hand is arithmetic somebody can get wrong.

The session works out *what* and reports it; the frame loop does the
`SetClipboardData`. The same split as a followed link (ADR-0011): the session is
the part of the runtime with no platform beneath it, so a test drives this and
nothing is copied. `crates/platform/src/clipboard.rs` is three calls and a
memory block, and takes a `&Window` rather than a raw handle so that no raw
pointer appears in a safe signature and the borrow proves the window is alive.

**Announcements.** A confirmation nobody can see is not a confirmation, and
`take_notes` goes to standard output, which during a talk is behind the window.
`Session::announce` puts a line in the bottom-left corner for three seconds. On
a *countdown* fed by `tick`'s elapsed time rather than a deadline read from a
clock, so a recording (§59) shows it for as long as a presenter would have seen
it.

### Dragging moves it, while the slide is being arranged

Direct manipulation, and the reason the rest of the overlay exists. Finding the
right offset by typing a number, rebuilding and looking is slow enough that
people stop doing it and settle for nearly right. Ctrl-`E`, then take hold of
the thing, drag it, let go, and it says where it landed:

```text
place(Top + Left).at(inches(4.40), inches(3.60))
```

**This used to be the middle button, in any window not started with
`--present`.** It is a mode now -- nothing moves outside it -- and inside it
the left button does the moving. `arrange.md` has the mode: what a hand takes
when things overlap, the list of changes, how one move is taken back, and how
they outlive a rebuild. ADR-0023 has why. What is here is what a *move* is,
which did not change.

**The deck is not edited.** It is a Rust program and its text is the truth.
What moves is the scene, until the deck is rebuilt; the list of lines to change
is the deliverable.

- **The transform moves the content, the placement records the arithmetic.** Set
  both, or the arrows and the yanked expression would describe where the thing
  used to be. `in_world` reads the anchor through the *parent's* world transform
  rather than the carrier's own, which is what stops a drag from dragging the
  anchor along — an offset that moved with its own anchor could never change.
  (That was a latent correctness bug: the two transforms are identical until the
  carrier has one of its own.)
- **It snaps to the same guides the ruler uses**, with its own excluded — its
  own edges would hold it in place and it would never move at all. Dragging a
  figure until its left edge lines up with another's is the thing this is for.
- **Anything a `place(..)` put somewhere**, named or not. Every placement leaves
  a `Placement` in the scene, and a heading, a subtitle or a page number is
  exactly the sort of thing whose offset gets fiddled with — having to `tag` it
  first, rebuild, and only then be able to nudge it is a step nobody should have
  to take. What is *excluded* is content laid out in flow: it has no offset to
  change, and moving it would be a lie about what the deck says. A click on it
  while arranging says so.

  An unnamed one is outlined only while it is pointed at (outlining every
  placement on a slide would be noise), and its label is the line that wrote it
  — `lib.rs:47` — which is the answer to "which one is this?" when there is no
  name to give.
- **A drag adds to where the object is now; putting back restores what the deck
  said.** Two different numbers, and conflating them made a second drag of the
  same object measure from the deck's value and jump.
- **A drag is measured on the page and applied in the parent's coordinates.**
  The two are the same until a placement sits inside a zoomed pane or something
  turned, where adding one to the other moved the thing the wrong distance or
  the wrong way. `arrange::into_parent`.
- **`moved` records the slide with the node.** A `NodeId` is a handle into one
  scene, and generations make a foreign one a silent wrong answer rather than a
  miss — so putting back from another slide would have moved something nobody
  touched. A drag that outlives its slide is dropped for the same reason.
- **The overlay says when something is out of place.** What is on screen is no
  longer what the deck says, and somebody who forgets that will wonder why the
  exported PDF disagrees with the window. `D` says how many things, and so does
  leaving the mode.

### The input log

`D` ends with the last few things that arrived, newest last:

```text
input
  l  Advance
  mouse  PanBy x37
  right down  MeasureFrom
  q  --
```

It lives on `Input` rather than on `Session`, because the input layer is the
only thing that knows a key from an action: by the time a session sees
`Advance` it cannot say whether the right arrow was pressed, a remote sent
page-down, or `l` was typed — which is exactly the question when a remote
misbehaves or a binding does not seem to fire.

- **A key that produced nothing is logged too** (`q  --`). It is the most useful
  line in there: "I pressed it and nothing happened" is otherwise a question
  with no way to ask it.
- **Repeats collapse into a count.** One drag would otherwise write sixty
  identical lines a second and push out everything worth reading.
- **The names come from `Debug`**, truncated at the first space or brace — the
  variant's own name, for actions and for mouse buttons alike, so neither needs
  a hand-written table that could drift. A log of
  `PanBy { dx: Abs(1.7), dy: Abs(0.0) }` is a log nobody reads.

### Stated size and measured size are different questions

The expression under a pointed-at object now reads

```text
place(Top + Left).at(inches(0.90), inches(2.00)).width(inches(6.20))    (6.20 x 4.10 in)
```

The first size was **stated**; the second is what the thing came out. Reporting
only the second made a figure given `.width(inches(6.2))` look exactly like one
that fits its contents — and the two are not the same question. The first has a
number somebody can edit; the second has no width in the source at all, so the
measurement is the only size there is.

`stage_scene::Sizing` records what the deck asked for, from the `Item::Box` and
`Item::Image` arms, and `Sizing` is separate from bounds for exactly this
reason. The measured size is in brackets, because it is a reading rather than
something to change — and for a stated size it is the check that the number did
what was meant.

`y` copies the stated part, and so does the announcement when a drag ends:
announcing one thing and copying another is worse than either.

### `i` inspects it, in the window

`<deck> inspect` has answered "what is this node?" from a shell for a while, but
not while the thing is on screen and not about the object being *looked at* —
which is when the question is actually asked (§41). `i` puts the same report in
the top-right corner, for whatever is under the pointer, from the same
`stage_scene::inspect::explain`. One answer, two ways of asking; a second
implementation for the window would be a second thing to keep true.

It reports on the **named** node where there is one, plus the placement that put
it there — because the placement is usually not on that node. `named_for` finds
the name at, above, *or below* the placement group, breadth-first: all three
orders occur and mean the same thing. `tag(name, place(..))` puts the name
above; `place(..).body(tag(name, ..))` puts it below; and how far below depends
on what is inside the tag, since a tag around *text* has a line group between
them. Searching only upwards — which this did — silently found nothing for the
form every deck in this repository writes.

Nothing under the pointer reports nothing, rather than a report about nothing:
an inspector that says "no node" whenever the mouse drifts over the background
is one nobody leaves on.

### The external programs

`D` names each one, whether it is running, restarting or stopped and why, how
many messages it has sent, and **how long since the last one**. That last number
is the point: a solver that stopped sending three minutes ago looks exactly like
one thinking hard, and nothing else on screen tells them apart. Its output goes
to standard output, which during a talk is behind the window.

### Ctrl-F: the console, shaped by what only a console can do

§58 lists an optional debug console last. A console offering `goto 5` and
`zoom figure` would be a slower spelling of keys that already exist, and this
project does not need a second way to do what it can already do. What it did
not have was a way to ask a question about the **whole deck**, whose answer is
a *list* and so cannot be carried by a key:

```text
find  ternary_
  slide 27  ternary   lib.rs:908
```

Everything else in the overlay works on the slide in front of you. On
forty-two slides, "where is that thing?" otherwise means walking the deck or
grepping the source — and grep finds the line, not the slide.

- **Names are typeable with letters alone.** A `Name` may contain letters,
  digits, `-` and `_` and nothing else, a restriction that exists so names stay
  usable as identifiers. It pays off here: key events already carry exactly
  those characters, so this needs no text-input path, no dead keys and no input
  method. `Finder::push` rejects anything else rather than showing it, because a
  search box holding text no name can contain can only fail.
- **A typing mode, and it suppresses everything.** This is the real difficulty
  of a text field in a program driven by single letters: `ternary` contains `t`,
  `e`, `r`, `n`, `a` and `y`, which would otherwise cycle the focus, advance a
  slide, toggle the bounds and copy to the clipboard on the way past. `Input`
  takes every key while typing, before the bindings see any of them, and gives
  them back on Escape, Enter, or losing the window.
- **Substring and case-insensitive.** Names run `ratio-map` and
  `ternary-legend`, and the half anybody remembers is as often the end as the
  beginning.
- **Sorted within each slide.** `Scene::named` walks a hash map, so without it
  the same search would list the same slide's objects differently each run — and
  a list that shuffles under the hand is one nobody can point at.
- **Ctrl-F rather than `/`.** A bare slash would be more vim, and arrives from
  Windows as an OEM scan code rather than a character, so it is not a key the
  binding table can name.

### What the overlay costs, measured

§68 says use real measurements rather than intuition, and this is what that was
for. The guess written into the test first was 0.9 ms to build the outline
overlay for thirty named objects. The truth was **27 ms** — nearly two frames,
every frame, for a picture that had not changed.

| named objects | survey | draw |
|---|---|---|
| 10 | 8 µs | 9 ms |
| 30 | 25 µs | 27 ms |
| 90 | 75 µs | 79 ms |

Drawing is expensive because every label is a box and a text run through the
same layout engine as a slide — which is the right architecture (§58's note on
this being introspection rather than a second drawing path) and is not free.
Surveying is a walk of the scene and is a thousand times cheaper.

So `outlines()` is split: `outline_survey` is what the frame loop calls every
frame, and `outline_scene` runs only when the survey differs from the one
already drawn. `Outlined` is `PartialEq` for exactly this. Steady-state cost
with the bounds showing is now 25 µs a frame instead of 27 ms, and a relayout
happens when the slide changes or the pointer crosses into a different object.

A test asserts every key is stable across calls, because a cache whose key is
unstable is not a cache: the comparison would fail every frame and the overlay
would relay out sixty times a second while appearing to be cached. It covers all
eight — the survey, the ruler, the report, the guides, the chosen size, the grid
step, the search and the announcement — with every gesture on at once.

It also asserts that **none of them is empty** before comparing. A key that is
`None` on both calls is equal for the wrong reason, and the test would pass
while asserting nothing about the overlay it is named for. Setting that up
failed first in a way worth keeping: pointing at a block and then dragging it
leaves the pointer over nothing, so the inspector correctly had nothing to
report. The drag happens first now.

Finding it in the bounds overlay meant looking for the same shape elsewhere, and
there were four more: a standing measurement, the scene report, the search and
an announcement each laid a scene out afresh on every dirty frame. They matter
on exactly the frames where the time is wanted — a camera move or a playing
video makes *every* frame dirty, so a ruler left on screen would have been a
layout pass sixty times a second underneath the animation.

`Cached<K>` is the answer, once, rather than six copies of the same three
lines: a key, a scene, and a rebuild only when the key changes. Each overlay's
key is everything its picture depends on. With every overlay in this section
turned on at once — which no presenter would do — a frame's checking costs about
80 µs.

**The `D` overlay needed more than a cache**, because its words really are
different on every frame: the frame rate is one of them. So it is written again
four times a second (`debug::Refresh`), and at once when the slide, the keys
pressed, the renderer or what it could not draw changes. A frame drawn in
between owes one more, so the numbers left on a slide that has stopped moving
are its last ones. The key card had no cache at all and now has one.

**And one line is cut at 400 characters.** A program may send 64 KiB in one
note. The terminal still has all of it.

Two things fell out of writing it down. The search and an announcement shared
the bottom-left corner, so an announcement is suppressed while a search is open;
it is still in the notes. And `Session::ruler_ends` exists purely as a key,
which is the honest way to say "this picture depends on exactly these two
points".

#### The slide underneath was still being redrawn

All of that made the *overlay* free while the pointer moved and left the thing
it sits on top of paying full price. `Action::Pointer` marked the session dirty
on every mouse event while `B` or `i` was showing, so authoring redrew a whole
slide — twelve milliseconds, plus handing it to the window — for each one, and
nearly every one of those frames was identical to the last. Reported as mouse
lag, and it was.

The fix is the same idea one level down: build what the pointer is drawing and
compare it with what it was drawing. A survey is 30-75 µs against a frame of
twelve milliseconds, so asking pays for itself the first time the answer is no —
and the answer is no for nearly every event, because a hand crosses far more
pixels than objects.

`Session::pointer_changes_the_picture` is conservative by construction. The
slide and the camera are part of the comparison, so anything that changes what
is under the pointer *without* the pointer moving counts as a change; the worst
it can do is draw a frame that would have looked the same, and it can never skip
one that would not. Both halves are under test: nineteen movements inside one
object draw nothing, and leaving that object draws.

### The overlay is under reference images too

Everything else about the overlay is tested by asking it questions: does the
survey find this, does the expression read that, does the key toggle it. None of
that catches a label drifting behind a figure, an arrow pointing the wrong way,
or two things printing on top of each other — which are the failures a developer
tool actually has, and each of which happened while this was being written.

`crates/stage/tests/overlay_look.rs` renders six of them against committed
images: the bounds, the pointer on something named and on something unnamed, a
measurement, the scene report, and a hidden object. The slide is built for the
purpose rather than taken from a reference deck, because the reference decks
name one or two things each — which is the right way to write a talk and the
wrong way to exercise a tool.

**It found two things immediately.** Objects were colliding in colour: the
palette is eight and a hash gives two of five objects the same one more often
than not, which undoes the one thing the colours are for. `distinguish` now
settles the whole slide's colours together — the hash picks a *preference* and
anything taken moves to the next free colour, so a name keeps its colour for as
long as the set of names on the slide does, which is as long as the slide
exists. And the hidden-object case revealed that a step's change is *faded*, so
it is not finished when the key is pressed; the test had to run the animation
out, exactly as the deck regression harness does.

## The ruler: the offset you want, rather than the one you wrote

The bounds arrows answer "what did I type?". Right-drag answers "what should I
type?", which was otherwise a matter of guessing a number, rebuilding and
looking again. Same visual language — an L, an arrow per axis, a label per axis
— because it is the same quantity; in white rather than a palette colour, so a
measurement is never mistaken for one of the things it is measuring between.

- **The right button, not a modifier.** A mouse event on Windows carries its own
  modifier bits and `PlatformEvent::MouseInput` does not. Adding them to every
  platform to reach one gesture is a worse trade than using the button nothing
  else uses.
- **It snaps to *lines*, not points.** The first version snapped to corners and
  edge midpoints, and could not answer the commonest question there is — "how
  far in from the left edge?" — because that wants the page's left edge at
  whatever height the hand is, and a corner is only ever at the corner.
  `Guide { axis, at, what }` is a line, and the two axes snap independently, so
  a point can take its x from the page's left edge and its y from a figure's
  top.
- **The snap is a screen distance, divided by zoom.** A ruler zoomed in eight
  times should be eight times more *precise*, not eight times more magnetic —
  otherwise zooming in to place something accurately makes the tool worse
  exactly where it is most needed.
- **Each end says what it took.** "2.40 in" is true and unquotable; "2.40 in
  from the page's left edge" is a number somebody can type.
- **World space, like the outlines**, so a measurement stays on what it was
  taken across when the camera moves.
- **A click dismisses it; a pan does not.** Not the *press*: a press that turns
  into a pan should keep the measurement, and there is no other gesture for "no
  thank you" that does not already mean something else.
- **Drawn whenever there is one**, rather than under a toggle. It exists because
  somebody just asked for it, and would be gone before they could turn anything
  on.

## Typography

The reference decks fiddle with type more than with anything else, and nothing
reported any of it. `i` and `<deck> inspect` now say:

```text
set in     Arial regular at 30.0 pt in #787878
```

For a group with no run of its own — a tag around a paragraph, which is what
anybody points at — it summarises the distinct combinations beneath, three at
most and a count after that. A paragraph is dozens of runs and the interesting
fact is that three of them differ.

**The font is an index in the scene and a name in the report.** A shaped run
carries an index into the chain layout was handed, and the scene outlives that
chain, so `stage_scene::inspect` can only print `font #0`. The runtime keeps the
request and rebuilds the chain identically, so `debug::name_fonts` turns it into
`Arial regular` — for the window and for the shell verb alike, because a shell
that answered differently would be a second thing to keep true.

That substitution has one trap, found by running it against a deck with a chain
long enough to hit it: `font #1` is a prefix of `font #12`, and replacing in
ascending order produced `Arial bold2`, which is not a font. Highest index
first.

## Rebuilding while it is open

A deck is a program, so reload is rebuild-and-**replace**: `stage watch` builds
the new one, hands over, and takes the old one down. Replacing a running
executable from inside itself is a worse trade than replacing the process.

The gesture is *save the file*, and nothing closes. The window that is up stays
up through the rebuild; the replacement is built behind it, hidden, and appears
only when it has a finished frame in it — at the same slide, step, camera,
overlays and window position. `docs/architecture/cli.md` has the sequence and
`stage_runtime::orders` has the protocol.

This is the second design. The first closed the window as soon as a newer build
existed and let the watcher reopen it, which worked and looked like a fault: a
second of desktop between two windows, on every save. What that version got
right and this one keeps is that **the watcher owns the loop** — a deck that
relaunched itself was written before either and thrown away, because two
processes deciding to open a window about the same save is a race.

- **The running executable is moved aside, not overwritten.** Windows refuses to
  overwrite a file a process has open and allows *renaming* it — measured rather
  than assumed, by holding a deck open and trying both. The running process
  keeps the file it already opened; the new build lands at the same path. Stale
  copies are swept at the *start* of the next build, because whatever held one
  may still be alive when this build ends.
- **The keyboard stays where it was.** A deck that did not have the focus does
  not take it back, because an author with an editor open beside the
  presentation is typing into the editor. Carried across the handover rather
  than switched off, since somebody driving the deck with the arrow keys should
  still be driving it after a save.
- **The old deck is asked to go, not killed.** It shuts down its external
  programs (§23) on the way out; killing it would orphan them.
- **What cannot be shown in the window goes in the terminal's title.** A build
  that fails leaves the window exactly as it was, which is right and is
  indistinguishable from a build still running. `BUILD FAILED - talk.rs` in a
  tab strip is the difference between knowing and guessing.

### Noticing a rebuild without a watcher

A deck run directly — from an editor, from a shell — while somebody rebuilds it
elsewhere still says so, once: `this deck has been rebuilt -- close and reopen
to see it`. Under `stage watch` this is switched off, because by the time such a
message could be read the rebuild is already on screen.

- **The modification time, not the contents.** Hashing five megabytes once a
  second to answer what a timestamp answers is work done for its own sake. A
  timestamp that goes *backwards* — a stale cache, a restored file — is still a
  different executable, so the comparison is inequality rather than "newer".
- **Once, not every second.** A rebuild is news the first time and nagging after
  that; the presenter has already decided what to do about it.
- **Fed by `tick`'s elapsed time**, like everything else the runtime advances
  (§59), so a recording behaves the same as a talk rather than noticing a
  rebuild in the middle of one.

### Choosing a size by eye

While arranging, choose an object and drag its **right or bottom edge**, and it
proposes a size: a dashed ghost outline and the call to type.

```text
.width(inches(6.50)).height(inches(3.20))
```

**Nothing is resized, and the dashes say so.** A width is a layout *input*, and
re-laying a slide out is a compile step this runtime does not have — a figure
that appeared to reflow here would be showing something a rebuild might not
produce, which is the one thing this overlay must never do. A solid outline
would look like the object at its new size; a dashed one looks like what it is.

- **Only where something is stated.** An object whose size fits its contents has
  no width in the source, so there is no number to choose and the edge is not a
  handle — the drag moves it instead.
- **Only on what is chosen.** The handles are drawn on the selection and are
  handles nowhere else. An edge used to resize whatever it belonged to, which
  made every press near any edge a gamble on whether the thing would move or
  grow a ghost.
- **The other axis comes along**, so what is copied is a whole call rather than
  half of one.
- **Snapped to hundredths of an inch**, because the number is going to be typed
  and `.width(inches(6.35))` is one somebody would write. `6.3471` is not.
- **The handle reaches a little past the edge**, and is measured in *viewport*
  points divided by zoom, like every other reach here. Pressing exactly on an
  edge originally found nothing at all — `Rect::contains` is exclusive there —
  so the handle could not be grabbed from the one place it looks like it is.

### The grid the offsets are measured in

Shift-`B` draws the page's coordinate system: a line an inch, numbered along the
top and down the left — of the *screen*, once the camera has gone in past the
page's own — heavier every few, and the page's edge outlined.
§4.2 makes absolute placement primary and every offset in a deck is inches from
an anchor, so this is that system made visible — "about a third of the way
across" becomes "six inches" without measuring anything.

- **Over the slide, not under it.** Under is truer to what a grid *is* and much
  less use: content is mostly opaque, so a grid behind it would appear only in
  the gaps — and the gaps are not where the question is. Seeing the inch lines
  cross a figure is how you read where its edges fall. Faint enough to read as
  ruled paper rather than as ink.
- **World space**, so the camera carries it. Zoomed into a figure, the grid is
  what says where on the page you are, which is otherwise the first thing lost.
- **Shift-`B`**, so it sits beside `B` in the key list: the bounds say where
  things are, and this is what they are measured in.
- **It gets finer as the camera moves in**, to the finest subdivision whose
  lines stay at least 46 pt apart on screen — halves and quarters, because
  thirds of an inch are not a unit anybody writes. A fixed inch is right at rest
  and wrong at six times, where an inch is most of the screen. The weights mean
  something too: heavy on the whole inches, fine on the subdivisions. An earlier
  version made every fourth line heavy, which looked like a grid and said
  nothing.

**A second press leaves the page's edge alone**, and a third takes that away
too. Asked for in those words (2026-10-22): *"I want to see only the outer
border, with no numeral markers, if I press B twice."* The lines and numbers are
for measuring, and over a figure they are in the way of looking at it; the edge
answers a question of its own, zoomed in or out — where does the slide stop?
So the session holds one of three states (`stage_runtime::Grid`: `Off`,
`Ruled`, `Edge`) rather than a flag, the numbers go with the lines, and nothing
snaps to a line that is not drawn. A rebuild brings it back as `--page-edge`,
which `render` also takes. At rest under the default fit the edge is the
window's edge as well, so it shows best zoomed out, with `za`, or zoomed in
past it.

**The grid and the ruler compose.** With the grid's lines showing, they are snap
targets too — half an inch becomes a place you can land on, which is what a grid
is for in every other program that has one. Only while it is showing: snapping
to a line nobody can see would be a gesture stopping for no visible reason,
which is the thing drawing the guides was meant to end.

An object's edge **wins a tie** against a grid line, because the grid's lines
come after the objects' in the list and both `snap` and `pull` take the first of
an equal-distance run. That is the right way round: lining up with the figure
above is a stronger intention than landing on a round number, and the two
coincide often enough for it to matter.

#### The numbers follow the camera

The lines are in world space and the **numbers are not**. They are their own
scene, laid out in viewport points, and both facts follow from one requirement:
*zoom into a figure and the increments are still on screen*.

- **Pinned to the visible edge.** A number sits at the page's top or left edge
  while that edge is on screen, and at the screen's edge once the camera has
  gone past it. Zooming into the middle of a slide keeps the scale — which is
  exactly the moment "where on the page am I?" is hardest to answer. Off the
  page altogether and there is nothing to measure, so nothing is drawn.
- **The same size at any zoom.** In world space an 11pt number becomes 66pt at
  six times, which is a label the size of the thing it labels. In viewport
  points it reads the same however far in the camera has gone.
- **They subdivide too, and never past the lines.** Whole inches at rest, halves
  and then quarters as there is room — the same ladder the lines use, with 96 pt
  of viewport demanded between one number and the next so a row of them stays
  readable. A number always sits *on* a line rather than where a line would be
  if the grid were finer.
- **A still uses the home camera.** `render --grid` draws the slide without a
  camera at all (§59), so the numbers are asked for through the framing that
  picture was taken with, and land on the page's own edges. Passing the
  session's camera would pin them to an edge the picture does not have.

**This reverses a decision, and the reversal is the interesting part.** The
numbers were deliberately left at the page's edges, with a note saying that
following the camera would mean a layout pass per frame of a zoom (§68), for a
number `D` already reports. The cost was real. It was simply never weighed:
what gets laid out is at most a dozen short numbers, `Cached` keyed on the
camera means it happens only on frames where the camera actually moved, and
those frames are already doing far more work than this. Measured at **0.31 ms**
in `crates/stage/tests/grid_numbers.rs`, against a twelve-millisecond frame
(§30). And `D`'s camera centre was never the same question: it says where the
middle of the screen is, not what the edge of the figure under the pointer lines
up with.

### Labels that would land on each other

The overlay puts each label where it belongs — above its box, beside its arrow —
and two objects close together put two labels in the same place. A name printed
over another name is worse than either alone, and on a slide naming four things
in a column *every* `dx` label landed on the same spot.

`spread` nudges them apart, after layout, by translating the groups rather than
by laying out again with different offsets: a second layout pass costs as much
as the first (§68), and moving a group is a transform.

- **Downwards only.** A label belongs above the thing it names, so pushing one
  up would take it further from its subject; pushing sideways would break the
  left edge it shares with its box.
- **Topmost first**, so a label that moves is only ever compared against ones
  already settled and the sweep converges in one pass.
- **Repeatedly**, because stepping clear of one label can land on the next —
  bounded by how many are already settled, which is the most it can have to step
  past.

### Labels that would land on another object

`spread` settles labels against *each other*. A label can still land on
something else entirely, and one case does it reliably: an offset label sits at
the midpoint of its own leg, and a `dy` leg of two and a half inches has its
midpoint an inch and a quarter down — which on a slide with a heading is
straight through the heading. Neither could then be read, and the label was
nowhere near the object it belonged to.

So a `dy` label steps along its own leg to the first position clear of every
other object's box. The details that matter:

- **The other objects' boxes, not its own.** A label sitting on the thing it
  measures is attributable. One sitting on something else is the problem.
- **Each box plus the strip above it**, where that object's name goes. Without
  the strip an offset label lands exactly where a name wants, and `spread` moves
  the *name* instead.
- **Towards the object only, never back towards the anchor.** This was got wrong
  first. Stepping either way finds a clear position more often — and on a
  crowded slide it finds one for every label in the same narrow band, so they
  pile up, `spread` pushes them apart, and what it pushes is whichever it
  reaches last. That turned out to be the names, and a name that has moved off
  its own box says the wrong object is there. Stepping one way means a blocked
  leg usually finds nothing and falls back to its midpoint, which is where it
  was anyway. The `overlay_crowded` reference image is unchanged by the whole
  feature, which is the evidence.
- **The label's size is a guess** — about ninety points by twenty. The real
  width is not known until the label has been through layout, and the position
  has to be chosen before it goes in. A wrong guess picks a slightly worse
  position, not a wrong picture.

`dx` is not stepped. A horizontal leg is at most the width of the page and the
label is most of an inch, so there is nowhere along it to step to; what saves it
is that a `dx` leg runs along its anchor's edge, where a slide rarely puts
anything.

### Nudging

Dragging chooses a position with a hand. That is right for "somewhere over
there" and hopeless for "a tenth of an inch left", which is most of what moving
a thing on a slide actually is — and the reason people stop adjusting and settle
for nearly right.

While arranging, an arrow moves what is chosen by a twentieth of an inch, or a
hundredth with `shift`. The decisions in it:

- **The bare arrows, while something is chosen, and only then.** That is what an
  arrow does to a selection in every program that has one. It was `alt` with an
  arrow, on the argument that a presenter reaching for the next slide must
  never move a figure instead — which is still true and is now answered by the
  mode: nothing is chosen outside it, and it cannot be entered under
  `--present`. `alt` with an arrow still nudges. With nothing chosen an arrow
  is the way through the deck, as are space, `l`, `j` and Page Down whatever
  is chosen.
- **The same subject the overlay draws brightest**: what is chosen, or failing
  that whatever is under the pointer, or failing that whatever `Tab` last
  framed. What moves is what is lit up.
- **The same list a drag lands in**, so it is in the list of changes and `u`
  takes it back — a whole run of presses at once, because holding an arrow down
  is one act. A gesture that could not be undone or copied out would be a
  different feature wearing the same name.
- **A length in the deck's numbers, a direction on the page.** Inside a pane
  zoomed to twice, a press still changes the offset by a round hundredth.
- **Rounded to hundredths of an inch**, because the number is going to be typed:
  `.at(inches(1.05), inches(2.60))` is a line somebody would write and
  `1.0499999` is not.
- **It does not snap.** A drag does, because a hand cannot land on an edge and
  the guides are what make it possible. A nudge is the gesture for when snapping
  is exactly what you do not want, and if both jumped to the same edge there
  would be no way to say "a hair off it".
- **It says the offset on every press.** Aiming at a number with a key that
  showed nothing would mean counting presses.

Neither this nor `ctrl`-arrow panning is in the binding table, because their
effect is a *length* and a table of key-to-action cannot carry one without every
entry paying for it. They were therefore in no list at all until now: a binding
nobody can discover is a binding nobody has, so `F1` prints both, with their
step read from `Bindings` so it cannot drift.

### When, as well as where

The overlay only ever answered questions about the step showing *now*. "Which
step does this appear at?" was left to stepping through and watching, which is
the guess-and-look loop the rest of it replaces.

The object under the pointer now gets a line saying which steps it is shown,
dimmed or hidden in — `steps: hidden 1, shown 2-3` — summarised as runs, and
omitted entirely when there is nothing to say: one step, or the same appearance
throughout. Most objects on a slide with steps are never mentioned by one, and
printing "shown throughout" for each would bury the ones that change.

Words rather than a strip of little squares, which was the first shape it took.
A strip has to be drawn, so it lands outside the layout engine, misses `spread`,
and collides with the labels; and it needs glyphs or geometry to say "dim" that
a phrase gets for free.

### A label needs room to lay out in

Adding that line was what found the older bug beneath it. A placement lays its
content out in the space from its origin to the page edge, so a label put at its
subject's left edge has only what is to the right of it — and the source
expression, by some way the longest thing the overlay draws, **wrapped** for any
object placed past about a quarter of the way across.

Ninety slides of reference images never caught it, because that label is drawn
only for the object under the pointer and none of those tests has one. (Those
decks are gone — ADR-0017 — so the sentence is history; the point it makes about
what a reference image cannot see is not.)

A label's `dx` is now clamped so that at least its estimated width remains: it
slides left only as far as it has to. The estimate is eight and a half points a
character, which is sixteen-point Arial over the mixture of letters, digits and
punctuation these labels are made of. As with the label size in `along`, the
real width is not known until layout has run and the position has to be chosen
before it goes in — so the guess leans *high*, because over-estimating slides a
label further left than it needed to go and under-estimating brings the wrap
back.

### One subject at a time

Six named objects with six sets of arrows is a thicket. Pointing at one
**dims the others** — enough that they still read as the same objects and still
answer "where is everything", little enough that the one under the hand is
obviously the subject. They fade rather than go: the overlay is for the overview
as well as the detail, and hiding the rest would trade one for the other.

**`Tab` is the other way in.** Focus was the pointer's alone, so a presenter
driving from the keyboard got none of the detail — `Tab` flew the camera to a
thing and then said nothing more about it than about anything else. What `Tab`
framed is now the subject when nothing is under the pointer, and the two mean
the same thing to the overlay.

A correction, recorded because it was committed before it was checked: this was
described as fixing a defect, and there was no defect. `Scene::named` walks the
**node list**, not the name index, and has since the camera-targeting work — its
own comment says so. `Tab` was already in document order, and the finder always
was. What survives is a test that runs the cycle nine times over and asserts it
is identical, which is worth having whether or not anything was ever wrong; the
sort added to the finder on the same false premise has been taken out, because
it replaced document order with alphabetical order and the finder's whole
intent is to read the way the talk does.

**The resize handle is visible**, too: short thick ticks at the middle of the
right and bottom edges of the focused object, and only where the deck states a
size — which is exactly when dragging there would do something. A capability
nobody can see is one nobody uses, and marking every object's edges would put
ticks on things that cannot be resized.

Order matters: `distinguish` settles the colours first and `focus` fades
afterwards. Fading first would compare faded colours against bright ones and
hand out duplicates.

### Showing what it lined up with

Snapping was invisible. An object stopped moving where a guide was and nothing
said which one, so the number it landed on looked *arbitrary* rather than
chosen — which is the opposite of what the whole overlay is for.

A drag or a measurement now draws the lines it is snapped to, across the page,
each named: `ratio top`, `panel left`. Named because "aligned with something" is
half an answer.

- **They belong to the hand.** Cleared when a move or a measurement ends, since
  a line left across the page afterwards is one nobody can get rid of. The
  measurement itself stays — that is the answer; the guides were the aiming.
- **Across the whole page**, not just between the two objects: a line that
  stopped at both would leave the reader working out which pair it meant.
- **Dimmer than everything else.** A guide runs the full width of the page, and
  one as bright as the things it is aligning would be the loudest thing on the
  slide.

The first version was *invisible* — 0.6 pt at 47% white, which the scene
contained and the reference image did not show. Discreet has to stop short of
absent, and only looking at the picture catches that.

### Several at once

`y` copies the one thing under the pointer. Nudging one thing and rebuilding is
the small loop; nudging three and then rebuilding once is the loop people are
actually in, and copying them one at a time means going back to the window twice
more. **Shift-`Y`** copies every change:

```text
C:\talks\talk.rs:99:13   figure
    place(Top + Left).at(inches(4.40), inches(2.80))
    was .at(inches(1.00), inches(1.00))   dx +3.40  dy +1.80
C:\talks\talk.rs:103:13
    place(Top + Right).at(inches(-0.85), inches(2.30))
    was .dx(inches(-0.50))   dx -0.35  dy +2.30
```

A *report* rather than something to paste whole: each entry names a place in
the source and what it should now say, which is what somebody with the file
open in the other window needs. Pasting it into a deck would not compile, and
pretending otherwise would waste the reader's time finding that out.

It is the same list the window shows while arranging, with the places written
in full — path, line and column — so an editor makes each one a link. In the
order they were moved, which is the order they were thought about. The line is
the *placement's*, not a tag's: a tag sits nearer to what an author recognises,
and it is not where the number is. `arrange.md` has the rest, including what is
said when one line wrote several things.

### Coming back where you were

`--at 3.2` restored the slide and nothing else, so a rebuild in the middle of
nudging a figure came back with the bounds off and the camera on the whole
slide: every build cost a `B` and a re-zoom, which is the friction the reopen
exists to remove.

A deck now prints, on closing, the arguments that would open it there again:

```text
left at 3.2
resume: --at 3.2 --bounds --grid --camera 2.400,5.100,3.200
```

`watch` passes that line back **verbatim** and never parses it, so a new thing
worth restoring is added to `LeftAt::arguments` in the engine and works in the
watcher without a change. The same line is what a running deck answers `where?`
with, which is how a handover knows where to put the replacement — one format,
written once, read in one place.

- **A camera at home is left out**, so the common case is a line somebody can
  read — *at home*, not merely at zoom 1: a pan with no zoom used to be dropped,
  which lost the view across a reload. The line also carries `--software`,
  `--adapter` and `--present`, so a handover does not silently move the talk
  onto the other renderer or re-arm the authoring keys — and one `--pane` for
  each pane the presenter moved by hand, which was the last thing on the slide
  that a rebuild still threw away (§19b).
- **`Session::look_at` puts the camera there rather than easing to it.** The
  keys and `FocusOn` ease, because a camera that jumps during a talk is
  disorienting; a camera that eases into place while a window is *opening* is a
  wobble nobody asked for.
- **Order matters at startup.** The slide first, then the rest: entering a state
  sets the camera to that state's framing, and doing it the other way round
  would overwrite the camera being restored.

#### All of the overlays, not the first one anybody wanted back

The line above carried `--bounds` and nothing else, and the reason was history
rather than design: outlines were the first overlay somebody missed after a
rebuild, so a `bool` was threaded through `Options`, `Resume` and `LeftAt` for
that one. The grid, the developer overlay, the key list and the inspector were
each added later, and each was silently left out. Reported as "if the background
grid was on, this is not restored when rebuilding" — four of the five were not.

`stage_runtime::Overlays` is all of them in one place, and it sits in all
three structures at once: in `Options` as what to switch on, in `LeftAt` as what
was on, in `Resume` as what a command line asked for. A sixth overlay is a field
there, a line in `parse`, a line in `arguments` and a line in each of
`Session::overlays` and `Session::show` — and nothing at any call site. There
*is* a sixth now: arranging (`--arrange`, `arrange.md`), added exactly that way.

- **Restored through `act`, not by assignment.** Whatever a key does besides
  setting a flag still happens, so a restored overlay is exactly the one the
  key would have turned on.
- **`show` only ever switches on.** A fresh session has every overlay off and
  this runs once before the first frame; being able to switch things off would
  be a second way to write state that nothing needs.
- **`--present` overrules all of them.** `Overlays::unless_presenting` is a
  function rather than an `if` inside `run`, so the rule can be tested without a
  window and is stated once for all of them. Both can be on one command line: a
  reload loop passes the overlays back verbatim and somebody adds `--present`
  before walking to the podium. Presenting wins, because it removes every
  authoring key — an overlay that survived it would be stuck on in front of an
  audience with no way to take it down.
- **`watch` still never reads the line.** It passes the `resume:` text through
  unchanged, so none of this needed a change there.

## And from a shell

The same questions, where the answers can be piped.

    <deck> names [substring]   every named object: slide, name, source line, size
    <deck> inspect [n] [name]  one slide's scene, or one object in it
    <deck> render p w --bounds --grid
                               the annotated picture, written to a file
    <deck> adapters            the graphics cards a presentation could run on

When several objects report one line, `names` says so:

```text
note: 6 of them report lib.rs:324.
      Mark that helper `#[track_caller]` and each call reports its own line.
```

That is not a mistake — writing a helper is the point of a deck being a program
— but it is a limit of what this listing can tell you, with a one-word fix. A
tool that knows its own limits should say so rather than leave somebody
wondering why three things share a line.

`names` and `inspect` decode **nothing at all**. An image's size in the scene
comes from its header, read at compile time, not from its contents — so decoding
a hundred and thirty megabytes to print eleven lines was six seconds of pure
waste. `names` is 1.5 seconds now and `inspect` half a second, and a test
asserts the claim underneath: every node's bounds are identical whether or not
anything was loaded.

Getting there took two goes, and the second is the interesting one. Not calling
`finish_loading` halved it; the rest was the **prefetch**. An ordinary compile
decodes the first slide's figures synchronously and queues the rest, and
dropping the deck then waits for whatever is in flight — a decode cannot be
aborted part-way through, so the only way not to wait is not to start.
`Deck::compile_geometry` does not start.

`check` still loads, deliberately. A figure that probes cleanly and then fails
to decode is exactly what it exists to find, and it is the one verb whose job is
finding them.

`names` and ctrl-`F` answer the same question and are not the same tool. One is
"where is that thing?" while presenting; the other is "what does this deck
name?" while writing one — a question asked against a whole file, with `grep`.

The reference decks make the point about `#[track_caller]` on their own:

```text
slide  20  elements  lib.rs:324  9.03 x 0.78 in at (3.79, 3.78)
slide  20  pair      lib.rs:324  5.34 x 0.62 in at (3.79, 5.71)
slide  20  ratio     lib.rs:324  3.26 x 0.61 in at (3.79, 7.50)
```

Three objects, one line — because they come from one helper, and the helper is
not itself `#[track_caller]`. That is the attribute doing exactly what it says,
and `docs/writing-a-deck.md` tells an author how to have the call sites instead.

### `i` and `B` follow the pointer, and nothing else does

Both are about "the thing under the mouse", so both track the mouse. That
sounds like it needs no saying, and it did: `i` recomputed its report from the
live pointer on every frame and **no frame was ever asked for**, because
`Action::Pointer` marked the session dirty only while `B` was up. So the
inspector showed whatever had been under the mouse when it was switched on,
while the outlines tracked it — two tools answering the same question,
behaving differently. Reported as a usability complaint; it was a defect.

The redraw condition is `Session::follows_the_pointer`, and it is deliberately a
**list rather than `true`**:

```rust
pub fn follows_the_pointer(&self) -> bool {
    self.bounds || self.inspecting
}
```

A presentation is not an editor. A talk spends almost all of its life with the
mouse still and every overlay off, and redrawing on each mouse event would cost
a frame per event for nothing visible. The pointer is still *recorded* when
nothing is drawing it, so switching an overlay on knows where the mouse is
without waiting for it to move.

Anything new that reads the pointer belongs in that function, and
`overlay.rs::the_inspector_asks_for_a_redraw_when_the_pointer_moves` is what
says so — it asserts the redraw rather than the report, which is why the
existing inspector test passed throughout. The model was never wrong.

### Which card is drawing

The overlay says which *renderer* drew the frame, which turned out to be half
the question. A machine can have several graphics adapters, they are not
equally fast, and this project ran on the wrong one of four for the life of the
GPU backend without anything anywhere saying so (ADR-0016). So `D` says which
card as well:

```text
frames  60/s   worst 1.0 ms   d3d11
        on AMD Radeon RX 9070 XT (15.9 GiB)
        uploaded 302 of 4076 MiB, 41 sent, 0 evicted
```

That transcript is from **the AMD desktop**; on **the XPS 15** the same three
lines read `on NVIDIA GeForce RTX 4050 Laptop GPU (5.8 GiB)` with a 1480 MiB
budget. Three lines that are only useful together: the renderer, the hardware it
is on, and what that hardware is holding — the budget on the third line is a
quarter of the memory on the second, so a figure cache that suddenly stops
fitting has its explanation directly above it.

**And if the device is lost mid-talk**, the runtime falls back to the software
renderer and the first line says so, which is the only way a presenter finds out
that frames just got heavier for a reason that is not their deck.

The software renderer names no card: it draws on the processor and there is
nothing to choose between. It does say **that it is the one drawing**, and why —
asked for with `--software`, no adapter on this machine, a named `--adapter`
nothing matched, or a device that would not be made. That line exists because
Direct3D is now the default, so a talk can end up in software without anybody
typing a flag, and a renderer nobody chose and nobody announced is the failure
this whole section is about. Asked for, it reads as a choice and goes to stdout;
anything else goes to stderr and is repeated in the `D` overlay for the rest of
the session, because the terminal is behind the presentation.

    <deck> adapters

lists them from a shell, with the one a presentation would choose marked, and
`present` prints `presenting on <card>` once at startup. `--adapter N` or
`--adapter <part of a name>` picks another — and naming one that is not there is
an error that lists what the machine does have, rather than a substitution
nobody was told about.

## The audit: what `check` cannot call an error

`check` reports what went *wrong* — a figure that would not load, a substituted
font, an equation that would not parse. `audit::look` is the other half: a deck
where nothing went wrong and something is still not what the author meant, and
where the symptom on screen is an **absence** rather than a message.

Two so far, both silent on all three decks here:

- **Content placed entirely off the page.** No error, no missing asset, just a
  slide with less on it than the source says. The usual cause is an offset with
  the wrong sign, which is exactly what the bounds arrows make visible while
  presenting; this is the same fact, said before the talk. It names which edge,
  because "off the page" leaves an author checking four of them.
- **A name on nothing.** A name is how a step hides something, how the camera
  frames it and how a live program updates it (§17). A name on something with no
  area answers all three with nothing, and none of that reports anything.
- **A link the runtime will refuse.** ADR-0011 follows only `http`, `https` and
  `mailto`, because `ShellExecuteW` will run a `file:` URL or anything with a
  registered handler and a presentation is a document rather than a program
  launcher. That refusal is right and it is silent to the *author*: the deck
  compiles, the link is underlined, and the presenter clicks it during the talk
  and nothing happens. Asked of `browser::is_openable` rather than of a list
  written out again, so the audit and the runtime cannot disagree about what
  will open — which is the only way the check is worth having.

### Checking §15b's list

§15b says to reserve this project's own diagnostics for what types cannot catch:
*a missing font, an unreadable figure, an unknown maths symbol, a camera target
that names nothing*. Rather than assume, each was tried against the engine:

| | |
|---|---|
| a missing font | reported by `check` |
| an unreadable figure | `error: cannot load 'Figures/nope.png'` |
| an unknown maths symbol | `error: unknown symbol 'notasymbol'` |
| a camera target that names nothing | reported — `Change::name` includes `Look` |

All four were already there. The probe found the two that were not on the list
and were silent anyway: a refused link, and a tag around nothing. Both are here
now.

### In the window as well as in the shell

`D` ends its report with what the audit found about **the slide being looked
at**, marked `?` beside the deck's own diagnostics' `!`. Two at most and a count
after, like the diagnostics.

That is where it belongs as much as in `check`. The audit's whole subject is
mistakes whose symptom is an *absence*, and the situation somebody is in when
they turn the overlay on is: looking at a slide, wondering where the figure
went. `check` says the same things before the talk; this says them while you are
standing in front of the gap.

It costs a walk of one slide's nodes, which the overlay's cost test measures
along with everything else it checks each frame.

### The bar, and what it threw out

**Silent, and unambiguous.** A warning that fires on correct work is worse than
no warning, because it teaches people to ignore the ones that matter.

The first thing tried here failed that bar. "Content reaching past the page
edge" sounded obviously wrong, and found eight objects in the radiometric deck —
every one a triangle on the title slide, deliberately bleeding off the edges,
which is a design. Measuring before building is what caught it; the check that
survives is *entirely* off the page, because nothing that cannot be seen at all
can be what anybody meant.

Both halves are tested: that it fires on a wrong-signed offset, and that it says
nothing about a whole reference deck.

## Run against a real deck

The note above says further additions should come from *using* this rather than
from thinking about it, so: the whole radiometric deck rendered with
`--bounds --grid`, and read.

It holds up. On slide 22 — three tagged rows, a hidden object and a title —
`elements`, `pair` and `ratio` all report `lib.rs:324`, which is the
`#[track_caller]` case visible in the wild: one helper, three calls, one line.
`question (hidden)` is outlined dim and marked, showing where a thing a step has
not revealed is sitting. The four `dx`/`dy` labels all anchor at the page corner
and would have printed on top of each other; `spread` has them as four readable
rows.

Two things it confirmed rather than changed:

- **Arrows that coincide stay coincident.** Three objects with the same offset
  draw three identical arrows, and only one is visible. Nudging them apart the
  way labels are nudged would make an arrow point somewhere it does not: a label
  is annotation and may move, geometry may not. Focus is the answer — pointing
  at one dims the other two, and its arrow is the only bright one.
- **A label far from its subject is correct.** All four objects on that slide
  anchor at the page's top-left, so all four arrows start there. That is what
  the deck says, and colour is what ties a label to its box.

### Every key says when it cannot help

A key that draws nothing and says nothing is indistinguishable from a broken
one. Each of these was silent until somebody ran into it:

| | |
|---|---|
| `i` with the pointer over the background | *"nothing under the pointer — move it over something placed"* |
| ctrl-`F` on a deck that names nothing | *"this deck names nothing at all, so there is nothing to find"* |
| `y` with nothing to copy | *"point at a named object, or right-drag to measure"* |
| `u` with nothing to take back | *"nothing to undo"* |
| shift-`U` with nothing moved | *"nothing has been moved"* |
| a press or a nudge with the slide not being arranged | *"nothing moves until the slide is being arranged -- ctrl-e"* |
| a click, arranging, on something no `place` put there | *"that is laid out in flow -- only what a `place` put somewhere can be moved"* |
| a key bound to nothing | `q  --` in the input log |

The pattern each follows: say what *is* there as well as what is not. "Nothing
under the pointer" would leave a reader stuck; "move it over something placed"
tells them what does work.

And only where the key really did nothing. `B` used to be on this list, saying
"this slide names nothing" on a slide without tags; the next section says why
it no longer is.

The ctrl-`F` one is worth its own note. Answering each search on such a deck
with "nothing is called that" is true every time and misses the fact worth
knowing, which is that there are no names *at all*.

### The deck that names nothing

The **ergodic** deck is forty-four slides and tags not a single thing. That is
an ordinary way to write a talk — a name is for a step, a camera target or a
live update, and a deck that does none of those needs none — and it is worth
knowing because it is half the reference material.

It is also the case the overlay was worst at. Pressing `B` on it drew nothing
and said nothing, which is indistinguishable from a broken key. For a while it
said so, on every press on a slide with no tags: *"this slide names nothing —
point at anything placed to see it"*.

**Removed, 2026-10-23,** at the presenter's request. On a talk that names only
what its steps, panes and links need — the radon talk names things on seven of
its twenty-seven slides — it came up on most presses, and it read as a warning
about the slide rather than a note about the key: "names" is this project's
word for `tag`, not a reader's. The sentence helped once, on a first press, and
cost every press after; whoever uses `B` knows to point, and pointing at
anything placed still outlines it.

Running the annotated render over it found three things, all of which only
appear on a deck like this:

- **`render --bounds` produced nothing at all.** A still has no pointer, so the
  window's rule — named objects plus whatever is under the hand — leaves nothing
  to draw. A picture written to a file is for studying and can be zoomed into,
  so it now gets **every** placement: `outline::everything`. The same slide that
  showed nothing now shows its title, its body block and its page number, each
  with its offsets and the line that wrote it.
- **`spread` pushed labels off the bottom of the page.** It only pushes
  downwards, so a label already at the bottom — a page number's, most often —
  went over the edge on the first push. It stops at a floor now: an overlapping
  label is hard to read, and one that is not there says nothing at all.
- **Labels near the right edge wrapped.** A placement lays its content out in
  the space from its origin to the page edge, so a label starting an inch from
  the right had an inch to fit in, and `dy -0.30 in` came out as three lines
  with the last half off the page. A cramped label is anchored to the *right*
  now, which gives it the whole page to lay out in and puts it where the object
  it labels already is.

One thing the radiometric pass changed. `names` reported a figure at
`(2.20, -0.00)` — its top
edge lands a millionth of an inch above the page. `-0.00` is not a number
anybody would write, and a reader who notices it wonders what it means rather
than reading past it. `outline::shown` rounds to hundredths and normalises
negative zero, and every number this tooling shows a person now goes through it,
so two places cannot disagree about the precision either.

### And then measured, over all of it

Each of those was found by looking at a picture, and looking does not scale to
ninety slides. `crates/stage/tests/overlay_on_real_decks.rs` builds the overlay
for every slide of every deck in the repository and asserts the things below.
**The numbers in this subsection — ninety slides, 857 labels, seventy-seven
overlapping pairs — are from the two reference decks and are history** (ADR-0017);
the test now runs against `examples/demo` and `examples/stress`, and what it
asserts is unchanged:

- no label reaches past the page edge, on any side;
- no label is taller than one line, which is how a wrapped one is recognised
  without the test having to know what any label says;
- no two labels overlap, because a plate is opaque and an overlap does not merely
  look untidy — the text underneath is *gone*.

It found a third case on the first slide it looked at: the radiometric title
slide's triangles deliberately bleed past the *left* edge, and a label put at
its subject's left edge went with it. The clamp handled the top and the right
and not that one.

And measuring the overlaps found **seventy-seven pairs** across the two decks,
which no amount of looking at individual slides had suggested. They turned out
to be one case repeated: `spread` sweeps downwards and stops at the page's
bottom, so a cluster sitting *on* the floor can never resolve — and on nearly
every slide of both decks the page number's `dx` and `dy` labels sat there an
eighth of an inch apart. A second sweep, bottom-up and pushing *up*, settles
exactly that cluster and nothing else, because a label with room below it was
already moved by the first. Seventy-seven to zero.

Two guesses preceded that fix and neither helped, which is the argument for
printing the offending pairs instead of reasoning about them: the first blamed
the floor clamp on the label's own position, the second tried an upward nudge
inside the downward sweep. The overlaps were unchanged both times. Printing
what actually overlapped named the case in one run.

Both decks matter here. Radiometric names eleven things across forty-two slides
and exercises the named path; ergodic names nothing across forty-four, so on it
the overlay is *entirely* the per-placement path — which is why every bug in
this section was found there.

### When the arrows are not drawn, and why

Measuring every placement in both decks — does anchor + offset land on the box?
— gave a median gap under two points and a handful of outliers up to **seven
inches**. Two of those were real defects in the pairing:

- One `place` holding a block of **three named rows**. A row's position is that
  offset plus however much flow is above it, so no single offset describes it,
  and the arrow ran five inches past its box.
- One tag around a **group of placements** — the pie chart's labels — where the
  tag adopted the first of them and claimed the whole group had been put where
  that one label was.

Both are refused now, structurally: a named object claims a placement only if
that placement's own extent *is* the object, and only if it is the sole name
beneath it. The object keeps its box, its name and its line, and has no arrows.
No arrow is better than an arrow that lies.

**The remaining gaps are not defects, and are not asserted against.** Content
centred inside its own fitted width has ink to the left of the origin the offset
lands on — half an inch, on this material. And a `place` whose body is *entirely
nested placements* measures as nothing, so it anchors at the page's centre while
its ink spans the slide; the radiometric pie labels are exactly that, and the
arrow is a true statement about what the author wrote. A bound on those would be
asserting something false.

Three attempts at a corpus test for this failed before that was clear — the last
of them flagged `plain` and `bordered` on slide 5, which are two different
figures stacked exactly and legitimately share an anchor. The rule is tested on
a scene built to have the shape instead, which states it exactly and cannot
drift into asserting a coincidence.

## What the reference images have caught

Not hypothetical. In the order they happened:

- Two objects nearly the same colour, because a hash into eight collides more
  often than not among five.
- A hidden object not marked as hidden — which turned out to be the *test* not
  running the step's fade out, since a step's change is animated and is not
  finished when the key is pressed.
- The scene report **right-aligned**, because a placement's own alignment
  becomes the alignment inside it. Right for a title under `place(top +
  center)`, unreadable for a column of `name  value`.
- An inspector golden that passed while showing nothing, because the point it
  pointed at was a hair outside the object. The point is computed from the
  survey now, and the test asserts a report exists before comparing the image.

Each is a failure that every structural test in this repository would have
missed, and that a person looking at the picture caught in seconds.

## `--present`, and why the overlay needs an off switch

Everything above exists for the person *writing* a deck. In front of an audience
every one of it is a hazard, and a hazard of one particular kind: **a presenter
who triggers one by accident cannot undo it while a room watches.** A stray `b`
outlines and labels every named object; a stray shift-`B` rules the slide in
inches; a stray `G` jumps to the last slide and `gg` to the first;
and a figure moved by hand stays moved. None of that is something to debug
while standing up.

`--present` removes them. `Action::is_authoring` is the single place that
decides which side an action is on, and `Input::present_only` applies it in the
two places that have to agree:

- **the bindings**, so the key does nothing *and* the help overlay stops
  offering it — that list is built by walking the bindings, so it follows for
  free and cannot fall out of step. The few lines of it that are *not* built
  that way — the gestures no table holds — did fall out of step: `F1` in front
  of an audience went on listing the alt-arrow nudge and the two authoring
  drags. `Bindings::is_presenting_only` is what `debug::keys` now asks before
  writing them;
- **the actions**, because a grab, a measurement and a click each arrive from
  the pointer without consulting a binding, and dragging a figure off its mark
  is the worst thing this runtime can do to somebody mid-talk.

Moving a figure has a second door in front of it as well, since ADR-0023: it
happens only while the slide is being *arranged*, which is a mode with a key of
its own that `--present` removes with the rest. `Input::set_arranging` refuses
to be told the mode is on while presenting, so even something that put a session
into it could not make the left button take hold of anything; and a `resume:`
line that carries moves has them left where the deck put them.

Navigating, the camera, links, video, fullscreen, help and quit all stay. A talk
is not made safer by being unable to zoom into a figure — that is what the
camera is for (§18) — and help stays for the reason it was added: a presenter
who does not know the reset key cannot use it.

### Two decisions worth keeping

**It is one call, not two.** `present_only` was briefly `keep_presenting_only`
plus `set_presenting`, and a test proved that was wrong: deleting one of the two
calls from `run` left the whole suite green, because every test made both calls
itself. Collapsing them means the wiring cannot be half done.

**There is no way back.** No `set_presenting(false)`, and removed bindings are
gone for the life of the window. A key that restored the authoring keys would be
a key that could be hit by accident, and then so could all the others. Leaving
present mode means closing the window and reopening it without the flag.

`--bounds` and `--present` can both appear on one command line, because
`watch-deck.sh` passes the first back verbatim and somebody adds the second
before walking to the podium. `--present` wins: an overlay that could only be
dismissed with a key that no longer exists would be a trap.
