# Export

Turning a presentation into a file somebody else can open.

Covers `stage-export-pdf`. AGENTS.md §27, §56, §61; ADR-0008.

---

## Which way round it goes

```text
    Content  ─►  layout  ─►  Scene  ─┬─►  renderer  ─►  window, PNG
                                     └─►  exporter   ─►  PDF
```

§61 is emphatic about the direction: this is not a PDF that happens to be shown
live, it is a scene that can also be written out. The exporter walks the *same*
retained scene the renderer draws, in the same order — so an exported handout
cannot describe a slide the presenter never saw.

The whole export is driven through a `Session`, for the same reason the
regression harness is. The pages come from the code that shows the talk,
including the state machinery, so a bug in one is a bug in both rather than a
divergence between them.

## One page per state

§50 claims a static deck and a live presentation are two representations of the
same scene. Export is where that becomes a file: a slide with three steps
exports as four pages. That is exactly what the reference decks are today — the
same figure several times, each with one more annotation — so converting a deck
to states loses nothing in the handout.

`deck pdf [file]` writes it.

## What survives

| | |
|---|---|
| Paths, fills, strokes, joins, caps, miter limits | vectors, exactly as drawn |
| Text, mathematics included | text, against an embedded `Type0` font. See below |
| Colour emoji | vectors, in colour — one filled outline per layer. See below |
| Images | embedded once, shared across pages, with a soft mask where there is alpha |
| Transparency | `ExtGState` constant alpha, shared between shapes that use the same value; a faded group of several things is a transparency group. See below |
| Transforms | one `cm` per node |
| Clips | `W n`, or `W* n` for an even-odd clip rule |
| Links | `/Annots` link annotations with a percent-encoded `/URI` action (§13), over the region `Scene::links` gives — what the runtime tests a click against. A URL the window would refuse to open is left out, and reported |
| Slide order | page order |

### Text is text, where the font allows it

Layout lowers every glyph to a filled outline, and puts *beside* it a `TextRun`
saying what those outlines are: the font, the glyph ids, where each sits along
the baseline, and the characters it came from (§16). Both readings are in the
scene, so a text node can be exported either way.

**With a font**, the exporter writes `BT`/`Tf`/`Tm`/`TJ` against an embedded
composite font and skips the outlines beneath the node. The handout can then be
selected, searched and copied out of, which for a scientific document is the
difference between a paper and a picture of one.

**Without one**, it writes the outlines, which is exact — the exporter and the
rasterizer then draw identical geometry — and is what the whole file used to be.

Two things decline a font, neither an error and neither worth a diagnostic,
because the page looks the same either way and there is nothing for a presenter
to do about it:

- a licence that forbids embedding, read from `OS/2.fsType` rather than assumed;
- a `CFF ` table the converter below cannot read — one that is already CID-keyed
  among them.

PostScript outlines were the third for a while and are not any more.
`FontFile3`/`CIDFontType0` is what they need, poppler draws that correctly, and
Ghostscript resolved one letter in twenty-eight of a *name-keyed* CFF to the
wrong glyph however correctly the wrapper was written. So the driver converts
the table to a CID-keyed one (`stage_text::to_cid_keyed`) before handing it
over, and mathematics — set in New Computer Modern Math — exports as text like
everything else. ADR-0008 has the reproduction.

The layered glyphs of a colour emoji never reach the question: they carry no
run, so the exporter needs no rule about them.

Two details are worth knowing.

**Positions come from the run, not the font.** `TJ` takes strings and
displacements; after each glyph the pen advances by the font's own width, and
wherever layout put the next glyph somewhere else the difference is written out.
Kerning, tracking, a justified space and a mathematical gap therefore survive
exactly, and a disagreement about a width moves nothing.

**The `ToUnicode` map comes from the shaper's clusters**, not from the font's
`cmap` reversed. A ligature is one glyph standing for two characters and a mark
is one standing for none, so the reverse map is wrong wherever shaping did
anything.

Fonts are embedded whole rather than subsetted — about 400 KB each as a
`FlateDecode` stream. Beside a deck of figures that is nothing (the radiometric
port went from 104 MB to 106 MB); beside a deck of eight text slides it is most
of the file (the demonstration deck went from 309 KB to 1.9 MB). ADR-0008 says
why subsetting is a subsystem rather than a detail.

### A page is the whole slide

A state may frame an object closely — that is what `look_at` does — but the
exported page shows the whole slide. A PDF page is a fixed rectangle and a
reader can zoom it; cropping each page to whatever the camera was doing would
give a handout of inconsistent framings, and lose the surrounding context that
made the zoom mean something. The camera is a *view*, and a page carries
content.

### Clipping, colour emoji and video, which are exported

This section used to say none of the three was, and each has since landed.

**Clipping** is a `W n` — or `W* n`, since the scene carries the clip's fill
rule and the distinction is a real one: a clip path holding two same-wound
circles is a disc under the non-zero rule and an annulus under even-odd. It is
written after the node's `cm`, because a clip is in the node's own coordinates,
and inside the `q`/`Q` pair, which is what makes clips compose down the tree the
way `TernaryArrow.svg` needs (ADR-0007).

**Colour emoji** export as vectors, in colour. Layout gives each COLR layer its
own fill and attaches no `TextRun` to any of them — one glyph drawn five times
in five colours is not a letter anybody selects — so they arrive at the exporter
as ordinary filled paths and need no rule of their own. Nothing is diagnosed
about them, and nothing should be.

**Video** exports the frame that was showing, as an image, which is what §27
asks of a dynamic object. A `Video` node and an `Image` node take the same path
here; the only difference is upstream, in who last wrote the pixels.

### A faded group fades as one thing

A node with an opacity below one and **more than one painted thing under it**
is written as a transparency group: its subtree is painted at full strength into
a form XObject carrying `/Group << /S /Transparency >>`, and the form is painted
once with the group's alpha in `ca`.

That is the rule both renderers follow (`stage_render::scene_render`, "Group
opacity needs a layer"), stated a second time in `content::painted_descendants`
because this crate does not depend on a renderer. One painted thing cannot
overlap itself, so a faded group of one is written the cheap way — its opacity
multiplied down to the leaf — and is exact.

**This used to be listed under "what is not exported"**, with the claim that a
constant alpha per leaf "is what the software renderer does, so an exported page
matches what the presenter saw". It had been true once and stopped being true
when the renderer grew layers. The case it gets wrong is the §12 stack dimmed by
a step: a figure with a black panel over it, in a group at half strength. On
screen the panel hides the figure and the pair fades together; a leaf at a time,
each at half, the figure shows *through* the panel. The handout then disagreed
with the talk about the one thing the step was for.

The mechanics, since they are what a reader will trip on:

- **`/BBox` is the subtree's bounds in the coordinates the group is invoked
  in**, which are its parent's: `local_bounds` through the node's own transform,
  plus a point. The form's content carries the node's own `cm`, so it is the
  same operators the node would have written in line.
- **Each group has a resource dictionary of its own** and draws with the same
  names the page does — `/GS0` is one graphics state wherever it is written — so
  the dictionaries are built from the same three pieces.
- **A group offers only the groups opened after it.** Groups are numbered as
  they are opened, so one drawn inside another always has the larger number;
  each dictionary names `/Gx{n}` for the later ones only, and no dictionary can
  reach its own stream by any route.

`a_reader_draws_a_faded_group_the_way_the_slide_showed_it` asks poppler rather
than the file: the overlap of a red figure and a white panel at half strength
has to come back neutral grey, not pink.

### What is not exported

- **Subsetted fonts.** See above: whole files, because subsetting is a font
  writer.

## The file

`object.rs` owns the container: indirect objects, streams, the cross-reference
table, the trailer. ISO 32000-1 clauses 7.3 and 7.5, which is a small enough job
to own outright (§1).

Two details worth knowing:

- **Forward references are reserved and filled.** A page names its content
  stream, which cannot exist yet. An id that is reserved and never filled is a
  panic when the file is written, not a corrupt file somebody opens next week.
- **Streams are deflated**, using this project's own encoder — a PDF's
  `FlateDecode` filter *is* zlib, so the one written for PNG export works
  unchanged. Streams under 64 bytes are left alone: the header costs more than
  it saves, and an uncompressed stream can be read in a text editor.
- **A figure costs what it is worth on the page.** A JPEG goes in as the file it
  is (`/DCTDecode`), byte for byte, when any reader will see the same picture in
  it (`stage_image::jpeg::portable`). Anything else has PNG's row filters put on
  it before it is deflated, and is one channel if it is grey. And a figure more
  than twice as fine as 300 pixels to the inch, at the largest any page draws
  it, is reduced by a whole number first; a pane zoomed into it counts as
  drawing it larger. A photograph is only reduced when it is drawn so small
  that its raw pixels then take less than the file, since there is no JPEG
  encoder here to write it smaller. The demonstration deck went from 27.6 MB to
  9.1.
- **The file can describe itself.** `metadata.rs` writes what a deck gave
  `Deck::metadata` into a document information dictionary (named by the
  trailer's `/Info`) and an unfiltered XMP stream (named by the catalogue's
  `/Metadata`), the same text in both; standard keys go to `dc:` and `pdf:`,
  custom ones to `pdfx:`. Nothing is on a page. With no entries neither object
  is written and the file is byte for byte what it was before.

`content.rs` owns the page: one flip at the top of every content stream, so
everything after it writes scene coordinates unchanged. A scene is y-down from
the top-left and a page is y-up from the bottom-left, and doing that per node
would mean every glyph outline carrying its own sign confusion.

## What it refuses, and says so

§34's rule is that nothing a sentence could cover is allowed to be silent or
fatal. Four things reach the exporter that a sentence has to cover, because a
deck computes (§15b) and arithmetic produces all four:

| | |
|---|---|
| a page with no area, or a non-finite one | refused outright: a `/MediaBox [0 0 0 0]` is a legal rectangle every reader draws nothing into, so the file opened as blank sheets and the export reported success |
| a bitmap whose buffer does not match its stated size | that figure is declined, like one the caller could not supply at all — the alternative is an image stream the dictionary above it lies about |
| a group nested deeper than 512 | that subtree is dropped. The walk is recursive, and about twelve hundred groups took the stack with it: no file, no diagnostic, no process |
| a coordinate that is not finite | written as `0`, which is what keeps the file readable, and **counted**. One sentence per document, because a `NaN` in a transform reaches every coordinate under it |

Each is a `problems` entry, which `deck pdf` prints. None of them fails the
export: a deck with one bad figure should still produce a handout.

## Verification

Three layers, each catching what the others cannot.

**Unit tests** on the file structure: that the cross-reference table points at
every object, that entries are the twenty bytes clause 7.5.4 requires, that the
trailer's `/Size` agrees with the table, that every stream's `/Length` reaches
its `endstream`, that a link's rectangle is in page coordinates rather than the
scene's, that a figure is embedded once however many pages use it, that a hidden
node is absent, that a dimmed one carries its opacity.

Those first four go through one door — `exported(..)` in the test module, which
calls `export` and then `assert_well_formed` — rather than being a line each test
remembers to write. They were a line each test remembered to write, and two of
forty-six remembered: a fault in the container would have been caught by whichever
two happened to exercise it and by nothing else.

**Round-tripping the streams**: the tests inflate the content streams and read
the operators back, which is also the only check that what was written can be
read at all.

**An independent rasterizer.** §56 asks for exported PDFs to be compared against
the live renderer. Rasterizing the PDF with this project's own code would only
prove it agrees with itself, so the comparison goes through `pdftoppm` from
poppler — a test-only dependency exactly parallel to the Typst oracle, and one
the test skips rather than fails without.

**Absent and refusing are not the same answer**, and conflating them cost this
layer everything it is for. `rasterise` returned an `Option`, and the `None`
meant both "poppler is not installed" and "poppler would not open the file" — so
an export that no independent reader would accept stood the test down with the
sentence a machine without poppler gets, and the suite reported green. It is
three outcomes now: pages, a stand-down, or a failure quoting what the tool said.
The same split applies to `pdftotext`, and to `gswin64c` in `cff_pdf.rs`, where
an `export_pdf` that exited non-zero was additionally reported as the *font*
being unavailable.

The metric is **mean absolute channel difference over the whole frame**, not any
single pixel: the worst pixel between two rasterizers is always 255, on the edge
of some glyph, and says nothing. At 100 dpi the demonstration deck's six pages
differ by 1.5 to 2.6 counts out of 255, which is antialiasing. A missing figure,
a wrong colour, a flipped page or a lost state lands in the tens.

The resolution matters and was chosen by measurement. At 30 dpi the same pages
differed by 4.3 to 5.1 — the frame is mostly glyph edge at that size, and the
disagreement about edges swamped everything the test was for.

## What this caught

Worth recording, because it is the argument for the third layer existing:

- **Images ignored inherited opacity.** Shapes applied it; images did not. A
  figure dimmed by a state (§20) exported at full strength, so the page showed
  something the presenter never did. Invisible in every structural test, obvious
  in a rendered page.
