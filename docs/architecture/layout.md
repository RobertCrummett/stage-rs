# Layout

The `stage-layout` crate: turning content into positioned scene nodes.

Required by AGENTS.md §69. Governed by §33 (a deliberately small layout
system), §16 (the scene graph is the central object) and §64 (layout is not
rendering).

## Where it sits

`stage-text` shapes runs and `stage-math` lays out equations. Neither knows what
a scene is, and §64 requires that: a layout object must be able to exist without
a GPU, so an equation can be measured in a test or exported to PDF without one.

This crate is the layer that takes their coordinates and produces the retained
nodes. It is the only one that depends on `stage-scene` *and* the content
engines, which is why lowering lives here rather than in `stage-math` — pushing
a scene dependency into the maths engine would cost §64's guarantee for no gain.

```
stage-text  ---.
                >--- stage-layout ---> stage-scene
stage-math  ---'
```

## The frame

A `Frame` is the box content is laid out inside: an origin, a size, a horizontal
alignment, and an `align_width`.

The last two are not the same thing, and conflating them breaks one or the
other:

- Text **wraps** against `size.width`, which for a placed block is whatever
  space is left from its origin to the page edge.
- Text **aligns** within `align_width`, the width of the thing containing it.

A placement is a shrink-to-fit box: it is laid out in the space available and
aligns within the width it turned out to be. That is what centres a short line
under a long one inside `place(top + left)`, and it is the only reading of
`align(center)` that means anything when the block has no width of its own.

Laying a shrink-to-fit box's body out in its own *measured* width would make the
two agree, and was tried. The re-wrap is unstable: a line measured as exactly
the widest can end a hair over it and lose its last word.

## The line

A line is one scene group, whatever it holds — words, a box, an image, an
equation. It has to be, because alignment shifts the finished line once its
width is known, and anything drawn outside the group stays where it was.

A line records the alignment the *first* content on it asked for. By the time
the line is closed the style that asked is out of scope, and the caller that
closes it is the container, which knows only its own default. First content
wins: a coloured phrase in the middle of a sentence must not be able to re-align
the sentence around it.

**A line born from a wrap claims the alignment of the run that wrapped it.**
That was missing, and the symptom was very specific: in a left-aligned paragraph
inside a right-placed box, every line was left-aligned except the *last*, which
flew off to the right on its own. A wrap starts a fresh line, a fresh line has
claimed nothing, and the only line nothing wraps after is closed by the
container — which supplies its own alignment, the placement's. Every earlier
line had been closed by the next wrap, which passes the run's alignment as the
fallback, so they were right by accident of when they were closed.

Nothing about the block is wrong when this happens: it is the right width, in
the right place, and only one line inside it moves. It was found by looking at a
rendered slide of `examples/09-plots.rs`, and `crates/layout/tests/alignment.rs` now
asserts that every inked band of a wrapped paragraph starts at the same column.

It also records the widest any line of the block has been, measured **by the
pen** rather than by where the ink stopped. Those differ by a glyph's side
bearing, which is invisible until something is aligned against it — a
right-aligned page number measured by its ink lands a bearing's width left of
where it belongs.

## Lists

A list is a group, one marker and one body frame per item. The body starts half
an em after the *widest* marker, so `10.` and `1.` line up and a wrapped line
sits under the first word rather than under the bullet.

**Items are separated the way lines are.** They used to be separated by nothing:
the advance from one item to the next was the line box alone, while the lines
*inside* a wrapped item were a leading apart. A list was therefore more tightly
set between its items than within them, which is the wrong way round and reads
as a collision as soon as an item wraps. A stated paragraph spacing wins over
the leading, because a list item is a block and that is what `spacing` means.

## The vertical model

Three quantities, and they are different settings with different names (§5.3).

**The line box** is the baseline to the **capitals**: `OS/2`'s `sCapHeight`, or
the outline of `H`, or seven tenths of an em where the font says neither. That
is what a reader sees of a line of Latin copy. Measured by the *size* instead,
the box includes the room a font leaves below the baseline whether or not the
line has a descender in it; measured by the *ascender*, it also includes the
room reserved for accents on lines that have none. Both make leading mean
something a reader cannot point at, and both put every block a sixth of its size
too far down the page — a fifth of an inch at the sizes a slide is set in.

**Leading** is the gap between one line's baseline and the next line's capitals,
*within* a paragraph. **0.65 em** by default (`DEFAULT_LEADING`), which clears a
descender — about a fifth of an em in the faces the reference decks used — with
enough room left that the lines read as separate. This said "two thirds of an
em", which is what it was before it was tuned and is close enough to be
believed and wrong enough to send somebody looking for the difference.

**Paragraph spacing** is the gap between two paragraphs, and it replaces the
leading rather than adding to it. A caption with tight lines and loose
paragraphs is a thing the decks routinely ask for, and it cannot be said with
one number.

A **vertical space** — `v(0.5in)`, `v(-1in)` — is a *correction* to the gap
between two blocks, not the whole of it. That is why a deck can write `v(-1in)`
and mean "an inch tighter than usual", and why, when the usual gap happens to be
an inch, two stacked figures end up flush. A space with nothing before it on the
line is plain space and gets no block gap added.

## Inline items

An image, a box, a plot or a video sits with its **top** on the line. A panel or
a picture in a sentence is what the decks put there, and that is where they want
it.

**Words of different sizes, or in different fonts, share a baseline.** They used
to share a top, so a word set larger in a sentence dropped below it. The line
keeps the baseline its first words set, and a run with taller capitals raises
the line the way a tall equation does (below). A large word makes its own line
taller and no other: the lines after it are as far apart as their own size asks.

Inline *mathematics* is another exception: it hangs from the text's baseline, so a
`gamma` in a sentence sits in the sentence rather than floating above it.

**A line grows upward by moving its own baseline down.** An expression taller
than a capital — `sigma^2` is one, because the superscript rises above the cap —
needs to reach above the line to share its baseline, and a line genuinely cannot
grow upwards once the line above it has been placed. That was read as "so it
hangs from the top like everything else", and hanging it from the top drops its
baseline below the sentence: a sigma sitting under the words it belongs to,
which is what a reader sees first and what the first person to look at a slide
of it reported.

The shift is unclamped now. `Line::rise` records how far anything reaches above
the line's nominal top, the whole line is translated down by that much when it
is placed, and the next line starts below it. Nothing inside the line moves
relative to anything else — the words and the equation keep the baseline they
share — and the block is taller by exactly the overshoot, which is what a taller
line *means*. `crates/layout/tests/inline_math.rs` measures it in ink.

`align(Horizon)` sits everything on the line on a shared centre instead, which
is what a colour swatch beside a caption wants, and `align(Bottom)` drops them
to a shared foot. That needs the line's final height, which is not known while
it is being built, so each item gets a group of its own and is shifted when the
line closes; the text moves with the line's own group, and each item moves by
the difference between its offset and the text's.

The two axes are independent, as they are for a placement: `align(Center)` sets
one, `align(Horizon)` the other, `align(Left + Horizon)` both.

**Displayed mathematics is the same kind of item, and does not break the line.**
`display_math` chooses the *style* — limits above and below a sum, fractions at
full size — and nothing about where the equation goes: it sits at the pen with
its top on the line, like a figure. Its documentation said "on its own line" for
a long time and layout never did that. The documentation is what changed.
Breaking the line would move every slide that sets a label beside a displayed
equation, which `examples/07-maths.rs` does on purpose; a deck that wants the
equation alone puts a `linebreak()` either side of it, or places it.

### A wrapper on a line aligns within itself

A tag, a link, a fade, a rotation and a live value that hold *words* are inline
items too: laid out as a block at the pen, each closing a line of its own inside
itself. That inner line was aligned within the width of the **block the wrapper
was part of**, and then the line the wrapper sat on was aligned again. In a
centred sentence the wrapped words were pushed half the rest of the sentence
further right; flush right they went the whole of it, off the edge —

    place(Top + Center).body(text("Misfit: ") + tag("value", text("0.31")))

— drew the value half a label's width clear of its label. A style scope had the
same fault once and was fixed by making it transparent; a wrapper cannot be
transparent, because it needs a group to carry the name, the link or the
opacity.

So an inline item's own lines align within **the item's own width**
(`Frame::align_width`, set in `Renderer::inline`). In the middle of a sentence
that is no shift at all. A wrapper holding several lines — a tagged title —
still centres its short line under its long one, and where the wrapper is all
there is in its block the two widths are the same number, so nothing that was
right moved. A list is the exception and keeps the width it was given: its items
are frames of the list's own making. A pane, which states its own width, aligns
within that. `crates/layout/tests/flow.rs` holds each case.

## A block is as tall as its lines, not as tall as its letters

A `place(Bottom + Right)` has to know how tall its contents are before it can
anchor them, and that measurement used to be the **ink**: the bounding box of
everything the measuring pass drew.

Ink is the wrong answer for text, because ink is a property of the particular
letters. A `3` has a round top and bottom that overshoot the capitals and the
baseline by a fraction of a point; a `1` is flat at both. So a page number set
from a counter sat 0.4 pt higher on pages 3, 5, 6, 8 and 9 than on pages 1, 2, 4
and 7 — in every deck, always, invisibly.

Nobody would ever have seen it. The exact-match golden harness saw it the first
time a run of slides was merged into one slide with states (§50): merging changes
which page number each state shows, 21 of the radiometric deck's 45 states were
renumbered, and every one of them moved by the same 0.331 pt. The conversion was
blamed and reverted. The conversion was innocent.

So `measure_content` now takes a text run's box to be **its line**, which the
flow already tracks, and lets ink extend the block only for things whose ink
*is* their box — an image, a rule, a rotated figure, a nested `place`. The line
runs from the top of the capitals to the baseline, with no depth below it, which
is the model the rest of this document describes and is what the source decks
were set against.

That was checked against the source rather than assumed. Rasterising the
original title slide and comparing both versions against it:

| | before | after |
|---|---|---|
| radiometric title, whole slide | 36.37 | **31.06** |
| — its title box | 56.34 | **40.65** |
| — its author box | 38.61 | **34.57** |
| ergodic title, whole slide | 51.69 | **47.71** |

Mean absolute difference in luminance levels, out of 255. It is closer
everywhere it changed, which is the only evidence that settles it: a committed
reference image only says what this engine did last time.

A first attempt gave the line a **depth** as well — baseline to the font's
descender — on the reasoning that a box drawn around text must contain the
descenders. It made every measurement worse against the source (the subtitle
block went from 25.5 to 40.7), because the decks were written against a model
whose bottom edge is the baseline. A box in these decks really does sit with its
bottom edge on the last baseline, and the original really does let the logo box
run off the bottom of the title slide.

## A tag does not move what it names

A tag is metadata (§16, §17): it says what an object *is* so that a step, the
camera or a live update can address it. Wrapping content in one has to leave the
geometry alone, and for a while it did not.

Everything in a paragraph that is not text goes through `inline`, which measures
the item and draws it at the pen. That is right for a figure or a box, which
occupy room on the line. It is wrong for a wrapper around an absolutely placed
item, because a placement is out of flow: measured, it reported the size of what
it contained, and drawn at the pen it resolved its anchor against a frame
starting where the pen happened to be. So `tag(name, place(...))` landed
somewhere other than its anchor, and a *second* one landed the height of the
first below it -- off the bottom of a nine-inch page, with no diagnostic,
because nothing about it was invalid.

`out_of_flow` is the rule that fixes it: content whose items are all placements,
or wrappers around placements, takes up no room on a line, so a tag or a fade
around it is routed to the frame exactly as a bare `place` is. It is
deliberately conservative — anything it does not recognise counts as taking up
room, so a new kind of item keeps the behaviour it had.

The symptom that led here is worth remembering, because it looks like a
different bug entirely: a step that swapped one figure for another showed
*nothing*. Both figures were tagged, one was hidden and the other shown, and the
shown one was off the page.

## Images

An image with a stated width or height takes it, preserving the aspect ratio.
An image with neither takes its **own** size, from the resolution the file
records: PNG's `pHYs`, JPEG's JFIF density. A file that says what resolution it
was made at is asking to be drawn at it, and one that does not gets a point to
the pixel, which is the only other reading available and is what a screenshot
means. Reading a 3104-pixel histogram exported at 600 dpi as points makes it
forty-three inches wide.

## Mathematics: `math::lower`

Walks a `MathBox` and emits shapes. Glyph boxes become filled paths, `Rule`
boxes become filled rectangles (fraction bars, radical overbars), and rows are
flattened.

The traversal is **iterative**, like every other traversal in the project: a
deeply nested formula must not overflow the stack mid-presentation (§34). A
1500-deep fraction is tested.

`origin` is where the equation's **baseline origin** goes, not its top-left.
Everything a `MathBox` reports is relative to its baseline, and converting once
here rather than at each leaf is what §32 asks for.

## Named groups, and why they are not universal

§17 wants stable identity; §19 wants `camera.zoom_to(<residual>)` to frame *one
term* rather than the whole line. `MathNode::Tagged` carries an author's name
through layout, and lowering turns it into a scene group the camera, an
animation or a live update can find by name.

Three properties this must have, all tested:

- **A name never changes the geometry.** Tagging a term must not move it, or an
  author would stop tagging things.
- **Names nest.** A name inside a named term is a *descendant* group, so moving
  the outer term carries the inner one with it.
- **Untagged subformulae get no group.** Wrapping every box would triple the
  node count for nodes nothing can address, and §12 wants draw order to stay
  obvious.

`bounds_of` answers the camera's question before a scene exists, which is also
what makes the property testable: a rectangle around one term, in the
equation's own coordinates. `names` lists what an equation offers, so a
diagnostic can say *which* names are available when the requested one is not.

Verify with `cargo run -p stage-render --example equation_targets`, which
outlines each named term of a misfit functional in its own colour. A bounds
error would be invisible in the equation itself, which is precisely why it is
drawn.

## What nesting costs, and where it stops

Two properties that are not about where anything is drawn, and that both had to
be measured before they were believed.

**Measuring means laying out.** `measure_content` lays content into a throwaway
scene and takes its extent, deliberately: there is no second implementation to
drift out of step with the first. The price is that anything measured *and*
drawn is laid out twice, and a container holding a container pays it twice over.
`Item::Box` escaped that by being drawn first and reporting the size it took;
nothing else could, because the size of a placement, a list, a tag or a fade is
whatever its contents came to. Measured: 22 nested `tag(..)` took **13.9 s** and
eight nested lists around a 400-shape leaf took **43.3 s**, each rising by a
factor of four per level.

Both measuring entry points are now **memoised** for the life of a slide, keyed
on the address of the item or content, the space it was measured in and the
alignment — with the style stored beside the answer and compared, so a style that
differs recomputes rather than answering wrongly. The same two decks are 0.3 ms
and 7.4 ms. A cache hit returns exactly what the miss computed, so unlike drawing
first it cannot move a single mark; every reference image was unchanged.

Keying on an address is sound because the document is borrowed for the whole of
a render and never mutated. The one thing that could have broken it was `run`
copying each slide's items into a fresh `Content` before laying them out — a
freed copy's address can come back as a different item's — and it no longer
copies; it lays each slide out from a *slice* of the document. The cache is
cleared per slide regardless, both for that and because `counter("page")` reads
a different number on each.

**Layout stops at 256 levels.** `flowing` is the single place every descent
passes through, so it is where the depth is counted; past the cap it emits one
warning and stops descending. Without it a chain of plain boxes overflowed a two
megabyte stack — a presenter's, not a test's — somewhere between 500 and 1000
levels, and a stack overflow is not a panic: the process is killed, so there is
no diagnostic, no slide and no talk. The same reasoning, and a cap of the same
size, is in the maths engine; the SVG parser caps at 64. `crates/layout/tests/
nesting.rs` asserts both halves on a deliberately small stack.

**The main thread is given the stack that cap needs.** Windows gives an
executable one megabyte, and a deck of nested boxes was killed at about two
hundred of them, long before 256. `stage` links a deck with eight
(`/STACK:8388608` in `crates/stage/src/toolchain.rs`, and in `.cargo/config.toml`
for decks cargo builds), which is what macOS gives already.

## What layout refuses to draw quietly

§34's rule applied to every number an author can get wrong, in the one place
each is resolved:

- a box's width, height or inset **negative**, and an inset **wider than half
  the box** — which is counted at both edges, so it otherwise leaves the
  contents a frame with its right edge left of its left one;
- a figure's, a video's or a pane's resolved width or height negative or
  non-finite (`Renderer::usable`), checked *before* the file is looked for, so
  that a missing figure does not hide a wrong width;
- the **page's** own width, height and margin, because everything downstream
  divides by them — the driver's `scale = width / page_width` most visibly;
- a **text size** that is zero, negative or a NaN, said once per document and
  floored at a point;
- a blend told to **open on a layer it does not have** — a misspelling, which
  used to be resolved in the builder to "the first layer" and never reached
  anywhere that could say so;
- a **placement's offset, a rotation, an opacity or a point of a shape** that is
  a NaN or infinite. The content is drawn as if that number had not been given.
  It used to vanish, with `check` calling the slide clean;
- a **counter name** nothing keeps, which used to draw a bare `?` and say
  nothing. There is no evaluation step between `counter("pgae")` and layout —
  a deck is a Rust program (§15b) — so this is the first and only place that
  could notice.

Every one of them clamps and carries on. `crates/layout/tests/box_sizes.rs` and
`counters.rs` hold the cases, including the "and the ordinary thing is silent"
half, which is the half that stops a diagnostic becoming noise.

## An em is the size in force, everywhere a length is taken

`em(..)` goes wherever a relative length does, and every site that resolves one
resolves it against the text size in force where it was written
(`Renderer::em`). Several did not: a placement's offset, a box's width and
height, a figure's, a video's and a pane's were all resolved with
`Relative::resolve`, which has no size to offer and drops the em part. So
`boxed().width(em(20.0))` was a box of no width — every word on a line of its
own — and `place(..).at(em(2.0), em(1.0))` moved nothing, both in silence. That
is the mistake `stage_deck::units` says the types were arranged to prevent, one
layer down from where they could prevent it. Nothing in layout calls
`Relative::resolve` now.

## What is written into a run of words

**A newline is a line break**, the same one `linebreak()` writes. A string that
runs over two lines of a deck's source holds one, and it is whitespace no font
draws: it advanced by nothing, is rightly exempt from the missing-character
report, and set the last word of one line hard against the first of the next.
The whitespace that begins the continued line is the source's indentation and is
dropped, as a space at the start of a line already was. A newline at the very
*end* is nothing — a program that writes its value with `println!` ends it with
one, and a live region must not grow a line for that. **A tab is a space.**
`lines_of` in `document.rs` is the whole of it.

**An underlined run is ruled once for each line it is on** (`Renderer::words`).
The rule used to be drawn once, after the run, and only if the run had ended on
the line it began on — so a run that wrapped was not underlined at all, and
neither was a single word that did not fit after the words before it and moved
to the next line whole.

## Two places a measurement is taken twice

A block is measured and then laid out, and the two have to agree.

**Against the right edge.** A placed block is laid out in the room left from its
origin to the far edge, which for `place(Top + Right)` with no offset is its own
width arrived at as `width - (width - w)`. That is `w` rounded to the page's
precision, and it is often a hair under: three words at two hundred sizes
wrapped their last word at 56 of them on a sixteen-inch page. Room that falls
short of the measurement by less than a millionth of a point is the
measurement.

**A rotation's centre.** `rotate` turns content about its own middle, found as
half of what the content measures. That is its middle only if it starts at the
corner it is laid out from, and a *placed* body does not: it was turned about a
point in the empty space before it. Such a body is laid out first and asked
where it landed. A rotated placement is also out of flow, like a tagged or a
linked one, so a second does not start where the first one's width left the pen.

## How it is checked

`crates/layout/tests/` renders short slides and measures the ink, because
"centred" and "a line apart" are claims about where the marks are and nothing
weaker will catch a container quietly overriding an author. `alignment.rs`
measures inked columns; `spacing.rs` measures the rows between bands of ink.

**History, and the most valuable check this engine ever had.** Above that, both
reference decks were rendered and compared against `pdftoppm` of the original
PDFs. That comparison is what found the line model, the paragraph spacing, the
image resolution and the rotation centre — none of which a structural test would
have noticed, because every one of them produced a perfectly self-consistent
wrong answer.

It does not run any more: the decks and the PDFs they were compared against were
removed with ADR-0017, and nothing has replaced the *external* reference. What
remains is `examples/demo`'s eight golden states, which catch a change against
this engine's own earlier output rather than against somebody else's typesetter.
That is a real loss and is recorded here rather than quietly dropped.

## Not yet built

- Line breaking better than "words advance until they would pass the right
  edge". §33 is explicit that a full typesetting line-breaker is not a Version 1
  requirement, and the decks place text in boxes and decide where lines end.
- Hyphenation, floats, columns, and anything else a document engine needs and a
  slide does not.
