# Rendering

The software rasterizer in `stage-render`. Per ADR-0004 this is the project's
**verification reference**, not the presentation renderer — D3D11 will be that.
Its performance budget is therefore test turnaround, not 60 fps.

## The backend seam

A frame is drawn in two passes, and they are the reason a second backend is an
addition rather than a rewrite (ADR-0015):

```text
Scene ──record────> RenderList ──execute──> SoftwareBackend -> Canvas
                         │                                     (PNG, window, goldens)
                         └────────execute──> D3d11Backend    -> swapchain
```

`scene_render::record` walks the scene and produces a flat, ordered,
**symbolic** command list. `scene_render::execute` draws one onto a `Canvas`.
`render`, `render_with` and `render_across_with` are both passes in one call,
which is what almost every caller wants.

Symbolic means a command holds no pixels and nothing a particular backend would
need. It borrows the scene's own `&Shape` or `&Image` and adds where to put it:
a transform, an inherited opacity, and a clip id. Curves are **not** flattened —
tolerance belongs to the output device. Clips are **not** rasterized — a mask is
sized and offset to the canvas it is drawn into, so it could never be recorded
once and shared, while a path and a transform can. That last point is exactly
what lets one recording serve all sixteen bands of a threaded frame.

Clips are interned into a chain of `(parent, path, transform, fill_rule)`, and
the executor memoizes `ClipId -> realized Clip`, so a group clipping fifty
shapes still builds one mask per band.

**Three things to know before changing it:**

- **Bit-identity is the acceptance test.** Every committed reference image must
  be byte-unchanged, single-threaded and banded. It was, through this whole
  change. The suite was 118 images at the time, ninety of them the two reference
  decks'; those decks were removed by ADR-0017 and 28 remain, so the *numbers*
  quoted throughout this file are historical while the rule is not.
- **A command's size is a frame-time budget**, because every band streams the
  whole list. The first version copied paint and stroke onto each command, made
  it 160 bytes, and measured 5% slower than the walk it replaced.
  `tests/command_size.rs` guards the 72-byte version.
- **The list must be pre-reserved.** Growing it by doubling was the rest of that
  regression.

Recording once instead of once per band was predicted to be worth something and
measured as worth nothing: these decks are shape- and pixel-bound, not
walk-bound. Same lesson as the two below.

## Coverage model

Scanline sampling with **exact horizontal coverage** and 16 sub-scanlines
vertically. Horizontal antialiasing is analytic rather than sampled, so only the
vertical axis is quantised — roughly the quality of 16x256 point sampling for 16
samples of work.

Signed-area accumulation (the font-rs approach) was rejected: it is faster but
yields winding *density* rather than a winding *number*, and even-odd needs the
number. Even-odd is not optional — the reference pie-chart SVGs specify it.

One `scan_contours` serves filling, stroking, clip-mask construction and image
drawing. A second implementation would eventually disagree with the first at the
sub-pixel level, and a clip that disagrees with a fill by half a pixel is a
visible seam.

## Performance

Measured at 1920x1080 on the development machine, release build, reusing one
canvas the way a frame loop does. `cargo run --release -p stage-render --example bench`.

> **These are absolute numbers from one session and do not compare across
> sessions.** Re-running this bench months later showed every line about 1.5x
> slower — not a regression, but a machine under a different load. A
> before-and-after on this bench is only meaningful if both halves are run
> minutes apart, which `git worktree add --detach <sha>` makes easy and which is
> what settled exactly that question once.

| Benchmark | Before | After | Speedup |
|---|---:|---:|---:|
| one full-screen rectangle | 92.6 ms | 5.6 ms | **16.4x** |
| 500 small ellipses | 165.3 ms | 24.7 ms | 6.7x |
| 200 rounded rectangles, 50% alpha | 197.8 ms | 29.9 ms | 6.6x |
| build a full-canvas clip mask | 14.5 ms | 1.8 ms | 8.1x |
| full-screen fill through a clip mask | 20.1 ms | 2.8 ms | 7.2x |
| draw one near-full-screen image | 138.0 ms | 58.2 ms | 2.4x |
| render a 1000-shape scene | 115.1 ms | 29.3 ms | 3.9x |

Every one of these produced **byte-identical output** — the whole golden suite
of the day (seven images then; 28 now) passed unchanged under
`Tolerance::EXACT` throughout. That is the whole reason
the golden harness gates on exactness rather than a perceptual threshold.

### What actually mattered

**Splitting `add_span` into partial/full/partial (the 16x).** Computing exact
pixel overlap for every pixel in a span costs two `f64` min/max, a compare and a
conversion each. A full-screen fill runs that 32.8 million times — 1080 rows x
16 sub-scanlines x 1900 pixels — which at ~10 cycles apiece predicts ~110 ms,
and the measurement was 92 ms. Interior pixels are fully covered by definition,
so their contribution is just `weight`: a plain add the compiler vectorises.

**Restricting the scan span to the geometry's x-range.** `scan_contours` cleared
and walked a full 1920-pixel row for every shape, however small. An 80-pixel
ellipse did 24x more work than it needed, and a slide is mostly small shapes.

**An opaque fast path in `Color::over`.** The general operator divides three
times per pixel; an opaque source simply replaces the backdrop.

### What did not matter

**Removing a 2M-entry `Vec` of pending writes from `draw_image`.** It looked
like an obvious 40 MB waste and moved the benchmark by 3%. Worth recording as a
reminder that §68 means it: the two changes that mattered were found by
arithmetic against a measurement, and the one that did not was found by
intuition.

### What the second pass did to this bench

Run both ways minutes apart, on the same machine, before and after the work
below:

| Benchmark | before | after | and then |
|---|---:|---:|---:|
| one full-screen rectangle | 9.19 ms | 8.15 ms | **7.39 ms** |
| 500 small ellipses | 38.04 ms | 40.83 ms | **36.57 ms** |
| near-full-screen image | 96.12 ms | **79.22 ms** | — |
| 1000-shape scene | 44.13 ms | 44.12 ms | **40.15 ms** |

The middle column is where the coverage change below first landed, and **many
small shapes were 7% slower** in it. That looked like the honest cost of the
scheme — a delta at each span end plus a prefix sum over the row is a large win
when a span is a thousand pixels and ought to be a small loss when it is forty.

It was not the scheme. It was a **second allocation per shape**: the delta
buffer was its own `vec!`, and five hundred small ellipses are five hundred
extra allocations, which for a forty-pixel shape costs more than the drawing.
Both rows now come from one allocation and are split apart, and the same
arithmetic runs. Small shapes ended up 4% *faster* than before any of this
work, and everything else gained too.

Worth keeping as a shape: a per-shape cost is invisible in a benchmark that
draws one big shape, and dominant in one that draws five hundred small ones. The
bench had both, and only the second noticed.

### Translucent blending

`Color::over` divided three times per pixel for any source that is not opaque —
once per channel, un-premultiplying by the composited alpha. One reciprocal does
it: **200 rounded rectangles at half alpha, 52.10 ms to 47.80**. Every reference
image unchanged, which was not a foregone conclusion, since `x * (1/a)` rounds
once more than `x / a`.

A fast path for the far commoner case — an *opaque backdrop*, where the
composited alpha is one and the whole thing is a lerp with no division at all —
was considered and not taken. `sa + (1.0 - sa)` is not exactly `1.0` in `f32`
for every `sa`, so returning one would change the result in the last place, and
the remaining gain is about a tenth of a case that the parallel path already
divides by sixteen. Not worth moving the reference images for — ninety of them
at the time.

### A second pass, measuring a frame rather than a function

The section above measured `stage-render`'s own benchmarks. A later pass
measured **the thing somebody waits for** — a whole frame of a real deck, and a
whole `render` — and found three more costs, each invisible to the measurement
before it. `crates/stage/tests/frame_cost.rs` is that measurement, and it
reports rather than asserts, because a threshold here fails on somebody else's
machine for reasons about their machine.

| | before | after |
|---|---:|---:|
| drawing a frame (mean, both decks) | 78.4 ms | **15.4 ms** |
| handing it to the window | 31.6 ms | **5.9 ms** |
| **a frame** | **~110 ms** | **~21 ms** |

**Coverage as span deltas (78 → 60 ms).** The interior of a span was accumulated
into the coverage buffer once per pixel *per sub-scanline*: with sixteen of
them, thirty-three million float additions for one full-screen shape. A delta at
each span end and one prefix sum per row do the same arithmetic in two writes.
Two traps came with it, neither visible in the algorithm — `add_span` stopped
being inlined when it grew from five arguments to six, and span deltas that
ought to cancel leave a **denormal** residue, which in every pixel of a wide row
turns a cheap skip into the full blend path.

**Sixteen divisions a pixel in the sampler (120 → 90 ms for a full-bleed
image).** `texel()` divided by 255 four times and bilinear reads four texels;
un-premultiplying divided three more times; mapping to texture coordinates twice
by constants fixed for the whole draw. The first is a 256-entry table —
deliberately a table rather than a multiply by `1.0/255.0`, because that
reciprocal is not exact in binary and would round differently, and the reference
images must not move. The device-to-texture map is now stepped along a row
rather than transformed per pixel.

**The frame's last two passes (31.6 → 5.9 ms).** The loop quantised the canvas
into a fresh eight-megabyte `Vec` with `flat_map(to_rgba8).collect()`, and
`Surface::write_rgba` then walked all two million pixels *again* swapping red
and blue for the DIB. `Canvas::write_bgra8_into` writes the window's own byte
order straight into the window's own buffer, across the cores.

One counter-intuitive result worth keeping: writing into an already-allocated
buffer *serially* was **slower** than allocating and collecting, 42.9 ms against
25.7. `collect` on a `flat_map` of fixed-size arrays vectorises; a
`chunks_exact_mut` loop with `copy_from_slice` does not. The win was the threads,
not removing the allocation — the opposite of what "allocates eight megabytes a
frame" suggests.

## Drawing a figure: the sampler was almost all of it

A full-bleed figure at 1920x1080 cost **96 ms**. Replacing `sample_color` with a
constant colour brought the same figure to **6.1 ms** — the same as a plain
full-screen rectangle. So ninety of those ninety-six milliseconds were the
bilinear sampler, and the write path, the coverage machinery, the compositing
and the canvas's pixel format were together the other six.

That measurement is worth more than the fix. The `f32` canvas has been named as
the next structural cost for a while — sixteen bytes a pixel, thirty-three
megabytes moved per full-screen pass — and it is real, but it is bounded above
by six milliseconds on this workload. It was not where the time was.

Two changes, in order of what they bought:

**The vertical half of a bilinear tap is constant along a row.** Along an output
row the sample point moves by `(du, dv)`, and `dv` is zero whenever the image is
axis-aligned — no rotation, no skew — which a figure on a slide almost always
is. Then `v` is the same for every pixel in the row, and so are the two source
rows being blended, the fraction between them, and their byte offsets.
`RowSampler` works those out once per row instead of two million times per
frame: one `floor`, one saturating cast, one multiply and two clamps, hoisted
out of the innermost loop in the renderer. **96 ms to 43.6.**

**An opaque texel needs no division.** `unpremultiply` divided by alpha
unconditionally, and a photograph is opaque on every pixel, so a full-bleed
figure paid two million reciprocals to divide by one. The early-out is exact
rather than approximate: `BYTE_TO_UNIT[255]` is 1.0 and the bilinear blend of
four alphas that are all 1.0 is `1 + (1 - 1) * f`, so an opaque source arrives
as exactly 1.0. **106 ms to 96.**

On the reference decks, single-threaded: radiometric's mean frame went 55.5 ms
to 30.4 and its worst 158.9 to 69.6. Across four cores the **worst** frame is
16.3 ms, which is inside a 60 Hz frame — §30's target met on the slowest slide
rather than on the average.

### Two implementations of one thing

`RowSampler` and `sample_level` must agree **bit for bit**, and only one of them
runs for any given image: an axis-aligned figure takes the row path, a rotated
one takes the general path. If they diverged, rotated figures would be right and
every other figure subtly wrong — and no reference image would catch it, because
the references were generated by whichever path was live when they were written.
`row_sampler_tests` compares the two over 12,707 points, including coordinates
outside `0..1` where the clamping differs, and asserts equality rather than a
tolerance: the row sampler does the same arithmetic in the same order, so
anything but exact agreement is a defect and not rounding.

A texture with a **detail window** declines the fast path, because the window is
chosen per point and a row cannot assume it is wholly inside or outside one.
Taking it there would silently ignore the sharpened pixels a viewer zoomed in to
see.

### One measurement that was wrong

The benchmarks in `frame_cost.rs` are `#[ignore]`d and were being run without
`--test-threads=1`, so three of them competed for the same twenty cores. That
reported 400 boxes at 118.5 ms against a true 27.6 — a **4.3x error**, in the
direction that would have sent the next day's work to the wrong subsystem.

## Drawing across the cores

`scene_render::render_across` cuts the canvas into horizontal bands and draws
the whole scene into each on its own thread. Scanline rendering is embarrassingly
parallel: a band's pixels depend on the scene and on nothing in any other band.

Three things make it exact rather than merely fast, and all three were found by
comparing pixels on every slide of a real deck rather than by looking at output:

- **`Canvas` carries the device row it starts at.** The first version shifted the
  *camera* by each band's offset instead — algebraically identical, and not
  identical in floating point, because `(w·d + (f − y0))` and `(w·d + f) − y0`
  differ by a unit in the last place. Fourteen pixels of nine hundred thousand
  came out different. Offsetting the storage rather than the geometry leaves
  nothing to differ.
- **An opacity group's layer canvas inherits that origin**, or a band draws its
  layer at row zero.
- **A clip mask carries one too.** A mask is a buffer indexed by device row and
  sized to the canvas it was built for, so a band's mask covered the wrong rows
  and everything below the first band read as clipped away. Until that was
  fixed, any scene containing a clip fell back to one thread — and the tell was
  that the worst frame sat at 58 ms at *every* thread count, which is not what
  load imbalance looks like.

`ClipMask::from_path` takes a `Grid` — width, first row, height — which is what
its three loose numbers had always been.

**Both copies happen on the band's own thread.** Seeding a band from the rows it
owns and copying it back is 130 MB of traffic a frame; done between the threads
it was serial and no thread count improved it. `chunks_mut` hands each thread a
slice nothing else can reach, which is what makes writing them concurrently
sound with no `unsafe` and without `Canvas` having to borrow its pixels.

That describes `Bands::execute_across_from`, which is **not** what the frame
loop uses. There the bands *are* the frame (`Bands::draw`): nothing is seeded
from a canvas, nothing is copied back, and `write_bgra8_into` reads the bands
themselves. The scratch-canvas arrangement is kept for a caller that owns a
`Canvas` and wants it filled — a test, a comparison — and the measurement below
says what removing it was worth, which was almost nothing.

**A band whose thread does not finish is counted, not dropped.** `join` answers
`None` for a thread that unwound; those used to go through a `filter_map`, so
the band contributed nothing to the tally, kept whatever was in its rows and was
presented with nothing saying a sixteenth of the frame had not been drawn.
`RenderStats::failed_bands` is the count, and the rows are put back: filled with
the page colour where the bands *are* the frame, and simply not copied back
where they are scratch — which is exactly "this band drew nothing".

**Bands are capped at sixteen**, because one band is one spawned thread: sixteen
gave a mean frame of 15.1 ms, thirty-two 15.3, and sixty-four **19.9**. Past
that the spawning costs more than the drawing saves. A pool of workers pulling
bands off a queue would remove the cliff rather than avoid it, and is the tidier
answer if this ever needs more.

### Nothing the camera can do may make an allocation unbounded

A glyph mask is `width x height x 4` bytes, and both dimensions come from the
device transform, which the camera drives. §18 requires smooth arbitrary zoom
and the runtime allows a factor of a thousand, at which one 28pt letter is tens
of thousands of pixels across — tens of gigabytes, and the byte budget was
consulted *after* the buffer had been filled. Two bounds, both cheap:

- `GlyphMask::rasterize_within` computes the size from the two numbers and
  refuses before allocating, answering `None` rather than a blank mask. A blank
  means "this glyph inks nothing" and the draw path believes it, so returning
  one would make a letter vanish instead of falling back to filling its outline.
- `GlyphAtlas` **remembers a refusal**. Without that, the glyph was rasterized,
  measured and thrown away on every frame that sighted it — the one case where
  the cache costs strictly more than having none.
- `scene_render::prepare_within` sights only glyphs that reach the rectangle
  being drawn. A camera zoomed in puts most of a slide off the canvas, and the
  glyphs furthest out of view are exactly the ones the zoom has made largest.

`crates/render/tests/hostile.rs` is the cross-product this came out of: every
transform a camera can produce against every path shape against every canvas,
through fill, stroke, image, clip mask and glyph mask, asserting only that each
call returns and the canvas still holds finite numbers. It found one thing
beyond the above — a NaN opacity reaching `draw_image_region` poisoned every
pixel it covered, because `opacity <= 0.0` is false for NaN.

### A path costs what can be seen of it

Curves are flattened to a tolerance in pixels, so a path drawn a thousand
screens wide becomes a great many segments. Two bounds:

- `Path::flatten` shares `MAX_PATH_SEGMENTS`, about a million, among a path's
  curves. Each curve had a limit of its own and a path of thousands had none.
- `stroke::reaching` leaves out the segments a stroke cannot reach the canvas
  from, joins and caps included, before any are turned into stamps. It changes
  no pixel. The SVG that found this, two kilobytes of huge curves, went from 22
  seconds and ten gigabytes to under three and 350 MB.

The software renderer does both. The GPU's strokes have only the first.

### Where a frame goes, measured now

The breakdown further up predates the command seam, the glyph cache and the row
sampler, and one of its conclusions has since been retracted. Re-measured at
1920x1080 across twenty cores, per state, taking minimums
(`frame_cost.rs::where_a_software_frame_goes`):

| | radiometric | ergodic |
|---|---:|---:|
| record | 0.00 ms | 0.00 ms |
| draw, one thread | 32.28 ms | 27.26 ms |
| draw, banded | **17.42 ms** | **15.04 ms** |
| hand it to the window | **6.13 ms** | **6.92 ms** |

Three things fall out.

**Recording is free** — below the timer's resolution. ADR-0015 said the seam
would cost nothing to have; this is that claim measured rather than asserted.

**Banding is worth 1.85x and 1.81x**, which settles the thread above for good.
An earlier reading put it at 1.1x and had it losing on a third of states; that
was noise, and this is what it is worth when the machine is quiet.

**Handing the frame to the window is 26% and 32% of what remains.** That is
`write_bgra8_into`: 33 MB of `f32` read, quantised, swizzled and written as 8 MB
of BGRA. At 41 MB moved in 6.1 ms it is already near memory bandwidth and
already across every core, so it does not get faster by being written better —
only by moving less.

Which promotes the `f32` canvas from "real but not first" to **the largest
single cost in a software frame**, with a number on it at last. Two ways to move
less, neither free:

- **Store 8-bit.** Quarters the traffic and quantises between composited layers,
  so it moves every committed reference image (118 when this was measured).
  That is a decision to take
  deliberately, with the results looked at, rather than a change to slip in.
- **Stop copying bands.** A band allocates its own buffer, is seeded from the
  canvas rows it owns and copied back. Sized against each other, the allocation
  is the larger half and is far cheaper to remove:

  | | radiometric | ergodic |
  |---|---:|---:|
  | banded draw | 18.82 ms | 16.50 ms |
  | with the buffers pooled | 12.55 ms | 10.53 ms |
  | with the copies gone too | 8.16 ms | 6.86 ms |

  **The pooling is done** — [`Bands`] holds the buffers between frames, and
  `SoftwareRenderer` keeps one. Measured back to back on the live path,
  22.48 ms became 14.47 (radiometric) and 20.86 became 13.70 (ergodic), with all
  reference images unchanged — all 118 of them at the time: the pixels are the
  same, only the allocator is
  not asked for thirty-three megabytes a frame.

  **Half the seeding is gone too.** A frame used to clear the whole canvas and
  then copy those cleared rows into each band — two passes over thirty-three
  megabytes to put one colour in one place. `Seed::Fill` lets a band fill itself
  instead, and `SoftwareRenderer::begin` no longer clears at all: the first draw
  of a frame does it, band by band, and the copy back covers every row.

  A frame with more than one draw still seeds from the canvas for the second and
  later ones, or every overlay would wipe the slide beneath it.
  `a_second_draw_composites_onto_the_first` is the guard, and making the seed
  unconditional makes it fail. A frame that draws nothing has its clear done by
  `present`, which is the case `begin` used to cover.

  | | radiometric | ergodic |
  |---|---:|---:|
  | banded draw, originally | 22.87 ms | 21.96 ms |
  | with the buffers pooled | 14.47 ms | 13.70 ms |
  | and the clear fused into the seed | **12.29 ms** | **10.07 ms** |

  **The copy back is gone too, and it was worth almost nothing.** It did not
  need the lifetime after all: if the bands *are* the frame rather than scratch
  beside it, there is nothing to copy back and the window is written straight
  from them. `SoftwareRenderer` holds no `Canvas` at all now.

  Measured in one run against the arrangement it replaces — draw plus hand to
  the window, both ways:

  | | radiometric | ergodic |
  |---|---:|---:|
  | canvas, copied back, then converted | 16.63 ms | 15.05 ms |
  | bands are the frame | **15.39 ms** | **14.99 ms** |

  1.24 ms and 0.06 ms. The copy back is threaded and overlaps well, so removing
  it recovers much less than its byte count suggests — the same shape as the
  band skip above. It is kept because the arrangement is simpler (there is no
  third copy of the frame to reason about, and an overlay needs no seeding at
  all), not because it is faster.

  The lesson across all four of these: on this workload, moving fewer bytes
  helps far less than not *allocating* them. Pooling was 8 ms; fusing the clear
  was 2 ms; the copy back and the per-command skip were about zero.

### A band skips what is not in its rows, and it changes nothing measurable

Every band executes the whole command list, so a shape at the top of a slide was
flattened once per band on the way to being clipped away by the rasterizer.
`RenderCommand::touches_rows` compares the command's device bounds against the
band's rows first — conservatively, from control-point bounds inflated by half a
stroke width and its miter limit, so a command wrongly kept is drawn as before
and one is never wrongly dropped.

**It removes 83% of command dispatches on the radiometric deck** — 6 422 skipped
against 1 274 executed — and moves the frame time by nothing that survives
run-to-run noise. Measured three times each way, on both decks, taking minimums:
the spread between repeats is larger than the difference between the two
versions.

That is worth recording rather than deleting, because it says where a frame
*is*: not in per-command overhead. Whoever optimises next should not start
there. It is kept because it is strictly less work and because it removes a
scaling hazard — dispatches are `commands × bands`, and the band cap is partly
what has been hiding that.

### An earlier note here was wrong

This file suggested the band count should fall out of the scene's size, because
a synthetic hundred-rectangle scene measured slower across twenty cores than on
one. Checked against the reference decks it does not hold up: whether a given
state is "slower when banded" varies between 27 and 39 of 86 across repeated
runs of the *same* build. Banding wins on the mean every time (about 1.1x), and
the per-state sign is noise.

The related claim that sixteen bands is too many is also not supported: four,
eight and sixteen threads all produce sixteen bands at 1080 rows, and the spread
between those three readings is the measurement, not the setting.

### Batch output is parallel too

Compressing a PNG is 90 ms for a flat 1920x1080 frame and about a fifth of a
second for a real one — an order of magnitude more than drawing one now costs.
`render` and `record` draw into a queue and compress a batch at a time, one
thread each, bounded by the core count because a frame is eight megabytes. A
batch render of the radiometric deck went from 16.6 s to 10.7, of which 6.0 is
compiling the deck and decoding its figures and cannot be helped: PNG decode is
inflate-bound, and a hundred-megapixel image must be expanded in full whatever
it will be drawn at.

### Still open

Canvas pixels are `Color` (f32x4, 16 bytes), so a 1080p canvas is 33 MB and
every full-screen pass moves it. That is the floor under both halves of a frame
now: the present is bandwidth rather than arithmetic. Storing 8-bit would
quarter it, at the cost of quantising between composited layers, and would move
every committed reference image — so it wants deliberate handling rather than a
quiet swap.

`stage-render-d3d11` is no longer the stub this paragraph described for a long
time. It is about seven thousand lines across `adapter`, `com`, `device`,
`execute`, `pipeline`, `swapchain` and a hand-written `sys` vtable
transcription; it executes ADR-0015's `RenderList`, draws shapes, images,
strokes, clips and layers, and **presents through a swapchain** — it is what
`present` now uses unless `--software` says otherwise, and ADR-0016 covers
choosing the adapter rather than letting DXGI pick the integrated one.

What that does not mean is that it draws everything. Anything it cannot draw
exactly is **declined and counted** rather than drawn wrongly (`Executed::
declined`), and the software renderer remains the correctness reference (§64):
every committed reference image is its output, and a GPU frame is compared
against a freshly rendered software one. The genuinely open GPU item is a glyph
atlas — a texture rather than a coverage mask — which `docs/architecture/
render-d3d11.md` describes.

None of that changes the order of the argument above: the `f32` canvas is a
software cost and is still the largest single one in a software frame.

## Reliability

Three defects found by review rather than by use, all in `stage-scene` and all
covered now by `crates/scene/tests/robustness.rs`:

**Handles from one scene silently aliased nodes in another.** `NodeId` was
`slot + 1`, so scene B's first node resolved to scene A's first node — a
different node of a different kind, returned as though correct. Handles now
carry a scene tag in their high 32 bits and a foreign handle resolves to `None`.
Mutations through one are ignored rather than applied to a bystander, and a
foreign *parent* attaches the child as a root rather than grafting it onto
whatever occupied that slot.

**Deep nesting overflowed the stack.** Every traversal — bounds, visiting,
rendering, the inspector — recursed on a depth that is author-supplied and
unbounded. That is a crash, which §34 forbids. All five are now iterative. The
renderer's version needs a little more care because group layers nest, so an
`EndLayer` step is scheduled before a group's children and popped after them.

**The inspector's tree dump was quadratic in depth.** It built `"  ".repeat(depth)`
per line, so a 200,000-deep scene assembled tens of gigabytes of spaces and
appeared to hang. Indentation is capped at 32 levels, with the true depth
printed alongside. A debugging tool that hangs on the structure you are
debugging is worse than useless.

None of these were caught by the ordinary tests, because ordinary tests build
well-formed shallow scenes using handles from the scene they belong to.


---

## Clipping (§10, §40, ADR-0007)

A node may carry a clip: a path, **in the node's own coordinates**, confining it
and everything under it.

Own coordinates rather than device space, so a clipped group can be moved or
scaled and takes its window with it — which is also what SVG means by
`clip-path`, resolved in the element's user space.

A property of the node rather than a node kind of its own, for the same reason
opacity is: clips have to **compose**, and composing properties down a tree is
what the walk already does. `TernaryArrow.svg` nests `clipPath` five levels
deep, and ADR-0007 is explicit that nesting must intersect rather than replace.
It does, and it needed no special case: the renderer intersects the incoming
clip with the node's own and hands the result to the children.

### What it costs

`Clip` carries a rectangle and *optionally* a coverage mask. A rectangle is four
numbers and bounds the scanline work directly; a mask is a full-canvas `f32`
buffer, 8 MB at 1920×1080, shared with `Arc` because nesting keeps the parent
alive.

The mask is built **once per clipping node**, not per leaf, so a group clipping
fifty shapes rasterises one mask. A subtree clipped to nothing is skipped
entirely — not an optimisation but a necessity, since an empty mask would
otherwise be intersected again at every level below it. `RenderStats` counts
those as `clipped_away`.

Coverage is fractional and filling *multiplies* by it. A clip path has an
antialiased edge of its own, and reducing it to in-or-out would reintroduce
exactly the staircase antialiasing exists to remove.

### Where it comes from

Two places, and there will be more:

- **SVG**, where `clip-path="url(#id)"` becomes the union of the shapes in that
  `clipPath`. Naming an id that does not exist is a diagnostic and leaves the
  group *unclipped* — dropping it would make a figure vanish because of a typo
  in an id somebody else wrote.
- **`boxed().clip()`**, which confines a box's contents to the box's own shape,
  rounded corners included. Off unless asked for: a box in the reference decks
  is a frame around something rather than a window onto it, and clipping by
  default would quietly cut the descender off a line sitting on the edge. The
  clip goes on a group holding the *contents*, never on the box itself — a
  stroke straddles the edge, and half the border would disappear.

### In an exported PDF

`W n` after the node's `cm` and inside its `q`, so the matching `Q` takes it
away again. Nesting composes there for free too, because that is what PDF's
graphics state stack does.
