# stage-core

The vocabulary every other crate speaks. Units, geometry, transforms, colour,
stable identity and diagnostics.

`stage-core` depends on nothing — not even on the rest of the workspace. That is
deliberate: AGENTS.md §64 requires a layout object to exist without a GPU, and
the cleanest enforcement is that the types layout is written in cannot reach a
renderer even in principle.

## Modules

| Module | Contents |
|---|---|
| `scalar` | `Scalar`, an `f64` with total ordering so lengths can be map keys |
| `units` | `Abs`, `Em`, `Length`, `Ratio`, `Rel`, `Angle` |
| `geom` | `Point`, `Size`, `Rect`, `Sides<T>`, `Corners<T>` |
| `transform` | `Transform`, a 2D affine matrix |
| `color` | `Color`, hex parsing, source-over compositing |
| `ids` | `NodeId`, `IdAllocator`, `Name` |
| `diag` | `SourceId`, `Span`, `Severity`, `Diagnostic`, `Diagnostics` |

## Decisions worth knowing

**The canonical unit is the point (1/72 inch).** Chosen over inches because
PDF user space is already in points (ADR-0008) and font metrics conventionally
are too, so the two heaviest consumers need no conversion. `Abs::to_px(ppi)` is
the single place logical units become device units, per ADR-0002.

**Resolution is explicit and total.** A `Rel` cannot become an `Abs` without
being handed both a reference length and a font size. It is therefore impossible
to accidentally treat `50%` as an absolute distance — the type system refuses.

**Derived lengths must be compared with a tolerance.** `Abs::inches(0.3)` is
21.599999999999998pt, because 0.3 has no exact binary representation. Anything
that has been through a unit conversion, a transform or a layout pass needs
`approx_eq`. Exact equality remains correct for whole-inch values like the 16x9
page, whose point values happen to be exactly representable — which is why the
page-geometry tests can and do assert exact equality.

**Transform storage is `(a, b, c, d, e, f)`, matching SVG and PDF.** Both
external formats the project reads and writes use that layout, so neither needs
a conversion step that could transpose a matrix by accident. Note `b` is the
vertical shear and `c` the horizontal one; that ordering is counter-intuitive
but deviating from it would guarantee a bug at every format boundary.

**Coordinates are y-down**, matching the `place(top + left, dx:, dy:)` model the
decks are authored in. A positive rotation therefore appears clockwise.

**Compositing happens in sRGB space, not linear light.** Linear is physically
correct; sRGB is what PDF, SVG, Canvas, Cairo and Typst all actually do. Since
the goal is reproducing decks authored against Typst (§3), matching the oracle
wins over physical correctness. Verified: see below.

**Runtime identity and authored identity are separate types.** `NodeId` is a
cheap handle valid within one compilation. `Name` is the `<residual>` the author
wrote, and survives recompilation — which is what makes §67's incremental
updates and §24's `update(<curve>, data)` meaningful. Conflating them would
break live data across a source edit.

**Diagnostics never sanitise.** `Color::from_hex`, `Name::new` and
`Transform::invert` all return `None` on bad input rather than guessing, so the
caller can emit a diagnostic naming a source location (§34). A presentation that
renders the wrong thing quietly is worse than one that says what went wrong: the
first is discovered on stage.

**And the caller must actually emit one.** Returning `None` rather than
guessing is half the rule, and the cheaper half. Three subsystems built the hard
half correctly and then dropped the report on the floor:

| Where | The machinery | What was missing |
|---|---|---|
| Font families | discovery loads a requested set | the document was never asked what it names |
| Maths characters | layout drops what it cannot set | a comment said the text layer reported it; maths never reaches the text layer |
| SVG elements | the parser reports what it skipped | `parse(..).ok().map(\|p\| p.document)` |

None was visible to a structural test — the output is a *hole*, not a wrong
value — and none was visible to a golden image, because the reference decks do
not contain the case. Each was found by asking one question of a subsystem that
can decline to draw something: **who hears about it?** That question is worth
asking of any new code that can return `None` for a reason a presenter would
want to know.

## Oracle verification

`Color`'s compositing is pinned against Typst. `scripts/probe-color.sh` renders
known `transparentize` expressions and samples the pixels; the values are
asserted in `color::tests::oracle_verified_compositing_over_white`.

Agreement is asserted to within 1/255 rather than exactly. The oracle quantises
alpha to 8 bits at every step — `transparentize(50%)` becomes `128/255 = 0.50196`,
not `0.5` — so its output differs from exact arithmetic by up to one
least-significant bit. Storing `f32` makes this implementation *more* accurate.
The divergence is deliberate and sits far inside the structural tolerances the
golden-image harness uses.

The `transparentize` semantics themselves were confirmed exactly: alpha scales
by `1 - amount`, and applying it twice compounds to 0.49 rather than subtracting
to 0.4.

## Testing

Effectively all of the crate's tests are unit tests here. Cases are drawn
from the reference decks wherever possible — the 16x9 page, `inset: (bottom: 1em)`,
`radius: 0.2in`, `rotate(270deg)`, the full colour palettes of both decks, and
the literal `matrix(1.29365 0 0 1.29622 34 34)` from `TernaryArrow.svg`.

Degenerate input is tested explicitly, because §34 forbids crashing on malformed
presentations: zero-height sizes have no aspect ratio rather than an infinity,
singular transforms have no inverse rather than NaNs, fully transparent
compositing does not divide by zero, and a span past end-of-file clamps rather
than panicking.
