# The scene graph

`crates/scene`. AGENTS.md §16 calls this the central architectural object, and
§69 requires this document.

Source compiles into a scene, the software renderer consumes it, the D3D11
backend consumes it, PDF export consumes it, the camera targets objects in it,
animation mutates it, live data updates it in place, and the developer overlay
reads it back. Nothing here knows about pixels, GPUs or files — §64's rule that
layout is not rendering is enforced by the crate's dependency list, which has
`stage-core` in it and nothing else.

## Storage: an arena, not a pointer tree

Nodes live in one `Vec<Node>` and refer to each other by `NodeId`. The obvious
alternative, `Rc<RefCell<Node>>`, is worse in every way that matters here:
traversal fights the borrow checker, a cycle leaks silently, and §41's
inspection tooling cannot cheaply walk *upward* from a node to its ancestors. An
arena makes parent links free, keeps traversal cache-friendly, and makes the
whole scene trivially serialisable for debugging.

Removed slots go on a free list and are reused. That is not an optimisation for
its own sake: §24's live data replaces a region's contents as often as a solver
sends numbers, and a talk that updates a readout ten times a second would
otherwise accumulate a few hundred thousand dead nodes in an hour.

## Two kinds of identity

**`NodeId`** is a handle valid within one compilation. It carries the slot, a
**generation** counter, and a **scene tag**:

- The generation is bumped when a node is removed, so a handle to something that
  is gone is refused rather than addressing whatever took its place. It is
  bumped at removal rather than at reuse, so that "removed" and "invalid" are
  the same moment.
- The tag distinguishes scenes. Handles were once `slot + 1`, so scene B's first
  node resolved to scene A's first node — a different node of a different kind,
  returned as though correct. A foreign handle now resolves to `None`, a
  mutation through one is ignored rather than applied to a bystander, and a
  foreign *parent* attaches the child as a root rather than grafting it onto an
  unrelated tree. `crates/scene/tests/robustness.rs` holds all three.

**`Name`** is what the author wrote — `tag("residual")` — and survives
recompilation, which is what makes §24's `update(<curve>, data)` and §19's
`camera.zoom_to(<figure>)` meaningful after a source edit. §17 warns against
relying on array indices for identity; a `NodeId` *is* derived from a slot,
which is exactly why `Name` exists alongside it and why anything outward-facing
uses the name. Names are unique within a scene: `set_name` returns the node that
held it, if any. A name is freed with its node, so a live region set again may
carry the same names it did before.

## What a node is

`NodeKind` is deliberately small:

| Kind | What it draws |
|---|---|
| `Group` | nothing of its own; a container and a coordinate system |
| `Shape` | a `Path`, with an optional fill, an optional stroke, or both |
| `Image` | a texture named by `ResourceId` at a stated size, optionally cropped |
| `Video` | the same, whose texture something else refills between frames |

Fill is drawn before stroke, which the type enforces rather than asking each
backend to remember; SVG and PDF both define it that way, and the reference
pie-chart assets fill *and* stroke every slice.

`Video` is its own kind rather than an image with a note attached. §26 asks the
scene to *contain* a video, an inspector should be able to say what a node is,
and PDF export has to know that what it is writing is one frame of something
moving. What it draws is a texture either way, which is why the two carry the
same fields.

Text is **not** a kind. §63 requires outlines in the scene rather than pixels,
so a letter is a `Shape` whose path is the glyph's outline, tagged with the
`GlyphSource` it came from — two small integers, so the scene stays independent
of the text engine. That tag is advisory: dropping it costs speed (the glyph
cache keys on it) and changes nothing about what is drawn. What a run *says*
travels beside the outlines as a `TextRun` on the group above them — characters,
font index, size, colour and each placed glyph — because the mapping from glyphs
back to characters is not invertible, and PDF export writes text as text.

## Properties every node carries

- **`transform`**, local to the parent. §11's general 2D affine; there is no
  special-case rotation anywhere.
- **`opacity`**, and **`visible`**. Both compose down the tree, and
  `Node::is_hidden` is the single definition of "contributes nothing" — not
  visible, or opacity at zero. The renderer's traversal, `Scene::visit_visible`,
  `Scene::is_drawn` and `Scene::links` all consult it, so "invisible" means one
  thing across the project. It has to: a link under a group a step had hidden
  used to stay clickable, because `links()` tested the node's own flag instead.
- **`clip`**, an optional `Path` in the node's own coordinates, with a
  **`clip_rule`** saying which side of it is inside. A clip is a *property of a
  subtree* rather than a node kind of its own, which is what makes ADR-0007's
  five-deep nesting in `TernaryArrow.svg` free: clips **intersect** down the
  tree, exactly the way opacity multiplies, and composing properties is what the
  walk already does. In the node's own coordinates, so a clipped group can be
  moved or scaled and take its clip with it.
- **`link`**, a URL as a plain string. Not a `Name`: names are restricted to
  letters, digits, `-` and `_` so they stay usable as identifiers, `Name::new`
  returned `None` for every URL ever written, and no link in any deck was
  clickable. It belongs on the node on its own merits too — PDF writes a link as
  a rectangular annotation over a region, which is a property of the region.
- **`span`**, where in the deck this came from (§66).

## Metadata a tool reads back

Four fields exist so that §41's *"why is this object here?"* has an answer
better than a number. All are boxed or optional, and absent on essentially every
node, so nothing pays for them:

- **`name`** — as above.
- **`placement`** — the arithmetic an author *wrote*: the anchor point, the two
  offsets, and which sides the anchor was taken from. Layout adds them together
  and would otherwise throw both away, but the sum is not what anybody typed:
  an anchor at (7.1, 0) could be a right anchor or a left one with a 7.1-inch
  offset, and a tool should show the line you wrote.
- **`sizing`** — the width or height the deck *stated*, as opposed to the one
  that fell out. "6.20 × 4.10 in" says nothing about whether either number is in
  the source, and editing a stated width is a different act from editing a
  figure that fits its contents.
- **`origin`** — the deck's file, line and column, from `#[track_caller]`.

## Panes and planes (§19b)

Two more optional fields, and the whole of matched zoom's presence in this
crate:

- **`pane`** marks the node that *is* a window: it carries the clip, and its
  single child carries the view transform the runtime drives. Two nodes rather
  than one, because a clip is in the node's own coordinates, so a clip and a
  moving view on the same node would move together — and a window whose frame
  slides about when you zoom is not a window. The name sits on the node like any
  other, so a pane is findable, framable and addressable from a step without any
  of those being taught what a pane is.
- **`plane`** is a `PlaneMap`: a name, an extent, and the size the figure ended
  up. Recorded rather than derived because the map depends on the size only
  layout knows. The name is an opaque token, matched and never interpreted —
  this is not a coordinate reference system and must not become one.

Both are cleared when a node is removed. `clear_children` resets **every** field
a fresh node gets, not the handful somebody remembered: the pane router, the
plane index and the inspector all scan the whole arena rather than the tree, and
a removed figure's plane stayed matchable against a live one until it did.

## Z-order

Children are drawn in insertion order, and insertion order is source order. §12
is explicit that ordering must not be inferred from node type, so nothing here
sorts or reorders — the only way to change what covers what is to change the
source. A renderer that grouped by kind would put every image behind every
glyph, which `pipeline.rs::text_and_images_compose_in_source_order` forbids.

## Traversal and geometry

Everything that walks the tree is **iterative**. A scene is author-supplied data
and its nesting depth is bounded by nothing, so recursion is a stack overflow
waiting for a deep SVG; `robustness.rs` builds a **200 000**-deep chain and
asserts every traversal survives it.

- `world_transform` composes the chain root-downwards, so each transform applies
  inside its parent's.
- `local_bounds` unions a subtree's geometry in the node's own coordinates; a
  group has no geometry of its own, so its bounds are its children's mapped
  through each child's transform. `world_bounds` is the same in root space, and
  is what §19's camera targeting derives a transform from.
- `visit_visible` hands out each drawn node with its accumulated transform and
  opacity — the shape the renderer, the exporter and the overlay all want.
- `hit_test_bounds` answers with the topmost node whose **bounding box** holds a
  point. Bounds, not geometry: a click inside a curved shape's box but outside
  the curve still hits, which is adequate for §13's links and avoids flattening
  every path on every mouse move. `link_at` is that, filtered to linked nodes,
  taking the last match because later nodes draw over earlier ones.
- Both of those, and `links`, go through **the draw walk**, which is the only
  definition of draw order there is. `links` used to iterate the arena on the
  reasoning that nodes are created in document order — true until §24's live
  updates give a slot back and something else takes it, after which a node
  created late sits early in the arena and "the last match is the topmost" names
  the wrong link.
- A **clip** above a node narrows what can be hit or clicked, intersected down
  the chain in world space from each clip path's control bounds. §19b pans a
  figure inside a fixed window; the half panned out of the window is not on
  screen to have been clicked. Control bounds rather than a mask, because these
  are questions about where an object is — a mask is the renderer's business —
  and control bounds contain the outline, so the narrowing is conservative.

## Resources

`Resources` is the registry: a path, a kind and a span go in, a `ResourceId`
comes out, and the same path registered twice returns the same id. The scene
holds ids and never pixels, which is what keeps it usable with no GPU and no
filesystem (§64) and what lets §31's cache decide separately what is resident.

## Inspection

`stage_scene::inspect` answers §41 in text: `explain(scene, id)` gives a node's
kind, name, source location, transform, world and local bounds, parent,
children, resources and the placement arithmetic; `tree(scene)` prints the whole
graph. It lives here rather than in a UI so that the interactive inspector, the
`inspect` subcommand and the `B` overlay are three presentations of one answer.

## Tests

`crates/scene`'s unit tests cover the arena, identity, geometry and traversal.
`crates/scene/tests/robustness.rs` is the regression suite for the things found
by review rather than by use — cross-scene handles, stale handles, foreign
parents, unbounded depth, slot reuse, and the fields a removed node must not
keep. Rendering is tested against this crate from `crates/render` and the golden
suite; nothing here asserts anything about pixels.
