# ADR-0019 — Blending between co-registered figures

**Status:** accepted
**Date:** 2026-09-08

## Context

ADR-0018 answered "two surveys of the same ground, side by side, zooming
together". The author asked for the neighbouring thing, in these words:

> *"I need the ability to interpolate between two maps. So in the same frame,
> overlapping maps can be flipped in between in a smooth way. For instance, one
> slide shows a figure of topography. Then I could zoom in. I could then fade
> into the gravity anomaly in the same area. Then I could pull back to DEM. This
> should work while zoomed, or not. It should work for figures with the same
> size."*

Two things in that are load-bearing and neither is obvious:

- **"in the same frame."** Not two windows. One rectangle, and the pictures take
  turns in it. That is a different comparison from the one panes make: nothing
  moves, so the eye does not have to re-find a feature in a second picture.
- **"flipped in between."** Not only at the ends. Held part way, deliberately,
  while the presenter says why.

Asked whether the mix should be driven by steps or by hand, the author said:
*"Should be mouse driven. Pdf export should just export two slides, with the end
members."*

## Decision

**A `blend` is a named stack of co-registered layers in one rectangle, plus one
number saying which is showing.**

```rust
blend("field")
    .layer("topography", image("terrain.png").width(inches(11.5)))
    .layer("gravity", image("bouguer.png").width(inches(11.5)))
```

Four decisions follow, and each was between real alternatives.

### 1. The mix is the layers' opacity, and nothing else

There is no `mix` field on anything. `Stack::put` writes `visible` and `opacity`
onto the layer groups; `Stack::mix` reads them back.

The alternative was a mix stored on the blend node, with the renderer taught to
interpret it. That would have made a blend a thing every consumer below the
runtime has to learn — the renderer, the PDF exporter, the recorder, the scene
inspector — for no gain, and it would have introduced a second copy of the state
that can disagree with what is drawn.

Because the mix is only ever node properties, a blend animates through the
existing `Track`s, exports through the existing exporter, records through the
existing recorder, and is a group with groups under it as far as everything else
is concerned. Adding it cost the renderer nothing.

### 2. A layer already passed stays fully opaque

Not the obvious cross-fade. Two opaque pictures fading past each other are not
opaque in the middle — at the half-way point each is at ½ and a quarter of the
page shows through, so two maps dissolve through a flash of black.

The rejected middle option was to keep only the layer *immediately* below
opaque, which bounds the cost at three draws whatever the depth. It is correct
for a one-layer step and wrong for `blend_to(.., 0)` from the third layer, which
is exactly what "pull back to DEM" is when there are three maps.

So the cost is one extra draw per layer already passed, and a blend is two or
three layers. `stage_doc::blend` asserts the composite is exactly opaque at every
mix rather than arguing it.

### 3. Both drivers, with the step winning where they meet

The author asked for mouse. The mouse alone would have left a talk unable to
*repeat* a dissolve, a recording unable to contain one, and the reversibility
§20 asks of every state property missing for this one.

So both, and they are the same mechanism: `blend_to("field", "gravity")` is a
`Change` like `dim` or `show`, and `shift`-wheel is an `Action` that writes the
same node properties. A state's mix overrules a hand's; a step about something
else leaves a scrubbed blend alone; Escape puts it back.

`shift`-wheel is checked after `ctrl`, so control-shift keeps meaning what it
meant. A gesture that hits no blend falls back to the only blend on the slide
and is refused when there are two.

### 4. Registration is the deck's business

The layers are laid out from one origin at the size the deck gave them. Nothing
resamples, stretches, crops or reprojects. This is ADR-0018's boundary restated:
whether two figures of the same size cover the same ground is a question about
the world.

Layout makes the one check it can — that the layers came out the same size,
within a twentieth of an inch — as a warning, because a deliberately mismatched
pair is a thing somebody may mean.

The author's own phrasing, *"It should work for figures with the same size"*, is
this decision stated from the other side, and is why it is a diagnostic rather
than a resampler.

## PDF export

*"Pdf export should just export two slides, with the end members."*

Taken literally — two pages per state — this doubles a handout that is already
complete: the blend example drives its own mix from steps, visits both maps, and
would export twelve pages, ten of them duplicates.

What was implemented is the requirement behind the sentence. After a slide's
states, one page is appended for each layer of each blend that **none of them
showed whole**. So:

- a blend driven only by hand, with no steps at all — the case the sentence is
  about — exports exactly two pages, one per map;
- a blend driven by steps that visit both ends gains nothing;
- and nothing else in any deck changes.

## Consequences

- **A layer with transparency shows what is underneath it.** For two opaque
  figures, which is what a blend is for, this never arises.
- **A hand-scrubbed mix travels on the `resume:` line** as
  `--blend <name>,<mix>`, once per blend the hand has moved — the last thing
  §58's reload loop was losing. Only the hand's: a blend a step dissolved comes
  back because `--at` enters the state again, and saying it twice is how the two
  come to disagree. A mix is carried rather than the layer names either side of
  it, which costs the same thing `--pane` costs — the number means something
  different if the layers are reordered between builds.
- **A wipe is not this.** Dragging a bar across two maps is a moving *clip*, not
  a changing opacity. If it is ever wanted it is a second item sharing the layer
  stack, not a mode on this one.

## What was rejected outright

**Making the deck stack two tagged figures by hand and drive them with
`show`/`hide`.** It works for two layers and is what somebody would try first —
and it makes the author responsible for the ordering rule, for keeping the lower
figure visible so the dissolve stays opaque, for repeating the placement so the
two register, and for managing pairs by hand at three layers. Every one of those
is a way to get a silently wrong slide. A blend states the intent once and the
engine keeps the invariants.
