# Imagery

How a figure gets from a file on disk onto a slide, and stays sharp when the
camera moves into it.

The decision record is `docs/design/adr-0014-high-resolution-imagery.md`, which
carries the measurements and the alternatives that were rejected. This describes
what was built.

## The problem, stated once

A raster figure used to be the one thing in this system that did not get sharper
when the camera came closer. Text is re-set at the new size, a path is
re-flattened, a plot is re-stroked — but an image was magnified pixels, which is
exactly the "screenshot, scaled" that AGENTS.md §18 forbids.

Pulling the other way: the reference decks hold 63 figures and 854 megapixels of
source, and `Sponsors.png` alone is 13333 × 7500 — 100 megapixels, 400 MB as
RGBA. Holding everything at full resolution is not an option, and neither is
deciding once, at load time, how much resolution a figure will ever need.

So resolution has to follow the camera.

## The budget only held where something asked for it

Eviction lived inside `Session::sharpen`, which the frame loop calls every frame
— so a presentation stayed inside its budget and nothing else did. `<deck>
render` ticks and advances through every state and has no reason to sharpen
anything, so it never dropped a figure: the radiometric deck peaked at **2088
MB** against a budget of 1024, twice over, on exactly the machine the budget
exists for.

It is `Session::forget_distant_figures` now, called by both. The peak is 1073 MB
— the budget plus whatever arrived last, since a figure is never dropped in the
same breath as being received — with twenty figures shed to thumbnails.

Found by looking at the `D` overlay's own `figures` line on a real deck, which
said `39 held, 2088 MB` and should never have been able to.

That line now reads `39 held, 2088 of 1074 MB -- over`. A number is only wrong
against another number, and this one was over by a factor of two with nothing on
screen to say so: it was wrong only if you happened to remember the budget.

### Capping the decode was measured and rejected

The obvious follow-on: reference images are 480 pixels wide and figures decode
at up to 4096, seventy times more pixels than are drawn, so cap the decode at
the output width.

Rendering the radiometric deck takes 9.3 s at 480 and 17.3 s at 1920, against a
fixed ~6 s to decode and resample its figures. That fixed part is **inflate**-
bound — a 100-megapixel PNG has to be expanded in full before anything can be
resampled, whatever the target — so capping saves the resample and not the
decode. The memory it would save is what the budget already handles. Not built.

## Where each piece lives

```
    file
      │  stage_image::probe            header only: size and dpi
      ▼
    stage_layout                       aspect ratio, placement
      │
      │  stage_render::loader          worker threads
      ▼
    stage_render::Texture              mip chain, plus a detail window
      │  stage_render::TextureCache    residency, keyed by ResourceId
      ▼
    stage_render::scene_render         draws it
      ▲
      │  stage_runtime::detail         what the camera needs
    stage_runtime::Session             asks, receives, evicts
```

Nothing above `Texture::sample_color` knows any of this is happening. The
rasterizer asks for a colour at a point and gets the best one available — from a
mip level, or from a detail window if one covers that point and is finer. That
is what keeps the mechanism out of the drawing path.

### `stage_image::probe`

Reads a PNG's `IHDR` and `pHYs`, or a JPEG's `SOFn` and JFIF `APP0`, and stops.
Both precede the pixel data in their formats, so no zlib stream is inflated and
no entropy coding is walked.

This exists because layout needs a figure's aspect ratio and *nothing else*, and
used to get it by decoding the whole file and reading two integers off the
result. Every figure in a deck was therefore decoded twice. `Sponsors.png`
probes in 2.4 µs and decodes in 2.24 s.

A file that probes need not decode, and that split is right: layout gets its
aspect ratio from the frame header, and the decoder reports any real problem
when the pixels are actually wanted.

### Progressive JPEG

The JPEG decoder reads **baseline and progressive** files (`SOF0`, `SOF1`,
`SOF2`), Huffman-coded, 8-bit, one or three components. Three components are
YCbCr unless the file says they are RGB — an Adobe `APP14` segment with
transform 0, or, with no JFIF and no Adobe segment, components named `R`, `G`
and `B` — in which case they are used as stored. That is libjpeg's order of
asking. Before it was asked at all, an RGB file went through the chroma matrix
like any other and came out with a violent cast and no diagnostic. Four
components (CMYK, YCCK) are refused by name. Progressive was a
diagnostic for most of the project's life on the grounds that nearly every
exporter writes baseline. That stopped being true: the first two photographs a
deck author downloaded for a talk — one from an art site, one from a blog —
were both progressive, and both failed with "progressive JPEG is not
supported". Progressive is now the default for most web-facing encoders, so a
decoder without it refuses the pictures people actually have.

A progressive file makes several passes over the whole image: a scan carries
the DC coefficients, then a band of AC coefficients, each possibly with its low
bits withheld and supplied by a later *refinement* scan. Nothing can be drawn
until the last scan, so the decoder keeps the coefficients of every block of
every component — four bytes a coefficient against one a sample, which is the
cost — and dequantizes and transforms them once at the end, through the same
zigzag, saturating multiply and IDCT the sequential path uses per block. The
two paths share the marker loop, the tables, the frame geometry and everything
from the IDCT down; what is progressive-only is one scan procedure and the four
block procedures under it, which follow T.81 Annex G and, where its prose is
ambiguous about AC refinement, the reading libjpeg takes, since that is what
every file in the wild was written to be read by.

`crates/image/tests/jpeg_progressive.rs` compares the decoder against libjpeg
(through Pillow) on fixtures written in every structure real files use —
4:4:4, 4:2:0, 4:2:2, greyscale, restart intervals inside refinement scans — and
on the two photographs when `STAGE_JPEG_SAMPLES` points at them. The
photographs, 4:4:4 like most, decode within a **mean of 0.03** of libjpeg. The
subsampled fixtures sit at a mean of about 6 with a worst pixel of 152, and a
baseline control with the same sampling measures the same: that is the
chroma upsampler, not the entropy decoder. This decoder takes the nearest
chroma sample where libjpeg uses a triangle filter, and it stays that way for
now because `mars.jpg` is 4:2:0 and is in the demo deck's golden images; a
centred bilinear upsampler is the right change and is a separate one.

### What bounds the decoders

A figure is the one thing in a deck that arrives from somewhere else, so the
decoders are written against a file built to hurt them rather than against a
file an exporter wrote (§34). Each bullet says which decoder it is about,
because they are three separate pieces of code and a bound one of them has is
not a bound the others have — which is how several of these came to be missing
on one side and present on the other.

**JPEG**

- **Nothing is allocated from a header alone.** The component planes are sized
  before any of them is committed, and the total — planes, the progressive
  coefficient stores, and the RGBA the decoder hands back — is checked against a
  byte budget. A frame header is twelve bytes and can otherwise ask for
  gigabytes.
- **One frame per file.** A second `SOFn` after a scan is refused. Everything
  derived from the frame — the planes, their sizes, the coefficient stores, the
  MCU geometry — is built at the first scan and never rebuilt, so a second frame
  header used to leave the component list describing one picture and the buffers
  beside it another, and four different index panics were reachable from a
  sixty-byte file.
- **A sequential scan is bounded by its own length.** A block cannot be coded in
  fewer than two bits, so a scan claiming more blocks than its bytes could carry
  is malformed and says so, rather than grinding through a grid the data cannot
  fill.
- **All the scans together are bounded by the frame.** A progressive AC scan has
  no length bound of its own — an end-of-band run codes sixteen thousand empty
  blocks in two bytes, legitimately — so the block visits are counted across the
  whole file against thirty-two passes over the frame. A real progressive file
  makes eight or ten. Without it a twenty-kilobyte file declaring two hundred
  scans over an 8192-square frame cost seconds, linear in the *file*, which is
  an amplification bug rather than a slow decode.
- **A table has to exist before it is used.** Huffman tables were always checked;
  the quantization tables were not, so a file with no `DQT` dequantized by zero
  and decoded to a flat grey rectangle of the right size with nothing said.
- **A Huffman table has to describe a tree that exists.** Kraft's inequality,
  the same check the inflate side has always had: an over-subscribed `DHT` hands
  out codes that overlap, so two symbols decode from the same bits and the
  entropy stream is read out of step, silently.
- **Arithmetic that a file chooses is checked.** A magnitude category comes
  straight out of a Huffman table the file wrote, so it is bounded to the
  0..=16 the specification allows before it shifts anything; the DC predictor
  and the quantization multiply saturate, because both overflow an `i32` on a
  file built to make them, which is a panic in a checked build.
- **Scans may be interleaved or not.** Baseline allows one scan per component,
  and then each scan codes that component's own block grid rather than the
  MCU's; reading the scan header's component count is what tells the two apart.
  Decoding a single-component scan as though it were interleaved reads the right
  bits into the wrong blocks and reports nothing.
- **`probe` refuses what `decode` would refuse.** A zero dimension divides in
  layout, and a probe's answer goes into layout before anybody asks for pixels.

**PNG**

- **Pixels and bytes are bounded separately.** A sample may be sixteen bits and
  a pixel four of them, so the memory a header implies is nearly a hundred times
  the pixel count at the extreme: 512Mi by 1 at 16-bit RGBA passes the pixel
  limit exactly and asks for ten gigabytes. The unfiltered rows and the output
  together are checked against a byte budget before a byte of `IDAT` is
  inflated, and inflation is bounded by what the header says the rows come to.
- **The zlib checksum is read where the deflate stream stopped**, not from the
  last four bytes of the buffer. A PNG's IDAT chunks are concatenated before
  inflating and may carry padding after the stream; the two positions are the
  same only when nothing trails it. Fewer than four bytes after the stream is an
  encoder that omitted the checksum, and the pixels are already decoded by then,
  so that is tolerated.
- **An unknown row filter is refused.** Guessing produces a plausible-looking
  and wrong image.
- **Adam7 interlacing is declined** rather than mis-read, with a diagnostic
  naming it. It is a different pass structure over the same pixels and no figure
  this project has met uses it.
- **Rows are unfiltered where they were inflated.** They used to be unfiltered
  into a second buffer the same size, which the memory budget never counted: the
  real peak for the largest file it admits was about 1.7 GB against a stated
  one.
- **The encoder refuses a zero dimension**, because the decoder does: writing a
  file that cannot be read back is worse than refusing at the call site, where
  the caller still knows what it was trying to save.

**DEFLATE**

- **Output is bounded by the caller's limit**, which for a PNG is the size the
  header implies. A hundredfold expansion is ordinary, so unbounded output is
  not an option.
- **Over-subscribed code trees are refused**, incomplete ones accepted: real
  encoders emit an incomplete distance alphabet for one they never use, and a
  code that is not in the tree is caught where its bits are read.

**SVG**

- **One counter bounds every kind of nesting.** `node`, `children`, `clip_path`
  and `use_element` call one another, so a cap on any of them alone caps
  nothing: a `<use>` depth of thirty-two re-entered the whole target subtree at
  every level, and a thousand `<clipPath>` elements each clipped by the next
  recursed a thousand frames deep with no `<use>` in the file at all. Both
  overflowed a two-megabyte stack, which aborts the process — no diagnostic, no
  figure, no deck. Sixty-four levels, then a diagnostic; the deepest figure this
  project has met is five.
- **A definition is borrowed, not copied.** `defs` holds references into the
  document. Every element with an `id` used to have its subtree *cloned* in, and
  cloned again on every `<use>` and `clip-path` that named it, so twenty
  thousand references to a four-thousand-element definition took thirty-four
  seconds and said nothing.
- **A `<use>` is charged what it expands.** The node budget is per element
  produced, and a reference to a definition that draws nothing used to cost one
  element however large the definition was.
- **A percentage is not a length and neither is infinity.** `width="100%"` had
  its `%` stripped like a unit and became a hundred user units; `1e400` parses
  to infinity and reaches the geometry as a NaN one subtraction later. Both are
  reported and ignored, and a figure without a usable `width` falls through to
  its `viewBox`, which is where the proportions are.

**And a corpus rather than a list.** `crates/image/tests/fuzz.rs` builds JPEG
files by mutating working ones with segments drawn from a pool — every frame
type, twelve-bit precision, restart intervals, 4:1:1, 4:4:0 and odd sampling
factors — hand-builds PNG headers across every depth and colour type, and drives
both plus inflate from a seeded generator, on a thread with an ordinary
two-megabyte stack. The claim is weak and therefore total: **every input
returns**. Where an input has one right answer, that is asserted beside it.

### `stage_render::loader`

A queue, worker threads, and a channel back. `std` only, per ADR-0001; there is
no work stealing, because the jobs are hundreds in number and seconds each.

It offers the two shapes the system needs:

- **`wait`** — an export, a headless render or `check` must not begin until
  every figure is in hand, and gains nothing from starting early.
- **`drain` + `request_first`** — a presentation shows its first slide
  immediately and decodes the rest while the presenter is talking. A frame never
  blocks on a decoder.

It leaves one core free. A presentation that decoded the rest of its deck on
every core would do it by stuttering the frame the presenter is standing in
front of.

### `stage_render::Texture`

A mip chain of premultiplied RGBA, plus an optional **detail window**.

**Premultiplied**, because averaging non-premultiplied pixels lets the colour of
a fully transparent pixel contribute to its neighbours — the classic dark halo
around a logo exported on transparency.

**Reduced to the storage cap by one area-average resample**, not by repeated
halving. Halving overshoots: thirty of the reference figures are 4330 px wide
against a 4096 px cap, and one halving stored them at 2165.

**The detail window** is the answer to §18. A mip chain only goes *coarser*, so
past level zero there is nothing left to show. A window is a higher-resolution
patch over the part of the figure being looked at, and it is bounded by the
**viewport** rather than by the file — however far the camera goes in, it can
still only show a screenful, so zooming into a 100-megapixel map costs what
zooming into a 4-megapixel one costs.

**A window is registered over the pixels it was cut from**, which is not the
region that was asked for. The view asks for whatever part of a figure the
screen can see — a fractional rectangle — and a crop is rows and columns, so
`loader::crop` hands back the rectangle it actually covers and that is what
`Loaded::region` carries to `Texture::set_detail`. The request used to be handed
straight back as the answer, and the window sat up to half a source pixel from
where its pixels belonged: several device pixels at the zoom where a window is
wanted at all, so the figure stepped sideways as it sharpened and stopped lining
up with whatever was drawn over it.

**`across` is a width.** The view computes it from the region's width, and a
window's resolution is measured along its width, so the crop is bounded to that
width whatever its shape. It was applied as a bound on the *longer* side, which
is the same thing for a wide region and gave a tall one — a borehole log filling
the height of the screen — a fraction of what was asked, often coarser than the
level it was meant to improve on. A sliver is still held under 8192 rows.

**A texture built from pixels put in directly builds its coarse levels
lazily.** `TextureCache::insert_rgba8` is the door a film's frames and a live
image's states come through, and such a texture is usually replaced before it is
ever drawn small — so it holds its base level and makes each coarser one the
first time something samples it (`Texture::from_rgba8_deferred`). A figure read
from a file still builds its whole chain on the decoder thread, where the cost
belongs. The picture is the same either way, level for level and byte for byte:
each level is the same function of the one above it whenever it is computed, and
a test holds the two constructors to that.

**A texture that takes another's place says so.** Every texture has an identity
of its own (`Texture::uid`), and one put under a handle that already held a
texture also carries that texture's *lineage* — the identity of the first in the
run of replacements. It is what lets something that uploaded the old pixels
elsewhere know they are dead; see the upload cache in
`docs/architecture/render-d3d11.md`.

**Shedding** is the other direction. A texture over budget drops its fine levels
and keeps the small end of the chain, which costs a third of the base level in
total. A 4096-pixel figure shed to 512 gives back 98% of its memory and stays
drawable. Nothing is ever forgotten outright, because a slide showing a blur is
one the audience reads as loading and a slide showing nothing is one they read
as broken.

#### Sizes that do not halve

Each smaller level is half the one above. Where both sides are even that is a
simple average; where one is odd, every pixel is weighed, about ten times
slower. Measured, for all the levels of one picture:

| size | time | | size | time |
|---|---|---|---|---|
| 4095 x 4095 | 1011 ms | | 4096 x 4096 | 112 ms |
| 4002 x 4002 | 286 ms | | 4008 x 4008 | 118 ms |
| 3001 x 2001 | 344 ms | | 3000 x 2000 | 43 ms |

So the author is told (`texture::quicker_size`), with the size to use: by
`check`, by the `D` overlay for the slide showing, and in the terminal the first
time a live program sends one. The suggestion is a **multiple of eight**, not
one more pixel. One is often enough, but 4001 padded to 4002 halves to 2001.

It is advice, and says so by not being a diagnostic: the picture drawn is the
same. Small pictures are not mentioned, nor any over the 4096 cap, which are
reduced to an arbitrary size first. Export at the suggested size where possible.
**Padding a figure that is on a plane changes what it covers**, so its `extent`
has to grow by the same pixels.

### `stage_runtime::detail`

The decision, which needs the camera and the scene together and so belongs in
neither.

The rule is arithmetic: compare the **device pixels per source pixel** the view
is producing against the **texels per source pixel** the texture holds. Above
1.25 the figure is visibly soft, and the visible region — grown by a fifth, so
an ordinary nudge of the camera does not invalidate it — is asked for at the
resolution it is being drawn at.

`wanted` returns what to ask for; `magnified` returns which figures the camera is
close to at all, which is a *different* question and the one that governs
release. Getting these confused is a real trap: a figure that has just been
sharpened stops *wanting* anything, so releasing on that signal throws the work
away in the frame that received it.

### `stage_runtime::Session`

Runs the whole thing once a frame, in `Session::sharpen`:

1. take what the loader finished, and keep the decoded file if it came with one,
2. release windows and decoded pixels for figures the camera has left,
3. shed whatever is over budget and not near the presenter,
4. ask for at most one new window.

And on a slide change, `Compiled::want` fetches that slide's figures and both
its neighbours' ahead of everything queued, so moving on is never the moment a
figure starts decoding.

## The numbers that shape the design

Measured on the radiometric deck (§68), not estimated:

| | |
|---|---|
| A 14-megapixel PNG, inflate plus texture build | **1.7 s** |
| `Sponsors.png`, probe against decode | 2.4 µs against 2.24 s |
| Opening the 44-slide deck, before any of this | 50 s |
| — after removing the double decode and parallelising | 13 s |
| — after deferring everything but slide one | **0.6 s** |
| Peak memory walking the deck, before | 3.2 GB |
| — after the budget | **1.07 GB** |
| First detail window on a 100-megapixel figure | 2.45 s |
| Second, after panning | **5.7 ms** |
| Error against the source at presentation size, before | 1.114 luminance levels |
| — after exact-fit reduction | **0.460** |
| Error zoomed 8× past the stored resolution, before | 127.5 (uniform grey) |
| — with a detail window | **0.0** |

The 1.7 s is the number everything else is arranged around. It is never in front
of a presenter: the first slide is loaded before anything is shown, the
neighbours are fetched ahead, a figure not yet decoded leaves its slide drawing
without it, and an evicted one leaves a thumbnail.

## What this deliberately does not do

**It does not tile.** A window is one rectangle, which is enough because the
window is chosen from the viewport and a viewport is one rectangle. Tiling would
matter if windows had to be composed from a cache, which is the shape stage 8
would take.

**It does not cache to disk.** So the *first* look at a figure costs a decode,
and so does a look after the camera has pulled back and the pixels were
released. Both are two seconds on a worker thread with something already on
screen. The alternative is holding 400 MB against the chance of a second look,
or writing a pyramid format; ADR-0014 records why neither has been done.

**The SVG side reads presentation attributes, inline `style`, and `<style>`
sheets.** A `<path fill="red">` gets a red fill, and so does a `<path
style="fill:red">`, and so does a `<path class="land">` under `.land { fill:
red }`. Where an element is reached by more than one, the cascade's own order
decides: an attribute loses to a sheet, a sheet loses to an inline `style`, and
within a sheet the more specific rule wins and then the later one. `fill`,
`fill-rule`, `fill-opacity`, `stroke` and its properties, `opacity`,
`clip-path`, `display` and `visibility` are all read from any of the three;
`display:none` on a layer hides it and its descendants, which is how Inkscape
writes a hidden layer.

**A selector is a compound, and nothing more.** An element name or `*`, any
number of `.class`, an `#id`, run together (`path.st0`), several to a block
separated by commas. That is what drawing programs write: Illustrator's
"Internal CSS" is a sheet of classes, matplotlib's is one `*` rule. A selector
with a combinator (`g path`), a pseudo-class or an attribute test, and any
`@`-rule, is **reported by name and not applied** — to nothing, rather than to
the part of it that could be read, since `g.axis path` applied as `path` paints
every path in the figure.

The sheet was not read at all for a long time, and it was found by trying to
ship a figure. Commons's `BlankMap-World.svg` is public domain and 2213 paths,
which looked ideal for an example — and rendered as a single black blob, because
every fill in it comes from a stylesheet. Nothing warned: the file parsed, the
paths were all there, and each drew correctly in the colour the specification
says to use when nobody says otherwise. The first version of this note said
supporting it "is not large, and it is not done". It was about two hundred
lines.

**A `<clipPath>` clips to everything inside it.** Shapes directly inside it,
shapes inside a `<g>`, shapes with a `transform` of their own, a `<use>` of a
shape defined elsewhere, and a `transform` on the `<clipPath>` itself — each
carried into the clip's own coordinates and unioned. A child with `fill="none"`
still clips: a clip is cut from what its contents *cover*, not from how they are
painted. Only the first of those used to work; the rest produced an empty union,
which was read as "no clip", so the figure was drawn unclipped with nothing
reported — and `<clipPath><use/></clipPath>` is how Illustrator writes every
clip it exports.

**What is said about rather than drawn**, each reported once per file, by name:

- `stroke-dasharray` — dashed and dotted lines are drawn **solid**. There is no
  dasher.
- `marker-start`, `marker-mid`, `marker-end` — arrowheads and point symbols
  drawn with markers are **missing**.
- `clipPathUnits="objectBoundingBox"` — the clip is dropped and what it clipped
  is drawn whole. Read as user units it would be a clip one unit square, hiding
  the figure.
- `clip-path` on something *inside* a `<clipPath>` — the inner clip is ignored;
  it would need two paths intersected as geometry.

The first two are open work rather than decisions. In a scientific figure a
dashed line is usually a different *kind* of line, and one drawn solid without a
word would be the figure saying something its author did not.

**Number lists are read the way path data is.** `transform`, `points` and
`viewBox` take numbers under the `d` attribute's grammar: `translate(10-5)` is
two numbers, as a minifier writes it. A token that is not a number fails the
whole list — `scale(2 x)` used to lose the `x` and become a uniform scale by
two, a transform the file never asked for.

**It does not touch the GPU.** Level selection, sampling and residency are all
in the software path, so a headless render, a PDF export and a golden test all
behave identically to the live renderer (§64). A GPU backend gets to use the
same decisions rather than making its own.

## What to be careful of when changing it

- **`sample_color` is the hot path.** It is called once per covered device
  pixel. The detail-window test there is four comparisons and a multiply, which
  is affordable; anything more is not.
- **Release is keyed on `magnified`, not on `wanted`.** See above.
- **An export must not shed.** `Compiled` defaults to `usize::MAX`, and only a
  `Session` sets a real budget. A shed texture exports at the resolution it was
  shed to, which would be a silently worse PDF.
- **`Texture::size` is the stored size and `source_size` the authored one.**
  Layout must use the second: an image placed at `width: 5.8in` derives its
  height from the aspect ratio the file has, which must not shift because
  storage happened to round differently.
