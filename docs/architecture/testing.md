# Testing

Required by AGENTS.md §35, §36 and §69. This note is the map: what levels of
test exist, where each lives, what a golden image is and how to move one, when a
test is allowed to stand down rather than fail, and which measurements are
deliberately not assertions.

## The gate

```sh
./scripts/check.sh
```

Format, `clippy -D warnings` over the whole workspace and all targets, then
`cargo build --workspace --all-targets`, then `cargo test --workspace`. Nothing
lands without it.

The order is **cheapest first**, and it is not cosmetic: clippy is a front-end
pass that reports the same type errors a build does, and after a one-line change
to `stage-core` it answers in about three seconds where the build takes
eighteen. A mistyped name used to cost eighteen seconds to hear about; it costs
four. The build step stays after them because it is what compiles the binaries
and the example decks, which nothing else here does.

`check.sh` finds `cargo-fmt` and `cargo-clippy` by *trying* each candidate
directory with `--version` and taking the first that answers. That has been
wrong three times — a hard-coded path, a shim directory with no `cargo-fmt` in
it, and rustup proxies with no default toolchain — each time in a way that
stopped the gate rather than making it lenient. Existing and executable was
never the question.

## The levels

| level | where | what it pins |
|---|---|---|
| unit | `crates/*/src/**` under `#[cfg(test)]` | one function's contract |
| authoring API | `crates/deck`, `crates/stage/tests/{building,abstraction,expression}.rs` | that a builder produces the document model it claims to, that defaults are the documented ones, that later calls override earlier ones |
| document model | `crates/doc` | that the model can say what the API can build |
| layout | `crates/layout/tests` | coordinates, anchors, dimensions, nested groups, transforms, text and image bounds |
| mathematics | `crates/math/tests`, `crates/layout/tests` | each construct independently, then its ink |
| rendering | `crates/render/tests/golden.rs` and friends | colours, transparency, boxes, paths, transforms, clipping, layering, against committed PNGs |
| scene | `crates/scene`, `crates/stage/tests/{inspect,finding,origins}.rs` | identity, bounds, the source location a node came from (§66) |
| runtime | `crates/runtime/tests` | camera, states, animation, input, panes, live processes, packaging |
| GPU | `crates/render-d3d11/tests` | see below |
| export | `crates/stage/tests/{pdf,cff_pdf}.rs` | that a PDF has the structure claimed, and that it *rasterises* to the same picture |
| decks | `crates/stage/tests/decks_compile.rs`, `crates/stage/tests/guide.rs` | that every deck in `examples/` still compiles, runs and reports nothing wrong, and that the guide's slide-building snippets still compile and draw. See below for what "the guide's snippets" does and does not cover |

`crates/testkit` is the shared harness: image comparison, the reference
directory, the update mode, and the skip policy.

## Golden images

Under `tests/golden/reference`, one PNG per name. **87 of them**: the eight
states of `examples/demo`, twenty-three from the renderer, layout and
developer-overlay suites, and fifty-six under `examples/` — one per state of
every single-file deck in the ladder. Failing output and a diff image are written beside the
reference under `tests/golden/` (gitignored) and named in the failure message —
an assertion that only says "images differ" is nearly useless when the question
is *how*.

```sh
UPDATE_GOLDEN=1 cargo test -p stage-render --test golden
```

rewrites references instead of comparing. **The result must then be looked at.**
A regenerated reference that nobody inspected records the bug rather than
catching it, and this repository has the scar: a golden written from a blank
page passed for as long as it took somebody to open the file.

`UPDATE_GOLDEN` is read as **exactly `1`**, and nothing else turns it on. The
rule used to be "anything that is not `0` and not empty", which accepts
`UPDATE_GOLDEN=false` — somebody saying the opposite of what they get, with every
committed reference overwritten by whatever the code currently draws on the other
side of it.

And the blank-page scar is guarded rather than merely remembered:
`stage::regression::check_slides` counts lit pixels before it compares, so a
state that drew nothing at all fails instead of being written out as a reference.

### Two tolerances, deliberately separated

§36 asks that "small anti-aliasing differences should be handled intelligently".
That is often read as "always compare loosely", and it should not be:

- `Tolerance::EXACT` — the software rasterizer against its own committed
  reference. That renderer is deterministic, so **one changed channel is a real
  change**, and a loose threshold would swallow it silently. This caught a
  fourteen-pixel difference from shifting a camera by a band offset.
- `Tolerance::CROSS_RENDERER` — across implementations: the D3D11 backend
  against the software one, or a PDF against the renderer that produced it.
  Sub-pixel disagreement there is expected and meaningless.

Picking `EXACT` where it applies is what makes the harness worth having.

### The numbered decks, which are compared a different way

The numbered decks in `examples/` are single-file programs built with `rustc`
rather than cargo targets, so `stage::regression` — which needs a deck it can
*link* — cannot reach them, and for most of the project's life they were not
compared at all. `decks_compile.rs` is the harness that renders a *built* deck:
it builds every deck in `examples/`, runs its `check` and requires nothing
wrong, nothing odd and no missing asset, and then asks the same executable to
`render` and compares every state with
`tests/golden/reference/examples/<deck>-<n>.png`. The pictures come from the
deck's own command line, so there is no second path that could agree with
itself.

Three things about it that are easy to get wrong:

- **It builds into cargo's temporary directory, not beside the source.** Beside
  the source is where a reader's own `stage run examples/07-maths.rs` leaves its
  executable, and the test used to write over that and then delete it; a deck
  open under `stage watch` made the link fail outright. The assets still
  resolve because an executable inside a `target` directory takes its root from
  where it was written (`deck_root!()`), which the test states when it compiles.
- **Exactly, except for a film.** A deck that names an `.mp4` is held to a
  channel tolerance over any area, because the operating system decodes it and
  two machines' decoders agree to a few levels rather than to the bit. That is
  loose on purpose and is still tight enough for a glyph, which differs by far
  more.
- **A blank page is refused before it is compared**, and therefore before
  `UPDATE_GOLDEN` would write it — the same guard `regression::check_slides`
  has, for the same scar.

A state that went away is a difference too: a reference for one state more than
the deck has fails the test.

`decks_compile.rs` exists because a deck can rot invisibly: nothing in the
workspace compiles a standalone `.rs` deck, and a tutorial deck written for this
project's first user was handed over having never been through a compiler. It
failed on the first line the reader ran.

`crates/stage/tests/guide.rs` does the same for prose: every example in
`docs/writing-a-deck.md`, compiled and laid out, so an API change that breaks
the guide breaks the build. Writing it found three examples that did not
compile.

"Every example" was an overstatement for a while, and the three ways it was one
are worth keeping, because each is a way a test can pass while asserting nothing:

- it named figures under `demo/Frames/`, which went with the reference decks
  (ADR-0017), and **never read the diagnostics** — so a missing figure produced a
  slide with a hole in it and the test was satisfied;
- its per-slide check was `compiled.slide(n).is_some()` for `n` in
  `0..compiled.len()`, which asks whether the first `len` slides exist. It is a
  node count and a lit-pixel count now;
- it covered neither the panes section (§19b) nor the blends section (§19c), the
  two longest and newest parts of the guide.

All three are fixed, and the claim is still **not** "every example". What the
test builds is the guide's *slide-building* snippets — everything under "What
goes on a slide", "Two maps that zoom together", "Two maps in one frame,
dissolved" and "Putting a video on a slide". What it does not build: the shell
commands, the editor configurations, the deck-structure and helper snippets, and
a handful of one-line variants inside those sections (`Extent::corners`,
`limits(..)`, `scatter`, `line`). `README.md` says the same, narrowed the same
way.

## Skipping is not passing

**A test that skips looks exactly like a test that passes.** That sentence is in
the testkit's own doc comment because it has cost this project real coverage
more than once.

The rule the harness encodes:

| what is missing | means | do |
|---|---|---|
| something the environment supplies — a system font, a GPU, a desktop, Python | this machine cannot answer the question | **skip**, through `stage_testkit::skip` |
| something *this repository commits* | a rename, a move, or a bad checkout | **fail** |

The second row is the whole rule, and it is stricter than the one that used to
be written here. That earlier version said a missing *directory* was a skip and
a missing *file inside it* was a failure — which sounds careful and is exactly
the hole ADR-0017 fell through: the directory moved, so every probe took the
skip branch and nothing ever reached the failure branch. Provenance, not
depth, is the test. A file committed here is never legitimately absent.

Getting that split wrong is how three tests over the asynchronous figure loader
spent their whole lives skipping: they named `CGEM.png` when the file was
`cgem-logo.png`, so the loader that keeps a large figure off the frame thread
had two of its five tests running and the suite reported five green.

And the guard itself then became the trap. The helper was then
`stage_testkit::reference_figures`, and it probed `examples/<deck>/Figures`,
which ADR-0017 deleted along with the reference decks; the assets are in
`examples/assets`, and the helper is `stage_testkit::figure` now. Every test
built on that probe went back to skipping — including the entire real-deck GPU comparison.
Those are repointed, and the class of failure is now guarded rather than merely
fixed. **A skip count is a measurement, not a property**: re-take it whenever
the assets move, and never write "the workspace reports zero skips" as though it
were a fact about the code.

### The guard

`stage_testkit::required_assets` names every file a test suite in this workspace
probes for or loads, each with a line saying what is lost if it goes missing.
`crates/testkit/tests/assets.rs` asserts they are all there, and reports **all**
the missing ones at once — a directory that moves takes a dozen files with it,
and naming one at a time turns one move into a dozen edit-and-rerun cycles.

It lives in testkit because that is where the list lives (a check kept apart
from its list drifts from it), because testkit has one dependency and so fails
in about a second rather than after the expensive suites have compiled, and
because there is no crate at the repository root for a "workspace-level" test to
live in. It is emphatically *not* copied into each consuming crate: that is how
the copies diverge, and pinning it to one arbitrary consumer means
`cargo test -p <the others>` never runs it.

What belongs in the list: a file this repository commits. What must never:
anything the environment supplies, since its absence is a legitimate skip and
listing it would fail the guard on any machine that lacks it.

### The same fonts on both systems

Ask for a font with `stage_testkit::system_font("arial.ttf")`, by its Windows
name. On macOS it finds the same family in `/System/Library/Fonts/Supplemental`.
Tests that looked in `C:\Windows\Fonts` themselves skipped on a Mac, which was
most of the layout suite.

### Auditing skips

A stand-down that goes through `stage_testkit::skip` prints one recognisable
line:

```text
SKIP: no Arial on this machine
```

so those can be counted without any harness support:

```sh
cargo test -p stage-text -- --nocapture 2>&1 | grep -c '^SKIP: '
```

`scripts/check.sh` now runs the test step through `tee` and prints that count at
the end of the gate. A *number*, not a threshold: how many skips are legitimate
depends on the machine — the reference fonts, poppler, Python, a GPU, an
interactive desktop — so there is nothing to assert, and what there is to do is
notice it moving.

A running total printed by the harness itself is deliberately **not** built.
Rust's test harness offers no end-of-run hook to print one from — there is no
`#[test_teardown]`, and a `Drop` on a static does not run before the harness
reports — so anything that survived the process boundary would be elaborate
machinery for a number `grep -c` already gives.

#### What that count does *not* cover

**It counts the stand-downs that announce themselves, not the stand-downs.**
This section used to say every stand-down goes through `skip`, and that is a
claim about the whole workspace which nobody has checked. A count over the
workspace finds on the order of a hundred `else { return }` and `let ... else {
return }` guards in test bodies that return quietly and print nothing, and a
`grep` cannot tell which of those are legitimate stand-downs from which are
early returns inside a loop.

Audited, in the sense that every stand-down in them was classified against the
rule above and either goes through `skip` or was turned into an assertion:

- `crates/testkit`, `crates/stage/tests/{guide,decks_compile,pdf,cff_pdf,
  combinations,packaging,record}.rs`, and `stage::regression`. `record.rs` was
  the last of those: it took *any* empty compilation for a machine without
  Arial, which is the hole `regression` had closed for itself and left open
  next door.

**Not audited**, and therefore not described by the number the gate prints:
everything else. `crates/render-d3d11/tests`, `crates/runtime/tests`,
`crates/text/tests`, `crates/layout/tests`, `crates/platform/tests` and the
`#[cfg(test)]` modules throughout `crates/*/src` each contain silent guards that
nobody has been through. Those crates belong to other notes and other work; what
is recorded here is that the audit is partial and which part of it is done.

Legitimate skips. In the audited files every one prints a reason; in the
unaudited ones above some return without a word, and some print `; skipping`
on standard output, which is not the `SKIP: ` line the gate counts:

- **no Arial, Times New Roman or Segoe UI Symbol.** Most of the golden suite and
  much of the layout suite need the reference fonts, and a machine without them
  cannot answer the question rather than answering it wrongly.
- **no `pdftoppm`.** The PDF comparison rasterises the exported file with an
  *independent* renderer — the whole point, since comparing this project's PDF
  against this project's rasteriser would prove nothing.
- **no Python.** The live-process tests spawn a real child.
- **no D3D11 device.** Everything in `crates/render-d3d11/tests`.
- **no interactive desktop.** Two window-visibility tests. `IsWindowVisible`
  answers `false` for *every* window on a non-interactive window station, so the
  question is unanswerable rather than false, and the tests say so. The same is
  true over SSH to a locked machine, which is how it was found — and it is why
  §37's CI item is still open: a hosted runner would need a Windows image with
  the reference fonts *and* an interactive desktop.

What stopped being a skip, when each site was classified against the rule above:

- **the example figures.** `examples/assets` is committed, so the frame-cost,
  glyph-cache, GPU-coverage, overlay-pixel and sharpening suites now assert
  rather than stand down. These were the five that had been silently green.
- **the bundled maths font.** `assets/fonts/NewCMMath-Regular.otf` is vendored
  here (ADR-0006), yet four suites in `crates/text/tests` read it with `.ok()`
  and returned quietly. A stand-down for a file that is right there in the
  checkout is not a stand-down; it is a rename waiting to happen.

## The GPU suites

Four files, each answering a different question, and the distinction matters:

- **`parity.rs` — the census.** Thirty-one synthetic capabilities, each drawn on
  both backends and reported as **same**, **DIFFERS** or **declined**. A silent
  disagreement is the only genuinely bad outcome: it is a wrong slide that
  nothing reports. `the_backends_have_no_silent_disagreements` is the assertion;
  the matrix is printed beside it so the gaps are legible rather than merely
  absent. Result on both machines: 29 same, 0 differing, 2 declined.
- **`agreement.rs` — exact agreement, synthetically.** One `RenderList`, two
  backends, diff the pixels. Its scenes are chosen so the two *should* agree
  exactly — rectangles on integer pixel boundaries, where coverage is 0 or 1 —
  so the only tolerance is `UNORM` quantisation. It is **not** deck-driven, and
  widening its scenes is how the backend grows.
- **`coverage.rs` — the real decks.** `examples/demo` and `examples/stress`
  through `execute`, counting what was drawn and what was declined, by reason,
  in every camera pose. This is the progress bar.
- **`adapters.rs`, `present.rs`, `bringup.rs`, `timing.rs`** — that the device
  is on the adapter that was asked for, that the swapchain presents on it, that
  the COM vtables were transcribed correctly, and what a frame costs.

Two rules make any of it mean something. **Completeness is asserted before
pixels are**, because a list the GPU declined entirely would agree beautifully
with a blank page. And **an incomplete frame is never presented**, so a
capability gap is a visible refusal rather than a silently wrong slide.

## Measurements are not assertions

Anything marked `#[ignore = "a measurement, not an assertion"]` is run by hand:

```sh
cargo test -p stage-render-d3d11 --test coverage -- --ignored --nocapture
cargo test -p stage --test frame_cost -- --ignored --nocapture --test-threads=1
```

They are ignored because the number changes every time something lands, and a
test that has to be edited whenever the code improves is a test nobody believes.
`--nocapture` because the output *is* the result. `--test-threads=1` where the
note says so: these saturate every core, and run in parallel they compete with
each other and report nonsense — 620 ms for a thousand rectangles in one run.

Every number they produce belongs in prose beside **the machine it was taken
on**: the AMD desktop (Radeon RX 9070 XT, 32 cores) or the XPS 15 (RTX 4050
Laptop, 20 threads). A figure with no machine beside it is a figure nobody can
reproduce, and this repository had three different unnamed "this machine"s
before the rule was written down.

## Writing a test that is worth having

Four lessons this project paid for, in the order they cost the most:

- **Break the thing the test is for, and check it fails.** Four tests written in
  one session passed while the thing they were for was broken: a recording's
  final batch (both runs lost the same tail and agreed), a golden written from a
  blank page, a ligature surviving a PDF round trip (text that never ligatured
  comes back unligatured), and line breaking on ligated width (a single word
  cannot wrap anyway).
- **Where breaking it is awkward, assert the premise and the opposite
  direction.** The wrap test now also checks that a narrow box *does* wrap.
- **Measure the thing somebody waits for**, not the function being worked on.
  Several costs were each invisible to the measurement that preceded them.
- **Do not pin a value read off the installed system fonts** unless the test
  skips without them. A kerning pair or a subtable count taken from a particular
  Windows build is an assertion about that machine, not about this code.

## See also

- `AGENTS.md` §35 (what to test), §36 (golden decks), §68 (what to measure).
- `crates/testkit/src/lib.rs` — the harness, and the tolerance argument in full.
- `docs/architecture/render-d3d11.md` — the GPU suites in detail.
- `docs/architecture/rendering.md` — why the frame benchmarks contend.
