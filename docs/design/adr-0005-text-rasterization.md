# ADR-0005: Glyph rasterization and the zoom problem

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §6, §18, §30, §63

## Context

§6 requires text to stay structured through to `glyph positions →
rasterization → GPU/text atlas`, and forbids rasterizing text blocks into
images during layout. §63 forbids baking pixels early.

The hard constraint is §18: the camera zooms smoothly and arbitrarily into the
scene. **A glyph atlas populated at one size is wrong at every other size.**
Zooming 5x into an equation drawn from a 48pt atlas yields a blurry 48pt bitmap
scaled up — visually identical to the screenshot-scaling §18 explicitly
prohibits. This is the decision that makes or breaks the headline feature.

## Options considered

1. **Fixed-size atlas, scale on zoom.** Cheapest. Blurry under zoom. Violates §18.
2. **Signed distance fields.** One texture, cheap at any scale, but SDFs round
   sharp corners and drop thin stems. Fatal for serif math: NCM Math's hairlines
   and the corners of integrals and radicals degrade visibly. Multi-channel SDF
   fixes corners but not thin-stem dropout.
3. **Re-rasterize on demand at device resolution.** Correct at every zoom level.
   Costs CPU rasterization and atlas churn during a zoom animation.
4. **Analytic curve rendering on the GPU.** Resolution-independent, no atlas.
   Substantially more complex; needs robust per-pixel curve and winding handling.

## Decision

Option 3, with the door left open to option 4.

Glyphs are cached in an atlas keyed by
`(font_id, glyph_id, quantized_device_ppem, subpixel_x_bucket)`.

- `quantized_device_ppem` snaps to a **geometric size ladder** (ratio 2^(1/4),
  about 19% steps). During a zoom animation this bounds re-rasterization to a
  handful of ladder crossings instead of one per frame, while never sitting more
  than ~9% from the ideal size — below the point where the scaling is visible.
- `subpixel_x_bucket` quantizes the horizontal fraction to quarters. Snapping
  glyph origins to integer pixels destroys inter-word spacing at presentation
  sizes; four buckets is the standard quality/memory trade.

  **Both of these were reversed.** See "The quantization was wrong" below: the
  key is now the exact device transform and nothing is snapped at all.
- Outlines are retained in the scene and never discarded (§63). The atlas is a
  *cache*, so it can be evicted, resized or bypassed without touching the scene.

Because outlines are retained, adopting option 4 later is a renderer-local
change: the command stream carries glyph identity and a transform, not pixels.

## The quantization was wrong, and so was the reason it looked safe

Quantizing existed to raise the hit rate while the camera moves. Two later
findings removed the need and then removed the option:

**It was not needed.** Admission control (below) makes a moving camera cost
essentially nothing — it builds no masks and retains none — which is better than
making its misses cheap. Once that is true, the only workload quantization helps
is one that no longer needs help.

**It could not be exact.** A ladder rung is up to 9% from the true size and a
quarter-pixel bucket up to an eighth of a pixel from the true position, so the
cached path and the direct path drew different pictures. That makes the cache
unbypassable in practice and contradicts §63, which is the whole basis for
keeping outlines in the scene. The mask's `u8` coverage was a third such
divergence, worth up to half of 1/255 per pixel. All three are gone: exact
transform in the key, `f32` coverage in the mask, and
`crates/render/tests/atlas_blit.rs` asserts equality rather than a tolerance.

### The mistake that survived longest: "valid at any integer offset"

A mask keyed on only the *fractional* part of its position is far more reusable,
and the argument for it looked airtight: the scanline rasterizer is exactly
equivariant under integer translation, which `crates/render/tests/integer_shift.rs`
demonstrates. So rasterize once per sub-pixel offset and blit wherever it lands.

The rasterizer is equivariant. **Flattening is not.** Curves are subdivided by
Wang's formula, whose segment count comes from a second difference
`p0 - 2*p1 + p2`. That is translation-invariant in exact arithmetic and not in
`f64`: evaluated on coordinates around 880 rather than around 16 the rounding
differs, and one Segoe UI Symbol glyph at 20pt flattened to **61 points at one
origin and 60 at another**. Different polygon, different coverage, up to 7/255
*inside* the glyph — not at its edge, which is where a bounds bug would have put
it.

Nothing short of comparing whole reference slides would have found this. It was
invisible to the synthetic tests, which used one outline at one position; the
argument from equivariance was correct about the thing it was about and silent
about the step before it.

The resolution: the key carries the whole translation, and a mask is rasterized
in **absolute device coordinates** — the same flattening, under the same
transform, through the same `scan_contours`, with only the output moved into a
tight buffer. Shifting the flattened contours into the buffer instead was tried
and left one pixel of ninety slides differing in the `f32` canvas, because an
edge crossing `x0 + t*dx` also rounds differently at 613 than at 11. Invisible
at eight bits, and not the same number.

The cost is a mask per *position* rather than per sub-pixel offset. That is a
few hundred kilobytes and no speed at all: a still picture redraws every glyph
at exactly the position it had last frame, which is the case the cache exists
for.

### A latent artefact this uncovered, not yet addressed

Flattening not being translation-invariant means a curve's polygon can change
as the camera pans — a shape very slightly changing shape as it moves. It is
below a quantization step per pixel and nobody has reported seeing it, but it is
real and it is not the cache's doing. Making `Path::flatten` decide subdivision
from the transform's linear part alone would fix it and would move committed
reference images, so it wants its own decision rather than being smuggled in
here. TODO(DESIGN).

## Consequences

> **Read the ladder in the next few bullets as history.** "The quantization was
> wrong" above reversed it: the cache key carries the **exact device transform**,
> bit for bit, and coverage is `f32`, so there are no rungs and no sub-pixel
> buckets. A budget expressed as "a ladder crossing must not drop a frame" no
> longer names anything that happens. What survives, and is the part worth
> keeping, is the *shape* of the measurement — a zoom is the worst case, its
> worst frame is what to measure, and the numbers below were taken with the
> ladder in place on the XPS 15 (RTX 4050 Laptop, 20 threads).

- The CPU rasterizer must refill the atlas fast enough mid-animation. Budget: a
  ladder crossing during a zoom must not drop a frame.

  **Measured** (`cargo run --release -p stage-render --example atlas_bench`,
  Arial 28pt, RTX 4050 laptop, software renderer):

  | | direct fill | via atlas |
  |---|---|---|
  | static slide, 1704 glyphs | 29.5 ms/frame | **3.2 ms/frame** (9.3x) |
  | resident | - | 12 KB, 99.8% hit rate |
  | 8x zoom, worst rung-crossing frame | - | **11.1 ms** |
  | 8x zoom, resident | - | 3.8 MB, 90.1% hit rate |

  The budget holds with 5.6 ms of the 16.7 ms frame to spare. More striking is
  the static case: **the direct path cannot reach 60 FPS on a text-heavy slide
  at all** (29.5 ms is 34 FPS), so the atlas is not an optimisation of a
  working renderer -- it is what makes real-time text possible. A 12-rung
  8x zoom matches the ~9 rungs this decision predicted.
- **The obvious cache makes a moving picture slower**, which the table above
  hides by measuring only the workload where caching wins. Rasterizing into a
  mask and blitting it is *not* free relative to filling the outline straight
  into the canvas, and a camera pan reuses nothing: every glyph lands on a fresh
  fractional offset every frame.

  Measured over twenty frames of the same 1704 glyphs (`examples/atlas_bench`):

  | | direct | eager cache | admitted cache |
  |---|---|---|---|
  | static slide | 32.3 ms/frame | 5.6 ms | **7.8 ms** |
  | camera pan | 30.9 ms/frame | **36.0 ms** | **32.5 ms** |
  | pan residency | — | **23.6 MB** | **28 KB** |

  An eager cache — rasterize on first sight, keep it — is 17% *slower* than no
  cache at all on a pan, and retains 23.6 MB in twenty frames; a fifteen-second
  pan would be about a gigabyte. Glyphs are 33-43% of a frame on the reference
  decks, so this is a stall an audience can see.

  The rule that follows: **admit a glyph only on its second sighting**, and drop
  at the end of each frame whatever that frame did not want. A pan sights each
  key once and pays a hash probe; stationary text sights every key every frame
  and pays the rasterization once, then hits forever.

  Getting this measurement right took three attempts, each of which reversed the
  previous answer, and the mistakes are worth recording because they are the
  ordinary ones:

  1. Keying the synthetic miss workload per *line* let repeated letters within a
     line hit, so a "100% miss" run was really one rasterization per distinct
     glyph per line. It reported the cache path 3x *faster* than direct.
  2. Building the placement list inside the timed loop charged every strategy
     for the allocation, moving the direct baseline by seven milliseconds.
  3. Laying twelve identical lines out at *integer* spacing gave every line the
     same sub-pixel offsets, so all twelve shared keys and a pan looked three
     times cheaper than it is. Real text under an arbitrary camera zoom does not
     sit at integer line spacing.

- Atlas residency needs eviction — a zoom sweep touches a new key every frame,
  which with the ladder gone is *every* frame rather than every rung. What
  answers it is the admission policy above (admit on second sighting, drop at
  the end of a frame what that frame did not want) rather than LRU over pages:
  a pan sights each key once and never retains it.
- **Colour emoji bypass this path.** COLR/CPAL glyphs are layered colour
  outlines needing per-layer fills, not a coverage mask. They share the atlas
  but store RGBA rather than alpha coverage.
- Hinting is deliberately **not** implemented. It optimises small text on
  low-DPI screens; this project renders large text on high-DPI displays under
  arbitrary zoom, where hinting would actively fight the camera — snapping
  outlines differently at each ladder step produces visible jitter during a zoom.
