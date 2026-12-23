# AGENTS.md

# Live Scientific Presentation Runtime

This is the brief the project is built from: instructions to the agents working
on it, and the reasons behind them. `README.md` is the introduction,
`docs/known-issues.md` is what is wrong or missing, and `./scripts/check.sh` is
the gate every change passes.

> **On the numbering.** Section numbers are stable and are cited throughout the
> source. When this document is revised, sections are rewritten in place rather
> than renumbered, and new ones are inserted with a suffix (§15b), so that a
> `§29` in a comment still means what it meant when it was written.

## Mission

Build a **presentation scripting engine in Rust**: a native, programmable
runtime in which a talk is a Rust program, with the visual control and
typographic quality of a typesetting system and the capabilities of a live
graphical application.

The finished system replaces this workflow:

    markup source
        ↓
    PDF
        ↓
    PDF viewer
        ↓
    presentation

with:

    a deck written in Rust
        ↓
    the authoring API
        ↓
    document model
        ↓
    layout engine
        ↓
    retained scene graph
        ↓
    real-time renderer
        ↓
    presentation window

**A deck is Rust code.** Not a document in a bespoke markup language that this
project also has to design, specify, parse and diagnose, but ordinary Rust that
calls an authoring API and produces a document model.

That is a deliberate decision, taken after building the alternative. What it
buys:

- **The engine is self-contained.** One language, one toolchain, one set of
  rules. There is no second grammar to keep consistent with the model beneath
  it, and no drift between what the model can express and what the syntax can
  say.
- **Nothing is inherited from anyone else's design.** A markup language for
  presentations is under constant pressure to resemble the markup languages
  people already know, and to answer "what does *that* system do here?". An API
  is free to be shaped by what a live, animated, data-driven presentation
  actually needs.
- **Diagnostics come from `rustc`.** A misspelled parameter, a wrong type, a
  missing argument: caught at compile time, at the right source location, by
  the best error reporting in the ecosystem. This project does not have to
  rebuild that, and cannot beat it.
- **The full language is available.** Loops, functions, modules, traits,
  generics, `Iterator`, the type system, `cargo` — for free, and without any of
  them having to be designed.
- **The escape hatch is the language itself.** A deck that needs to read a CSV,
  call a solver, or generate a hundred slides from a directory of data does so
  in Rust, in the deck, without the engine growing a feature for it.

What it costs, stated plainly so nobody has to rediscover it:

- A deck needs a Rust toolchain to build. It is a program, not a document.
- Authoring is more verbose than markup, and the API's job is to keep that
  difference small.
- Compiling a deck is slower than parsing one. Live reload becomes a rebuild.

The runtime must additionally support:

- smooth camera zoom and pan
- interactive presentation control
- live-updating figures
- animation
- videos
- hyperlinks
- mathematical typesetting
- vector graphics
- raster images
- external/live programs
- live numerical data
- optional PDF export
- eventual recording to video/images

The system is intended to become a serious long-term software project. It is NOT a throwaway prototype.

The user has explicitly stated that time and development effort are not constraints. Prefer a correct, extensible architecture over a quick demonstration.

---

# 1. Most Important Constraint: Own the Core

The project must not depend on an existing presentation, typesetting, rendering, or graphics codebase.

Do NOT embed or build the project around:

- Typst
- LaTeX
- TeX engines
- MathJax
- KaTeX
- Skia
- Cairo
- Pango
- GTK rendering
- Qt rendering
- Electron
- browser rendering
- Chromium
- an existing presentation engine
- an existing PDF viewer
- an existing slide engine
- an existing game engine

Do not solve the central problem by wrapping another presentation system.

The authoring language is Rust, which is the toolchain rather than a
dependency: no crate is being wrapped, and nothing about a deck's meaning comes
from outside this repository. Everything a deck does is defined by the API in
this project.

The project is specifically intended to develop its own:

- document representation
- layout model
- scene graph
- rendering abstraction
- presentation state model
- animation system
- interaction model
- live-data interface
- export architecture

System APIs, operating-system APIs, graphics APIs, and low-level platform interfaces are acceptable where necessary.

A small number of low-level dependencies may eventually be considered if they do not replace a core subsystem, but Version 1 should be developed with the explicit goal that the project's fundamental behavior is understood and controlled by this codebase.

If a dependency is proposed, document:

1. exactly what it provides,
2. why implementing it internally is inappropriate,
3. whether it creates architectural lock-in,
4. what would be required to remove it later.

Never silently introduce a major dependency merely to accelerate a prototype.

---

# 2. Development Philosophy

This is a long-running autonomous development task.

Do not optimize for:

- "something that runs in an hour"
- superficial feature count
- demonstrations that bypass the architecture
- hard-coded slide rendering
- one-off special cases
- compatibility hacks
- undocumented behavior

Optimize for:

- clean abstractions
- deterministic behavior
- testability
- inspectable intermediate representations
- modularity
- portability
- numerical correctness
- rendering correctness
- extensibility
- good diagnostics
- reproducible builds
- long-term maintainability

When a difficult subsystem is encountered, stop and design it properly rather than accumulating hacks around it.

The agent is expected to spend substantial time:

- reading
- experimenting
- benchmarking
- designing
- writing tests
- refactoring
- documenting
- validating behavior
- comparing implementation alternatives

A feature is not complete merely because a simple example works.

---

# 3. Reference Material

> **This section is history now, and is kept because it explains the shape of
> everything below it.** The two talks it names were ported in full, which is
> what closed Version 1 (§60), and they have since been **removed** — they were
> the author's own unpublished survey work, and comparing against them had
> become, in the author's words, exhausted territory. ADR-0017 records the
> decision, what they were load-bearing for, and what replaced each part.
>
> What survives is the *standard* they set: the capability list below is what a
> real scientific talk turned out to need, and it is still the list. New
> comparison material, when there is any, comes from the author or from decks
> written here — `examples/` is the ladder, `examples/demo` the designed deck,
> `examples/stress` the heavy one.

The repository contained the user's existing presentations, written in the
markup system they are moving away from.

They were treated as **behavioural specifications**: they fixed what a
presentation must be able to look like and do. They did **not** fix how it is
written. Where the old markup and this project's API differed, the API won,
provided the resulting slide was the same.

What was inventoried, and what any replacement should be measured against:

- capabilities actually used
- layout primitives
- text properties
- math constructs
- image formats
- hyperlink behavior
- colors
- positioning patterns
- functions/macros
- conditional constructs
- page/slide transitions
- layering behavior
- use of transparent colors
- rotations
- list syntax
- inline formatting
- footnotes
- custom semantic objects
- unusual expressions
- appendix behavior
- bibliography behavior

The reference presentations are more authoritative than a generic feature wishlist.

The first release must be capable of reproducing them.

---

# 4. Observed User Presentation Style

The system must be designed around the following actual usage patterns.

## 4.1 Canvas

The user's presentations are generally:

    width  = 16 in
    height = 9 in
    margin = 0

The renderer must support an explicit logical presentation coordinate system independent of physical display resolution.

The presentation should render correctly at:

- 1920×1080
- 2560×1440
- 3840×2160
- arbitrary window sizes

without changing logical layout.

**A window that is not the page's shape** has to lose something, and which is a
choice (`stage_runtime::fit`). `Fit::Width` is the default and is what every
presentation did before there was a choice: the slide is as wide as the window,
so one wider than sixteen by nine loses the slide's bottom edge — which is how
this was reported, from a small window the night before a talk. `Fit::Page`
shows the whole slide with bars; `Fit::Height` matches the height. `zw`, `zh`
and `za` choose during a talk, `--fit` on the command line, `Deck::fit` in the
deck. It is the last thing applied on the way to pixels — a scale and an offset
in the frame loop — so the session's viewport is still the page, the camera
still works in page units, and nothing `render`, `record` or `pdf` writes
depends on it. It is a fact about a window.

---

## 4.2 Absolute positioning

Absolute positioning is a primary feature, not an escape hatch.

The user's existing code frequently uses constructs equivalent to:

    place(top + left, dx: ..., dy: ...)
    place(top + center, ...)
    place(bottom + right, ...)
    place(horizon + center, ...)
    place(...)

The new layout engine must support:

- absolute coordinates
- anchor points
- x/y offsets
- top/center/bottom anchors
- left/center/right anchors
- arbitrary combinations
- nested coordinate systems
- transforms

Do not force the user into a conventional flow layout.

Flow layout may exist, but absolute placement must remain first-class.

---

# 5. Required Version 1 Feature Set

Version 1 is complete only when the two reference presentations can be ported into the new system without fundamentally changing their visual design.

Version 1 must support all of the following.

## 5.1 Presentation configuration

Implement:

- logical page width
- logical page height
- margins
- background color
- default font
- default font size
- default text color
- slide boundaries
- slide numbering

---

## 5.2 Colors

Implement:

- RGB
- RGBA
- hexadecimal colors
- transparency
- alpha compositing
- named user variables for colors

The reference presentations use colors extensively.

Transparency is important.

Correct compositing order must be tested.

---

## 5.3 Text

Implement:

- text runs
- font family
- font size
- bold
- italic
- oblique
- underline
- text color
- line breaks
- paragraph leading
- paragraph spacing
- horizontal alignment
- nested formatting
- mixed formatting within one paragraph
- Unicode text
- symbols
- emoji where technically feasible
- text inside boxes
- text positioned independently
- rotated text

At minimum, Version 1 must handle the Latin/Unicode typography used in the reference presentations extremely well.

---

# 6. Fonts

Font handling must be treated as a major subsystem.

The renderer must not rasterize text into screenshots during layout.

Text must remain structured.

At minimum:

    font file
        ↓
    font parser
        ↓
    glyph selection
        ↓
    glyph metrics
        ↓
    shaping
        ↓
    glyph positions
        ↓
    rasterization
        ↓
    GPU/text atlas

The system must support the fonts used by the reference presentations, including Arial and Times New Roman when available.

Do not assume a font is available merely because it exists on the developer machine.

Implement explicit font discovery and diagnostics.

The runtime should eventually support bundled fonts so a presentation can be portable.

---

# 7. Mathematics

Mathematics is a first-class requirement.

The reference presentations use substantial mathematical notation, including:

- fractions
- superscripts
- subscripts
- Greek letters
- operators
- integrals
- sums
- vectors
- matrices
- accents
- underbraces
- spacing
- text inside mathematics
- mathematical symbols
- blackboard-bold symbols
- calligraphic symbols
- arrows
- parentheses and delimiters
- multi-line equations

Version 1 must support enough mathematical typesetting to reproduce the equations in both reference presentations.

Do not simply render equations as pre-generated images.

Mathematics must become structured scene objects.

For example:

    fraction
       ├── numerator
       └── denominator

rather than:

    bitmap("equation.png")

The long-term objective is to make mathematical components individually addressable and animatable.

---

# 8. Images

Version 1 must support raster images.

At minimum:

- PNG
- JPEG — baseline **and progressive**. Progressive was refused with a
  diagnostic for most of the project's life, on the grounds that exporters
  write baseline; the first two photographs a deck author downloaded were both
  progressive, which is what most web-facing encoders write now.
  `docs/architecture/imagery.md` has the decoder's shape and its measured
  agreement with libjpeg.

Support:

- explicit width
- explicit height
- aspect-ratio preservation
- cropping
- transparency
- image scaling
- image positioning
- image rotation
- layering

Large images must not require unnecessary CPU copies on every frame.

Image resources should be cached.

---

# 9. SVG / Vector Graphics

SVG is a major requirement because the user's presentations already use SVG figures.

Version 1 must support the subset required by the reference presentations.

The implementation should parse SVG into the project's own scene representation rather than merely displaying SVG through an opaque external renderer.

At minimum investigate and implement:

- paths
- fills
- strokes
- line joins
- line caps
- transforms
- groups
- opacity
- clipping
- images embedded in SVG
- basic text if required by reference assets

The SVG parser should be modular so additional SVG features can be added later.

---

# 10. Boxes and Primitive Geometry

Implement native primitives:

- rectangle
- rounded rectangle
- line
- path
- border/stroke
- fill
- clipping region

Required properties include:

- width
- height
- fill
- stroke color
- stroke width
- corner radius
- inset/padding
- opacity
- transforms

The user's presentations use boxes for:

- title cards
- borders
- labels
- black occlusion panels
- highlighted warnings
- logos
- containers
- visual grouping

These are not incidental use cases.

---

# 11. Rotation and Transforms

Implement a general 2D transform system.

At minimum:

- translation
- scaling
- rotation
- transform composition
- local coordinate systems

Use matrices internally rather than implementing special-case rotation logic.

Every scene node should be capable of participating in transforms where appropriate.

---

# 12. Layering and Z Order

The user's presentations depend heavily on deliberate ordering.

For example:

    image
    ↓
    black overlay
    ↓
    text
    ↓
    annotation

The scene graph must preserve explicit draw ordering.

Do not infer z-order from object type.

The source order should produce deterministic ordering unless explicitly overridden.

---

# 13. Links

Version 1 must support clickable hyperlinks.

Links must work for:

- text
- images
- boxes/groups where practical

The runtime must detect mouse interaction with linked objects.

PDF export must preserve links.

A link leads either **out of the deck**, to a URL the operating system opens, or **within it**, to the first slide that carries a named object (§17). Within the deck is what a citation needs: a reference on one slide leading to its entry in the references at the end. The two are kept apart by type, not by how a string is spelled. Following a link within the deck is a jump to that slide's first state, and the presenter must be able to come back from it to the slide and state it was followed from. An exported PDF carries it as a jump to that page. A link to a name that nothing in the deck carries is reported before the talk, not discovered during it.

The presentation runtime should visually indicate interaction only if configured to do so; do not impose browser-like styling on the user's presentation.

---

# 14. User Variables and Functions

The user's presentations define reusable objects such as:

    CGEM
    Red
    Green
    Blue
    Gray
    Potassium
    Thorium
    Uranium
    PageNumber
    SlideTitle
    EndOfSlide
    GeoEntry

These are **Rust items in the deck**: constants, functions, closures. The
engine provides none of them and knows none of their names.

    const CGEM: Color = hex("#90C5FB");

    fn slide_title(title: &str) -> Content {
        place(Top + Center).dy(inches(0.5)).body(text(title).size(pt(76.0)))
    }

Everything §14 previously demanded of a bespoke language — variables, functions,
arguments, named arguments, nested content, conditionals, expressions, reusable
styles, user-defined semantic helpers — Rust already has, with a type checker
and error messages this project could not match.

The requirement that survives is the one that mattered: **do not hard-code
`SlideTitle`, `PageNumber` or `GeoEntry` into the engine.** They must be
expressible by an author, in the deck, using nothing the engine reserves for
itself. The authoring API is judged by whether they can be.

---

# 15. Authoring API Design

The API is the project's user interface. It is designed, not accreted.

## The semantic model comes first

The document model — what a slide *is* — is the durable artefact. The API is one
way of building it; PDF export, live updates and any future editor are other
consumers of the same thing. Design the model, then design the API that
constructs it. Never let a convenience in the API dictate what the model can
represent.

## What the API should feel like

Concretely, this shape:

    fn results(data: &Survey) -> Content {
        content![
            slide_title("Results"),
            place(Top + Left).at(inches(1.0), inches(2.6)).body(
                boxed().width(inches(6.5)).body(
                    text("The ").size(pt(44.0))
                        + text("anomaly").bold()
                        + text(format!(" resolved at {:.2} ppm", data.peak)).fill(ACCENT),
                ),
            ),
            place(Top + Right).at(inches(-1.0), inches(2.4)).body(
                tag("figure", image("grid.png").width(inches(6.5))),
            ),
            page_number(),
        ]
    }

Principles:

- **Builders, not positional arguments.** `boxed().width(w).inset(i).fill(c)`
  reads at the call site and extends without breaking callers. Rust has no named
  arguments; builders are how to get them.
- **Types carry meaning.** `inches(1.0)` and `pt(60.0)` are lengths, not `f64`.
  A colour is a `Color`. An alignment is an alignment. Mixing them is a compile
  error rather than a wrong slide.
- **Content is a value.** It can be held in a variable, returned from a
  function, collected from an iterator, stored in a `Vec`. This is what makes
  author-level abstraction free.
- **Compose with `content![]`.** A macro for sequences, because that is what a
  slide is and `vec![]`-shaped syntax is what a Rust programmer expects.
- **No macro DSL.** Do not build a proc-macro that reinvents markup inside
  `deck! { ... }`. That reintroduces every problem this decision avoids — a
  second grammar, worse errors, opaque expansion — while looking clever.
- **Common things must be short.** If placing a title takes six lines, the API
  is wrong. Measure the API by porting real slides and counting.

## Domain notations are allowed where they earn it

Mathematics is written as a string in a compact notation:

    math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2")

That is not a retreat to markup. Mathematical notation is a genuine domain
language with a century of convention behind it, it is what a scientist already
writes, and a builder API for it would be unreadable. The same test applies to
any future notation: does it describe a *domain* that has its own established
written form, or is it a document syntax by another name?

## The reference decks are behavioural specifications, not syntactic ones

They fix what a presentation must be able to *look like* and *do*. They do not
fix how it is written. Where the old markup and the API differ, the API wins —
provided the resulting slide is the same.

---

# 15b. What a Deck Is

A deck is a Rust program. The smallest one:

    use stage::prelude::*;

    fn main() -> ExitCode {
        Deck::new()
            .assets(deck_root!())
            .slide(content![
                place(Top + Left).at(inches(1.0), inches(1.0)).body(text("Hello")),
            ])
            .run()
    }

`run()` reads the command line and does what is asked: open a window, write
PNGs, export a PDF, print diagnostics. It returns an `ExitCode` rather than a
`Result`, because a deck that could not draw something has already *reported* it
(§34) and what `main` still owes the shell is a status. One deck, one binary, several outputs —
and the same compilation behind all of them, so what is exported is what was
shown.

## Consequences to design for

- **Compile errors are the primary diagnostic**, and they are `rustc`'s. The
  API's job is to make the *right* thing easy to say and the wrong thing fail to
  compile. Reserve this project's own diagnostics for what types cannot catch:
  a missing font, an unreadable figure, an unknown maths symbol, a camera target
  that names nothing.
- **A deck can compute.** Slides generated in a loop, content built from a data
  file, a figure regenerated from a solver. The engine should never need a
  feature for something the deck can do in Rust.
- **Source locations still matter** (§66). A runtime diagnostic should be able
  to say which line of the deck produced the object it is about; `#[track_caller]`
  is how, and the API should use it where a diagnostic is possible.
- **Live reload becomes rebuild-and-reload.** Slower than reparsing, and the
  runtime should be built to reload a rebuilt deck rather than to re-evaluate a
  source file.

---

# 16. Scene Graph

The scene graph is the central architectural object.

A slide should compile into a retained representation resembling:

    Presentation
        ├── Slide
        │    ├── Group
        │    │    ├── Text
        │    │    ├── Image
        │    │    ├── Path
        │    │    ├── Math
        │    │    ├── Video
        │    │    └── Group
        │    └── ...
        └── Slide

Each object should have:

- stable identity
- local coordinates
- transform
- bounds
- visibility
- opacity
- z-order
- semantic metadata where applicable

The scene graph must be retained between frames.

Do not regenerate the entire presentation every frame.

---

# 17. Stable Object Identity

Every meaningful scene object should be addressable.

Eventually the source should be able to express concepts equivalent to:

    <map>
    <equation>
    <model>
    <legend>
    <residual>

This is essential for:

- animation
- live updates
- camera targeting
- highlighting
- interaction
- debugging
- incremental recompilation

Do not rely exclusively on array indices for identity.

---

# 18. Camera System

This is one of the most important Version 1 features.

The presentation should conceptually exist in a world coordinate system.

The screen is a camera viewing that world.

The camera must support:

- position
- zoom
- rotation
- viewport
- smooth interpolation

The user must be able to:

- zoom into an image
- zoom into a graph
- pan
- return to the full slide
- smoothly transition between viewpoints

Mouse-wheel zoom and click-drag pan should eventually be available as presentation/debug controls.

The camera must be independent of slide layout.

Do not implement zoom by rendering a screenshot and scaling it.

**A slide change frames the new slide whole, unless asked.** Carrying a zoom
across shows the next slide's corner at four times, which looks like a bug to
anybody who did not ask for it — and is the feature for a run of slides that are
one figure in different states, where finding the corner again on every slide is
the whole cost of comparing them. `zk` keeps the view and lets it go, `--view
keep` says it on the command line, `Deck::keep_view()` in the deck. A state that
frames a *named object* still takes the camera there: "the whole slide" is the
absence of an opinion, and a name is an instruction (§20). Both this and the fit
travel on the `resume:` line only when a hand has moved them from what the deck
opens with, as the camera does.

---

# 18b. A Light on the Pointer

The camera answers *where is the room looking?* This answers the question a
presenter asks next, standing in front of the figure they have just zoomed
into: *which part of it do I mean?*

The author's framing, which is the specification:

> *"like Tsodings boomer project, our zoom should allow for a highlight mode,
> that effectively fixes the zoom level and shadows the screen around the
> cursor as it moves around a fixed portion of the screen. [...] it should be
> an extra layer of functionality, on top of the zoom we already have"*

`S` puts the screen in shadow and leaves a circle of it lit around the pointer;
`S` again takes the shadow away. Nothing about the view changes. While the
light is on, the wheel sizes it.

## The rules that shape it

**It is a layer over the view and nothing below the runtime knows it exists.**
A black path with a hole in it and a thin rim, drawn after the slide through
the device transform and not through the camera. So it is as wide on screen at
any zoom, it is under the hand when the camera moves, and it covers the window
— bars and all — rather than the page. There is no node kind for it, no layout
item and no renderer command: a path with a hole wound against it is what a
glyph with a counter is.

**The bare wheel is the light's while it is on.** That is what "fixes the zoom
level" means. With the light on a hand is pointing, not exploring, and the
gesture that costs nothing must be one a pointing hand can afford to make by
accident. So `Session::act` gives the bare wheel to the light *before* a plot
(§19d) or a pane (§19b) under the pointer sees it. **Control**-wheel is still
the slide, wherever the pointer is, so the zoom is held rather than locked; a
drag still pans, because a button held down is deliberate too. The tool this
is modelled on puts the radius on control-wheel, which here has meant the slide
for longer.

**Escape takes the top layer off and stops.** The light is the last thing a
presenter put on, so it is the first thing the key that means "undo that" takes
away — and only it. The view they found is still there, and the key again
resets it as it always did. A shadow stuck on a slide is the panic case, and
getting out of it must not also cost the zoom.

**It is for the room.** Everything else drawn over a slide is for the person
building it, and `--present` takes all of it away (§22). This stays, and is not
one of the `Overlays` for that reason.

**It is a way of presenting, not a view of a slide.** A slide change leaves it
on; somebody walking through three figures with it should not turn it on three
times. And it is where the *hand* is: a drag moves it, and when the pointer
leaves the window it stays where it was last seen, which is the last thing
pointed at.

**It comes on over a quarter of a second**, the shadow deepening while the
circle closes from past the window's farthest corner. That is what tells a room
where the light is before the presenter has moved it. It is movement for the
frame loop and not part of arriving at a state: `record` has no hand (§59).

**It has a rim because most of these slides are black.** Shadow over black is
black, so a light held over an empty part of a dark slide could not be seen,
and nor could the wheel sizing it. Found by opening a deck in a window, with
the reference image already drawn — on a light page, where the problem does not
exist. §36's rule, again: a picture only holds what somebody has looked at.

**What a hand found survives a rebuild**, as `--spotlight <radius>,<x>,<y>` on
the `resume:` line (§58), while it is on. The place travels with the size
because the window that replaces this one opens before the mouse has moved
over it.

**The edge is hard.** A soft one is a radial gradient and there is no gradient
paint (§10). Faked with rings it is either a full-screen fill per ring on every
movement of the mouse or a seam where the rings meet the shadow.

**A step cannot turn it on, and that is the other half.** `render`, `record`
and `pdf` do not draw it. A spotlight a step puts on a *named object*, in world
space and exported like any state property, is the authorable form of this the
way `zoom_plot` is of the wheel over a plot. Not built, because it was not
asked for.

Design: `docs/architecture/spotlight.md`. ADR-0022 records what was rejected.

---

# 19. Semantic Camera Targets

Objects should eventually be targetable.

For example:

    camera.zoom_to(<figure>)
    camera.zoom_to(<equation>)
    camera.zoom_to(<anomaly>)

The engine should derive a suitable camera transform from object bounds.

Allow padding around targets.

Allow duration and easing.

This feature is central to the user's desired "Boomer-like" workflow.

---

# 19b. Panes and Coordinate Planes

Two grids of the same ground, side by side, zooming together — so an audience
compares like with like rather than being asked to hold one picture in their
head while looking at another. The scientific case this exists for.

Three ideas, each useful alone:

**A plane** is a name and an affine map. A figure declares what region of what
named plane it depicts:

    image("magnetics.png")
        .width(inches(6.6))
        .plane("survey", extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0))

**A pane** is a window with a view of its own: a clipped group with a transform
under it, so zooming inside one changes that part of the screen and leaves the
rest of the slide alone. Useful on its own, for exploring one large figure.

**The link** is what makes it matched zoom: two panes whose figures name the
same plane track each other, matching the **centre and the scale** rather than
the visible rectangle — a differently-shaped window then simply sees more,
rather than distorting to agree.

**A step** drives them, so matched zoom is authorable and not only interactive:

    .step(look_on("survey", (515_100.0, 4_310_800.0), 1_500.0).label("the anomaly"))

`across` is an amount of *ground*, not a zoom factor: a factor means something
different in each pane, since the figures are drawn at different sizes, while an
amount of ground means the same thing in both. This is §19 generalized from
object names to coordinates, which is what having a plane makes possible.

## The rules that shape it

**An extent calibrates; it does not bound.** Two corners determine an affine
map, and that map stays valid everywhere — west of the west edge, north of the
north edge, arbitrarily far outside the picture. So zooming into the corner of a
figure and continuing works by construction. There is no clamp, no boundary
rule, and nothing anywhere asks "is the pointer inside the data?". Routing is by
the pane's rectangle on screen, which is a different question with a different
answer.

**This is not a coordinate reference system, and must not become one.** Nothing
parses an EPSG code, reprojects, or knows what a datum is. The name is an opaque
token, matched and never interpreted, exactly like a `tag`. If a deck declares
two figures on one plane and they were exported in different projections, they
will zoom together and be wrong, and no part of this system can detect it —
that is an authoring error of the same kind as a mislabelled axis, and the
alternative is a geospatial library. This is a presentation system.

**Declaring a plane is optional and per figure.** A figure is a picture unless
somebody says otherwise, and an undeclared figure must cost no metadata and
produce no diagnostic.

**Sharing a plane is not a collision.** The opposite of a tag: many figures
naming one plane is the expected case and the entire point.

**Figures need not match.** Not in pixel size, not in size on the page, not in
the region they cover. They need only overlap, and not even that. Requiring
"two images of the same size" would fail silently the first time one was
re-exported with a different crop; a stated extent cannot.

**A window is not a figure.** A pane may be — and usually should be — larger
than what is in it: a whole half of the screen, with the data somewhere inside.
That is what makes this a split view rather than two picture frames, and nothing
may assume the two are the same size.

**The common gesture is unmodified.** The bare wheel goes to the window under
the pointer; **control**-wheel goes to the slide, wherever the pointer is. It
must be this way round rather than the other: a deck whose panes fill the screen
leaves nowhere to put the pointer that is not a pane, so without the modifier
the slide would be unreachable — and during a talk the wheel is over the data,
which makes zooming the data the gesture that should cost nothing.

**A view found by hand survives a rebuild.** A pane driven by a *step* always
came back, because entering the state reapplies it; one somebody had zoomed with
the wheel did not, so an author adjusting a figure in a split view lost both
windows on every save while the slide camera returned (§58). Each pane a *hand* has moved now
travels on the `resume:` line as `--pane <name>,<zoom>,<x>,<y>`, in the pane's
own coordinates — not as a plane and an amount of ground, because a pane need
not be on a plane at all and because `across` is per pane while matching
equalises magnification, so the two agree only when the panes are the same
width, which §19b is explicit they need not be.

Design: `docs/architecture/panes.md`. ADR-0018 records what was rejected.

---

# 19c. Blending Between Co-Registered Figures

Two pictures of the same ground in **one rectangle**, dissolved into one
another. §19b's panes put them side by side and zoom them together; this takes
the other half of the same problem, and takes it further: nothing moves at all,
so an audience compares two maps without ever re-finding a feature.

The author's framing, which is the specification:

> *"one slide shows a figure of topography. Then I could zoom in. I could then
> fade into the gravity anomaly in the same area. Then I could pull back to
> DEM. This should work while zoomed, or not."*

```rust
blend("field")
    .layer("topography", image("terrain.png").width(inches(11.5)))
    .layer("gravity", image("bouguer.png").width(inches(11.5)))
```

The whole of it is **one number** — the mix — saying which layer is showing and
how far into the next. A step names a layer; the presenter's hand scrubs it with
**shift**-wheel, a fifth of a layer per notch, at any zoom.

## The rules that shape it

**The mix has no home of its own.** It *is* the layers' visibility and opacity,
which are properties the renderer already reads. So a blend is a group with
groups under it, and it zooms, records, exports, clips and inspects with nothing
below the runtime learning a new concept — the same argument §19b makes for a
pane being a clipped group rather than a second camera. There is no second copy
of the state that can disagree with what is drawn.

**A layer already passed stays fully opaque.** The obvious cross-fade — one
fading down as the other comes up — is not opaque in the middle: each is at a
half, a quarter of the page shows through, and two maps dissolve through a flash
of the slide's background. Keeping the layer below solid is what makes the sum
exactly opaque all the way across. It costs one extra draw per layer passed,
which is why a blend is two or three layers rather than twenty, and the middle
option — keeping only the layer *immediately* below — is correct for a one-layer
step and wrong for "back to the topography" from the third.

**Registration is the deck's business.** The layers are drawn from one origin at
the size the deck gave them, and nothing resamples, crops or reprojects anything
to make them fit. This is §19b's boundary restated: whether two figures of the
same size cover the same ground is a question about the world. Layout makes the
one check it *can* — that they came out the same size — and warns.

**Layers are named.** `blend_to("field", "gravity")` reads as the sentence being
spoken and survives a fourth map being inserted above the third; a number is
kept for the one thing a name cannot say, a mix held part way. Layer names are
local to their blend, so two blends on a slide may each hold a `gravity`.

**Both drivers, and the step wins where they meet.** A step's mix is a state
property like every other, so stepping back lands where stepping forward did
however far the presenter had scrubbed. A step about something *else* leaves a
scrubbed blend alone — advancing to reveal a label must not snap the map back
underneath it. Escape puts every scrubbed blend back, with the camera and the
panes, because a stray gesture in front of a room is otherwise a dissolve nobody
can undo.

**A handout gets both maps.** A blend is the one thing on a slide whose content
a *presenter* changes rather than a step, so a deck can put two pictures in front
of a room without writing a single step — and a PDF of it would carry one of
them. After a slide's states, PDF export appends one page for each layer no
state showed whole. Two pages per state was the first design and doubles a
handout that was already complete.

**A hand-scrubbed mix survives a rebuild.** Each blend the hand has moved
travels on the `resume:` line as `--blend <name>,<mix>`, the way a moved pane
travels as `--pane` (§58) — without it an author adjusting a figure lost the
dissolve on every save while the camera and the windows came back. Only the
hand's: a blend a *step* dissolved comes back because `--at` enters the state
again, and saying it twice is how the two come to disagree. A number rather than
the layer names either side of it, which costs what `--pane` costs — reorder the
stack between builds and the number points somewhere else.

Design: `docs/architecture/blend.md`. ADR-0019 records what was rejected.

---

# 19d. Plots That Can Be Looked Into

A plot is a **window onto data**. §19b's panes are windows onto a picture, and
the difference between the two is the whole of this section: a pane's view is a
transform, and a plot's is a pair of *ranges*.

The author's framing, which is the specification:

> *"Zooming on plots should scale the grid and put axis on edges, similar to how
> zooming with the 'B' option on in the interactive viewer scales the B axis.
> [...] plots should be living dynamic ways to interact with data."*

The comparison is exact. With the page grid on, zooming the camera makes the
grid *finer* and keeps its numbers on the visible edge; the grid is not
magnified, it is chosen again for what is showing. A plot does that.

```rust
plot().name("decay").x_range(0.0, 6.0).y_range(0.0, 1.0).series(curve("modelled", &decay))
```

The wheel over it narrows its ranges about the value under the pointer; a drag
slides them; over the numbers along an axis, that axis alone. A step says the
same thing reproducibly:

```rust
.step(zoom_plot("decay", (1.8, 3.0), (0.25, 0.5)).label("the knee"))
.step(whole_plot("decay"))
```

## The rules that shape it

**Looking into a plot is lowering it again, not scaling it.** The lowering takes
a view and everything it draws is a function of the ranges that gives. So the
ticks come out at round values at a finer step, the axes are on the edges of a
frame that has not moved, a line is as thick as it was and a marker as big.
Scaling the nodes instead would magnify the plot, which is what a picture of one
does — and is exactly what the slide's camera did to a plot before this. **One
exception, asked for by a series:** `marker_grows(power)` draws its markers at
their size times the plot's magnification to that power, never smaller — for a
map of stations, whose dots are specks between them once a presenter zooms in
(*"grid points need to get slightly bigger when I zoom in"*; ADR-0021, amended
2026-10-28).

**The frame is the deck's and the view is the presenter's.** Where a plot sits
and how big it is drawn never change under a hand. That is also why the key is
never clipped by a zoom: it belongs to the frame.

**The common gesture is unmodified**, for §19b's reason. The bare wheel over a
plot is about its data; **control**-wheel is the slide, wherever the pointer is,
and makes a plot bigger the way it makes anything bigger. `fixed()` gives a plot
back to the slide altogether. A touchpad's pinch is the bare wheel on both
systems: Windows reports it as control-wheel, and the window tells it from a
Control key held on a keyboard by raw input -- a keyboard's Control has a
device and a scan code, a touchpad's pinch's has no scan code
(`docs/architecture/runtime.md`, 2026-10-28).

**Arithmetic is along the axis, not on its values.** A position along an axis is
the value on an even one and its logarithm on a logarithmic one, and zooming,
sliding and easing are done on those. So a logarithmic axis zooms by *ratio*,
and no code asks which kind of axis it is on.

**Both drivers, and the step wins where they meet** — §19c's rule, for §19c's
reason. A state carries what every plot a step has named is showing, so stepping
back lands where stepping forward did. A step about something *else* leaves a
plot a hand has zoomed alone: advancing to reveal a note must not put the curve
back under it. Escape puts a plot back to what the state showing says.

**A drag belongs to what it began on.** Sliding a curve past the edge of its own
frame must not let go of the plot and take hold of the slide, and a pan of the
slide that crosses a plot must not stop and start sliding that.

**What a hand found survives a rebuild**, as `--plot <key>,<x0>,<x1>,<y0>,<y1>`
on the `resume:` line (§58) — in the plot's own units, so unlike a pane's it
keeps its meaning when the plot is moved or resized. A plot is known by its name
if it has one and otherwise by its place among its slide's plots; a name is not
required for a plot to answer to the wheel.

**A live update does not put a zoomed plot back.** The deck owns the axes and a
solver owns the data (§24), but where a presenter is looking is the session's,
and is put back after the region is laid out again.

**Geometry is cut before it is a path.** A plot zoomed a million times must not
hand a renderer a coordinate a million areas wide, so a series seen through a
chosen range is clipped as geometry, not only by the scene's clip.

**A plot does not follow the camera.** Control-wheel into a plot and it is
magnified, key and all. Making a plot notice the camera and re-rule itself to
the screen's edge would make layout read the camera (§18) and would magnify the
title beside the plot anyway. Recorded because it is the other thing the request
could have meant.

Design: `docs/architecture/plotting.md`. ADR-0021 records what was rejected.

---

# 20. Presentation State

A slide should not be limited to a single static state.

The runtime should support states conceptually like:

    overview
    explanation
    zoomed
    highlighted
    result

A state may modify:

- visibility
- opacity
- camera
- transforms
- colors
- text
- live data
- animation parameters

The user currently represents many conceptual states as separate slides.

The long-term goal is to represent those states directly.

---

# 21. Animation

Build an explicit animation subsystem.

Support:

- position interpolation
- scale interpolation
- rotation interpolation
- opacity interpolation
- color interpolation
- camera movement
- numeric property interpolation

Use a time-based model.

Support easing functions.

At minimum:

- linear
- ease-in
- ease-out
- ease-in-out

Design the system so additional animation types can be added without modifying the renderer.

---

# 22. Interactive Input

The presentation runtime must eventually handle:

- keyboard
- mouse movement
- mouse buttons
- mouse wheel

Map input to semantic presentation actions.

Examples:

    next slide
    previous slide
    next state
    previous state
    zoom
    pan
    activate link
    trigger animation
    update live object

Do not hard-code all interaction behavior into the rendering loop.

Create an input/action abstraction.

---

# 23. Live Programs

A central goal is to allow an external computation to update presentation content during a talk.

Do NOT execute arbitrary external programs directly inside the renderer.

Instead create a process/runtime interface.

Conceptually:

    Presentation Runtime
             │
             │ IPC
             ▼
        external process

The external process may be:

- Python
- C
- C++
- Rust
- Julia
- MATLAB
- another executable

The protocol must be language-independent.

At minimum investigate:

- process spawning
- stdin/stdout communication
- local sockets
- named pipes
- shared memory for large numerical arrays

For Version 1, a simple robust IPC mechanism is preferable to premature optimization.

---

# 24. Live Data Model

The presentation must be able to update an existing scene object without rebuilding the entire presentation.

Examples:

    update(<curve>, data)
    update(<image>, pixels)
    update(<model>, geometry)
    update(<value>, 2.31)

The runtime must distinguish:

    layout change

from:

    content/data change

A numerical update should not cause unrelated text to be re-laid out.

---

# 25. Scientific Plotting

Do not make scientific plots into screenshots by default.

> **What this sentence means, since it has been misread once.** It is a rule
> about what *this system* does, not about where the author's figures come from.
>
> Composing a plot in another tool — a Python script, a GIS package, whatever
> draws the science best — exporting it as a PNG or an SVG and placing it in a
> slide is a **normal and fully supported workflow**. The reference decks do it
> for most of their figures, deliberately. A directory of exported figures is
> not a defect, is not evidence of a missing feature, and is not something to
> be designed away.
>
> What is forbidden is the *presentation system* reaching for a bitmap as a
> shortcut for something it should be drawing. If a deck asks for a plot — a
> curve, a bar, an axis, anything an author builds out of the drawing API — it
> must become scene objects and be rendered directly, never rasterised
> internally and blitted. That is the same requirement as §63, stated for
> plotting.
>
> The practical consequence: the engine's job is to make an author-written
> `histogram` or `bar` command render as real geometry. It is **not** to grow
> its own replacements for the figures somebody already exported.

The long-term scene model should understand:

- axes
- ticks
- labels
- curves
- markers
- legends
- annotations
- grids

However, Version 1 does not need to implement a gigantic plotting library.

Implement enough native plotting capability to demonstrate:

- live curve updates
- axes
- labels
- multiple series
- scientific numerical data

Design the plotting API so it can grow.

---

# 26. Video

Video support is required for the architecture, although implementation order may place it after the static renderer.

The scene graph should contain a Video node conceptually consisting of:

    decoder
    ↓
    frame buffer
    ↓
    GPU texture
    ↓
    scene node

Support:

- play
- pause
- seek
- looping
- current time
- volume/audio eventually

Do not make video a special full-screen subsystem.

A video must be able to occupy an arbitrary rectangle in the scene.

Coming back to a slide finds its videos as they were left: at the same position, playing or paused as they were, at the same speed. A presenter who stops a film to look at another slide must not have to find the place again.

---

# 27. PDF Export

PDF is an output format, not the internal presentation format.

The architecture must remain:

    source
      ↓
    scene/layout representation
      ↓
    renderer

rather than:

    source
      ↓
    PDF
      ↓
    live presentation

PDF export should eventually consume the same retained representation used by the runtime.

Static objects should export as vectors whenever possible.

Dynamic objects should export their current state.

Links must be retained.

---

# 28. Portability

The long-term goal is portable presentations.

A deck is a Rust crate, and a package is that crate plus everything it needs
to build and run:

    talk/
        Cargo.toml
        src/
            main.rs          the deck
            slides/          one module per section, as it grows
        assets/
        fonts/
        talk.pdf             the exported handout

Building requires a Rust toolchain; **presenting must not**. A built deck is an
executable, and it has to run on a machine that has never seen `cargo`:

- fonts, images and figures resolve relative to the deck rather than to the
  working directory,
- everything a talk needs is either inside the executable or beside it,
- and the built artefact plus its assets is the unit that gets copied to the
  conference laptop.

This is the cost of decks being programs, and it is paid here rather than by
the presenter ten minutes before a talk.

Do not make portability an afterthought.

Never assume the presentation will be run from the original source directory.

Paths must be handled deliberately.

---

# 29. Rendering Architecture

Separate:

    parsing
    evaluation
    layout
    scene graph
    animation
    input
    resource management
    rendering
    export

Do not allow these concerns to become tightly coupled.

The renderer should consume a scene graph.

The layout engine should not know about GPU textures.

The authoring API should not know about window handles.

The animation engine should not know about PDF.

The PDF exporter should not know about keyboard input.

---

# 30. Renderer Requirements

The renderer should eventually be GPU accelerated.

The architecture should support:

- high-DPI displays
- arbitrary resolution
- smooth camera movement
- large images
- many vector objects
- text
- transparency
- clipping
- transforms

Target stable real-time rendering rather than merely producing correct screenshots.

Establish a frame loop early:

    input
    ↓
    update
    ↓
    animation
    ↓
    scene update
    ↓
    render
    ↓
    present

Aim for 60 FPS as the baseline.

**Where the software renderer stands, measured** (`crates/stage/tests/
frame_cost.rs`, 1920x1080, `--test-threads=1` because these contend). These are
**history**: they were taken on the AMD desktop (Radeon RX 9070 XT, 32 cores)
against the two reference decks, which have since been retired (ADR-0017), and
have not been re-measured against `examples/` since. Drawing a frame was 78.4
ms, then 15.4, and was 12.1 across four bands — with the **worst** frame at 16.3
ms, inside a 60 Hz frame rather than merely averaging one. Handing it to the
window was 31.6 ms and became 5.9. Entirely in software, with every reference
image unchanged throughout.

The largest single win was not where it was expected. A full-bleed figure cost
96 ms, and replacing the sampler with a constant colour brought it to 6.1 — the
same as a plain rectangle. Ninety of ninety-six milliseconds were the bilinear
sampler; the write path, the coverage machinery, the compositing and the canvas
pixel format were the other six. `RowSampler` hoists the vertical half of a
bilinear tap out of the row, which an axis-aligned image shares: 96 ms to 43.6.

**The GPU backend, in one statement, because this section used to give three.**
`stage-render-d3d11` executes a `RenderList` on the GPU and **presents through
its own swapchain**, and **it is now what a presentation runs on**: `<deck>
present` draws through Direct3D, `--software` is the way to ask for the
rasterizer instead, `--adapter` names a card,
and `Presenter` draws into a multisampled offscreen target, resolves it into the
back buffer and flips. It chooses its adapter — most dedicated video memory,
software adapters excluded — rather than taking whatever DXGI hands over
(ADR-0016). It draws **images, strokes, translucency, non-rectangular clips and
opacity layers**, blending premultiplied source-over (`ONE`/`INV_SRC_ALPHA`) so
that a layer starting transparent composites correctly. When the device is lost
mid-talk — a driver reset, a card taken away — the runtime **falls back to the
software renderer and keeps going**, and the `D` overlay says which renderer is
drawing. What it still declines it *counts*, by reason, on `Executed`, and an
incomplete frame is never presented: a device that grants no multisampling, a
layer with no target. That list used to be longer, and two of its entries were
slides that never appeared: a stroke of no width, and a rotated clip inside
another, each declined the whole frame where the software renderer simply drew
it. A stroke that produces nothing now draws nothing, and any chain of clips a
recorder can write is laid down a clip at a time.

**And a driver that stops answering does not take the talk with it.** A
Direct3D call can block for ever — the thread cannot be killed, the process
cannot be ended, and it happened twice in one afternoon on the development
machine, once mid-zoom and once at device creation because the first wedge had
jammed the driver for every process after it. A clean reboot reproduced the
chain: the adapter policy had chosen a card whose monitor is on the *other*
adapter, every present crossed adapters at two seconds a frame, and killing
that crawl mid-present jammed device creation for everyone. The concrete cause
is the kernel's own classification, which `dxdiag` prints as "Hybrid Graphics
GPU: Not Supported": Windows can show a display-less card's frames only in a
*hybrid system*, and this desktop is not one, so presenting from the 9070 XT
was not slow but unsupported. **The policy reads that classification**
(`Adapter::presentable`, ADR-0016 amended three times): a card that drives a
display, or is the hybrid-discrete part of a hybrid system, is offered; a
display-less card on a non-hybrid machine is left out, and `--adapter` naming
it is refused with the reason. The watchdog below is what makes a driver that
stops answering on a *supported* path survivable. So every driver call a
presentation makes is made on a worker thread behind a watchdog
(`stage_runtime::guard`): the frame loop records the scene itself, hands the
worker an **owned** copy, and waits for each reply with a deadline (ten seconds
to come up, two seconds a call after the first frame). A worker that misses its
deadline is abandoned, never joined, and the talk continues in software through
the same fallback a lost device takes. The swapchain lives in a **child window**
the frame loop can destroy without destroying the presentation window, because
a wedged swapchain otherwise keeps the window's picture for ever. Checked on the
jammed machine itself: a deck that used to hang unkillably with no window now
opens in software eleven seconds after launch and says why. ADR-0020, and
`docs/architecture/render-d3d11.md`, have the investigation and the design;
what neither can do is clear the one-thread husk such a wedge leaves behind,
which only a reboot does.

**The one open item is a GPU glyph atlas.** Text is drawn as filled outline
paths — correct, and agreeing with software, but a glyph is a stencil-and-cover
pass rather than a blit. The software glyph cache is not shared with it: an
atlas on the GPU is a texture rather than a coverage mask, and the admission
policy that keeps a camera pan from thrashing the CPU cache is a CPU-cost
argument that may not carry over. `docs/architecture/render-d3d11.md` has the
detail.

Measured on **the XPS 15**, at 1920×1080 with 8× MSAA, on **both of its cards**
(`crates/render-d3d11/tests/coverage.rs`, `--ignored --nocapture`):

| | `examples/demo`, 8 states | `examples/stress`, 68 states |
|---|---|---|
| RTX 4050 Laptop | 0.60 ms mean, 0.75 worst | 0.88 ms mean, 1.29 worst |
| Intel Iris Xe | 1.68 ms mean, 2.80 worst | 2.20 ms mean, 3.53 worst |

Every *state*, not every slide: for most of its life the census drew each
slide's opening state and called the count "states", so no step's revealed
opacity or state camera had been drawn on the GPU until the twenty-first pass
walked them all. **Nothing declined on either card, on either deck**, and both
agree with the software reference to the same bound — worst channel 74 and 73
on the stress deck, and an identical per-state mean of 0.1618. The same
picture, from two vendors' rasterizers. The equivalent number from **the AMD desktop** was 0.47 ms
mean on the RX 9070 XT. The older claim that the backend covered "95% and 99%"
of two decks is history from before images, strokes, translucency, clips and
layers were drawn.

**Which card is a question about the display, not about the card**, and this
project has now guessed it wrong in both directions. The desktop's monitor is on
the integrated Radeon beside a 16 GiB RX 9070 XT that drives nothing; the XPS
15's panel enumerates on the *discrete* RTX 4050 and its Iris Xe drives nothing
— the opposite of what ADR-0016 originally predicted a hybrid laptop would do,
and the opposite of what `Win32_VideoController` reports on that same laptop.
DXGI is what governs a swapchain, so DXGI's outputs are what the policy
reads; presenting from the card DXGI says drives nothing costs 2–5× more there,
and the *difference* grows with the pixel count, which is a per-pixel copy
rather than a slower card. ADR-0016's second amendment has the table. And it
is a question about *the* display, not *a* display: the first key is whether
the card drives the monitor the window is on, matched by handle
(`adapter::preference_for`), because a headset on the other card is also "a
display" and counting could not tell them apart (fourth amendment).

The `f32` canvas — sixteen bytes a pixel, thirty-three megabytes per full-screen
pass — was the named next cost for the software renderer for a long time and is
real, but the measurement above bounds it by six milliseconds on that workload,
so it is no longer first.

**The default is Direct3D and software is the opt-out**, which is the reverse of
what this section said for most of the project's life. The old default named its
own condition — "the default flips when somebody has actually presented a talk
on the other one" — and everything that condition was standing in for is now
true: nothing declined on either example deck, agreement with the software
renderer within the multisample bound on every state and in ten camera poses,
thirty times faster, a swapchain, a chosen adapter, and a fallback that survives
a device lost mid-talk. The software renderer stays the correctness reference
(§64) and is what every committed reference image is made with, which is why
`--software` has to exist: comparing the two on a real deck is how a
disagreement gets found. `--gpu` is still accepted and now names the default,
because stored `resume:` lines and habits carry it. **A run that ends up in
software says so at startup and says why** — asked for, no adapter, a named
adapter that matched nothing, or a device that would not be made. That sentence
is the whole of the change: a renderer nobody chose and nobody announced is the
failure ADR-0016 was written about, and with the GPU as the default it can now
happen without anybody typing a flag.

---

# 31. Resource Management

Implement a centralized resource system.

Resources include:

- fonts
- images
- SVGs
- videos
- external data

Resources should be:

- cached
- reference counted or otherwise lifetime-managed
- asynchronously loadable where appropriate
- diagnosed clearly when missing

Do not repeatedly decode the same image.

---

# 32. Coordinate System

Use a logical presentation coordinate system.

Do not make source files depend on pixels.

The user's existing presentations are written in physical units such as inches.

Version 1 should support a logical unit system with at least:

- inches
- points
- percentages
- relative dimensions where practical

Internally, convert to a canonical representation.

Never scatter unit conversion throughout rendering code.

---

# 33. Layout Engine

Version 1 primarily needs:

- absolute placement
- boxes
- text blocks
- image placement
- basic flow within containers

Do NOT attempt to reproduce a full typesetting system's layout algorithm
immediately.

Implement a deliberately small layout system.

However, the layout engine must be designed so future features can be added without rewriting the scene graph.

---

# 34. Evaluation Model

A deck must produce deterministic output.

Given:

    source
    assets
    fonts
    configuration

the same inputs should produce the same scene graph.

Live data may of course make runtime state nondeterministic, but static compilation must be reproducible.

Provide useful diagnostics:

- source location
- object ID
- invalid property
- missing asset
- font failure
- math parse failure
- layout failure

Never crash on a malformed presentation if a useful diagnostic can be produced.

---

# 35. Testing Strategy

Testing is mandatory.

Create tests at multiple levels.

## Authoring API tests

`rustc` checks the deck; these check the API.

Test:

- every builder produces the document model it claims to
- defaults are the documented ones
- a builder's options compose, and later calls override earlier ones
- content composes: sequences, nesting, values held and reused
- author-level abstraction: a helper function is indistinguishable from a
  built-in
- misuse that the type system *cannot* catch — a negative width, an empty
  name, a length where a fraction was wanted — produces a diagnostic rather
  than a wrong slide

Compile-fail tests are worth having for the cases where a compile error *is*
the intended diagnostic, so that a refactor cannot quietly make them compile.
There are four, as `compile_fail` doctests: `hex` with a bad literal, a
percentage where a length is wanted, `Left + Right`, and `.align(..)` on a
container builder — each beside a positive companion so the refusal cannot go
vacuous.

## Layout tests

Test:

- coordinates
- anchors
- dimensions
- nested groups
- transforms
- text bounds
- image bounds

## Math tests

Test each supported mathematical construct independently.

## Rendering tests

Use deterministic reference images where practical.

Test:

- colors
- transparency
- text
- images
- boxes
- paths
- transforms
- clipping
- layering

## Interaction tests

Test:

- mouse
- keyboard
- hyperlinks
- camera
- state changes

## Export tests

Test PDF generation and link preservation.

Do not accept "looks right on my machine" as the only validation.

---

# 36. Golden Reference Presentations

Keep canonical presentations under exact comparison.

This used to say "the two existing presentations should become regression
tests", and they did: **historically**, ninety of 118 committed images were
theirs. They are gone (ADR-0017), and the suite is smaller than it was:
`tests/golden/reference` holds every state of `examples/demo`, the images of the
renderer and overlay suites, and, under `examples/`, one per state of every
single-file deck in the ladder. Every number
below that names a reference deck is history and is labelled as such wherever it
appears. That is the real cost of removing them, written down rather than
glossed:

- `examples/demo` is still compared exactly, every state — its eight, via
  `stage::regression::check`.
- `crates/render/tests/golden.rs`, the layout suite and the maths suite compare
  ink directly, and never depended on a deck.
- Every deck in `examples/` is **built and run** on each commit, and must report
  nothing wrong, nothing odd and no missing asset. That catches a figure that is
  not there, a symbol the notation does not know and a block placed off the
  page. It does not catch a glyph moving two pixels.

**The numbered examples are compared too, which for most of the project's life
they were not.** They are single-file decks with a `main`, so
`stage::regression` — which needs a deck it can link — could not reach them, and
the ladder a newcomer learns from was the least-watched thing in the repository.
`crates/stage/tests/decks_compile.rs` already built and ran each one; it now
also asks each built deck to `render` and compares every state it writes with
`tests/golden/reference/examples/<deck>-<n>.png`, exactly. The decks about
text, maths and plot styles are compared at full size as well (`examples/full/`),
because at 480 pixels across a letter is too small to hold a fault. The pictures come
from the deck's own executable through its own command line, so there is no
second path that could agree with itself. A deck that names a compressed film is
held to a channel tolerance instead, because the operating system decodes it and
two machines' decoders agree to a few levels rather than to the bit.

Writing the references is what found that `examples/playground.rs` had two
slides whose figures sat on their own titles and captions — laid out for the
wide survey figures ADR-0017 removed, and square photographs since. Nothing had
been looking. That is the argument for the rule at the end of this section's
recipe: **look at** a regenerated reference before committing it.

And a reference image only holds what somebody has looked at *closely*.
`examples/07-maths.rs` was under exact comparison with a bar touching its `x`,
a hat beside its `f`, an integral's limits in a column and an exponent adrift
of its bracket, all four faithfully reproduced on every commit. They were found
by its author reading the slide. What it has now is two **proof sheets**: rows
that set one construction several ways side by side, because a misplaced accent
looks slightly odd alone and looks *different* beside its neighbour. The sheets
found three more faults the first time they were drawn
(`docs/architecture/math.md`, "Accents").

A future build must not silently break what remains.

The test suite should eventually be able to:

1. compile the presentation,
2. render each slide/state,
3. compare against known-good output,
4. report visual differences.

Small anti-aliasing differences should be handled intelligently rather than producing meaningless failures.

---

# 37. Development Roadmap

The following roadmap is deliberately long.

Do not skip phases merely because a later feature appears easy.

---

## Phase 0 — Repository and Engineering Foundation

Checklist:

- [x] Establish repository structure.
- [x] Establish build system.
- [x] Establish debug/release configurations.
- [x] Establish formatting/linting.
- [x] Establish automated tests.
- [ ] Establish logging — there is none, and none has been wanted. Errors go through `Diagnostics` (§34), which is a *reported* structure rather than a stream, and the developer overlay answers at runtime what a log would be read for afterwards. Left open rather than closed.
- [x] Establish error reporting.
- [x] Establish command-line interface.
- [x] Establish version numbering.
- [x] Establish architecture documentation.
- [ ] Add CI if practical — not set up. `./scripts/check.sh` is the gate and is run before every commit; a hosted runner would need a Windows image with the reference fonts, without which most of the golden suite skips rather than passes, and an **interactive desktop**, without which the two window-visibility tests skip too. Neither is a defect in the runner: `IsWindowVisible` answers `false` for every window on a non-interactive window station, so the question those tests ask is unanswerable rather than false, and they say so. The same is true over SSH to a locked machine, which is how it was found.
- [x] Record compiler/toolchain versions.
- [x] Document platform assumptions.

Before implementing presentation features, create:

    docs/architecture/
    docs/design/
    tests/
    examples/
    assets/
    src/

Do not permit the repository to become a single giant source file.

---

# 38. Phase 1 — Architecture Experiments

Before committing to major implementation decisions:

- [x] Evaluate windowing options.
- [x] Evaluate GPU API options.
- [x] Evaluate text rasterization approaches.
- [x] Evaluate font file parsing requirements.
- [x] Evaluate SVG parsing requirements.
- [x] Evaluate PDF generation requirements.
- [x] Evaluate video decoding requirements.
- [x] Evaluate process/IPC options.
- [x] Evaluate cross-platform strategy.

Write short technical design documents for each.

The purpose is not to choose the most fashionable technology.

The purpose is to understand where the project must own functionality and where operating-system facilities can safely be used.

---

# 39. Phase 2 — Minimal Native Window

Create the smallest real executable.

Requirements:

- [x] Open a window.
- [x] Handle resize.
- [x] Handle close.
- [x] Handle keyboard.
- [x] Handle mouse.
- [x] Establish a render loop.
- [x] Render a known background.
- [x] Display FPS/debug information in development builds.
- [x] Cleanly shut down.

No authoring API yet.

---

# 40. Phase 3 — Primitive Renderer

Implement:

- [x] rectangle
- [x] rounded rectangle
- [x] line
- [x] path
- [x] fill
- [x] stroke
- [x] alpha
- [x] clipping
- [x] transform
- [x] grouping
- [x] z-order

Create renderer tests and visual tests.

Do not proceed until the primitive renderer is reliable.

---

# 41. Phase 4 — Scene Graph

Implement:

- [x] node hierarchy
- [x] stable IDs
- [x] local coordinates
- [x] transforms
- [x] bounds
- [x] visibility
- [x] opacity
- [x] z-order
- [x] resource references
- [x] semantic metadata

Create tools to inspect the scene graph.

A developer should eventually be able to ask:

    Why is this object here?

and see:

    source location
    node type
    bounds
    transform
    parent
    children
    resource

---

# 42. Phase 5 — Image Renderer

Implement:

- [x] PNG
- [x] JPEG
- [x] scaling
- [x] cropping
- [x] transparency
- [x] caching
- [x] image bounds
- [x] image transforms

Port several figures from the reference presentations.

Do not yet attempt to port the entire presentations.

---

# 43. Phase 6 — Text Engine

Implement:

- [x] font discovery
- [x] font loading
- [x] glyph metrics
- [x] glyph selection
- [x] text runs
- [x] font size
- [x] weight
- [x] style
- [x] alignment
- [x] line breaking
- [x] leading
- [x] Unicode
- [x] glyph atlas/cache
- [ ] GPU text rendering — **the one item still open in §30's backend.** `stage-render-d3d11` draws, presents through a swapchain and handles images, strokes, translucency, clips and opacity layers; text it draws as **filled outline paths**, one stencil-and-cover pass per glyph, with no atlas. The software glyph cache is not shared with it, and what a GPU one should be is explicitly open in `docs/architecture/render-d3d11.md`: an atlas *texture* rather than a coverage mask, and the admission policy below is a CPU-cost argument that may not carry over. **The software glyph cache is on the software drawing path**, which this line twice described wrongly: first claiming it was when it was not, then claiming wiring it in would move every reference image. Neither was true. `scene_render::prepare` sights glyphs before the frame is banded and `Frame::with_glyphs` lets the bands blit from it; `SoftwareRenderer::draw` supplies it and `GpuRenderer::draw` passes the frame through bare. Every one of the 118 reference images was **bit-identical** with the cache on — asserted per state of both reference decks by `stage/tests/glyph_cache.rs`, on one thread and across four. That is **history**: those decks are gone (ADR-0017) and the suite is the one §36 counts. `glyph_cache.rs` has since been repointed at `examples/assets` and asserts the same identity per state of `examples/demo` and `examples/stress`, with a blit threshold re-tuned for each.

      Getting there reversed two beliefs this file had recorded as settled:

      - The atlas quantised size onto a ladder and sub-pixel position into quarters, which *would* have moved every image. It does neither now: the key is the exact device transform, bit for bit, and coverage is `f32` rather than `u8`. ADR-0005 has why quantising was never needed.
      - A mask was assumed valid at any whole-pixel offset, since a rasterizer is equivariant under integer translation. **The rasterizer is; flattening is not.** Wang's formula takes a second difference, which is translation-invariant in exact arithmetic and not in `f64`: one Segoe UI Symbol glyph flattened to 61 points at one origin and 60 at another, differing by 7/255 inside the glyph. So the key carries the whole translation, and masks are rasterized in absolute device coordinates.

      Worth, measured on the reference decks rather than on body text: **7-14% off a frame that redraws with the text still**, and nothing either way on a cold frame or a moving one — the admission policy exists to guarantee that second half.

Test against the fonts and text used by the reference presentations.

This phase may be one of the longest.

Do not shortcut it by rasterizing entire text blocks.

---

# 44. Phase 7 — SVG

Implement the required SVG subset.

Checklist:

- [x] XML parsing
- [x] groups
- [x] paths
- [x] fills
- [x] strokes
- [x] transforms
- [x] opacity
- [x] clipping
- [x] images
- [ ] basic text if needed — not needed: no `<text>` appears in any SVG either reference deck uses, which was checked rather than assumed (ADR-0007).
- [x] SVG → internal scene representation

Port the SVG assets from the reference presentations.

---

# 45. Phase 8 — Math Engine

Implement the mathematical AST.

Then implement layout for:

- [x] symbols
- [x] Greek letters
- [x] superscripts
- [x] subscripts
- [x] fractions
- [x] radicals
- [x] delimiters
- [x] matrices
- [x] operators
- [x] integrals
- [x] sums
- [x] accents
- [x] underbraces
- [x] mathematical text
- [x] spacing
- [x] vectors
- [x] common arrows

Create a mathematical visual regression suite.

The goal is not to reproduce TeX perfectly.

The goal is to reproduce the equations actually used by the user and establish an extensible mathematical layout engine.

---

# 46. Phase 9 — Authoring API

Only after the scene/layout architecture is stable should the authoring API
become substantial.

The document model comes first, and is the thing to get right:

- [x] content and item model
- [x] text style, and how styles scope and compose
- [x] page configuration
- [x] deck and slide structure

Then the builders:

- [x] units: inches, points, em, percentages
- [x] colours, including transparency
- [x] `text` with family, size, weight, style, fill
- [x] `place` with anchors and offsets
- [x] `boxed` with size, fill, stroke, radius, inset
- [x] `image`, raster and vector
- [x] `math`
- [x] `link`
- [x] `list` and `enumerate`
- [x] spacing, breaks and rules
- [x] `tag`, for camera targets and live updates
- [x] `content![]` composition

Then prove it by porting real slides, and shorten whatever turned out to be
long. An API that can express a slide but takes twenty lines to do it has
failed a requirement, not merely a preference.

Done: `stage-doc` holds the model, `stage-deck` the builders, `stage` the
facade a deck depends on. `examples/demo` and `examples/stress` are Rust
crates; the ported reference decks were too, and their rendered slides matched
what the markup front end produced before they were removed (ADR-0017).

**Then measured and shortened, which is what this section asks for.** Counting
conversion calls across every real deck in the repository found 109 of them —
`.into()` and `.into_content()` — carrying no meaning whatever. Three changes
took that to 18, with all ninety reference images unchanged (a count from when
the reference decks were still here — history, not the present suite of 28):

- `body(..)` finishes a builder and returns `Content`. It was already the last
  call in 109 of 110 chains; the type now says so, and nothing needs converting
  after it.
- `slides![..]` beside `content![..]`, because a section is a sequence of slides
  the way a slide is a sequence of content, and three different types all become
  a `Slide`.
- Helpers take `impl IntoContent` rather than `Content`, so a caller hands over
  whatever it has.

The eighteen that remain are load-bearing: Rust forbids `impl Trait` in a
closure's parameters, and `+` joins `Content`, so a helper that composes
converts once at its boundary. `docs/architecture/authoring.md` has both.

**Then shortened again, on a report rather than a count.** `body` being terminal
left the API one nesting: setting a size over a block meant putting the block
inside `styled().size(..).body(..)` — a wrapper, a second `body(..)` and a
bracket, for one setting. Reported by the first person learning the API from the
examples, in those words: the nested bodies are ugly and it is what a slide
needs constantly.

A style can now be said **after** the thing it applies to. `Styling` offers the
same eleven settings `styled()` carries, on `Content` and on `Text`, so
`place(..).body(a + b).size(pt(28.0))` and `list([..]).leading(em(0.4))` and
`content![..].font("Times New Roman")` — a whole slide in one setting — need no
wrapper at all. It builds the same document, which is asserted by comparing the
two models rather than argued, and every rendered image is unchanged: the demo
deck's eight golden states, the stress deck's sixty-eight, and every state of
the four numbered examples that were converted, compared byte for byte.

Half of the example decks' 22 `styled()` calls were the nested shape and are now
flat. The other half state a style as a preamble over a multi-line `+` chain,
where a setting at the end would be one nobody sees until they have read the
block — so `styled()` stays, for that and for naming a style to reuse.

Two things fell out of it. `styled()` had no `underline`, so a run could be
underlined and a block could not; offering "the same settings" on both sides is
what made the gap visible. And the rule an author has to know is written down
rather than discovered: these set the style of the **text**, so a box's own fill
stays on the box, before its body.

Do not hard-code the reference presentations into the engine.

---

# 47. Phase 10 — First Static Presentation

Create a small presentation from scratch.

It must contain:

- [x] title
- [x] text
- [x] image
- [x] SVG
- [x] equation
- [x] boxes
- [x] absolute positioning
- [x] colors
- [x] hyperlink
- [x] page number
- [x] multiple slides

Then reproduce selected slides from both reference presentations.

Done three times over: `examples/playground.rs` is six slides written to be
poked at, `examples/demo` is §74's demonstration, and `examples/01-hello.rs`
through `examples/19-plot-styles.rs` are a ladder of small decks, one idea each,
numbered in order of complexity. Between them they use every item above, and
both reference decks are ported in full (§60).

**A ladder rather than one long tour, deliberately.** The first attempt was a
single seventeen-state deck that showed each feature beside its own source; it
was replaced because somebody learning this does not want a tour, they want the
forty lines that answer the question they have. Each file is now one idea and
short enough to read in a sitting, and `examples/README.md` is the index.

The exercise earned its place by what it caught rather than by what it shows: a
floating accent, a wrapped paragraph's last line taking the container's
alignment instead of its own, two list items with no gap between them, and a
false diagnostic about a space. All four were invisible to every existing test,
because the document model was self-consistently wrong in each case, and all
four were found by looking at a rendered slide.

---

# 48. Phase 11 — Full Reference Port

**Done, and the decks have since been removed** (ADR-0017). This section is the
record of what the port had to achieve; the list below is still the standard a
deck written here is held to.

Port both reference presentations.

Do not simplify their visual design.

The port should reproduce:

- title slides
- overlays
- multiple images
- labels
- equations
- colored text
- transparency
- boxes
- rotations
- hyperlinks
- bibliography
- appendix
- page numbering
- custom helper functions

If a reference presentation cannot be reproduced, determine whether:

1. the implementation is missing a legitimate feature, or
2. the authoring API needs a better abstraction.

Do not introduce arbitrary special cases.

---

# 49. Phase 12 — Camera

Implement:

- [x] camera transform
- [x] zoom
- [x] pan
- [x] rotation
- [x] mouse zoom
- [x] mouse pan
- [x] reset
- [x] target object
- [x] smooth interpolation
- [x] easing

Create a dedicated demonstration where a large scientific figure can be explored interactively.

This should be one of the first genuinely novel features beyond the reference presentations.

---

# 50. Phase 13 — Presentation State

Implement:

- [x] slide states
- [x] state transitions
- [x] next state
- [x] previous state
- [x] state-local camera
- [x] object visibility
- [x] object opacity
- [x] state-local property changes

Convert several sequences from the reference presentations into states rather than separate slides.

Done for the demonstration deck, whose third slide is one slide and three steps
where it would once have been four near-identical pages. The reference decks
themselves are still page-per-state and are the next thing to convert.

The implementation should demonstrate that:

    static slide deck

and:

    live presentation

are two representations of the same underlying scene.

---

# 51. Phase 14 — Animation

Implement:

- [x] property interpolation
- [x] camera interpolation
- [x] easing
- [x] animation timelines
- [x] animation completion callbacks
- [x] interruption
- [x] reverse
- [x] chaining

Completion is *reported* rather than called back: a closure held by the runtime
would have to capture the runtime to be useful, and calling into a caller
mid-frame is a re-entrancy problem nobody needs. `Session::just_finished`
after a tick is the same shape as every other thing this runtime reports.

Demonstrate:

    overview
        ↓
    zoom to figure
        ↓
    highlight feature
        ↓
    zoom to equation
        ↓
    return to overview

---

# 52. Phase 15 — Live Data

Implement a first live object.

Example:

    live curve

The external process should be able to send new numerical values.

The presentation should update without recompiling.

Then implement:

- [x] live scalar
- [x] live text
- [x] live curve
- [x] live image
- [x] live point set

Benchmark update latency.

Measured: a scalar or text update is about 30µs, which includes rebuilding the
font chain and setting the run again; a 256x256 image is 1.2ms, nearly all of it
building the mip chain. Both are well inside a frame at 60 Hz.

---

# 53. Phase 16 — External Programs

Implement:

- [x] process spawning
- [x] lifecycle management
- [x] stdin/stdout IPC
- [x] protocol framing
- [x] errors
- [x] process restart
- [x] graceful termination

Done: `examples/demo/solver.py` iterates, reports its misfit, and drives a
live curve on the demonstration deck's fourth slide. `examples/live/stage_live.py`
is the client module it uses — two hundred and fifty lines, no dependencies — and is what
proves §23's language independence rather than asserting it.

A realistic scientific example is still to write, and wants a real inversion
rather than a plausible-looking sequence.

---

# 54. Phase 17 — Scientific Plotting

Implement enough native plotting to support:

- [x] axes
- [x] ticks
- [x] labels
- [x] numerical series
- [x] markers
- [x] legends
- [x] annotations
- [x] live updates

Test large datasets.

Do not rasterize plots merely because that is easier.

Nothing is rasterised: a curve is a path, a tick label is glyphs, a legend is a
sample and a word, and a histogram is one rectangle per bin. So a plot exports
as vectors, can be fed new numbers without anything around it moving, and can be
looked into (§19d).

**Then made broad, on a request rather than a count.** The first plot was the
checklist above and little else, and the first person to use one in anger asked
for it to be *"highly configurable, like matlab is"*, accepting in the same
sentence what that costs: *"This will add more surface area to the program, but
it is worth it for good plots."* So a series has dashes, seven markers, a fill
to a level, and its uncertainty as whiskers or a band; an axis is even or
logarithmic, with ticks about so many, every so much or exactly where they are
put, minor ticks, a grid for either, a number format and a unit; a plot has a
title, a frame, reference lines and shaded spans, and a key that goes in any
corner or beside the data. What stayed out is the line §15b draws: how a series
is *drawn* is the plotter's, and what numbers it holds is the deck's.

Three things in that are worth stating as rules, because each was got wrong
first:

- **A legend is asked for.** It used to be drawn for every plot that named its
  series, over the data, and a series is named for other reasons. A plot has
  none until `.legend()`.
- **A key is drawn by its series.** A scatter was keyed by a line, which says
  the points are joined when nobody joined them. The data and the key now share
  the code that draws a marker and cuts a dash.
- **Every label is content.** A curve is keyed by its equation with
  `math("e^(-x/tau)")`, the call that writes one anywhere else. `"$1/e$"` was
  tried, by habit, and is drawn as written: a second notation for mathematics
  that only worked inside a plot's strings is §15's "document syntax by another
  name".

**Bars were added after the port, and then withdrawn.** A `bars` series drew
each point as a rectangle of a stated width in *data* units — the third way to
draw a series beside a curve and a scatter. It was the right picture reached
from the wrong direction: a rectangle on a slide is a *drawing* capability, and
a plot is one thing that happens to want it. `shape` is what replaced it — the
general path primitive of §10, not tied to plotting — and a bar chart is now
one `shape` per bar, which a deck can also use for a rule, a bracket, an arrow
or a connector. `crates/doc/src/lib.rs` records the reversal on the `Path` item,
and `docs/architecture/plotting.md` has the argument and the code. Nothing in
the engine is named `bars`; a deck that writes it will not compile.

**Binning is deliberately not here.** A first version had `histogram(&samples)`
in the engine, which was wrong on §15b's own terms: counting samples into bins
is arithmetic a deck does in nine lines, and doing it here would have made the
engine the owner of choices — how many bins, whether the last is closed, what
becomes of a `NaN` — that belong to the author. `docs/architecture/plotting.md`
has the nine lines and the argument.

Still missing, and named in `docs/architecture/plotting.md`: linked axes
between plots, a readout under the pointer, a second y-axis, and colour-mapped
grids with a colour bar — the last being the largest remaining block of figures
that have to be exported rather than drawn. Logarithmic axes and error bars were
on this list and are done.

---

# 55. Phase 18 — Video

Implement:

- [x] media resource
- [x] decoder integration — `IMFSourceReader` through hand-written COM, an
      operating-system call rather than a dependency (§1), as ADR-0009 settled
      it; built 2026-10-10. A directory is still numbered frames this project
      decodes itself; a file is a compressed video the system decodes, and
      nothing above `stage-video` knows which it was given.
- [x] frame timing
- [x] texture updates
- [x] play
- [x] pause
- [x] seek
- [x] looping
- [x] arbitrary placement
- [x] a hand on it — a frame at a time in both directions (`.` `,`), a second
      at a time (`>` `<`), half and double speed (`-` `+`), and tenths of the
      way through (`1`–`9`); `video(..).speed(x)` for the deck to say. A
      scientific film is something a presenter stops and points at. All of it
      is arithmetic on the player's one clock, so it is the same over frames and
      a file, on both renderers and in a recording
      (`docs/architecture/video.md`, "A hand on it").
- [x] and a step's — `play("film")`, `pause`, `seek("film", 1.4)`, `.speed`, as
      steps of a slide's states (§20), about *one* named video where a key is
      about all of them. The one change that is an instruction rather than a
      property: a video has a clock of its own, so a cue is carried out on
      entering its state, from either direction, and a step that says nothing
      about a video leaves it alone. `examples/18-cued.rs`.

A video is a directory of numbered frames, which needs no codec, is what a
simulation writes anyway, and decodes with this project's own PNG and JPEG
readers — or a compressed file, which the operating system decodes. `Decoder`
is a trait; ADR-0009 explains why a Media Foundation implementation of it is an
operating-system call rather than a dependency, and records what was built and
what was left: no sound, and RGB asked of the system rather than NV12 converted
in a shader.

**The first time a file was played on a second machine it was a black
rectangle**, and nothing was wrong with the decoder, the deck or the machine:
the `stage` in use there had been built a month before the commit that taught
it to read a file, and a deck built against a stale engine does not always fail
to compile — sometimes it compiles and *is* the old engine. The warning existed
and was one line above rustc's echo, in a terminal behind a presentation. It
is no longer a warning at all: `stage` rebuilds the engine first, and refuses
the deck if it cannot (§58).

Test video alongside camera movement and other scene objects.

---

# 56. Phase 19 — PDF Export

Implement:

- [x] page creation
- [x] vector primitives
- [x] images
- [x] text
- [x] links
- [x] transparency
- [x] clipping
- [x] transforms
- [x] math
- [x] slide ordering

Text exports as text, mathematics included: the scene carries a run beside the
glyph outlines, and the exporter writes one or the other. So an exported handout
can be selected, searched and copied out of, equations and all. The maths font
is PostScript-flavoured, which needed a CFF writer to embed — ADR-0008 has the
detail, including the reader defect that motivated it and could not afterwards
be reproduced.

Compare exported PDFs visually against the live renderer.

PDF export must consume the scene representation rather than a screenshot.

Done: the comparison runs through an independent rasterizer (`pdftoppm`), on
mean absolute difference over the whole frame, at a resolution chosen by
measurement rather than guessed. It immediately found a bug no structural test
could: figures ignored the opacity of the groups above them.

---

# 57. Phase 20 — Portable Presentation Packages

Implement a package format containing:

- [x] source — the *built* deck rather than its text. A deck is a program, and
      §28 says presenting must not require a toolchain, so what travels is the
      executable.
- [x] assets — the figures, vector figures and video frames the deck names,
      which is not the same as the files beside it.
- [x] fonts — the ones that may travel. See below.
- [x] metadata — a note saying what to run and what to install first.
- [ ] optional cached compilation data — nothing to cache: the deck is already
      compiled, and ADR-0014 argues against a figure cache.

Done: `<deck> package <dir>`. For a long time this said "tested by packaging a
deck and running it", and the test packaged a deck whose assets *were* its
directory and never ran the copy: every deck with `.assets(deck_root!()
.join("assets"))` -- most of them -- had its figures put where the packaged
deck would not look. Assets now land where the deck names them relative to
itself, a deck whose assets are not under it is refused before anything is
written, a program's script travels and its interpreter is asked for, and the
test runs the copy's own `check` with the original deleted. Tested by packaging a deck and running it from
the package directory, with every asset present and nothing compiled.

**The font question turned out to be the interesting one.** `OS/2.fsType` says
whether a font may be *embedded in a document*; copying the file next to an
executable is *redistribution*, a different permission that a font file carries
no answer to. A first version read the bit, concluded Arial could travel, and
copied it. The rule is provenance instead: a font travels only if this project
bundles it, and everything found on the machine is reported as something the
other machine must supply.

The objective is:

    copy package
        ↓
    run presentation

without reconstructing the development environment.

---

# 58. Phase 21 — Developer Tooling

Implement:

- [x] source reload — `stage watch <deck.rs>`. A deck is a program (§15b), so
      reload is rebuild-and-**replace** rather than re-parse, and the order it
      is done in is the whole of the feature. Closing the window first and
      reopening it worked and read as a fault: a second of desktop between two
      windows, on every save, which for somebody adjusting a figure *is* the
      experience. So the replacement is built behind the window that is still
      up — hidden until it has a finished frame in it — and the old one is asked
      to go only once the new one says `ready`. Where to put it comes from
      asking the running deck `where?` while it is still on screen, answered
      with the same `resume:` line it prints on the way out. Nothing closes,
      nothing flashes, and closing the window now stops the loop rather than
      reopening it.

      **And the replacement does not take the keyboard**, unless the deck it
      replaces had it. Writing a deck in an editor beside the presentation means
      typing, and a window that activates on every save sends the next keystroke
      into the presentation — worse than the flash it was fixing. So focus is
      carried across the handover like the slide and the camera, and the two
      remaining sources of visible change went with it: an active window frame
      where the old one was inactive, and the compositor's own fade-in and
      fade-out, which a window built for a handover turns off.

      **And the engine a deck is built against is never older than the
      engine's sources.** `stage` used to warn; the first compressed video this
      project played was a black rectangle for an afternoon because the warning
      was one line above rustc's echo in a terminal behind a presentation, and
      the deck had compiled perfectly against a month-old library. So `build`,
      `run` and `watch` now run `cargo build -p stage` first when a source is
      newer than the library — the one place this tool calls cargo, and only
      then, so the 240 ms loop is untouched until the engine changes — and
      refuse to build the deck if that fails. Under `watch` a failed engine
      build keeps the window and titles the terminal `OLD ENGINE`. A deck run
      *directly* has nothing in front of it to check, so it checks itself: built
      before the engine's sources last changed, it says so on the way in.

      What the window cannot show goes in the **terminal's title**: `building`,
      `BUILD FAILED`, `DECK FAILED`, or the deck's name. A failed rebuild leaves
      the window exactly as it was, which is right and is indistinguishable from
      a build still running — and the terminal is behind the presentation, so
      its title is the part of it that stays visible. The old title comes back,
      including on Ctrl-C.

      **And a deck the machine cannot kill does not take the watcher with it.**
      On Windows `TerminateProcess` returns once termination is *signalled*; a
      process whose thread is wedged in a display driver is never reaped, and an
      unbounded `wait()` after `kill()` blocked the loop for the life of the
      machine — no rebuild, no diagnostic, no exit, five decks each with one
      thread left and a session that ended in a reboot. The reap is now bounded
      like the close before it, and the loop says which pid it is leaving and
      carries on. What wedged those decks was a remembered `--window` rectangle
      from a display that had since gone away, replayed on every rebuild eleven
      pixels on screen and 947 past its edge; a restored rectangle is now
      checked against the displays before it is used, the way `--camera` always
      was, and an unusable one costs the position and keeps the size.
- [x] error overlay — the diagnostics themselves in the `D` overlay, not a count
      of them: a number is something a presenter can do nothing with.
- [x] scene inspector — `<deck> inspect [n] [name]`, which is `stage_scene::
      inspect` finally reachable from outside a test.
- [x] object bounds visualization — `B` outlines every named object with its
      name, hidden ones included and marked, in world space so it follows the
      camera (§41's "why is this object here?").
- [x] FPS counter — `D`, with the worst frame in the last two seconds beside it,
      and **which renderer drew it**: there are two behind one flag now, so
      "which one is this?" is a question a developer can have. A frame the
      backend could not draw in full says so and says it was not shown, because
      the symptom otherwise is a screen that stops changing and nothing saying
      why.
- [x] resource inspector — in the same overlay: how many figures are held, how
      many megabytes, how many are thumbnails, and how far past its stored
      resolution the sharpest has been taken.
- [x] camera coordinates — likewise.
- [x] input diagnostics — in the same overlay: which *key* produced which
      action, newest last, repeats collapsed, and a key that produced nothing
      still listed. By the time a `Session` sees `Advance` it cannot say whether
      a presenter pressed right-arrow, a remote sent page-down, or `l` was
      typed, which is exactly the question when a remote misbehaves.
- [x] live-process diagnostics — likewise: each child's command, status,
      messages received, restarts, and **how long since the last one**, which is
      the number that matters. A solver that stopped three minutes ago looks
      exactly like one thinking hard.
- [ ] optional debug console — and increasingly hard to justify. The three
      questions a console would be for are answered by keys that do not require
      typing a query while standing in front of an audience: `i` reports the
      scene under the pointer, ctrl-`F` finds a named object anywhere in the
      deck, and `D` reports what the runtime is doing. Left open rather than
      closed, but nothing is currently waiting on it.

Standalone decks are type-checked by the test suite (`crates/stage/tests/
decks_compile.rs`). A deck is built with `rustc` rather than by cargo, which is
what makes it a deck — and what let one rot unnoticed until somebody following
it hit a compile error on the first line they ran.

A long-running development project requires excellent introspection.

---

# 58b. Arranging a Slide by Hand

Where a figure sits is a number in a source file, and finding the right one
has been a loop: change it, rebuild, look. This is the way out of the loop —
take hold of the thing, put it where it should be, and be told which line to
change and what it should now say.

The author's framing, which is the specification:

> *"we should be able to take an executable window, drag and drop elements,
> and see the necessary changes that would need to be made to source code in
> order to recreate the result. that way, i do not do the classic tweak and
> peek method of trying to get placement right. this is one of thpse features
> i never want to accidentally enable during a talk, but is super useful
> during development. [...] design something that is intuitive. check for
> edge cases --- how to handle overlapping elements, etc"*

Ctrl-`E` begins arranging and ctrl-`E` again stops. While it is on, the left
button moves what it lands on, a click chooses, the arrows nudge what is
chosen, and a list in the corner says what the deck would have to say.

**It extends something an earlier steer had closed, and the two agree.** A
drag had existed for six weeks — on the middle button, always armed — and had
been left alone on the author's word that *"doing visual editing is not the end
goal of this project"*. This is not visual editing. The window is where the
number is *found*; the deck is still the only place a slide is written.

## The rules that shape it

**The deck is not edited.** Nothing writes a file. `Location::caller` says
where `place(` is and not what follows it, and what follows is as often a
constant, an expression or a helper's parameter as it is two literals — so an
edit made here would be right for the easy case and silently wrong for the
rest. A line, what it said, and how far the thing has come is right for all of
them.

**Nothing moves outside the mode.** The reverse of how it was, when a
middle-drag moved a figure in any window not started with `--present`. Three
things now stand between a talk and a moved figure, each against a different
mistake: `--present` removes the key and the gestures with the rest of
authoring (§22); the key takes a modifier, for the window somebody *forgot* to
start with `--present`; and the mode draws a frame round the whole window for
as long as it is on, so one entered by accident is seen before anything has
moved.

**The left button, because that is where a hand goes.** The middle one is why
nobody found the old gesture. Making the left button move things is only safe
*because* it is a mode. A press on the background still pans, and the middle
button pans anywhere — a slide whose background is a full-bleed figure leaves
the left button nowhere to land that is not a thing.

**A hand takes what the eye is on.** The first click takes what is *drawn on
top* at that point (§12), asked of the ink there and not of bounding boxes: the
box round an outlined rectangle is the whole of its inside, so by boxes a
border round three figures is on top of all three. The rule this replaces took
the smallest box, which for a panel over a figure is the one that cannot be
seen.

**A second click in the same place takes the one beneath**, and the next the
one under that, and round. It is said on screen — `2 of 3 here: click again for
the one beneath` — because a way down that has to be read about is not one.

**A drag that begins inside what is chosen moves what is chosen**, whatever is
drawn over it there. This is what makes the rule above worth having: without it
the figure under a caption could be selected and never moved.

**What cannot be seen cannot be taken.** Hidden by a step, faded to nothing, or
panned out of a window. It used to be possible to move a thing nobody could
see had moved.

**A move is on the page and an offset is in its parent.** Inside a pane zoomed
to twice (§19b) an inch of hand is half an inch of offset, and inside something
turned a drag to the right is an offset down. The number that comes out is the
one to type, in the coordinates the deck writes it in.

**What comes out is a change, not a position.** Where, what the line should
now say, what it said, and how far that is. The last is the half that still
applies when the line holds an expression rather than a number — and when one
line wrote several things, a helper or a loop, the list says how many, because
a number changed there is changed for all of them.

**It is the `place(..)` and nothing after it.** A stated size belongs to the
box inside the placement, which is another call and has not changed. The first
version printed it on the end and made a line no deck could contain; found by
looking at the picture (§36).

**One move can be taken back without the rest.** `u` is one gesture — a drag,
or a whole run of nudges, because holding an arrow down is one act — and
shift-`U` is everything. Putting *everything* back used to be the only way to
recover from a drag that went wrong.

**Escape takes the top layer off and stops** (§18b): what is chosen is let go
of, and the view somebody zoomed in to work at is still there.

**What was moved stays moved when the mode is left.** Looking at the result
without the frame and the list over it is half of why anybody leaves. Leaving
says how many things are out of place, since nothing else then does.

**It outlives a rebuild, until the deck says it** (§58). `--arrange`, and a
`--moved` for each thing. A moved thing is known as *the nth placement on its
slide anchored to these sides with this offset* — by what the deck says and
not by where, since the edit being made moves every line below it. So a move
that has been written into the deck matches nothing and drops off the list,
and one that has not is put back. The list shrinks as the edits are made.
Never under `--present`.

**The list keeps out of the way.** It is words over the slide it is about. It
says only what is of use yet, and it sits on whichever side of the window the
hand is not. Both from the first look at a real window, where it was on top of
the figure in the corner.

**A size is still only proposed.** A width is a layout input and nothing here
lays anything out again (§64); a thing moved up against the page's edge is
*cautioned* about for the same reason, rather than shown wrapping.

Design: `docs/architecture/arrange.md`. ADR-0023 records what was rejected.

---

# 59. Phase 22 — Recording

After the live runtime is stable:

- [x] frame capture
- [x] deterministic playback
- [x] presentation recording
- [x] image sequence export
- [ ] eventual video export — one `ffmpeg` command away, and `record` prints it.
      Encoding is a codec, and ADR-0009 already says why one is an
      operating-system call rather than a subsystem here.

The same state/animation system should drive both live presentation and recording.

Done: `<deck> record [prefix] [fps] [hold] [width]`. It cost almost nothing,
because `Session::tick` takes the elapsed time as an *argument* rather than
reading a clock — a decision made for testability that turns out to be exactly
what a recording needs. Advance the clock in equal steps, draw after each, and
what comes out is what a presenter would have seen: camera moves, fades, live
values, everything the state system drives.

Two things it does that `render` does not: it follows the **camera**, and it
draws the frames *between* states while a move is in progress. A test asserts
that two runs of the same deck produce byte-identical frames, which is the
property the whole phase rests on.

---

# 60. Version 1 Definition of Done

Version 1 is NOT:

    "the executable opens and shows slides."

Version 1 is complete only when all of these are true:

- [x] Both reference presentations can be ported. (They were, in full, and
      were then removed — ADR-0017. The port is what closed this item; keeping
      the author's unpublished survey figures in the repository afterwards was
      a separate question with a separate answer.)
- [x] Their visual appearance is acceptably close.
- [x] Their images render correctly.
- [x] Their SVG assets render correctly.
- [x] Their typography works.
- [x] Their equations work.
- [x] Their links work.
- [x] Their custom helper functions can be expressed as ordinary Rust
      functions, using nothing the engine reserves for itself.
- [x] Absolute placement works.
- [x] Rotation works.
- [x] Transparency works.
- [x] Layering works.
- [x] Slide navigation works.
- [x] Page numbering works.
- [x] Camera zoom works.
- [x] Camera pan works.
- [x] At least basic animation works.
- [x] At least one live numerical object works.
- [x] An external process can update presentation content.
- [x] A video can be displayed.
- [x] A static PDF can be exported.
- [x] Automated tests exist.
- [x] Reference rendering tests exist.
- [x] The architecture is documented.
- [x] A new developer can understand the major subsystems.
- [x] No major subsystem is secretly delegated to an existing presentation
      engine, and nothing about a deck's meaning comes from outside this
      repository.
- [x] A deck built here runs on a machine with no Rust toolchain.

## Where this actually stands

**Both reference presentations were ported in full** — 44 slides and 46 — and
every slide of both was under a committed reference image. *Was*: the decks and
their ninety images have since been removed (ADR-0017), so this paragraph is the
record of what closed the item rather than a description of the suite today,
which is the images §36 counts. That was the last item
and it was not mechanical: it found a rotation that turned about the wrong
centre, a line model that was a constant where it should have read the font, a
paragraph spacing that did not exist, an image that was read at one point per
pixel, and eight more. All of them were closed as general capabilities rather
than fixes for the slides that exposed them (§65), which is what makes the port
worth having done rather than merely finished.

Every subsystem has a design note under `docs/architecture/`, and the
significant decisions have ADRs under `docs/design/` including the ones that
were reversed. What was missing for a long time was the way *in*: a newcomer
cloning this repository met this charter and nothing that said what the thing
is or where to start. `README.md` is that, and `examples/01-hello.rs` is a deck small enough to read in one sitting and build
with one command — the first rung of the ladder `examples/README.md` indexes.

Whether it succeeds is still a judgement somebody else has to make; what this
file can assert is that the door is now marked.

The last item was checked rather than assumed: `cargo build --release`, then the
executable, its figures, its frames, its fonts and its solver copied to a
directory with no source and no toolchain in it. It compiles nothing, opens,
renders every state to a PNG, and exports its PDF. 3.7 MB in all.

---

# 61. Important Architectural Principle: Dynamic First

Do not build:

    markup clone → PDF renderer → later add interactivity

Build:

    source
      ↓
    semantic representation
      ↓
    scene graph
      ↓
    runtime

The PDF exporter is merely one consumer of the scene graph.

So is a renderer, which is why there can be two of them and why which one is
drawing is a flag rather than an architecture: the live runtime presents through
Direct3D, `--software` presents the same scene graph through the rasterizer, and
the headless verbs (`render`, `pdf`, `record`, `package`) draw in software with
no window at all. Nothing above the renderer knows the difference (§29).

This distinction must remain visible throughout development.

---

# 62. Important Architectural Principle: Scene Objects Are Data

A plot is data.

An equation is data.

A paragraph is data.

An image is data.

A camera is data.

An animation is data.

A slide is data.

The renderer should primarily answer:

    "Given this scene, how should it appear?"

It should not contain presentation-specific business logic.

---

# 63. Important Architectural Principle: Don't Bake Pixels Too Early

Avoid architectures where:

    source → giant bitmap → GPU

This is about **the system's own output**. An `image(...)` a deck places is
already a bitmap and is meant to be: a photograph, a screenshot, a figure
exported from another program. Reading, caching and drawing that efficiently is
§8 and ADR-0014's business, and is not what this section forbids. What it
forbids is *this* renderer flattening its own structured content — text, maths,
paths, plots — into pixels on the way to the screen.

The renderer should preserve structure whenever possible:

    text → glyphs
    math → mathematical objects
    SVG → paths
    plot → curves
    image → texture

This is what makes:

- zoom
- animation
- interaction
- accessibility
- export
- live updating

possible.

---

# 64. Important Architectural Principle: Layout Is Not Rendering

Do not mix:

    "where is this object?"

with:

    "how do I draw this object?"

A layout object should be able to exist without a GPU.

This is important for:

- PDF export
- testing
- scene inspection
- headless rendering
- future alternate renderers

---

# 65. Important Architectural Principle: Never Special-Case the Reference Slides

If a particular reference slide requires:

    if slide == 17:
        ...

the implementation is wrong.

Instead ask:

    What general capability does this slide demonstrate?

Then implement that capability.

The reference presentations are specifications, not fixtures to hack around.

---

# 66. Important Architectural Principle: Preserve Source-Level Semantics

Where possible, maintain a mapping:

    source location
        ↓
    AST node
        ↓
    scene node

This will eventually make possible:

- source-aware debugging
- live recompilation
- editor integration
- object inspection
- error messages
- semantic camera targeting

Do not throw source information away unnecessarily.

---

# 67. Incremental Recompilation

Design toward incremental updates.

A change to:

    one text object

should not require rebuilding:

    every slide
    every image
    every font atlas
    every unrelated object

The eventual architecture should permit:

    source change
        ↓
    affected AST nodes
        ↓
    affected layout
        ↓
    affected scene nodes
        ↓
    renderer update

Do not necessarily implement full incremental compilation immediately, but do not architect it out of existence.

---

# 68. Performance

Performance matters, but correctness comes first.

Track:

- startup time
- source compilation time
- layout time
- frame time
- GPU time where available
- image decode time
- font loading time
- live update latency
- memory consumption

Use real measurements.

Do not optimize based on intuition.

## Compiling, measured

"Source compilation time" above is now two different numbers, because a deck is
a program and the engine is a workspace. **Every figure in this section was
taken on the AMD desktop** — Radeon RX 9070 XT, 32 cores — and none of it has
been re-measured on the XPS 15 (RTX 4050 Laptop, 20 threads), which is the other
machine this project has run on. A number with no machine beside it is a number
nobody can reproduce, which is why they are named here.

**A deck rebuilds in 240 ms** — 70 ms of front end, 35 of codegen, 110 of
linking — and the deck it starts is up in 20 more. That is the `stage watch`
loop, and it runs cargo only when an engine source is newer than the library
(§58): the engine is an rlib already, so a save
recompiles one file. Nothing obvious is left in it; `rust-lld` is not faster
than the default linker (216 ms against 219), stripping debug information saves
six milliseconds, and an engine built without any saves thirteen more at the
cost of every backtrace's line numbers.

**The engine is eighteen seconds**, after a one-line change to `stage-core` and
a `cargo build --workspace --all-targets`. Where it goes, from cargo's own
timing report: ten seconds is the library chain, which is serial because §29's
layers are, and the remaining eight is eighty-six test binaries — bounded not by
their number but by the longest single one, `stage-runtime`'s own unit tests at
7.6 s. On that machine's thirty-two cores that is the whole tail, which means **merging the
test binaries would buy almost nothing** and is worth writing down so nobody
attempts it.

What actually moves:

| | |
|---|---|
| `cargo check --workspace --all-targets` | 2.1 s |
| `cargo clippy --workspace --all-targets` | 3.0 s |
| `cargo build --workspace --all-targets` | 18.3 s |
| `cargo build --release -p stage` | 5.6 s |
| the same under `--profile quick` | 2.9 s |

So the gate runs cheapest-first — a type error costs four seconds rather than
eighteen — and `[profile.quick]` exists for somebody changing the engine while
looking at a deck. It is `release` plus incremental compilation, kept separate
because `release` is bit-reproducible (checked: two clean builds of `libstage`
hash the same, an incrementally-reached one does not) and that is the property
the artefact copied to a conference laptop should have.

**And two things that did not survive being measured**, recorded because they
both sound obviously right. Dropping debug information from the dev profile is
worth *nothing* — 18.2 s at `debug = 2`, 17.7 at `line-tables-only`, 18.3 at
`0`, one noise band. `opt-level = 0` for dev is *slower* to build than the
`opt-level = 1` the workspace uses, as well as slower to run.

The methodology is the finding as much as the numbers are. A first pass measured
each configuration **once** and reported debug information as a 26% win; it did
not replicate. Everything above is best-of-three, interleaved between
configurations, driven by a real edit rather than a `touch` — a `touch` leaves
rustc's incremental cache able to reuse the codegen and measures the wrong
thing.

---

# 69. Documentation Requirements

Every major subsystem must have a design document.

At minimum:

    docs/architecture/scene-graph.md
    docs/architecture/layout.md
    docs/architecture/rendering.md
    docs/architecture/text.md
    docs/architecture/math.md
    docs/architecture/runtime.md
    docs/architecture/ipc.md
    docs/architecture/export.md

Document important rejected alternatives too.

A future agent must be able to understand not only what was built, but why.

---

# 70. Long-Running Agent Behavior

The agent is expected to operate autonomously for many days.

At the beginning of each work period:

1. inspect repository state,
2. inspect recent changes,
3. inspect outstanding TODOs,
4. run relevant tests,
5. identify the current architectural goal,
6. continue from the existing design.

Do not repeatedly restart the project from scratch.

Before implementing a substantial feature:

1. inspect existing abstractions,
2. identify where the feature belongs,
3. write or update a design note if necessary,
4. implement,
5. test,
6. integrate,
7. refactor,
8. document.

Do not accumulate unfinished prototype branches.

---

# 71. Agent Checkpointing

A future agent must be able to resume without reconstructing the project's
history. There is no running log for that; each kind of fact has one home:

- what is wrong or missing: `docs/known-issues.md`
- how a subsystem works, and why: its note in `docs/architecture/`
- a decision, and what was rejected: an ADR in `docs/design/`
- what changed, and what was checked: the commit message

Update them in the change that makes them wrong. This repository is public: no
private conversations, unpublished data or details of anybody's machines beyond
what a measurement needs.

---

# 72. TODO Discipline

TODOs must be categorized.

Use:

    TODO(P0)
    TODO(P1)
    TODO(P2)
    TODO(EXPERIMENT)
    TODO(DESIGN)

Do not use TODOs as permanent substitutes for architecture.

When a TODO becomes important enough to affect architecture, convert it into a design document or tracked task.

---

# 73. Do Not Declare Victory Prematurely

The following are NOT evidence that Version 1 is complete:

- one slide renders
- one font renders
- a rectangle appears
- a PDF exports
- a camera can zoom
- a demo looks impressive
- one equation works

The agent must continue toward complete reference-presentation coverage.

---

# 74. Final Demonstration Required

Before declaring Version 1 complete, create a demonstration presentation specifically designed to exercise the system.

It should demonstrate:

1. title slide,
2. rich typography,
3. mathematical equation,
4. SVG scientific figure,
5. large raster figure,
6. hyperlink,
7. layered annotations,
8. camera zoom,
9. camera pan,
10. animated highlight,
11. live-updating plot,
12. external numerical computation,
13. video,
14. return to overview,
15. PDF export.

The demonstration should itself be a deck written against the authoring API,
and should read as something a person would willingly write.

---

# 75. Ultimate Direction

Version 1 is a foundation, not the final product.

The architecture should make future capabilities possible without fundamental rewrites:

- live scientific simulations
- embedded terminals
- interactive maps
- real-time geophysical inversions
- interactive 3D eventually
- WebSocket/network data
- multiple live data sources
- presentation branching
- interactive audience demonstrations
- source editor integration
- synchronized presenter notes
- automatic recording
- deterministic replay
- collaborative presentations
- richer vector graphics
- richer mathematical animation

Do not implement these prematurely.

Build Version 1 so they remain possible.

---

# 76. North Star

The finished system should feel like this:

    a typesetter's source-level control
             +
    a vector graphics engine
             +
    a camera
             +
    a timeline
             +
    a live scientific notebook
             +
    a programmable runtime

but it should remain fundamentally a **presentation system**.

The user should be able to write a deck that feels as direct and controllable
as their existing presentations, in Rust, while gaining capabilities a PDF
fundamentally cannot provide — and without any part of the system's design being
inherited from somebody else's document format.

The central test is:

> Can the presenter explain a scientific idea by changing the world on screen, rather than advancing through a sequence of frozen pages?

If yes, the architecture is succeeding.

# End of AGENTS.md