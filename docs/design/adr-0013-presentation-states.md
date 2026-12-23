# ADR-0013: Presentation states

- **Status:** accepted
- **Date:** 2026-08-27
- **Relates to:** AGENTS.md §20, §16, §17, §19, §21, §24, §50, §61, §62, §67

## The question

§20: *"A slide should not be limited to a single static state."* The user's
existing decks represent many conceptual states as separate slides — the same
figure four times, each with one more annotation, each a full page in the PDF.
§50 wants those to become states of one slide, and wants the demonstration that

> a static slide deck and a live presentation are two representations of the
> same underlying scene.

What is a state, where does it live, and what does advancing through one do?

## What a state is not

**Not another scene.** Compiling four scenes for four states of one slide
re-lays-out everything four times, holds four copies of the same figure's
geometry, and makes an animated transition between states impossible: the
runtime would be cross-fading two unrelated node trees rather than moving one
object. It also contradicts §16 — the scene graph is retained *between frames*,
and a state change is a frame.

**Not a marker in the content stream.** The obvious cheap design is an item
meaning "everything after this belongs to the next state", which gives
incremental reveal and nothing else. §20 lists visibility, opacity, camera,
transforms, colours, text and live data. A marker can express the first and none
of the rest, and it cannot express *un*-revealing, dimming what came before, or
moving the camera without changing what is drawn.

## The decision

**A slide is a body and a list of steps. A state is the body with the first *k*
steps applied.**

```rust
pub struct Slide {
    pub body: Content,
    pub steps: Vec<Step>,
}

pub struct Step {
    pub label: Option<String>,
    pub changes: Vec<Change>,
}

pub enum Change {
    Show(String),
    Hide(String),
    Dim { name: String, opacity: f64 },
    Shift { name: String, dx: Relative, dy: Relative },
    Scale { name: String, factor: f64 },
    Look(Target),          // where the camera goes
}

pub enum Target {
    Whole,
    Object(String),
}
```

A slide with no steps has exactly one state, which is what every deck written so
far has, so nothing changes for them.

### Changes address objects by name

This is §17 earning its keep. A change names a region the deck tagged, and the
scene already records those names — `Scene::find(&Name) -> Option<NodeId>` is
the lookup, and `Scene::named()` iterates every name-to-node pair, which is how
§19's camera targeting and the `B` overlay both work. States and camera targeting use the
same mechanism, which is the point: `look_at("figure")` and `dim("figure", 0.3)`
should not resolve their argument two different ways.

A change naming nothing is a diagnostic, not a silent no-op (§34). It is the
exact failure §17 exists to catch: a tag renamed in the body and not in the
steps.

### Applying a state does not re-run layout

§24 requires that a content change and a layout change be distinguished, and §67
requires that changing one thing not rebuild everything. Every change here is a
property of a node the renderer already reads — `visible`, `opacity`,
`transform` — so applying a state is a handful of writes into the retained
scene. Nothing is measured, no glyph is reshaped, no image is decoded.

### A state is absolute, not a difference

Applying step *k* backwards by inverting it is wrong in general: two steps that
both dim the same object cannot be undone independently.

So a state does not hold a difference. Each state carries the *final* value of
every node any step touches — computed once, when the deck is compiled, by
folding the changes forward from the slide as laid out. Showing a state is then
writing those values, whatever was showing before. Order is irrelevant, nothing
has to be invertible, and jumping from state four to state one costs exactly
what stepping costs.

The cost is a few entries per state per named object, which is nothing: the
reference decks name a handful of objects per slide.

### `Show` implies hidden before it

A step that shows an object it never hid would be a no-op, so:

> **Rule.** An object that any step shows is hidden in every state before the
> first step that shows it.

That is what makes an incremental reveal read as the deck intends:

```rust
slide(content![
    place(...).body(tag("first",  ...)),
    place(...).body(tag("second", ...)),
])
.step(show("first"))
.step(show("second"))
```

Three states: nothing, the first, both. The deck says what appears and in what
order, and says nothing about hiding — which is the half nobody remembers to
write.

The alternative — requiring the body to mark the object hidden — was rejected
for saying the same thing twice, in two places that can disagree.

### The camera is a state's property, not an action

`Look(Target)` is a change like any other, and a state's camera is the most
recent `Look` at or before it, defaulting to the whole slide. So the camera has
a defined position in *every* state, including one arrived at by pressing back,
and a state's framing does not depend on how the presenter got there.

Moving between states animates the camera through the existing §21 tween, with
the existing easing. Moving between *slides* remains a cut, for the reason
already recorded: the outgoing and incoming slides are different scenes.

### Advance means "next state, then next slide"

`Action::Advance` already documents this and until now had nothing to advance
through. §20 treats a slide's states and the deck's slides as one sequence, so a
presenter's remote is one button and the deck decides where a slide ends.
`NextSlide` skips whatever states remain, which is what the down arrow is for.

### Animating a state change

Added in Phase 14, and it changes nothing decided above: animation is how a
state is *reached*, never what it is. A state settles on exactly the values it
carries, so an exported deck and a presented one remain the same thing — there
is a test asserting that a state arrived at by stepping and one arrived at by
jumping hold identical values.

Opacity and transform interpolate. **Visibility does not**, because there is no
value half way between drawn and not drawn. So a node that appears is drawn from
the first frame and fades up from nothing; one that leaves fades down and is
hidden when the fade lands. That is the only honest reading of "animate a state
change", and it is why `Show` and `Hide` need no special case above the timeline.

Three consequences worth writing down, each of which was a bug first:

- A track is dropped as soon as it lands, so its final value has to survive one
  more read or a fade stops a frame short of where it was going. Invisible on
  screen; a difference of one count in an exported image, which is how it was
  found.
- A tween returns its endpoints *exactly* at the ends rather than whatever
  interpolating by 0 or 1 produces, for the same reason.
- Leaving a slide lands whatever was fading on it, and must do so **before** the
  current slide changes, or the destination is written into the wrong scene.

## What is deliberately not in this version

- **Colour changes.** §20 lists them. A node's colour lives in the leaf shapes
  and glyph runs beneath it, so overriding it means reaching into a subtree and
  remembering per-leaf paints, which is a different mechanism from the four
  properties above. `Dim` covers the emphasis case that decks actually use, and
  colour can be added later without changing anything decided here.
- **Text changes and live data.** §24's business, and they need the live-update
  path (§52) rather than this one.
- **Per-step durations.** Every animated change on a slide uses one duration
  and one easing, set on the session rather than per step. A step that wants a
  slower reveal than the one before it has no way to say so yet; the timeline
  underneath takes a duration per track, so saying it is an authoring question
  rather than an engine one.

## Consequences

- PDF export (§56) has an obvious meaning: one page per state, which is exactly
  what the user's decks are today. The claim in §50 — that a static deck and a
  live presentation are two representations of one scene — becomes testable
  rather than aspirational, and the golden harness renders every state.
- Slide counts and state counts are different numbers, and the page counter
  counts slides. A state is not a page.
- A deck can be *converted* to states incrementally: an author replaces four
  near-identical slides with one slide and three steps, and nothing else in the
  deck changes.
