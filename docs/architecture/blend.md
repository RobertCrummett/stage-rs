# Blends

AGENTS.md §19c. Two pictures of the same ground, dissolved into one another
rather than set side by side.

## The problem

A talk has a digital elevation model and the gravity anomaly under it, over the
same survey. The question an audience is being asked is not "what does each look
like?" — it is "what is in the **same place** in both?".

Two figures side by side make that a memory exercise: look at the hill, look
away, find the hill again in the other picture, decide whether the anomaly is
under it. `15-panes.rs` makes it as easy as it can be — matched zoom, the same
ground at the same magnification — and it is still two pictures.

A dissolve makes it a non-exercise. Nothing moves. The hills stay exactly where
they are and the colours change underneath them, and the correlation, or the
lack of one, is simply visible.

## The three pieces

| | what it is | where it lives |
|---|---|---|
| **the mix** | one number: which layer, and how far into the next | `stage_doc::blend::mixture` |
| **the blend** | a named group with a group per layer | `stage_doc::Item::Blend`, `stage_scene::Blend`, `stage_layout` |
| **the two drivers** | a step, and the presenter's hand | `stage_doc::Change::Blend`, `stage_runtime::blends` |

## The mix rule, and why a passed layer stays opaque

For a mix *m* over *n* layers, with *b* = ⌊*m*⌋:

| layer | drawn |
|---|---|
| *i* ≤ *b* | yes, fully opaque |
| *i* = *b* + 1 | yes, at the fraction *m* − *b* |
| *i* > *b* + 1 | no |

The first row is the one that surprises people. A layer that has been dissolved
*past* is still drawn, at full opacity, underneath the ones above it. It is a
wasted draw, and it is the entire reason the dissolve is correct.

The obvious rule — draw only the two layers either side of the mix, fading one
down as the other comes up — is a cross-fade, and a cross-fade of two opaque
pictures is not opaque. At the half-way point each is at ½, so a quarter of the
page shows through the pair, and two maps fade through a flash of the slide's
black background. Keeping the layer below at full opacity means the incoming one
composites over a solid picture at every instant, and `stage_doc::blend`'s tests
assert that the stack is exactly opaque at every mix rather than arguing it.

The alternative considered and rejected was keeping only the layer *immediately*
below opaque, which bounds the cost at three draws whatever the depth. It is
correct for a one-layer step and wrong for `blend_to(.., 0)` from the third
layer — which is exactly what "back to the topography" is. So the cost is one
draw per layer already passed, and a blend is two or three layers rather than
twenty.

**The consequence to know about:** a layer with transparency in it shows what is
underneath. For two opaque figures — which is what a blend is for — that never
arises. For a layer that is a PNG with alpha, it does, and it is what "stacked
layers" means.

## The mix has no home of its own

There is no `mix` field anywhere. A blend's state **is** its layers' `visible`
and `opacity`, which are properties the renderer, the PDF exporter, the recorder
and the scene inspector already read. `Stack::put` writes them and `Stack::mix`
reads them back.

That is what makes a blend cost nothing below the runtime. It is a group with
groups under it, so it zooms, records, exports, clips, hit-tests and inspects
with nothing learning a new concept — the same argument `panes.md` makes for a
pane being a clipped group rather than a second camera.

It also means the two drivers cannot disagree with each other about what is on
screen, because neither of them is holding a copy.

## Registration is the deck's business

The layers are laid out from **one origin**, at the size the deck gave them.
Nothing resamples, stretches, crops or reprojects anything. Give two figures the
same width and they line up; give them different widths and they do not.

This is the same boundary ADR-0018 draws for coordinate planes, for the same
reason: whether two figures of the same size cover the same ground is a question
about the world, and a system that could answer it would be a geospatial one.

Layout makes the one check it *can* — that the layers came out the same size,
within a twentieth of an inch — and says so when they did not. It is a warning
rather than an error: a deliberately mismatched pair (a map and an inset over
part of it) is a thing somebody may mean.

## Why layers are named

`blend_to("field", "gravity")` rather than `blend_to("field", 1)`. It reads as
the sentence the presenter is about to speak, it survives a fourth map being
inserted above the third, and a name that is not there produces a diagnostic
listing the ones that are — where a number off the end can only be clamped.

The numeric form stays for the one thing a name cannot say: a mix held part way
between two layers. That is also what the presenter's hand produces, so the two
forms are not redundant.

The same holds for where a blend **opens**. `blend(..).at("gravity")` is carried
into the document as the name it was written with (`Item::Blend::at` is a `Mix`,
not a number), and layout finds it among the layers and says so if it is not
there. The builder used to look it up as `.at(..)` was called — among the layers
given *so far*, so saying it before the layers found nothing — and turned a miss
into the first layer, where no diagnostic could follow it.

Layer names are **local to their blend** and are not in the scene's name table.
Two blends on one slide may each have a `gravity`, which a `tag` could not.

## Two drivers, and which wins

**A step** resolves at compile time into the state's node properties, like every
other `Change`. Entering a state writes them, so stepping back lands on the mix
the earlier state named however far the presenter had scrubbed in between. This
is what makes a dissolve reproducible, reversible, and part of a recording.

**The hand** is `shift`-wheel over the blend, a fifth of a layer per notch,
eased. `blends::Mixes` holds where each scrubbed blend is *heading* — the
destination rather than the current value — so a fast spin and a slow one land
in the same place, which is the same argument `panes.md` makes for `Views::goal`.

Where they meet:

| | |
|---|---|
| a step sets a blend | the hand's mix for that blend is forgotten; Escape now returns to what the step said |
| a step sets something else | a scrubbed blend stays scrubbed — stepping forward to reveal a label must not snap the map back underneath it |
| Escape | every scrubbed blend goes back to what **the state showing** says, with the camera and the panes |
| leaving the slide | likewise, and at once: coming back should show the map the slide opens on |

Escape is the recovery from a stray gesture, and it has to exist for the reason
`panes.md` gives about `ResetCamera`: nothing else a presenter can reach undoes
it, and "undo my fiddling" is what they mean by the key.

**Where a blend goes back to is asked when it goes back, not remembered from the
first notch.** A blend any step names has its layers in every state of the
slide, so what it should be showing is there to read, and it changes when the
state does (`Session::blend_home`). Remembering it went wrong exactly then:
scrub on the state that says gravity, step back onto one that says topography —
the hand's mix is kept through a step that does not name the blend — press
Escape, and the slide went to gravity on a state that had never asked for it. A
blend no step names is in no state, and for that one alone the mix before the
hand is remembered.

**And "before the hand" is where the blend was heading, not what a fade had
reached.** A notch that lands during a dissolve — a step's, or Escape's own on
the way back — reads the end of the dissolve in flight (`Session::blend_heading`)
rather than the scene, which part way through is a mix nobody asked for. It is
both what the notch compounds from and what is remembered.

### Why shift-wheel, and why it is not a camera action

`ctrl`-wheel was already "the slide, wherever the pointer is". `shift`-wheel is
the other thing that is not "closer to this", and it is checked *after* control
so that control-shift keeps meaning what it meant before blends existed.

It is dispatched before `Action::is_camera`, not routed through
`Session::act_on_pane`, because a blend is chosen by what the pointer is *over*
and a pane by which window the hand is *in* — two different hit tests with two
different answers. A blend inside a pane is found correctly either way, because
`Scene::world_bounds` runs through the pane's view transform.

A gesture that hits no blend falls back to the only blend on the slide, and is
refused the moment there are two. The pointer is wherever the hand left it, and
a presenter reaching for the wheel to dissolve the one map in front of them
should not have to aim first; with two maps, pointing is the only thing that
could have been meant.

## What a handout contains

A blend is the one thing on a slide whose content a **presenter** changes rather
than a step. A deck can put both maps in front of a room without writing a single
`blend_to` — that is the point of scrubbing by hand — and a PDF of it would
carry the topography and no trace of the gravity. Half the slide, silently gone.

So after a slide's states, `blends::missing_layers` appends one page for each
layer of each blend that none of them showed whole. Each is the slide's **last**
state with that one blend moved, so the page is the finished slide showing the
other map.

Two pages per state was the first design and is wrong: a deck that *does* drive
its blend from steps already visits both end members, and expanding every state
turns this project's own six-page blend example into twelve, ten of them
duplicates. Asking which layers the states actually reach answers both cases with
one rule and adds nothing when nothing is missing.

A state resting part way between two layers stays as it is. It is a muddy page,
and it is a page the deck asked for: some step said `blend_to(.., 0.5)`.

## What it deliberately does not do

- **Wipe, swipe or split.** A swipe bar dragged across two maps is the other
  well-known gesture for this, and it is a *clip* that moves rather than an
  opacity that changes. It would need a clip driven per frame, a handle to drag,
  and a rule for what a handout does with a half-swiped picture. Nothing has
  wanted it; if it arrives, it is a second item beside this one and shares the
  layer stack, not a mode on this one.
- **Know that its layers are figures.** A layer is `Content`. The blend example
  puts each map's caption *inside* its layer, so the caption fades with the map
  it belongs to, and that falls out of the layer being content rather than being
  a feature.
- **Interpolate pixels.** Nothing resamples one figure towards another. A
  dissolve is alpha compositing, which is what a room reads as "one becoming the
  other", and it is the only thing that works for two pictures with different
  colour ramps.

## A hand-scrubbed mix survives a rebuild

Each blend the hand has moved travels on the `resume:` line as
`--blend <name>,<mix>`, the way a moved pane travels as `--pane`. Without it an
author adjusting a figure lost the dissolve on every save while the camera and
the windows came back — the last door §58's watch loop had left open.

Only the *hand*. A blend a step dissolved comes back because `--at` enters the
state again, and saying it twice is how the two come to disagree; an untouched
blend is where the deck put it. So the ordinary line stays short, which is the
rule the camera and the panes already follow.

**Why a mix rather than the layer names either side of it.** A mix is one number
and is already what the feature is about; two layer names reconstruct it only
while the rebuilt deck still has both, and a deck that lost its middle layer a
second ago would carry a line naming something gone. A number lands somewhere
sensible and is clamped to the shorter stack — the *goal* as well as what is
drawn, because a goal left off the end leaves the next wheel notch apparently
dead until it winds back inside.

What that costs is the same thing `--pane` costs: **the number means something
different if the layers are reordered between builds.** Insert a map above the
first and `0.6` points at a different dissolve. Bounded by how far the stack
moved, and the alternative gives up whole categories of view.

The mixes are applied by `Session::blend_mixes_at`, **after** the slide and step
are opened — entering a state writes the layers of every blend a step names, so
applying them first would be applying them to be thrown away — and at once
rather than dissolved, because a map fading in while a window is opening is a
wobble nobody asked for. A name the rebuilt deck no longer has is skipped in
silence.

What a blend was showing *before* the line is recorded as its home, so Escape
afterwards returns to the deck's own mix rather than to the one being restored.
Panes reach the same behaviour from the other side: `Views::moved` compares
against the identity view, so a restored pane is still a moved one.

## A step that names no blend must leave a hidden layer hidden

Found by recording the example rather than by any test: after
`blend_to("field", "gravity")` then `blend_to("field", "topography")`, the next
step — `whole_slide()`, which says nothing about the blend — showed the gravity
map in full for a third of a second and hid it again.

The mix rule gives an undrawn layer `(hidden, opacity 1)`. A dissolve *out*
lands that layer at `(hidden, opacity 0)`, because the fade carries the
disappearance and hides the node when it lands. The next state's stored
properties for the layer are `(hidden, opacity 1)` again, the two differ, and a
track between them — which draws its node throughout, so that a fade-in can be
seen — showed the layer while its opacity climbed from 0 to 1, then hid it.

The fix is in `Track::between`, not here, because it was never about blends: two
hidden states differ only in what nobody can see, and no track should be started
between them. `crates/runtime/tests/blending.rs` asserts every frame of the step
now, and `motion.rs` has the unit test.

## Still open

- **The `i` inspector does not say "blend".** It reports the node as a group,
  which is what it is. A line saying which layer is showing would be useful and
  is not there — the same gap panes have.
- **One blend per gesture.** Two blends on a slide are scrubbed one at a time,
  by pointing. Two blends that should move together — the way two panes on one
  plane do — have no way to say so. Nobody has needed it, and the shape it would
  take is a shared name rather than a new mechanism.
