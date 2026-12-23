# ADR-0012: Rust as the presentation authoring language

- **Status:** **accepted** — reversed by the user on 2026-08-27, the same day it was declined. See *The reversal* at the end.
- **Date:** 2026-08-27
- **Relates to:** AGENTS.md §14, §15, §23, §28, §34, §46, §67

## The question

AGENTS.md §46 (Phase 9) plans a bespoke source language: tokenizer, parser,
AST, evaluator, variables, functions, named arguments, conditionals. Should
presentations instead be written in **Rust**, against a typed API, compiled by
the Rust compiler?

## Does it invalidate what exists?

No, and this is the decisive practical fact.

§15 already says: *"syntax is secondary to the underlying representation. First
define the semantic model. Then define syntax. Do not allow syntax decisions to
dictate the architecture."* Everything built so far — `stage-core`,
`stage-scene`, `stage-text`, `stage-render` — **is** that semantic model. A
source language is a front end that produces a `Scene`.

Choosing Rust means the front end is `rustc`. Nothing built is discarded:

| Subsystem | Under a DSL | Under Rust |
|---|---|---|
| units, geometry, transforms, colour | unchanged | unchanged |
| scene graph, identity, z-order | unchanged | unchanged |
| text, shaping, fallback, symbols | unchanged | unchanged |
| rasterizer, atlas, clipping | unchanged | unchanged |
| missing-glyph / missing-asset diagnostics | unchanged | unchanged |
| tokenizer, parser, evaluator, type checker | **months of work** | **deleted from the plan** |

The scene-building API has to exist either way — a DSL evaluator has to call
*something* to construct a scene. Making that API the authored surface is
strictly less work, not a redirection.

## Mock: a title slide

The reference decks' idiom, in a hypothetical Typst-like DSL:

```typst
#let Red = rgb("#D94F3D")
#let SlideTitle(body) = place(top + left, dx: 1in, dy: 0.6in,
  text(size: 48pt, fill: white, body))

#slide[
  #SlideTitle[Radiometric Survey]
  #place(top + right, dx: -1in, dy: 0.6in, image("Figures/Map.png", width: 6in))
  #place(bottom + left, dx: 1in, dy: -0.5in)[
    Anomaly at #text(fill: Red)[2.31 ppm] over the #text(style: "italic")[CGEM] block.
  ]
]
```

The same slide in Rust, against the native API:

```rust
const RED: Color = Color::hex(0xD9_4F_3D);

fn slide_title(deck: &mut Slide, body: &str) {
    deck.place(Top + Left, in_(1.0), in_(0.6),
        text(body).size(pt(48)).fill(WHITE));
}

pub fn radiometric_survey(deck: &mut Slide) {
    slide_title(deck, "Radiometric Survey");

    deck.place(Top + Right, in_(-1.0), in_(0.6),
        image("Figures/Map.png").width(in_(6.0)));

    deck.place(Bottom + Left, in_(1.0), in_(-0.5),
        para()
            .then("Anomaly at ")
            .then(text("2.31 ppm").fill(RED))
            .then(" over the ")
            .then(text("CGEM").italic())
            .then(" block."));
}
```

Verbosity cost: real but modest. The mixed-formatting paragraph is where it
bites — `.then(...)` chains are clumsier than interleaved markup. Everything
else is comparable or better.

`slide_title` is a plain function. §14 wanted user-defined `SlideTitle`,
`PageNumber`, `GeoEntry` as *user-level abstractions the engine does not know
about* — that requirement is satisfied by the host language for free, with
autocomplete and go-to-definition.

## Mock: where Rust clearly wins

Live data (§23, §24). Under a DSL this needs a binding layer, a value marshaller
and a dynamic type system:

```rust
let residual = deck.plot("residual")
    .x(Axis::linear(0.0, 10.0).label("offset (km)"))
    .y(Axis::log(1e-3, 1e3).label("misfit"))
    .series(Series::line(&depth, &misfit).color(RED));

deck.on_message("inversion", move |scene, msg: Update| {
    scene[residual].set_series(0, &msg.depth, &msg.misfit);
});
```

`residual` is a typed handle. Rename the field, delete the plot, change the
series type — the compiler finds every use. A DSL would find it at runtime,
during the talk.

Camera targeting (§19) with the same property:

```rust
let anomaly = deck.group("anomaly", |g| { /* ... */ });
deck.state("zoomed", |s| s.camera(Camera::focus(anomaly).pad(pt(24.0)).ease(EaseInOut, ms(700))));
```

## Mock: a light macro recovers most of the terseness

If verbosity proves annoying, macros are additive and stay inside Rust — no
parser, no evaluator, no new error-reporting machinery:

```rust
slide! { deck,
    place(top + left,  dx: 1.in,  dy: 0.6.in)  => title("Radiometric Survey"),
    place(top + right, dx: -1.in, dy: 0.6.in)  => image("Figures/Map.png").width(6.in),
    place(bottom + left, dx: 1.in, dy: -0.5.in) => para![
        "Anomaly at ", red("2.31 ppm"), " over the ", italic("CGEM"), " block."
    ],
}
```

This is a decision that can be deferred. Start with plain functions; add macros
only where measured pain justifies them.

## The honest arguments against

1. **Compile latency is the real risk.** §67 wants incremental recompilation and
   §58 wants source reload. A 5-second rebuild between edit and view would be a
   worse authoring experience than any DSL. This must be de-risked *early*, not
   discovered in Phase 15.
   **Mitigation:** the presentation compiles to a `cdylib` that the runtime
   loads and hot-reloads; the engine is a prebuilt dependency, so an edit
   recompiles one small crate. Needs a spike to confirm the number.

2. **Portability regresses (§28).** "Copy package → run presentation" now means
   shipping a compiled artifact per platform, or requiring a Rust toolchain on
   the target. A DSL deck is a text file that runs anywhere the runtime does.
   **Mitigation:** package the built `cdylib` alongside assets; accept that
   cross-platform decks need a build per platform. This is a genuine loss.

3. **Authoring-error quality is a wash, not a win.** rustc is excellent at
   *structural* errors — typos, wrong types, missing arguments — and those come
   free. But *content* errors are the ones that matter here (no font covers this
   glyph, this asset is missing, this equation will not parse), and those are
   ours to report either way. The diagnostics already built stay exactly as
   valuable.

4. **It departs from the charter's stated plan.** §14–§15 and §46 describe a
   bespoke language. This ADR proposes overriding that, on the authority of §15's
   own "syntax is secondary" and the project owner's judgement.

5. **The audience is one expert.** If these decks were ever to be authored by
   collaborators who do not write Rust, this choice would be wrong. Recorded
   because it is the assumption the decision rests on.

## Decision

**Rejected.** The bespoke source language of §14–§15 and §46 stands.

The project owner weighed the trade and chose portability and diagnostic
control over implementation cost and ease of scripting. Both halves of that are
the arguments this ADR itself rated as the strongest against:

- **Portability (§28) is a first-class goal, not a nicety.** "Copy package → run
  presentation" is a text file plus assets. Under Rust it is a compiled artifact
  per platform, and §28 explicitly says portability must not be an afterthought.
- **Diagnostics are better under a DSL than this ADR credited.** The ADR argued
  error quality was a wash because content errors are ours either way. That
  undersells it: with a DSL, *every* error is ours — structural mistakes as well
  as content ones — so a misspelled argument, a bad colour and a missing glyph
  can all be reported in the same domain vocabulary, with the same source
  snippets, tuned for someone writing a talk rather than someone reading rustc.
  Owning the whole diagnostic surface is worth more than inheriting an excellent
  one built for a different audience.

The implementation cost is accepted deliberately, and is consistent with §1's
"own the core".

### What this ADR is kept for

Not the outcome, but the reasoning: a future agent proposing "just use Rust" to
save Phase 9 should find this and the reasons it was declined, per §69's
requirement to document rejected alternatives.

### What survives the rejection

The observation that made the ADR arguable is still true and still load-bearing:
**the scene-building API has to exist either way**, because the DSL evaluator has
to call something to construct a scene. That API should be designed as a real
typed surface — it is what Phase 9's evaluator targets, and designing it well
keeps the evaluator thin.

## The proposal, as it stood

**Adopt Rust as the authoring language for Version 1**, with the native scene
API as the authored surface.

Conditions:

- The API is designed as a real semantic surface — typed handles, anchors as
  values, exhaustive enums — not a thin wrapper over the scene graph.
- **Hot-reload is spiked before Phase 10.** If edit-to-view cannot get under
  roughly a second, this decision is revisited rather than endured.
- A DSL front end remains possible and is not designed out. It would lower to
  the same API, so it stays purely additive.
- Phase 9 in AGENTS.md is replaced by "design the authoring API", which is
  smaller and was needed regardless.

## Consequences

- Phases 9 and 46 shrink dramatically; the schedule moves toward camera, states,
  animation and live data — the features that actually distinguish this runtime
  from a PDF.
- §23's external-process interface becomes ordinary Rust, and §24's live updates
  become typed method calls rather than a dynamic binding layer.
- The 5653-name symbol table becomes autocompletable identifiers rather than
  strings parsed at runtime.
- Presentation packages (§28) carry a compiled artifact. An ADR at Phase 20 must
  address cross-platform distribution.


---

## The reversal

**2026-08-27, the user, after the bespoke language had been built and used.**

The DSL was not a paper alternative when this was reversed. It existed: lexer,
parser, evaluator, roughly 3,500 lines and 90 tests, and all three example decks
were written in it. The decision was taken with that in hand, which is the only
way it could have been taken well.

The user's reasons, in their words: the entire thinking for the package stays
self-contained; future design is not limited by another system's syntax; and
they want to develop in Rust. Stated separately and worth repeating: *"The goal
is not to rewrite typst, but to make our own set apart scripting engine for
presentations, in rust."*

### What the built DSL taught, which the argument above could not

Every reason this ADR gave for the DSL survived contact with the implementation
except one, and that one turned out to be decisive.

- **"Decks stay portable text files (§28)."** True, and it does not help as much
  as it reads. The figures, fonts and assets are the portability problem; a
  built executable beside them is no worse than a source file beside them. The
  real §28 work — resolving assets relative to the deck rather than the working
  directory — had to be done either way, and is now `deck_root!`.
- **"Owning every diagnostic an author sees."** This is the one that did not
  hold. The diagnostics that mattered in practice were about **the world**, not
  the grammar: a missing figure, a font that resolved to the wrong cut, an
  unknown mathematical symbol. Those are kept and unchanged. The diagnostics the
  DSL owned — unexpected token, unknown identifier, wrong argument type — are
  exactly the ones `rustc` does better, and this project spent real effort
  producing worse versions of them.
- **"Structural mistakes included."** Also inverted. Several structural mistakes
  the DSL *accepted silently* are now compile errors: a font size given as a
  percentage, an alignment combining `left` with `right`, a vertical alignment
  where a horizontal one was needed. Each had been a runtime diagnostic to write
  and maintain; each is now something that cannot be typed.

### What it cost, and what it did not

Deleted: `stage-lang` entirely — lexer, parser, AST, evaluator, native
built-ins. About 4,500 lines with their tests.

Kept: everything else, which is the large majority. `stage-core`, `stage-scene`,
`stage-text`, `stage-math`, `stage-svg`, `stage-image`, `stage-render`,
`stage-platform`, `stage-runtime`, the camera, the animation system, the golden
harness — and, crucially, the **document model and the layout engine**, which
moved to `stage-doc` and `stage-layout` and were not otherwise touched.

Nearly every bug the DSL work found was a bug in that kept half: page settings
that were accepted and never applied, styles that never reached an equation,
alignment measured against the wrong width, links that could never be
constructed. That work is not lost; it is the reason the ported decks rendered
correctly on the first attempt.

### Evidence the reversal cost no fidelity

The three example decks were ported and compared, at zero tolerance, against
reference images produced by the DSL. `examples/demo` matched pixel for pixel.
The other two differed only where the markup left a trailing space before a hard
line break, shifting a centred block by half a space — an artefact of the markup,
not of either renderer.

### What this ADR is now kept for

The prediction it made and got exactly right:

> The scene-building API has to exist either way, because the DSL evaluator has
> to call something to construct a scene. That API should be designed as a real
> typed surface.

It was, and making it the authored surface was the reversal. A future agent
proposing to add a markup front end should read both halves of this document:
the case for one is genuine, and the case against it is now evidence rather than
argument.
