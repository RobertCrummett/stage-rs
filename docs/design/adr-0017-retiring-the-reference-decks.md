# ADR-0017 — Retiring the reference decks

**Status:** accepted
**Date:** 2026-09-02

## Context

Two ported talks — `examples/ergodic` (44 slides) and `examples/radiometric`
(46) — had three jobs in this repository:

1. **Specification.** AGENTS.md §3 named them behavioural specifications and §48
   and §60 made porting them the definition of Version 1 being done.
2. **Regression suite.** Ninety of the 118 committed golden images were theirs,
   and six test files plus every performance benchmark drew on them.
3. **Fixtures.** A dozen tests reached into their `Figures/` directories for a
   PNG with alpha, a palettised PNG, a JPEG, an SVG with nested clip paths, and
   a directory to point a loader at.

They were also **the author's own unpublished work**: real survey data, real
figures, 154 MB of them, in a repository that may be shared.

Version 1 is done and both were ported in full, so job 1 is finished on its own
terms. The author's judgement on jobs 2 and 3 was that comparing against them
had become "old business, exhausted territory", and that the figures should not
be spread around.

## Decision

**Remove both decks, their figures and their golden images.** Replace what they
were load-bearing for:

| what they carried | replacement |
|---|---|
| a heavy, realistic workload for the benchmarks and the GPU census | `examples/stress`, a deck **generated** in a loop: 40 slides, 68 states, figures, equations, plots and named objects |
| a designed slide to compare against | `examples/demo`, which was always the §74 demonstration |
| PNG/JPEG/SVG decoder fixtures | `examples/assets`, public domain or generated here |
| an SVG with clip paths nested five deep | `tests/fixtures/nested-clips.svg`, written for the purpose |
| 90 golden images | the demo deck's 8, plus `check` run against every example deck on every commit |

## Why generated, for the workload

`examples/stress` is a better benchmark subject than a hand-written talk, not a
worse one:

- **The workload is stated in one place.** Forty lines say what a slide costs.
  Against a real deck, "what is being measured?" is answered by reading 46
  slides.
- **It does not drift.** Editing a talk changes the benchmark silently. This
  changes only when somebody edits the generator, and the diff says so.
- **It scales on purpose.** `SLIDES` is a constant. Doubling the workload does
  not mean writing twenty more pages.

What is lost is realism of *design* — nothing in it is arranged to be looked at
— and that is what `examples/demo` is for.

## Why the fixtures are better, not merely different

The decoder tests previously took their expected pixel values from .NET
`System.Drawing` run against a deck figure. That was sound, and it depended on
files nobody could regenerate.

`examples/assets/mark.png` is written from a formula by
`examples/assets/generate.py`, with **a different row filter on every row**,
cycling 0 to 4. Filter coverage is now deliberate rather than a property
somebody hoped a downloaded file had, the expected values come from a second
decoder written in Python for the purpose, and anyone can regenerate the file.
`spiral.png` adds a palettised real-world PNG, which nothing covered before.

## What this costs

**The visual regression suite is a quarter of the size it was.** 118 golden
images become 28. That is the real price, and it is not paid back by anything
above: `check` catches a missing figure, an unknown symbol and content off the
page on every example deck, but it does not catch a glyph moving two pixels.

Three things reduce the exposure, and none of them closes the gap:

- the demo deck's eight states are still compared exactly;
- `crates/render/tests/golden.rs`, the layout tests and the maths suite compare
  ink directly and were never about the reference decks;
- every example deck is built and run on every commit.

If this proves too thin, the answer is golden coverage for the numbered
examples — they are single-file decks, so it needs a harness that renders a
*built* deck rather than a linked one, which is why it was not done here.

## Alternatives rejected

**Keep them as regression tests only.** The figures are the author's, and a
regression suite is not a reason to keep redistributing somebody's unpublished
survey data.

**Keep the decks, replace their figures.** The slides are *about* those
figures; with public-domain planets in place of chargeability maps they would be
neither the author's talk nor a designed deck, and would still need every
caption rewritten.

**Synthesise a benchmark scene instead of a deck.** Three rectangles and a
gradient measure the rasterizer, not the system. The whole reason the reference
decks were used for timing is that a real slide has text, figures, mathematics
and transparency on it at once; `examples/stress` keeps that and drops only the
authorship.
