# ADR-0014: High-resolution imagery

## Status

Accepted. Being implemented in stages; the staging is part of the decision.

## Context

A raster figure is the one thing in this system that does not get sharper when
the camera moves closer. Text is re-rasterized at the new size, a path is
re-flattened, a plot is re-stroked — §18's rule that zoom must not be "a
screenshot, scaled" holds everywhere except the images, which today are
magnified pixels and look it.

The numbers, measured across both reference decks rather than estimated (§68).
**They are history**: those decks and their figures were removed by ADR-0017, so
nothing in this table can be re-run today. They are what the decision was taken
on, and `Sponsors.png` in particular no longer exists — the largest figure in
the repository is now `examples/assets/earth.jpg`, 3000 × 3002, nine megapixels.

| | |
|---|---|
| Raster figures | 63 |
| Source resolution, in total | 854 MP |
| Largest single figure | `Sponsors.png`, 13333 × 7500, 100 MP |
| Typical map figure | 4330 × 3307, 14.3 MP, and there are about thirty |
| Resident RGBA at the current 4096 cap, with mips | **1.50 GB** |
| Resident RGBA with no cap at all | 4.55 GB |

Two problems, and they pull against each other:

1. **The ceiling is too low to zoom through.** A figure is stored at no more
   than 4096 px on its long side. Placed 11.6 inches wide on a 16-inch page and
   shown on a 4K display, it is already at 2784 device pixels before the
   presenter has zoomed at all. One notch of the wheel and it is soft.
2. **The floor is too high to hold.** Nothing is ever evicted, so a deck's
   whole figure set accumulates. 1.5 GB for a talk is not a budget, it is a
   consequence.

Raising the cap makes (1) better and (2) worse. That is the shape of the
problem, and it is why the answer is not a number.

The user's requirement, stated plainly: *really high resolution images, crisp
when zoomed in, without large images making the program lag.*

## Decision

**A raster image becomes a pyramid of tiles, resident sparsely against a memory
budget, with the resident set chosen from the camera.**

```
    file
      ↓  decode
    pyramid build  (levels, each cut into tiles)
      ↓
    tile store  ←── budget + LRU eviction
      ↓  residency chosen from camera × node transform
    sampler
```

Four properties, in the order they matter:

1. **Something is always drawable.** The top of every pyramid — the level small
   enough to fit in a single tile — is pinned. A frame therefore never waits on
   I/O and never draws nothing; detail *arrives*, and is never required. This is
   what makes "no lag" a structural guarantee rather than a hope about how fast
   decoding is.
2. **Memory is a budget, not a consequence.** Tiles are evicted least-recently-
   used against an explicit byte budget. How many figures a deck has stops
   affecting whether it runs.
3. **Resolution follows the camera.** The level comes from the drawing
   transform's scale, and only the tiles under the viewport are asked for.
   Zooming into one corner of a 100-megapixel map costs the tiles in that
   corner, not the map.
4. **Decoding happens off the frame thread.** §31 already asks for resources to
   be asynchronously loadable; this is the case that needs it.

## Consequences

- The resolution cap stops being a quality decision and becomes a *build*
  parameter: how deep the pyramid goes. Sharpness is bounded by the source file
  from then on, which is the right bound.
- `Texture` grows an interior notion of what is resident, so sampling can fall
  back to a coarser level. Sampling stays a pure function of the resident set,
  so a headless render and a PDF export behave identically — they simply ask
  for everything and get it (§64).
- Pyramid building is expensive enough to want caching between runs. That cache
  is derived data keyed by the source file, and deleting it must only cost time.
- A deck that never zooms pays approximately what it pays today, because the
  levels it asks for are the coarse ones.

## Alternatives rejected

**Hold whole images in RAM and raise the cap.** 4.55 GB for the reference decks
(the retired ones — see above),
and it scales with the deck rather than with the display. This is the status quo
with the dial turned the wrong way.

**Re-decode a crop from the file for each request.** PNG's per-row filters make
random access sequential-from-the-top: reading the bottom-right tile of
`Sponsors.png` means inflating almost the whole image. Latency would be
unpredictable and occasionally enormous, in a frame.

**Require authors to pre-tile their assets.** Puts a build step between a
photograph and a slide, and §28 is explicit that presenting must not require a
toolchain. The engine should do this to the file the author already has.

**Tiled resources on the GPU (`D3D11_RESOURCE_MISC_TILED`).** Solves it in one
backend and nowhere else — not the software renderer, not PDF export, not the
headless tests. §64 says layout and sampling must work without a GPU, and this
would put the only correct implementation behind one.

**A fixed higher cap with LRU eviction of whole textures.** Half the design, and
the wrong half: eviction at whole-texture granularity means the frame that needs
a figure back re-decodes 100 MP to draw a thumbnail of it.

## Staging

Each stage is useful on its own, and none of them is a prototype to be thrown
away.

1. **Exact-fit reduction.** The cap was applied by repeated halving, so a figure
   6% over it was stored at *half* the cap. Resample once, to the cap. — *done*:
   59% less error against the source at presentation size.
2. **Loading off the frame thread, on every core**, and stop decoding every
   figure twice. — *done*: a deck opens in 13 s where it took 50.
3. **The detail window.** A higher-resolution window over the part of a figure
   being looked at, preferred by the sampler where it is finer than the level
   beneath it. — *done*: zoomed eight times past the stored resolution, error
   against the source falls from 127.5 luminance levels to 0.0.
4. **Camera-driven residency.** The runtime asks for a window when the view is
   putting more device pixels on a figure than the texture has texels, over the
   part on screen, one figure at a time, never blocking. — *done*: zooming into
   `Sponsors.png` reaches 3.26x its stored resolution, which is the file's own
   limit.
5. **Open on the first slide.** Only slide one's figures have to be in hand
   before anything is shown; the rest decode while the presenter is
   introducing themselves. — *done*: showable in 606 ms rather than 13 s, with
   36 of the deck's 37 figures still arriving.
6. **A budget with eviction.** — *done*: a gigabyte by default, with the slide
   being shown and the ones either side pinned. Eviction **sheds** rather than
   forgets: a figure over budget is cut down to a 512-pixel thumbnail, which
   gives back 98% of its memory and leaves it drawable. A budget is a hint about
   memory, not permission to show the audience a black rectangle, so nothing is
   ever dropped outright — if even thumbnails will not fit, they shrink again to
   128 pixels and the budget is simply exceeded.
7. **Keep the figure being examined.** The first window over a figure costs a
   whole decode; keeping what it was cut from makes every window after it a
   crop. — *done*: 2.45 s for the first, **5.7 ms** after panning. Released as
   soon as the camera pulls back, because these are the largest single things
   the program holds.
8. **A pyramid cache on disk**, so the second *visit* to a figure — a later
   slide, a talk given twice — does not re-inflate the file. This is where
   tiling belongs, if it is ever needed.

Sharpness stopped being bounded by the cap at stage 3. Memory becomes bounded at
stage 5.

## What is not solved

**The first look at a figure costs a decode.** Two seconds for a hundred
megapixels, on a worker thread, with the coarse image on screen. Everything
after it is milliseconds, until the camera pulls back — at which point the
pixels are released and coming back costs the decode again. Stage 8 is what
would fix that, and it is a real cost rather than a bug: the alternative is
holding 400 MB against the chance of a second look.

**A jump across the deck lands on a soft figure.** The slides either side of the
presenter are fetched ahead; `GoToSlide(30)` from slide 2 is not, so it shows
the thumbnail the budget left behind and sharpens a second or two later. That is
loading rather than broken, which is the distinction shedding exists to make,
but it is not instant.

**A figure takes about 1.7 seconds to decode** — 0.9 s to inflate a 14-megapixel
PNG and 0.9 s to build a texture from it, measured. Everything above is arranged
so that number is never in front of a presenter: the first slide is loaded
before anything is shown, the slides either side are fetched ahead, and a figure
that is not yet there leaves a slide drawing without it rather than stalling.
But a presenter who jumps twenty slides sideways will see a moment of nothing,
and stage 8 is what would fix it.
