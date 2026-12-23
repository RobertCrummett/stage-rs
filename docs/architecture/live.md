# Live data

Letting an external computation change a slide while it is on screen.

Covers `stage-live` (the protocol and the process), the live region in
`stage-doc`/`stage-layout`, and plotting. AGENTS.md §23, §24, §25, §52, §53, §54;
ADR-0010.

---

## The shape of it

```text
    deck declares:  live("residual", plot()...)
                              │
                              ▼
    layout records a Slot: name, node, frame, style, template
                              │
    solver.py  ──frames──►  Child  ──►  Session  ──►  Compiled::set_live
                                                          │
                                                          ▼
                                              one subtree, laid out again
```

Nothing in `stage-live` knows what a scene is. What arrives is a **name** and a
**value**; what a name means is the runtime's business, which is §29's line and
the reason the protocol can be tested without a renderer and the renderer
without a subprocess.

## Declared, not discovered

A deck writes down which regions are live. That buys two things:

- **A client is sent the inventory** when it connects, so a name the deck does
  not have is a diagnostic rather than values disappearing for a whole talk. A
  *restarted* client is sent it again: a replacement is a new process, and one
  that waits to be told the names waits for ever otherwise.
- **Layout knows in advance** which subtrees must be rebuildable, and records
  what it takes to rebuild them.

## §24: which updates cost what

The distinction the whole design rests on, and it is made in **one place**:
`Compiled::set_live`, in the runtime.

| Value | What happens | Cost |
|---|---|---|
| Image | pixels replaced in the texture; nothing measured, nothing laid out | 1.2 ms for 256×256, nearly all of it mip building |
| Series | goes into the deck's placeholder; **the region's subtree is laid out again** | with the ticks |
| Text, scalar | goes into the deck's placeholder; **the region's subtree is laid out again** | ~30 µs |

**A relayout is followed by the state showing.** Laying a region out again
builds new nodes under it, and a new node is as layout makes one: shown, opaque,
unmoved. A step holding something *inside* the region hidden until its reveal
therefore lost it to the first value a solver sent. `Compiled::re_resolve`
records which step-addressed nodes it found again, and `Session::update_live`
(which is what a program's update goes through) writes the showing state's
values onto them at once, without easing; a value put into the deck directly is
caught up with on the next `tick`.

**A large picture is made ready on another thread.** Premultiplying one and
making its smaller levels is 4 ms at 512 pixels square, 100 at 4096 and a second
at 4095, whose halves are not whole. So from a running program, anything over
256 × 256 goes to a worker (`stage_runtime::pictures`) and the slide shows the
picture before it until `Compiled::pump` finds it done. One waits per figure and
a newer one replaces it, so a fast solver never builds a queue; the one being
made is always finished, so it never starves the slide either; and a small
picture put in meanwhile cancels an older large one. `Compiled::set_live` itself
still does everything before it returns.

**A figure a program has drawn is no longer its file.** The file is the
placeholder, and it used to come back: when it finished loading after the first
picture arrived, when the slide was returned to after its memory had been taken
back, and when somebody zoomed in far enough for the runtime to read the file
for more detail. `Compiled` now remembers which figures were given their pixels,
never reads the file for one, and never takes its memory back, since there would
be nothing to restore it from.

So there are two paths and not three: everything that is not pixels is relaid,
inside its own region, immediately. There is **no dirty-flag model** underneath
this and nothing defers that work to a later frame. `stage-live` once carried a
`Value::changes_layout` that purported to decide it and got it wrong — it said a
`Series` did not need layout — and it is gone rather than corrected, because the
question is not the value's to answer: what an update costs depends on what the
deck put in the region, which is knowledge the runtime has and the protocol
deliberately does not (§29).

Nothing outside the region moves in any case. The test that says so compares the
rest of the slide **pixel for pixel** before and after — a design that re-laid
out the slide would pass a test that only checked the new value was visible.

### The placeholder is a template

An update replaces the value *inside* what the deck wrote, not the whole thing.
So `live("misfit", text("—").bold())` stays bold, and a live plot keeps the axes,
the colour and the legend the deck chose while a solver sends only numbers.

The first version built a bare text run from the value and relied on the ambient
style. Everything the deck said about the region was lost the moment a solver
spoke, which is the kind of bug that shows up in front of an audience.

## What it took underneath

Three things had to change, and each is load-bearing:

- **`Compiled` keeps its font bytes.** Setting text again needs a shaper. A
  struct holding both the bytes and the parsed faces would be self-referential
  and unwritable in a crate that forbids `unsafe`, so the borrow graph is rebuilt
  per call — which is most of the 30 µs.
- **The scene reclaims nodes.** Ten updates a second for an hour is thirty-six
  thousand replacements. Slots come back, and a generation in the handle stops a
  stale one — held by a slide state, say — from addressing whatever moved in.
- **Layout knows when it is measuring.** A placed block lays its contents into a
  throwaway scene to size them, so a live region inside one was recorded four
  times, with handles into scenes that had already been dropped.

## Plots (§25, §54)

A plot is **data** in the document model and geometry in the scene: a curve is a
path, a tick label is glyphs, a legend is a swatch and a word. Nothing is
rasterised, so a plot zooms, exports as vectors, and can be fed new numbers.

The model is in `stage-doc::plot` and the lowering in `stage-layout::plot`, the
same split maths and SVG use — because placing the axes needs the tick labels
*measured*, and measuring needs a font (§64). The plotter draws text through two
closures and never learns what a font is.

Ticks fall on 1, 2 or 5 times a power of ten, and are rounded to the precision
they are printed with. Snapping to the step is not enough: three times 0.2 is
0.6000000000000001 however it is arrived at, and a grid line a hair off its own
label is exactly the sort of thing a scientific audience notices.

**A stated range is the setting that matters for a live curve.** Left to fit the
data, every new point can move the axis, and an audience watching a solver
converge sees the numbers change while the curve appears to stand still.

## The client

`examples/live/stage_live.py` — a hundred lines, no dependencies. What §23's
language independence actually costs is `struct.pack` and
`sys.stdout.buffer.write`, and the integration tests drive that module through a
real process rather than testing our encoder against our decoder.

Two things it has to get right, both found by running it:

- **stdout is the protocol.** stderr is passed through untouched, precisely so
  that a stray `print` in scientific code cannot corrupt a frame — and it is
  decoded lossily, because Python on Windows writes stderr in the machine's ANSI
  code page and a drain that stopped at the first non-UTF-8 byte would leave the
  child blocked on a full pipe.
- **Reads go through the raw file descriptor.** A listener thread blocked on
  `sys.stdin.buffer` still holds its lock at interpreter shutdown, and Python
  prints `Fatal Python error: _enter_buffered_busy` over a solver that finished
  perfectly well.

And one thing the *runtime* has to get right about a client that does not:
**a solver sending faster than a presentation draws must be made to wait, not
buffered.** `docs/architecture/ipc.md` has the three bounds that do it — bounded
channels, a bounded poll, and only the newest value per name surviving one. The
last of those is visible from here: a thousand values for one curve between two
frames are a thousand re-layouts of which nine hundred and ninety-nine are drawn
over before anybody sees them.
