# Authoring

How a presentation is written, and what it becomes.

Covers `stage-doc` (the document model), `stage-deck` (the builders) and
`stage` (the facade a deck depends on). AGENTS.md §14, §15, §15b and §46.

---

## The decision

**A deck is a Rust program.**

The project spent a phase on the alternative — a small markup language with its
own lexer, parser, evaluator and diagnostics — and then reversed. The reversal
was the user's, and the reasons were these:

- the engine's thinking stays in one language, with one toolchain and one set of
  rules;
- future design is not boxed in by another system's syntax, and does not have to
  keep answering "what does *that* system do here?";
- `rustc`'s diagnostics are better than anything this project would write for a
  bespoke grammar, and they are free;
- the whole language — loops, functions, modules, traits, `Iterator`, `cargo` —
  is available without any of it being designed;
- the escape hatch for anything the engine does not do is the language itself.

What it costs, recorded so nobody rediscovers it: a deck needs a Rust toolchain
to *build* (though not to *present* — see §28 and `deck_root!` below), authoring
is more verbose than markup, and live reload becomes rebuild-and-reload.

### What survived the reversal

Nearly everything, and that is the interesting part. The bugs the markup front
end uncovered — page settings that were accepted and never applied, styles that
never reached an equation, alignment measured against the wrong width, links
that could never be constructed — were all bugs in the **model and layout**,
which is kept. Only the lexer, parser and evaluator were superseded.

That is what §15's "define the semantic model, then the syntax" bought. It is
worth restating as a rule: *the model is the durable artefact; a way of writing
it is not.*

---

## The layers

```text
    a deck (a Rust crate)
        │  depends on
        ▼
    stage            facade: Deck, run(), driver, regression
        │
        ├──► stage-deck     builders: text, place, boxed, image, math, …
        │        │
        │        ▼
        │    stage-doc      Content, Item, TextStyle, Align, Relative, Page
        │        ▲
        └──► stage-runtime ─┘   compile: fonts, layout, scenes, textures
                 │
                 ▼
             window, PNG, PDF
```

`stage-doc` depends on `stage-core` and nothing else. `stage-deck` depends on
those two and nothing else — no fonts, no renderer, no window. A deck's
structure can therefore be built and asserted in a test with no graphics
present at all, which is §64 applied one layer higher than it was written for.

### Why the model is its own crate

It used to live inside the crate that parsed the markup language, which made it
look like that language's internal representation. It is not. It is the
interface between *how a deck is written* and *how a slide is drawn*, and it has
several consumers: layout, PDF export, the scene inspector, and any future front
end. Naming it after what it is was the first step of the reversal and the one
that made the rest cheap.

---

## API principles

Recorded in AGENTS.md §15; here is how each shows up in the code.

**Builders, not positional arguments.** Rust has no named arguments.
`boxed().width(w).inset(i).fill(c)` reads at the call site, takes its options in
any order, and gains one later without breaking a caller. Each builder is a
plain struct with `#[must_use]` setters and a `From<Builder> for Content`.

**`body` finishes a builder.** `place(..).at(..).body(x)` returns `Content`, not
a `Placed`. Everything configurable comes before it, and the type then says the
thing is built.

That is measured, not stylistic. Across the two reference decks, the demo, the
playground and the first user's own decks, `.body(..)` was the last call in 109
of 110 chains — and each of those 109 in a helper returning `Content` needed a
`.into_content()` after it, which carries no meaning at all. Making `body`
terminal deleted 81 of them and changed no pixel of any of the ninety reference
images.

The cost is a real constraint: an *object's own* option can no longer be
applied after the body. The one place in the repository that did it reads
better rearranged — whatever is conditional goes before `.body`, which is where
it belongs.

**A style can be said afterwards.** `body` being terminal is what made the one
remaining nesting in the API: to set a size over a block, the block went inside
`styled().size(..).body(..)`, which is a wrapper, a second `body(..)` and a
closing bracket for one setting.

```rust
place(Bottom + Right).body(styled().size(pt(28.0)).body(counter("page") + text(" / ") + counter("total")))
place(Bottom + Right).body(counter("page") + text(" / ") + counter("total")).size(pt(28.0))
```

The `Styling` trait is the second line: the same eleven settings `styled()`
carries, on `Content` and on `Text`, each returning `Content`. It builds the
same document — asserted by comparing the two models directly — so nothing
below the authoring layer knows there are two spellings.

Reported as friction by the first person to learn the API from the examples,
and it was real: **the example decks called `styled()` 22 times, and half of
those were this shape**. Those eleven are now flat. The other eleven state a
style as a *preamble* over a multi-line `+` chain, where a setting at the end
would be one nobody sees until they have read the whole block — `styled()` is
still the way to say it first, and the way to name a style and reuse it.

Three rules make it safe rather than merely short:

- **It sets the style of the text inside.** An object's own properties stay on
  its builder, before its body: `boxed().fill(BLACK).body(..)` is a black box,
  `boxed().body(..).fill(WHITE)` is white words. That is the one thing to know
  before writing it, and it is the same rule as `styled().fill(..)` around a
  box, which has always meant the words.
- **Repeats collapse into one scope and the last wins.** A nested scope would
  have meant the *earlier* call won, since the inner one wins at layout — a
  trap, and the reason `restyle` merges in place.
- **A style stated inside still wins**, so `text(..).fill(RED)` inside a block
  set to blue is still red — *including* when the block is one helper's run and
  the style comes after it.

  That second half was wrong for a while, and the way it was wrong is worth
  keeping. `text(..)` writes its style onto the run **and** onto the scope
  around it, and layout merges the run's own copy last. An earlier fix concluded
  that a style said afterwards should therefore be written into *both*, so that
  `caption("x").size(pt(40.0))` came out at 40 rather than at whatever `caption`
  had set. It does — and so does `content![caption("x")].fill(WHITE)`, which
  erased the red `caption` chose, while `content![caption("a"), caption("b")]
  .fill(WHITE)` kept it, because two items leave no single scope to write into.
  One helper and it lost its colour; two and it did not.

  So the rule is the other way round: a scope that *is* one `text(..)` — one run
  whose own style is the scope's, the shape `Text::build` makes and nothing else
  does — is that run's own style, and a style said around it wraps rather than
  replacing. Everything else still collapses, which is every container and every
  multi-item block.

  The cost, stated because it is real: two *block* settings chained onto a bare
  run — `text("x").leading(em(0.5)).align(Left)` — now nest rather than
  collapsing, so repeating one of those in that one shape is won by the earlier
  call. A style a chain is still holding a `Text` for goes onto the run
  directly, which is why the *first* such setting costs nothing.

  It is not fixable in general without giving a chain an identity a `Content`
  does not carry: `f().size(a)` and an `f` that ends in `.size(a)` produce the
  same value, so no rule that reads the value alone can tell them apart. A
  marker in the document model would have meant a new field on `Item::Styled`,
  which is constructed outside this crate.

`Text` gets the trait as well, which adds only the four settings a *block*
carries — `align`, `leading`, `spacing`, `list_marker` — since its own `size`,
`fill` and `bold` are inherent and win. The container builders deliberately do
not have it: `boxed()`, `place(..)` and `image(..)` have a body still to come,
and a style applied before it would have nothing to reach, so leaving them out
turns that into a compile error naming the method rather than a setting that
was quietly dropped.

**A helper takes `impl IntoContent`, and converts once.** A parameter typed
`Content` forces every caller to convert; typed `impl IntoContent` it accepts a
`text(..)`, a `boxed(..)`, a string, or content. Widening seventeen parameters
in the reference decks removed twenty-two conversions at their call sites.

The catch, worth knowing before hitting it: `+` joins **`Content`**, so a
parameter still generic cannot be added to anything. A helper that composes with
`+` converts once at its boundary —

```rust
fn caption(text: impl IntoContent) -> Content {
    let text = text.into_content();
    text + parbreak() + image("Figures/map.png")
}
```

— which is the same shape as `fn f(s: impl Into<String>) { let s = s.into(); }`,
and turns N conversions at call sites into one. Closures cannot take `impl
Trait` at all, so a closure parameter stays `Content`; that is Rust, not a
choice made here.

**`content!` and `slides!`.** A slide is a sequence of content and a section is
a sequence of slides, and both are `vec!`-shaped because that is what a Rust
programmer expects. `slides![]` exists because `slide(..)`, a bare `content![]`
and a builder carrying steps are three different types that all become a
`Slide`, so a hand-written `vec![]` needed `.into()` on every element —
thirty-three of them in the radiometric deck alone, saying nothing.

**Two drawing primitives, and no more.** §10 asks for a rectangle, a rounded
rectangle, a line, a path, borders, fills and clipping. `boxed` covers the
first two and their borders, fills and clip; `shape` covers the rest — a run of
straight and curved segments, filled, stroked, or both.

That is the whole graphics vocabulary, and it is deliberately not tied to
anything. An earlier version reached the same picture through a `bars` field on
a plot series, which was the right capability arrived at from the wrong
direction: **a rectangle on a slide is a drawing capability, and a plot is one
thing that happens to want it.** A deck that wants a bar chart writes one out of
`boxed` and `shape`, the way it writes its own `SlideTitle` (§14) — and the
engine does not grow a chart type per chart.

It is called `shape` rather than `path` because `path` is a built-in attribute
in Rust and a glob-imported function of that name loses to it: `path(..)` in a
deck fails with *expected function, found built-in attribute*. That was found by
writing a deck with it, not by compiling the crate, where the name resolves
locally and the collision never appears.

**Types carry meaning.** Two length types, deliberately:

| Function | Type | Because |
|---|---|---|
| `inches`, `pt`, `mm`, `cm` | `Abs` | it is what it says |
| `em`, `percent` | `Relative` | it depends on the text size, or the container |

Anything that *may* be relative takes `impl Into<Relative>` and accepts both.
Anything that *must* be absolute — a font size, a stroke thickness — takes
`Abs`, so `text("x").size(percent(50.0))` does not compile. An earlier version
took `Relative` everywhere and silently discarded the relative part; that is the
class of mistake the types are here to catch.

Alignment is two types for the same reason. `Top + Left` works because
`Add<HAlign> for VAlign` exists; `Left + Right` — an alignment with no sensible
reading — is a compile error because `Add<HAlign> for HAlign` does not.

**A builder is not the default shape.** `Boxed`, `Placed`, `Figure` and the
rest earn theirs: they accumulate options and produce a different type, and the
type they produce should not be assembled by hand. `SlideBuilder` and
`StepBuilder` did not — each wrapped one struct whose fields were already
public, guarded no invariant, and charged for itself at the end of every helper
that named `Slide` or `Step` as a return type, where the deck wrote `.into()` to
convert a value into itself. `slide(..)`, `show(..)`, `dim(..)` and `look_at(..)`
return the thing. The test is whether the type could be built correctly without
the builder; if it could, the builder is a tax.

**Content is a value.** `Content` can be held in a variable, returned from a
function, collected from an iterator (`FromIterator`, flattening, so a helper
returning several items nests no deeper than writing them out), stored in a
`Vec`. That is what makes an
author's own abstractions free, and §14 requires it: the engine must not know
the names `SlideTitle`, `PageNumber` or `GeoEntry`, because they are functions
in the deck. Every example deck defines its own and the engine never sees them.

**Compose with `content![]` and `+`.** A slide is a sequence, so the macro is
`vec!`-shaped. Inline runs join with `+`, which works across builders because
`Content`'s `Add` is generic over `Into<Content>` and every builder implements
it.

**No macro DSL.** No `deck! { … }` proc-macro reinventing markup inside Rust.
That would reintroduce a second grammar, worse errors and opaque expansion —
every problem the reversal avoided — while looking clever. The one macro,
`content![]`, expands to a sequence of `Content::from` calls and has no grammar
of its own.

**Common things must be short.** Measured by porting real slides, not by
opinion. If placing a title takes six lines the API is wrong.

### Domain notation is allowed where it earns it

Mathematics is a string:

```rust
math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2")
```

Not a retreat to markup. Mathematical notation is a domain language with a
century of convention behind it, it is what a scientist already writes, and a
builder API for it would be unreadable. The test for any future notation: does
it describe a *domain* with its own established written form, or is it a
document syntax by another name?

### Errors that types cannot catch

`rustc` is the primary diagnostic, and the API's job is to make wrong statements
fail to compile. What is left over is this project's:

- a missing font, an unreadable figure, an unknown maths symbol — reported as
  diagnostics on the compiled deck, never as a crash (§34);
- a malformed colour — `hex` is a `const fn` that panics, so a typo in a deck's
  palette is a *compile* error pointing at the line, and the same call on a
  runtime string panics with the same message.

---

## What a deck looks like

```rust
use stage::prelude::*;

const CGEM: Color = hex("#90C5FB");

fn page_number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.3), inches(-0.3))
        .body(counter("page").fill(CGEM).size(pt(32.0)))
}

fn main() -> ExitCode {
    Deck::new()
        .font("Arial")
        .assets(deck_root!())
        .slide(content![
            place(Top + Center).dy(inches(0.5)).body(text("Results").size(pt(76.0))),
            place(Top + Right).at(inches(-1.0), inches(2.4))
                .body(tag("figure", image("Figures/grid.png").width(inches(6.5)))),
            page_number(),
        ])
        .run()
}
```

`run()` reads the command line: present (the default, and what a leading flag
means), `check`, `render`, `pdf`, `record`, `package`, `inspect`, `names`,
`fonts`, `adapters`, and `help` — which is also `--help` and `-h`, because
asking a program what it does is the one flag that cannot mean "do it". One
program, several outputs, and the same compilation behind all of them — so what
is exported is what was shown.

A positional argument that is not what it should be is refused with the usage
text and exit 2, *before* anything is compiled: `render out 192o` used to write
1920-pixel images, `record talk 3o` recorded at 30 frames a second, and
`inspect map` printed slide one while the author waited to be told about an
object called `map`. All three are §34's failure — the wrong output, produced
quietly — and `Deck::run` reads them through one pure function that a test can
call with a command line.

### Slides are not in the model

`Deck::document()` joins the slides into one `Content` with `Item::Pagebreak`
between them, and layout decides where pages fall. The model has no notion of a
list of slides, because a document does not: §20 wants a slide's *states* to be
modifications of one scene rather than separate scenes, and a model that hard-
codes "a deck is a `Vec<Slide>`" would have to be undone to get there.

### Slides with states

A slide may be a body and a list of steps (§20, ADR-0013). Each step is one
press of the forward key and names objects the body tagged:

```rust
slide(content![
    place(Top + Left).body(tag("grid", image("Figures/grid.png").width(inches(7.0)))),
    place(Top + Right).body(tag("reading", text("2.31 ppm"))),
])
.step(look_at("grid"))
.step(show("reading").look_at("reading").dim("grid", 0.35))
.step(whole_slide().dim("grid", 1.0))
```

Four states from one layout. `Deck::slide` takes either content or a slide with
steps, so a deck that does not use states never has to mention them.

The change constructors — `show`, `hide`, `dim`, `shift`, `scale`,
`look_at`, `whole_slide`, `hold` — are free functions that are *also*
builders, because most steps are one change and `show("note")` should be the
whole step. Chaining adds more to the same step.

Steps animate. Opacity and transform interpolate over `Session::fade_duration`
(shorter than a camera move, on purpose); visibility steps, so an object
appearing fades up from nothing and one leaving fades down before it goes.
Animation is how a state is *reached* and never what it is, so an exported deck
and a presented one show the same thing.

An object some step shows is hidden until then, which is what makes an
incremental reveal read the way it is written; ADR-0013 argues why that is
inferred rather than restated in the body.

### `deck_root!`

§28 forbids assuming a presentation runs from where it was written, and a deck
being a program adds a second case: `cargo run` puts the executable in
`target/debug`, nowhere near the figures.

`deck_root!()` expands to the executable's own directory, **unless** that
directory is inside a Cargo `target` directory — recognised as a directory named
`target` whose parent holds a `Cargo.toml`, so a deck *about* targets is not
caught — in which case it is the deck crate's source directory, supplied by
`env!("CARGO_MANIFEST_DIR")` at the deck's own compile time.

The compile-time path is the fallback rather than the first choice, so a
packaged deck can never be shadowed by a directory that only exists on the
author's machine.

**A deck that says nothing gets the same answer.** `Deck::assets` used to
default to `"."`, so omitting one line made a deck depend on the working
directory — precisely what §28 forbids assuming, and invisible until somebody
opened the executable from a file manager on another machine and found every
figure missing. The default is now `resolve_deck_root(None)`: the same rule,
without the deck's manifest directory to fall back on.

---

## Regression testing

`stage::regression::check(&deck, "name", states)` compiles a deck, drives a real
`Session` through every state, renders each at 480 pixels across and compares it
against `tests/golden/reference/name{n}.png`. A deck crate gets visual
regression testing by writing one `#[test]`.

States rather than slides, and through a `Session` rather than around one:
§50 claims a static deck and a live presentation are two representations of the
same scene, and this is where that claim is checked. Images produced any other
way would be testing a second implementation of states.

It lives in the facade rather than in a test file because every deck wants it —
the reference decks in this repository and any talk written later. §36 asks for
the reference presentations to become regression tests; this is the machinery.

Small images on purpose: a slide at 1920 across is two megabytes of reference
for a change that shows at a tenth of that, and the failures worth catching here
are layout and colour, not hinting.

`UPDATE_GOLDEN=1` rewrites the references. **Look at them before committing.** A
regenerated reference nobody inspected records the bug instead of catching it.

---

## Evidence the port is faithful

**History.** `examples/ergodic` and `examples/radiometric` were the author's own
unpublished survey decks and were removed with ADR-0017; they are named here
because they are what this evidence was gathered from, and there is no way to
state the evidence without them. Only `examples/demo` still exists, and only its
goldens still run.

The example decks were ported from the markup versions against references
generated by the markup front end, compared at zero tolerance:

| Deck | Result |
|---|---|
| `examples/demo` | pixel-identical on the first run |
| `examples/ergodic` (since removed) | 3 of 5 slides identical; 2 differed |
| `examples/radiometric` (since removed) | differed |

Every difference had one cause: the markup wrote `A \ B`, and the space before
the hard break stayed in the line, widening it by half a space and shifting a
centred block. The Rust decks have no such space. The differences were inspected
image by image, the Rust rendering judged correct, and the references
regenerated.

That is worth recording because it is the strongest available evidence that the
authoring API and the markup language describe the *same* documents, and that
the reversal cost no fidelity.

---

## Rejected alternatives

**A `deck! { … }` proc-macro.** Would let a deck look like markup while being
Rust. Rejected: it is a second grammar with worse errors and opaque expansion,
which is precisely what the reversal was for. §15 states this as a rule.

**Keeping the markup front end alongside the API.** Two ways to write a deck
means two things to keep working, two sets of semantics to keep aligned, and a
standing temptation to add a feature to one and not the other. The front end is
being retired.

**A trait `IntoContent` of this crate's own.** Was tried; replaced by
`Into<Content>`. The bespoke trait meant `+` needed an impl for every pair of
builder types, because the standard `Add` on `Content` could not be generic over
it. `IntoContent` survives as a marker with a blanket impl, purely so signatures
can read `impl IntoContent`.

**Positional constructors, or struct literals with `..Default::default()`.**
Rejected for the reason builders exist: eight-parameter calls are unreadable and
`..Default::default()` at every call site is noise that hides the one field that
matters.
