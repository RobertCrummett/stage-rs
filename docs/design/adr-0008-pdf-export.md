# ADR-0008: PDF export

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §27, §56, §61

## Context

§27 and §61 are emphatic that PDF is an *output*, never the internal format.
The exporter consumes the same retained scene the live renderer does, and must
preserve links (§13).

## Decision

A hand-written PDF 1.7 writer in `stage-export-pdf`, consuming
`stage-scene` directly — not the `RenderCommand` stream.

That distinction matters. The command stream is a rasterization plan: it has
already decided which glyph atlas entry to use and how a path is filled. PDF
wants the *semantic* level — a text-showing operator with a font and a string, a
path construction operator, a link annotation rectangle. Exporting from the
scene keeps text as text and paths as vectors, which is what §27's "static
objects should export as vectors whenever possible" requires.

## Mapping

| Scene concept | PDF construct |
|---|---|
| Slide | Page with `MediaBox` of 16x9 inches (1152x648 pt) |
| Path fill/stroke | `re`/`m`/`l`/`c` plus `f`, `f*` (even-odd), `S` |
| Transform | `cm` concatenation |
| Clip | `W`/`W*` followed by `n` |
| Text run | `Tf`/`Td`/`TJ` with an embedded subset font |
| Constant alpha | `ExtGState` with `/ca` and `/CA` |
| Image | `XObject`, `DeviceRGB`, `SMask` for the alpha channel |
| Link | `/Annots` entry, `/Subtype /Link`, `/A` with a `/URI` action |

Fonts are embedded as **subsetted CIDFontType2 (Type0)** with an `Identity-H`
encoding. Composite fonts avoid the 256-glyph ceiling of simple fonts, which the
math and emoji content would blow through immediately, and they map cleanly onto
the glyph-id-based output the shaper already produces.

## Deliberate simplifications for Version 1

- **Uncompressed content streams initially.** A DEFLATE *encoder* is a separate
  piece of work from the *decoder* PNG needs, and PDF accepts uncompressed
  streams. Files will be large; correctness lands first, then `FlateDecode`.
- **Colour emoji will not round-trip as colour.** COLR/CPAL layers have no
  direct PDF equivalent short of drawing each layer as a separate filled glyph.
  That is the eventual fix; until then emoji export monochrome, and the exporter
  emits a diagnostic saying so rather than silently degrading.
- **Dynamic objects export their current state** (§27) — a live plot exports the
  data it holds at export time. Video exports its current frame as an image.

## Verification

§56 asks for exported PDFs to be compared visually against the live renderer.
Since a PDF must be rasterized to be compared, and rasterizing it with our own
code would only prove we agree with ourselves, the check runs the exported PDF
through an independent rasterizer (Ghostscript is already installed on this
machine) and diffs against the software renderer's output for the same scene.
This is a **test-only** use, exactly parallel to the Typst oracle: it never
appears in the build or the runtime.


---

## What building it changed

**2026-08-27.** The exporter exists. Three things this ADR assumed turned out
not to hold, and one turned out to matter a great deal.

### Text is not text in a scene

The mapping table above promised *"Text run → `Tf`/`Td`/`TJ` with an embedded
subset font"*, and the font plan that follows it — subsetted `CIDFontType2` with
`Identity-H` — was the largest single piece of work this ADR foresaw.

None of it was written, because there is nothing to write it against. Layout
lowers every glyph to a filled outline before the scene exists: a `Scene` holds
`Group`, `Shape` and `Image`, and nothing else. §63's "preserve structure" stops
at `text → glyphs → outlines`.

So text exports as vectors. That is what §27 asks for in the same breath —
*static objects should export as vectors whenever possible* — and it is exact by
construction, since the exporter and the rasterizer draw identical geometry.

**What it costs is real and should not be soft-pedalled: the text in an exported
file cannot be selected, searched or copied.** For a scientific handout that is
a genuine loss. Recovering it needs a `NodeKind::Text` carrying font, glyph ids
and positions, which the renderer would consume as happily as the exporter —
and *then* the font embedding this ADR planned. That is the follow-up, and it is
a change to the scene model rather than to this crate.

The subsetting question changes shape with it: embedding whole font files is
legal and simpler, and Arial's embedding permissions would have to be read from
`OS/2.fsType` rather than assumed.

### A page is the whole slide

Not anticipated here, because states did not exist when this was written. A
state may frame an object closely; the exported page shows the whole slide. A
PDF page is a fixed rectangle and a reader can zoom it, while cropping each page
to whatever the camera was doing would give a handout of inconsistent framings
and lose the context that made the zoom mean something.

### Compression landed immediately, not later

*"Uncompressed content streams initially"* was the plan. It was unnecessary: the
DEFLATE encoder written for PNG export is exactly what `FlateDecode` wants, so
streams are compressed from the first version. The demonstration deck exports at
309 KB with a hundred-megapixel figure in it.

### The verification plan was right, and the resolution was not

Comparing against an independent rasterizer — `pdftoppm` rather than the
Ghostscript this ADR named, but the same idea — found a bug that every
structural test missed: **images ignored inherited opacity**, so a figure dimmed
by a state exported at full strength. Nothing about the file was malformed; the
page simply showed something the presenter never did.

The metric had to be chosen carefully. Comparing at 30 dpi, two rasterizers
disagreeing about glyph edges produced a difference of 5 counts out of 255,
where a genuine fault would have produced 10 — no room to distinguish them. At
100 dpi the same pages differ by 1.5 to 2.6, and the measurement means
something. A "visual comparison" is only a test if the tolerance was measured
rather than guessed.

---

## What the follow-up turned out to cost

**2026-08-28.** The section above ends by saying that recovering selectable text
needs a text node in the scene *and then* the font embedding this ADR planned.
Both are now built, and the file is text.

### The scene node was the easy half

`TextRun` sits *beside* the glyph outlines on the group that already held them:
the font, the glyph ids, each one's offset along the baseline, and the byte
range of the source it came from. Nothing about the geometry changed — every
golden image stayed byte-identical when it landed — because it adds a reading of
the outlines rather than replacing them.

Two things fell out of putting it there rather than in place of the outlines.
A consumer that wants the shapes is unaffected, so the renderer never had to
learn about it. And a run that *should not* be text — the layers of a colour
emoji, which are one glyph drawn several times in several colours — simply
carries no run, so the exporter needs no rule about emoji.

One thing had to move for it. A synthetic oblique used to be a shear on each
glyph; it is now a shear on the group. That is exactly equivalent, because a
shear about the baseline is linear in y alone and commutes with a translation
along x — and it is what lets a slanted run still be written as text, since a
reader's text matrix carries the same shear.

### Subsetting was dropped, deliberately

The decision above said *subsetted `CIDFontType2`*. Fonts are embedded whole.

Subsetting means rebuilding `loca`, `glyf`, `hmtx` and `cmap`, renumbering every
glyph, and following composite-glyph references so that an `é` does not lose its
accent. That is a font *writer* — a subsystem with its own correctness problem —
in exchange for file size, and §1's "own the core" is a reason to write one
eventually rather than a reason to write one now.

What it costs is measurable and worth stating: Arial is about 400 KB as a
`FlateDecode` stream. The demonstration deck went from 309 KB to 1.9 MB, because
three faces of Arial are most of it. The radiometric deck went from 104 MB to
106 MB, because a hundred megapixels of figures are most of *that*. So the cost
is a constant, and it is only visible on a deck with nothing else in it.

`OS/2.fsType` is read rather than assumed, as the note above said it would have
to be. It is the designer's statement about what may be done with the file, and
a font that forbids embedding falls back to outlines with no diagnostic — the
page looks identical, and there is nothing for a presenter to act on.

### PostScript outlines were the line that had to be drawn

A CFF-flavoured OpenType font is embedded through `FontFile3` and a
`CIDFontType0` descendant, not `FontFile2` and `CIDFontType2`. Writing one as
the other produces a file readers accept and then draw nothing from, which is
the worst available outcome.

So the exporter declines CFF and those runs stay outlines. In practice that
means mathematics, which is set in New Computer Modern Math — exactly what this
ADR's original "colour emoji and mathematics stay vectors" said, arrived at for
a different reason than expected. The remaining work is one more embedding path,
not a change to anything above it.

### Positions come from the run, not from the font

`TJ` takes strings and displacements, and the obvious implementation writes a
string and lets the font's own advances carry the pen. This does not: after each
glyph the pen advances by the font's width, and wherever layout put the next
glyph somewhere else the difference is written out explicitly.

That makes the exported page agree with the rendered one whatever the widths
say — kerning, tracking, a justified space and a mathematical gap all survive
without the exporter knowing which is which. It is also why the verification
number *improved*. The independent-rasterizer comparison ran between 1.5 and 2.6
counts per channel with text as outlines, and runs between 1.2 and 2.2 with text
as text, against the same tolerance of 4. Two rasterizers now disagree slightly
less, because one of them is no longer being handed a filled path where it
expected a glyph.

### `ToUnicode` cannot come from the font

The map from glyph back to characters is not the font's `cmap` reversed. A
ligature is one glyph standing for two characters and a mark is one glyph
standing for none, so the reverse map is wrong wherever shaping did anything.
It comes from the clusters the shaper recorded, which is the only place the
truth exists — and is the reason `TextRun` carries the source text at all rather
than only the glyphs.

---

## The PostScript half, and why it is not switched on

**2026-08-28, later.** The note above says CFF is "one more embedding path, not
a change to anything above it". The path is written. It is not switched on, and
the reason is worth recording in full, because the next person to look at this
will otherwise write it again.

### What was built

A `Font` carrying `postscript: true` is written as `FontFile3` with
`/Subtype /OpenType` under a `CIDFontType0` descendant, with no `CIDToGIDMap`
and no `Length1` — neither of which belongs to that pair. That is what
ISO 32000-1 §9.7.4.2 asks for, and it says that where the embedded CFF is not
CID-keyed, the CIDs are used directly as glyph indices. New Computer Modern
Math's CFF is name-keyed (no `ROS` in its top dictionary — checked, not
assumed), so `Identity-H` and the shaper's glyph ids line up with no mapping at
all.

### What two readers actually did with it

A one-slide deck with a line of Arial and a line of New Computer Modern Math,
exported and rasterised twice:

| | |
|---|---|
| `pdftotext` | both lines, correct |
| `pdffonts` | `NewCMMath-Regular`, `CID Type 0C (OT)`, embedded, `uni yes` |
| `pdftoppm` (poppler) | correct |
| Ghostscript | **the `u` of "outlines" drawn as a different, smaller glyph, dropped below the baseline** |

One glyph out of twenty-eight. Embedding the bare `CFF ` table as
`/Subtype /Type1C` instead of the whole `.otf` as `/Subtype /OpenType` changed
nothing except to make poppler warn (*"Mismatch between font type and embedded
font file"*), which places the fault in the CID-to-glyph resolution rather than
in the wrapper.

### The conclusion

Poppler follows the specification here and Ghostscript does not, and that is
not the useful question. A handout that renders wrong in a major reader — and
in everything built on it, which includes a good deal of printing — is not a
handout, and being right about the specification does not make it one.

The fix producers actually use is to convert a name-keyed CFF to a **CID-keyed**
one on the way in: add `ROS`, build `FDArray` and `FDSelect`, rewrite the
charset in CID form and move the private dictionary. That is a CFF *writer*,
which is the same shape of subsystem as the subsetter this ADR already deferred,
and the two would share most of their machinery.

### The writer, and what happened when it was built

`stage_text::to_cid_keyed` now does the conversion: `ROS`, a CID charset, an
`FDSelect` sending every glyph to a single font dictionary, and an `FDArray`
holding the private dictionary the top dictionary used to carry. Charstrings
and subroutines are copied byte for byte, so no outline is re-encoded and none
can be got wrong. Every offset is written in the five-byte form regardless of
magnitude, which fixes the dictionary lengths before their contents are known
and makes the whole layout resolvable in two passes.

The CFF *parser* had refused CID-keyed fonts outright, so it was taught to read
them too — which is what allows the conversion to be checked by the engine's own
interpreter rather than by a second reader written for the purpose. All **8577**
glyphs of New Computer Modern Math draw identically before and after.

The exporter now writes a PostScript font as a bare CID-keyed `CFF ` table
under `/Subtype /CIDFontType0C`, which is the unambiguous construction for one.
`/Subtype /OpenType` says the stream is a whole SFNT container; the earlier code
satisfied that by embedding the whole `.otf`, and labelling a bare table that way
makes poppler warn.

### The defect could not be reproduced

Stated plainly, because it changes what this ADR is evidence for.

The failure above was found by eye, on this machine, before the writer existed.
Now that there is something to compare against, the same page was rendered by
both readers with the font embedded **both** ways — name-keyed under `/OpenType`
as before, and CID-keyed under `/CIDFontType0C` — and Ghostscript 9.54.0 and
poppler 24.04.0 agree with each other in both cases, to within 0.8% of the ink
on the page. Latin text and mathematical symbols alike. One hairline row differs
between the two readers by about a fifth of a line's ink, identically in both
embeddings, which makes it a rasterizer difference rather than a substituted
glyph.

So: either the Ghostscript on this machine has since been updated past the
fault, or the original observation was of something else. The honest position is
that **the CID-keyed embedding is adopted because it is the correct and
unambiguous construction, not because a failure was demonstrated against it.**
`crates/stage/tests/cff_pdf.rs` renders the same page with both readers and
compares them, so a regression in either direction would be caught by
measurement rather than by eye.

### Mathematics as text

The font writer was never the only thing in the way. A maths glyph carried no
`TextRun` at all, and two things were missing before it could:

**Which character is this glyph?** A font maps characters to glyphs and not the
other way, so `Cmap::characters` enumerates the map — walking format 4's
segments and format 12's groups — and the caller turns it round. Probing a
million codepoints would answer the same question in the time it takes to
notice. The maths font maps 4887 characters, and a test checks every one of
them against the forward lookup in three fonts.

**Which font is it?** It turned out to be in the chain already, under
`Role::Math`; only its index had to be found.

An equation's glyphs are placed one at a time by the maths layout, at sizes that
change mid-expression, so there is no run to gather them into: each glyph gets a
group carrying a one-glyph run. The tree that produces is the same shape prose
produces — a translated group holding scaled outlines — so the renderer and the
exporter both already knew what to do with it, and not one reference image
moved.

`pdftotext` on the demonstration deck returns the misfit equation as text:
`Φ = ∑ᵢ₌₁ⁿ (𝑑ᵢ − 𝑚ᵢ) / 𝜎² + 𝜆`. It is selectable, searchable and copyable, which
was the whole point.

### Two traps, both worth naming

**The measuring pass must not attach runs.** A text run's box is its line, so
`measure_content` ignores the ink underneath one (see
`docs/architecture/layout.md`). A maths glyph is placed by the equation rather
than by a line, so attaching a run during measurement made a placed equation
measure as *nothing* and land somewhere else. One reference image caught it.

**A test that skips is not a test that passes.** `extract` read `pdftotext`'s
output with `read_to_string`, and poppler writes a character outside the basic
plane as a surrogate pair in three-byte form — CESU-8, which Rust rejects. So
the read failed, the helper returned `None`, and every test using it printed
"skipped: pdftotext is not available here" and went green. It had been doing
that for as long as the deck has had non-BMP mathematics in it. Reading lossily
fixed it and immediately exposed a second thing the test had never checked: it
asserted a sentence that the reader wraps across two lines.

