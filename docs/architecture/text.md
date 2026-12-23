# Text

The `stage-text` crate: font files in, glyph outlines and positions out.

Required by AGENTS.md §69. Governed by §6 ("font handling must be treated as a
major subsystem"), ADR-0005 (size ladder, no hinting) and ADR-0006 (CFF is not
optional).

## The pipeline §6 mandates

```
font file → parser → glyph selection → metrics → shaping → positions → raster → atlas
```

§6 forbids collapsing any stage: "the renderer must not rasterize text into
screenshots during layout. Text must remain structured." The consequence that
shapes this crate is that **nothing here produces pixels**. `Font::outline`
returns a `stage_core::Path`, the same type a rectangle or an SVG figure
produces. Rasterization is the renderer's job, and the same outline serves the
software renderer, the eventual D3D11 backend and PDF export (§64: a layout
object must be able to exist without a GPU). `stage-text` has no dependency on
`stage-render`.

## Module map

| Module | Responsibility |
|---|---|
| `sfnt` | SFNT container: bounds-checked big-endian `Reader`, `Tag`, table directory |
| `metrics` | `head`, `hhea`, `maxp`, `hmtx`, `post`, `OS/2` — units per em, ascent/descent, advances, underline position, cap height |
| `cmap` | character → glyph. Formats 4 (BMP), 12 (full range), 14 (variation selectors) |
| `glyf` | TrueType outlines: quadratic contours, composite glyphs |
| `cff` | CFF/Type2 charstring interpreter — cubic outlines, subroutines, hint ops skipped |
| `name` | `name` table, with normalised family matching |
| `chain` | role-aware fallback across several fonts |
| `gpos` | pair kerning: coverage, class definitions, extension lookups |
| `colr` | COLR/CPAL layered colour glyphs |
| `shape` | the composition point: text + chain + role → positioned glyphs |
| `font` | the facade: one type over both outline formats |

`Font::parse` tries `glyf`, then `CFF `, and records which in `OutlineFormat`.
Callers never branch on it — `Font::outline` returns a `Path` either way. This
matters because the reference decks need Arial (TrueType) and New Computer
Modern Math (CFF) in the *same line of text*, and no caller should care.

### Cap height, and why layout asks for it

`Metrics::cap_height` reads `OS/2`'s `sCapHeight`, which only version 2 and
later carry, and `Font::cap_height` falls back to the outline of `H` and then to
seven tenths of an em. A zero is treated as absent: some fonts carry the field
and never fill it in.

Layout measures a **line** by it. For Latin copy the visible band runs from the
baseline to the capitals, and that is what makes leading the gap a reader can
point at. See `docs/architecture/layout.md` for what the three vertical
quantities are and how they compose.

The answer is **floored at a thousandth of a point**, because the doc comment
promises it is never zero and every branch that computes it multiplies by the
requested size. A deck writes that size as an `f64`, so it can be zero, negative
or `NaN`, and the promise held for none of them — a line of no height stacks a
paragraph on one baseline and a `NaN` takes every coordinate downstream with it.
Diagnosing a nonsense size belongs to the builder that accepted it; not handing
layout a zero belongs here.

### Why CFF is unavoidable

Recorded in full in ADR-0006. In short: NCM Math is CFF-flavoured OpenType, it
is Typst's default maths font, and §7 requires structured mathematics. There is
no TrueType-outline maths font with comparable coverage that is also
redistributable. A Type2 charstring interpreter is therefore a hard requirement,
not an optimisation.

## Fallback is role-aware, not a single priority list

No font covers what the decks contain, so §6 requires a fallback chain. The
obvious design — one ordered list, first font that covers the character wins —
is wrong, and it fails silently.

Measured coverage of the seven operators the decks actually use
(`cargo run -p stage-text --example coverage_probe`):

| | ∫ | ∑ | √ | ∞ | ≤ | ≥ | ≠ | ℋ |
|---|---|---|---|---|---|---|---|---|
| Arial | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — |
| NCM Math | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

Arial covers every operator. With Arial first, an equation draws its operators
from Arial and reaches the maths font only for the characters Arial happens to
lack — in a representative equation, exactly one. The result is a single
equation set in two typefaces, with no error, no diagnostic and nothing wrong in
any log. It was found by rendering a mixed-font line with each glyph coloured by
its source font, which is the only way it was ever going to be found: this is a
defect that exists purely in the output.

So `FontChain::resolve` takes a `Role` describing what the run *is*. A run of
mathematics consults `Role::Math` fonts first; prose consults `Role::Text`
first. A role is a **preference, not a restriction**: `FontChain::order`
visits every font exactly once for every role, so preference decides who wins a
contested character and can never narrow coverage. `order_visits_every_font_exactly_once`
and `preference_never_narrows_coverage` hold that property down.

This pushes a requirement upstream: the layout engine must tag runs with a role.
That is the right place for it — only the source language knows that `$...$` is
mathematics — and it is cheap, because §15's model already distinguishes maths
content from prose content.

`FontChain::uncovered` names the characters no font supplies, rather than
counting them, so §34's "missing glyph" diagnostic can quote the text.

## What goes into the chain: the request, then the document

`FontRequest` is the deck's stated *preference* — the family it defaults to,
what to fall back to, where to look. Order matters there, because it is the
fallback order.

It is not the whole set, and for a long time it was treated as though it were.
A family named anywhere else in the document — `text(..).font("Georgia")`, a
styled block — never reached discovery. The run was set in the default face, and
**there was no diagnostic**, because the chain had no Georgia in it to miss: a
family is reported missing when discovery fails to find it, and discovery was
never asked. That is the same silent-output failure as the role problem above,
arriving by a different route, and it is worth noticing that both were invisible
to every structural test.

`Content::families` walks the document for every family it names and the compile
appends those to the request. Appends rather than merges: a run naming a face is
not expressing a preference about what should happen to *other* characters, so
it must not reorder the chain.

The walk is an exhaustive `match` on `Item`. A variant added later that can
carry a text style will not compile until somebody decides whether its family
counts — which is the only mechanism that would have prevented the original
omission.

## Cuts are a second axis, and role outranks them

A run is *both* prose and bold. `Role` and `Cut` are therefore independent:
`Cut { bold, italic }` breaks ties **within** a role rather than replacing it.

The ordering rule matters more than it looks. A bold run must not be answered
by a bold *emoji* font before the regular text one — getting the typeface right
matters more than getting the weight right, and a chain that reversed this
would substitute wildly on any document whose bold cut happens to be missing.
`role_outranks_cut` holds that down.

A missing cut falls back to the nearest one by a distance that counts each axis
once, so italic answers a bold-italic request before regular does. A chain with
only the regular weight still answers every request — it just answers them all
the same way, which is what a font set without a bold cut can honestly do.

## Kerning comes from GPOS, not the `kern` table

Both mechanisms exist, and which to implement was decided by measurement rather
than convention:

| font | `kern` table | GPOS `kern` feature | pair subtables |
|---|---|---|---|
| Arial, Arial Bold, Times | yes | yes | 1, class-based (format 2) |
| Segoe UI | yes | yes | 6, mixed formats 1 and 2 |
| Segoe UI Emoji | yes | yes | 1, format 1 |
| New Computer Modern Math | **no** | yes | 2, format 1 |

The maths font ships no legacy `kern` table at all, so implementing that one
would have left every equation unkerned — the content §7 cares most about. GPOS
is therefore the only path implemented; the legacy table would be duplication.

Arial and Times reach their pair subtable through a **type-9 extension lookup**,
so extension resolution is not optional either.

`Gpos::parse` walks the feature list once and resolves the `kern` feature's
lookups down to concrete subtable offsets, following extensions. A query is then
a walk over a short `Vec` with a binary search inside each subtable, rather than
a re-traversal of the script, feature and lookup lists per glyph pair.

### How it was validated

A second GPOS reader was written in Python, independently of this one, and used
to extract every non-zero pair for two fonts covering both subtable formats:

- Arial — 115 pairs, class-based, through an extension lookup
- New Computer Modern Math — 413 pairs, two format-1 lookups

All 528 agree exactly. The check also runs in reverse: every pair the reference
does *not* list must kern to zero, which catches a reader that returns correct
values for real pairs while inventing adjustments elsewhere. Zero spurious
kerns.

That reverse check earned its place. A first scan of the maths font over glyph
ids 1-499 found no kerning at all and looked like a parser failure; the
independent dump showed its coverage starts at glyph 977 and lives in the
mathematical alphabets around 3525-5859. The parser was right and the scan was
too narrow.

Visual confirmation is `cargo run -p stage-render --example kerning`, which
draws each sample twice — nominal advances above, kerned below — with the
adjusted pairs picked out in colour and a rule at the unkerned end. In `AVATAR`
the highlighted pairs are exactly `AV`, `VA`, `AT` and `TA`; `AR` is correctly
left alone.

## Colour emoji are vector layers, not bitmaps

The decks use emoji in running text and as list markers, so §5.3's "where
technically feasible" is settled: they have to work. Drawn from `glyf` alone
they come out as flat grey outlines.

COLR expresses a colour glyph as an ordered list of *layers*, each an ordinary
glyph in the same font paired with a CPAL palette index. Nothing about it is a
bitmap, so §63 holds for emoji exactly as it does for text: `Font::color_layers`
returns glyphs and colours, the caller draws them the way it draws anything
else, and they scale, transform and export as vectors.

Segoe UI Emoji declares COLR **version 1** and lists all 3372 base glyphs in
*both* the v0 records and the v1 `baseGlyphList`. That duplication is how a v1
font stays renderable by a v0 reader, so consuming the v0 records is a supported
path rather than a shortcut around one. Not implemented: v1's paint graph —
gradients, per-layer transforms, blend modes. A glyph whose v1 form uses a
gradient renders as the flat-colour v0 approximation the font author supplied
for that purpose.

Layer counts are not small: 🌊 has 7 layers, 💻 has 6, and the font's maximum is
83.

### The byte order is the trap

CPAL colour records are **BGRA and non-premultiplied**. Reading them as RGBA
swaps red and blue, and the result still looks like emoji — which is why it is
pinned by a test that asserts meaning rather than field order: the lightning
bolt must be warm, the wave blue, the no-entry sign red, the check mark green.
Measured first layers: ⛔ `#F8312F`, ⚡ `#FF822D`, 🌊 `#26C9FC`, ✅ `#00D26A`.

Visual confirmation is `cargo run -p stage-render --example color_emoji`, which
draws the base outline above and the layered form below.

A layer may name palette index `0xFFFF`, meaning "use the surrounding text
colour". That is reported as `None` rather than resolved to black, so the caller
can honour it.

## Ligatures

GSUB lookup type 4, `liga` only. `crates/text/src/gsub.rs` reads the same way
GPOS does, because the two tables share a header: script list, feature list,
lookup list, at the same offsets. Resolved once at parse time into a short list
of subtable offsets, so shaping is a lookup rather than a re-traversal.

Shaping is two passes now rather than one. A ligature has to see the glyphs
*after* the one being placed, and a single pass over characters has already
committed to drawing the `f` by the time it learns an `i` follows. So: resolve
every character to a glyph, then walk that list substituting, kerning and
positioning.

Three rules worth stating:

- **Longest wins.** The spec calls a ligature set merely "ordered" and does not
  promise longest-first, so taking the first match would give `fi` + `i` for
  "ffi". Taking the longest across every subtable costs a handful of
  comparisons.
- **Never across a font boundary**, for the same reason kerning is not: one
  font's table has no business claiming another font's glyphs.
- **Lookahead is capped at eight glyphs.** Four is the longest anybody ships.
  Unbounded lookahead would make shaping quadratic in the length of a run, for
  no font that exists.

### What this does *not* fix, stated plainly

It was built after looking at `fi` and `ffi` colliding in Times New Roman at
96pt and concluding a ligature would fix it. **It does not**, because *Windows
Arial and Times New Roman ship no Latin ligatures at all* — their `liga`
lookups cover Arabic and Armenian, and there is no `fi` glyph to substitute.
The collision in Times at display size is simply how that face sets those
letters.

So both reference decks are byte-identical with this in, which is the honest
measure of its effect on them: nothing. It pays off for a deck set in Calibri
or Constantia, or one that bundles a serif with a proper `liga` (§28), and it
costs nothing at runtime for a font without the feature.

Verified against fonts that do have it rather than asserted: Calibri gives
`fi` → one glyph, `ffi` → one glyph over three, `fl` → one, and invents nothing
for `if`.

## Shaping is where the crate composes

`shape(chain, text, size, role) -> ShapedRun` is the API layout calls, and the
only one it needs. One call resolves every character through the role-aware
chain, applies GPOS kerning, expands COLR glyphs into their layers, and reports
what nothing covered. What comes out is a list of `PositionedGlyph` — font
index, glyph, x offset, size, optional colour, source cluster — which the
renderer draws exactly as it draws any other vector content.

Two rules in it are worth stating because they are invisible when right and
subtle when wrong:

- **Kerning never crosses a font boundary.** A pair adjustment is a property of
  two glyphs *in one font*; applying Arial's metrics to a maths glyph would be
  meaningless. The shaper clears its kern state whenever the font changes.
- **An uncovered character advances by nothing.** Not by a guessed width, and
  not by a `.notdef` box. The gap in the output is then honest about what
  happened, and `ShapedRun::missing` names the characters so §34's diagnostic
  can quote them.
- **Whitespace and control characters are exempt from that report, on both
  sides.** No font maps U+000A and none is supposed to: a line break is not a
  character anybody draws. `FontChain::uncovered` had always skipped them and
  `shape_in` had not, so the same string gave two different answers depending on
  which was asked — and a live process ending a value with a newline produced
  "no font contains U+000A", a message naming a real gap in a real font about
  which the author could do precisely nothing. A tab, a carriage return and a
  `NUL` are the same story. They advance by nothing either way; what changed is
  that neither side now calls that a missing glyph.

The order the chain is consulted in is computed **once per run**, not once per
character. It depends on the run — its role, its cut, the family it names — and
never on the character, and building it allocates a `Vec` and does a linear
membership test per font. `FontChain::resolve_along` is the shape that takes an
order already computed; `resolve_in` is written in terms of it, so the two
cannot disagree.

`PositionedGlyph::cluster` is the byte offset of the source character. §66 asks
that source-level semantics survive into the scene; this is the thread that
later lets a caret, a selection or an error message point at the right
character after shaping has rearranged everything.

`ShapedRun::fonts_used()` exists because "more than one font in a run of
mathematics" is exactly the signature of the fallback defect above, and it is
worth being able to assert against cheaply. `an_equation_shapes_from_a_single_font`
does.

Not here, and deliberately: line breaking, bidirectional reordering,
complex-script shaping. A `ShapedRun` is one run of one role on one line;
deciding where lines end needs column widths and belongs to layout.

Ligatures **are** here — `liga` through `gsub.rs`; this sentence listed them as
absent long after they were implemented. So are variation selectors: a selector
following a character is resolved against the font's cmap format 14 subtable and
consumed with it, so `⛰️` asks for the presentation it names and U+FE0F is never
reported as a character no font covers.

Visual confirmation is `cargo run -p stage-render --example shaped_text`, which
drives kerned Latin, an equation, inline colour emoji and an uncovered
character through one `shape()` call each.

## Deliberately absent, and why

- **Hinting.** ADR-0005: we render at presentation sizes on high-DPI displays
  with analytic anti-aliasing. Hinting solves a problem we do not have, and its
  bytecode interpreter is a large attack surface for a visual gain of nothing.
- **Rasterization.** Belongs to `stage-render` (§64).
- **Substitution (GSUB).** *Done since* — `gsub.rs`, lookup type 4 through
  type-7 extensions, the `liga` feature only. The groundwork this section
  predicted was real: coverage tables and extension lookups came straight from
  `gpos`. Still absent: `dlig`, `clig`, and types 1/2/3.
- **Mark attachment** (GPOS types 4-6). Present in these fonts, used for
  diacritics, which the decks do not have. Another lookup type in `gpos`, not a
  rewrite.
- **Contextual kerning** (GPOS type 8). Arial, Times and Segoe UI each carry
  dozens of type-8 subtables inside their `kern` feature. We skip them, so a
  handful of context-dependent pairs stay at their pair-adjusted value. Named
  here rather than implied to be covered.
- **COLR version 1 paint graphs.** Gradients, per-layer transforms and blend
  modes. The v0 records are implemented; see the COLR section above.
- **The legacy `kern` table.** Both it and GPOS exist in Arial, Times and Segoe
  UI; New Computer Modern Math ships **only** GPOS, so the legacy table would
  leave every equation unkerned — the content §7 cares most about. GPOS is
  therefore the required path and the legacy table is pure duplication. See the
  table at the top of `gpos.rs`.
- **GSUB types 1, 2 and 3** — single, multiple and alternate substitution. Type
  4 (ligature) is implemented; the others are not reached by any deck here.

**Not** absent, though this list said so until it was checked: the `MATH` table
is parsed and consumed — constants, variants, assemblies and italic corrections
— by `math.rs`, and `liga` ligature substitution by `gsub.rs`.

## Known coverage gaps

Unicode subscripts (U+2081 and friends) are **not in the maths font**, though
Arial has them, so prose sets one and mathematics does not. This is correct
rather than a bug: mathematical layout positions a scaled-down regular digit,
which is Phase 8's job. Pinned by test so it is not re-diagnosed as a `cmap`
defect later.

It is also the clearest example of the asymmetry worth knowing about here.
**Prose has the whole chain; mathematics has one font.** `Context` is built on
`math.font` alone, because a maths glyph carries `MATH`-table metrics that only
that font has — an italic *x* borrowed from Arial would sit at the wrong height
and take the wrong italic correction. The consequence is that a character prose
renders happily can vanish from an equation, and for a long time it vanished
*silently*: the layout comment said uncovered characters were "reported by the
text layer's diagnostics", and mathematics never passes through `shape_in`.
`Context::missing` records what it could not set and the caller reports it. Of
eight probed characters, three are in the chain but not the maths font.

## Testing

Parser correctness is unit-tested per module against the real font files.
Chain behaviour is tested in `tests/coverage_overlap.rs`, which asserts the
property that matters — *an equation resolves to a single typeface* — rather
than any particular font's coverage. A test that needs a *system* font stands
down through `stage_testkit::skip` when that font is absent, so the suite stays
green on a machine without the Windows font set — but a test that needs the
**vendored** maths font fails instead, through `stage_testkit::required`,
because that file is committed here and its absence is a broken checkout rather
than a machine without it. The distinction is the difference between a suite
that reports what it could not run and one that reports green for not running.

Visual confirmation is `cargo run -p stage-render --example font_fallback`,
which renders the same equation as a text run and as a maths run with glyphs
coloured by source font. Numbers in a log would not have caught this; the render
did.

### A font is untrusted input, and the suite says so

`discover` walks the system font directory and the chain falls back through
whatever it finds, so **every font on the machine is an input** — including the
broken one an installer left behind and the one a font editor half-wrote. The
reader must return an error, never panic, never hang and never allocate
unboundedly, on any bytes at all.

Each module's unit tests damage one structure in one way, which is how a
*specific* bound gets tested. `tests/hostile_fonts.rs` is the other half: it
takes the fonts that really work, applies a seeded set of single-byte mutations
and truncations, and runs the whole pipeline over each mutant — `Font::parse`,
`characters`, `outline`, `kern`, `ligature`, `cap_height`, `shape`. 6912 mutants
over three fonts, of which 6147 survive `Font::parse` and exercise everything
after it, in 0.56 s. It runs on a thread with a **512 KiB stack**, because the
failure it is looking for is recursion and a generous stack hides exactly that,
and under a wall-clock bound, because "did not panic" is not a useful claim
about a reader that takes a minute per glyph.

The bounds that sweep and its neighbours protect, each of which was a hang or a
panic before it existed:

| where | the bound | what it is for |
|---|---|---|
| `cff.rs` | `MAX_SUBR_CALLS` | the depth cap bounds nesting, not branching: ten subroutines each calling the next ten times is 10^9 calls inside the specification's own depth limit |
| `glyf.rs` | `MAX_COMPONENTS` | the same argument for composite outlines, which is where it was first made |
| `cmap.rs` | `MAX_ENUMERATED`, and refusing an overlapping segment | 4000 format 4 segments each claiming the whole plane enumerate 262 million entries from a table a few kilobytes long |
| `coverage.rs` | a checked add | `startCoverageIndex` plus the offset into the range overflows a `u16`, which in a debug build is a panic |
| `math.rs` | `MAX_ASSEMBLY_PARTS` | `partCount` is a `u16`, and the assembly search rebuilt the sequence for each of 256 candidate repeat counts |

Every one of those numbers is far past what a real font uses, and the comment
beside each says which real font it was measured against.
