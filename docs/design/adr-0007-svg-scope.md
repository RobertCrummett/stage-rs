# ADR-0007: SVG subset, scoped from the actual assets

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §9, §44

## Context

§9 requires SVG be parsed into the project's own scene representation rather
than displayed through an opaque external renderer, and asks that the parser be
modular so features can be added later.

Rather than guess at a subset, all three SVG assets used by the reference decks
were inspected in full. The scope below is what they actually need — §3 treats
the decks as executable specifications.

## Required subset

From `PieChart1.svg` and `PieChart2.svg`:
- `<svg>` with `width`, `height`, `xmlns`, `overflow`
- `<g>`, `<rect>`, `<path>`
- Path commands `M`, `L`, `C`, `Z` (absolute and relative forms)
- `fill`, `fill-rule="evenodd"`, `stroke`, `stroke-width`, `stroke-linecap`,
  `stroke-linejoin`, `stroke-miterlimit`

From `TernaryArrow.svg`:
- `<defs>`, `<clipPath>`, `clip-path="url(#id)"` — **nested five levels deep**
- `<use xlink:href="#id">`
- `transform="matrix(a b c d e f)"`
- `preserveAspectRatio`
- `<image>` carrying a **base64 data URI containing JPEG**

From `rgb.svg`:
- XML declaration and `<!DOCTYPE>` (must be skipped, not choked on)
- `viewBox`, `enable-background` (parsed and ignored)
- `<image>` carrying a **base64 data URI containing PNG**

## Consequences that are easy to miss

- **`<rect>` with no `fill` attribute defaults to black.** Both pie charts open
  with a full-canvas unfilled `<rect>`. On the decks' black page this is
  invisible, so getting it wrong looks correct — until the same asset is placed
  on a light background. The default must be implemented, not elided.
- **The image decoders are a hard prerequisite.** Two of the three assets are
  essentially raster images in an SVG wrapper, so `stage-svg` depends on
  `stage-image` for base64 plus PNG plus baseline JPEG. SVG cannot be scheduled
  before the decoders exist.
- **`<use>` requires a reference resolution pass** over `<defs>` before geometry
  is built, and must detect reference cycles rather than recursing forever on a
  malformed file (§34: never crash when a diagnostic is possible).

## Explicitly deferred

`<text>` — **no SVG asset in either deck contains any**, so it is deferred with
evidence rather than optimism. Also deferred: gradients, patterns, filters,
masks, markers, `<symbol>`, animation elements, and CSS style sheets. Elliptical
arc (`A`) and quadratic (`Q`) path commands are unused by these assets but are
cheap and will be implemented alongside `C` since the path parser is one place.

## Structure

XML parsing is separate from SVG interpretation: a small pull parser in
`stage-svg` produces elements and attributes, and a second stage maps those onto
scene nodes. The parser is generic enough to be reused if another XML-ish format
appears, and the SVG stage stays a table of element handlers, which is what §9's
"modular so additional SVG features can be added later" asks for.

The output is `stage-scene` nodes — paths, groups, transforms, clips, images —
identical to those the source language produces. An SVG figure is therefore
zoomable, animatable and individually addressable (§17, §63) rather than an
opaque blob.

## Amendment, 2026-09-11: three sentences above describe something else

Kept in place above, and corrected here, because the reasoning is still the
reasoning and only the descriptions were wrong.

**"A small pull parser."** `xml.rs` builds a **tree**, and says why in its own
module doc: SVG refers backwards, `clip-path="url(#a)"` names an element that
may appear anywhere, and resolving that from a stream means buffering the parts
that might be referenced — which is a tree with extra steps. It was never a pull
parser.

**"The output is `stage-scene` nodes."** The output is `stage_svg::tree`, this
crate's own `Document` of groups, shapes and images, which `stage-layout` lowers
into the scene. The consequence the sentence was drawing is unchanged and is
arguably stronger: a figure can be parsed, measured and compared in a test that
never builds a scene, which is the same separation `MathBox` has (§64).

**"Must detect reference cycles."** It does not, and deliberately. Detecting a
cycle answers the wrong question: `<g id="a"><use href="#a"/><use href="#a"/></g>`
contains a cycle by any definition and branches two ways at every level, so
"stop when an id repeats" still permits 2³² expansions. What bounds it is three
things that do not care whether anything repeats — a depth cap over every kind
of nesting, a total node budget, and a charge against that budget for the size
of what a `<use>` expands. A chain of a thousand *distinct* `clipPath` ids has
no cycle in it at all and used to overflow the stack; only the depth cap stops
that. The one place an "is this already open?" test survives is `clip-path`
resolving itself, where the answer is a better diagnostic rather than the bound.

Also settled since: `<symbol>` is listed under "explicitly deferred" above and
is no longer deferred as a `<use>` target — a `<use>` of one drew nothing at
all, silently, which is what every icon sheet on the web is made of. It is still
not drawn where it sits, which is what a symbol is for.
