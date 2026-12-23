# ADR-0015: The backend seam is a symbolic command list

- **Status:** accepted
- **Date:** 2026-09-01
- **Relates to:** AGENTS.md §29, §30, §62, §63, §64; ADR-0004, ADR-0008, ADR-0011

## Context

ADR-0004 says "both backends consume the same `RenderCommand` stream produced
by `stage-render`". ADR-0011 calls the software renderer "the first consumer of
the `RenderCommand` interface". `crates/render/src/lib.rs` opens by describing
itself as the "backend-independent RenderCommand interface". ADR-0008 defines
PDF export by contrast with it.

**None of it existed.** `grep -rn RenderCommand crates` returned nothing but
those four sentences. What existed was `scene_render::render_with(scene,
&mut Canvas, camera, clip, frame)` — a scene walk that rasterizes into a
concrete software canvas as it goes — called directly from the live loop
(`runtime/src/app.rs`), the batch renderer and recorder (`stage/src/driver.rs`)
and the golden harness (`stage/src/regression.rs`).

That is not a seam. Adding a D3D11 backend would have meant editing every call
site and having no way to tell whether the two backends agreed except by eye.

This ADR builds the thing the other four already describe.

## Decision

The scene walk is **recording**, and produces a `RenderList`: a flat, ordered,
**symbolic** command list. A backend **executes** a `RenderList`. The two are
separate passes over separate types.

```text
Scene ──record────> RenderList ──execute──> SoftwareBackend -> Canvas
                         │                                     (PNG, window, goldens)
                         └────────execute──> D3d11Backend    -> swapchain
```

Symbolic is the load-bearing word. A command carries **what to draw**, never
pixels and never anything a particular backend would need:

- a shape command carries the scene's `&Shape` and a `Transform`, not flattened
  contours — each backend flattens with its own tolerance, and a GPU backend may
  not flatten at all,
- `RenderCommand::glyph` says which glyph an outline is, so a backend can
  consult its own cache (a coverage mask here, an atlas quad on the GPU) and
  fall back to the outline when it misses,
- an image command carries the scene's `&Image`, which names a resource; a
  backend resolves that against its own textures, and the recording never holds
  one,
- a clip carries a `ClipId` into an interned chain of `(parent, path,
  transform, fill_rule)`, not a rasterized mask,
- opacity groups are a flat `PushLayer` / `PopLayer { opacity }` pair rather
  than a tree.

Inherited opacity is carried on the command and folded into the shape's paints
by `RenderCommand::fill` and `::stroke` rather than at record time. That is
deliberate: two backends each folding it themselves are two chances to disagree
by a rounding step, and a disagreement of one rounding step is invisible until
somebody compares a slide pixel by pixel.

This is §63 stated for the seam itself: the intermediate representation between
the scene and the screen preserves structure, and the *backend* is the first
thing allowed to decide what a pixel is.

## Why clips are interned rather than inlined

A clip is a property of a subtree, so a naive flat list would repeat the whole
chain on every command under it, and an executor would rebuild the same mask
for each. Interning gives every distinct clip chain one id, which lets an
executor memoize `ClipId -> realized mask` and build each exactly once. It also
keeps `RenderList` cheap to clone-free-share across threads.

Crucially it moves clip **realization** out of the walk. That is what makes one
recording valid for every band: a mask is sized and offset to the canvas it is
drawn into, so it could never have been recorded once and shared, while a path
and a transform can.

## What this buys, beyond being able to switch

- **The switch is testable.** One `RenderList`, two backends, diff the pixels —
  which is the validation strategy ADR-0004 already promised and had no way to
  perform.
- **One walk per frame instead of one per band.** `render_across_with` called
  `render_with` on every band, so a sixteen-band frame walked the scene sixteen
  times and re-flattened every clip path sixteen times. Recording once removes
  that. It was predicted to be worth something and **is not** — see below.
- **An inspectable intermediate representation**, which §2 asks for by name and
  which the scene inspector had no equivalent of below the scene graph.

## What it is worth, measured

**Nothing, either way.** On both reference decks at 1920x1080 — the retired ones
(ADR-0017), so this measurement is history and has not been re-taken against
`examples/` — recording once and replaying per band is indistinguishable from
the per-band walk it replaces: run-to-run spread on the AMD desktop (Radeon RX
9070 XT, 32 cores; the figure below is at four threads) is larger than
any difference between the two. The predicted win did not appear because these
decks are shape- and pixel-bound rather than walk-bound — the walk was never
where the time was, which is the same lesson `docs/architecture/rendering.md`
records about the `f32` canvas and the bilinear sampler.

That is the honest result and it does not weaken the case: the seam is here so a
second backend can exist and be verified, and it costs nothing to have.

Two things measurement *did* find, neither of which was the interesting
hypothesis:

- **A command is streamed by every band, so its size is a frame-time budget.**
  The first version copied the paint, the stroke and the glyph hint onto each
  command, making it 160 bytes, and measured a consistent 5% slower. Borrowing
  the scene's `&Shape` and `&Image` instead — the scene is data, it outlives the
  recording, and a backend reading it holds no pixels — took a command to 72
  bytes. `crates/render/tests/command_size.rs` is the guard.
- **The list must be pre-reserved.** Growing it by doubling was the *whole* of
  the remaining regression: a slide of ten thousand commands reallocated
  fourteen times, once per frame. `record` reserves the scene's node count.

## What it costs

- A per-frame allocation for the list, pre-reserved from the scene's size.
  `RenderList::clear` keeps the buffer for a caller that wants to reuse one.
- `RenderList` borrows from the `Scene`, so it cannot outlive it. That is the
  honest lifetime — both backends execute within the frame they record — and it
  is what keeps recording free of path copies.
- Two things that must not drift: the recorder is the only definition of *what*
  a scene means, and each backend is a definition of *how*. A backend that
  quietly reinterprets a command is the failure mode, and pixel-diffing against
  the software backend is the guard.

## Bit-identity is the acceptance test

The software backend must produce **byte-identical** output to the walk it
replaces, on every committed reference image, single-threaded and banded. There
were 118 when this was written; ninety of them belonged to the reference decks
ADR-0017 retired, and **28 remain**.
Anything else means the recording lost or reordered something, and the reference
images are the only instrument sensitive enough to say so — three separate
defects this repository has recorded were invisible to structural tests and
visible only in pixels.

## Alternatives rejected

**A `Backend` trait the walk is generic over.** Less code to write, and it does
make a backend swappable. Rejected because it produces no artifact: there is
nothing to record, inspect, diff, or replay, so the per-band walk stays and the
"same commands, two backends" test in ADR-0004 remains unwritable. The walk
would also stay coupled to whoever calls it, which is what made the current
shape hard to extend.

**Commands carrying flattened geometry.** Simpler executors, and fatal: a GPU
backend wants the curve, flattening tolerance is a property of the output
device, and it would bake pixels-in-waiting into the one place §63 says not to.

**A retained command list, diffed between frames.** The natural next step for
§67's incremental rendering, and deliberately not now — it needs a stable
identity per command and a reason to believe the diff is cheaper than the walk,
and neither has been measured. The list is rebuilt every frame.

## Consequences

`RenderStats` splits along the same line. `nodes_visited`, `layers_created` and
`clipped_away` are properties of the *recording* and are now counted once per
frame; they were previously summed across bands, so a sixteen-band frame
reported sixteen times the nodes in it. `shapes_drawn`, `images_drawn`,
`images_skipped` and `glyphs_blitted` are properties of *execution* and stay
per-band sums, because that is what they measure.

PDF export is unaffected: ADR-0008's reasoning — that an exporter wants the
scene's structure and not a draw order — is unchanged, and it continues to
consume `stage-scene` directly.
