# ADR-0006: Font parsing and shaping scope

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §6, §7, §5.3; ADR-0005

## Context

§6 says font handling "must be treated as a major subsystem" and demands
explicit font discovery and diagnostics rather than assuming a font exists
because it is on the developer's machine.

The reference decks constrain the scope precisely. They use Arial, Times New
Roman, Segoe UI Emoji (via fallback) and New Computer Modern Math. The scripts
involved are Latin, Greek, mathematical symbols and emoji. **No Arabic, Hebrew,
Indic or CJK appears anywhere**, which removes the single largest source of
complexity in text shaping.

## Decision: tables to implement

Required for Version 1:

| Table | Why |
|---|---|
| `head`, `hhea`, `maxp`, `OS/2`, `post`, `name` | Metrics, units-per-em, family identification |
| `hmtx` | Advance widths |
| `cmap` formats 4, 12, 14 | BMP, supplementary planes, and **variation selectors** — the ⛰️ in pres1 carries VS16 |
| `loca` + `glyf` | TrueType outlines (Arial, Times) |
| `CFF ` | Type2 charstrings. **Not optional** — NCM Math is CFF-flavoured, so without this no equation renders at all |
| `GPOS` pair positioning | Kerning. Arial and Times ship kern pairs that are visible at 60pt |
| `GSUB` ligature substitution (type 4) | `fi`/`fl` in Times |
| `COLR` / `CPAL` (v0) | Layered colour emoji — Segoe UI Emoji is COLRv0 |
| `MATH` | Constants, glyph variants and assemblies. See ADR-0008-adjacent notes in §7 |

Two rows of that table were narrowed after the work was done, and are recorded
here rather than quietly dropped:

- **The legacy `kern` table is deliberately not implemented.** Arial, Times and
  Segoe UI carry both it and GPOS; New Computer Modern Math carries **only**
  GPOS. Implementing the legacy table alone would leave every equation unkerned,
  and implementing it alongside GPOS is duplication for no font in use. The
  measurement is in the table at the top of `gpos.rs`.
- **`GSUB` single substitution (type 1) is not implemented either.** It was
  listed for "math alphabet mappings", which turned out to be wrong: the maths
  alphabets are reached through `cmap` as ordinary codepoints, and nothing in
  either deck asked for a type 1 lookup. Open rather than refused — it is
  another lookup type in `gsub.rs` if a font ever needs it.

Explicitly **out of scope** for Version 1: complex-script shaping (no Arabic
joining, no Indic reordering), bidirectional text, vertical writing, `CBDT`/`sbix`
bitmap emoji, `COLR` v1 gradients, and variable-font `fvar`/`gvar` interpolation.
Each is a clean later addition because the shaper is a pipeline stage, not a
tangle.

## Decision: shaping

A deliberately small shaper, in this order: cmap mapping (with variation
selector resolution) → GSUB substitution → advance from `hmtx` → GPOS
adjustment. This is sufficient for every glyph in both decks, and it is a real
shaping pipeline rather than a lookup table, so complex scripts can be added
later without redesign.

## Decision: discovery

Font discovery is ours, not DirectWrite's. §6 calls font handling a subsystem we
own, and DirectWrite would supply exactly the family matching, fallback and
metric resolution in question.

Resolution order, most to least specific:

1. Fonts bundled with the presentation package (§28) — highest priority so a
   package renders identically on any machine
2. `assets/fonts/` in the repository (NCM Math lives here)
3. System fonts, discovered by scanning `%WINDIR%\Fonts` and the per-user font
   directory, and reading the font `name` table for the real family name rather
   than trusting the filename

**Diagnostics are a requirement, not a nicety.** A missing font produces a
diagnostic naming the requested family, the fallback actually chosen, and the
source location that asked for it (§34). Silently substituting a font is how a
presentation looks wrong on the projector and right on the laptop.

## Fallback chain

Requested family → declared fallbacks → emoji font for codepoints in emoji
ranges → last-resort font. Fallback is per-codepoint, not per-run: pres1's
bullet list mixes Arial text with emoji in a single paragraph, so a run must be
splittable mid-paragraph when the primary font lacks coverage.

## Consequences

The CFF/Type2 interpreter is the largest single item here and gates all of
Phase 8. It is a stack machine with hint operators that can be parsed and
discarded, subroutine calls with bias, and `seac`-style accent composition —
tractable, but it must be scheduled as real work rather than assumed to fall out
of glyph parsing.
