# Stage

A presentation system in which a talk is a Rust program.

You write slides against an authoring API and compile them. What comes out is an
executable that opens a window and presents. The slides stay live while it runs:
zoom into a figure until its pixels show, look into a plot and have its axes
re-ruled, compare two maps that move together, or feed a curve from a solver
that is still working. The same deck exports to a PDF with searchable text.

It was made for scientific talks, by somebody who gives them.

![The Navier-Stokes momentum equation, each term braced and named](docs/images/navier-stokes.png)

**Mathematics**, typed in a compact notation.

![Sixty years of carbon dioxide at Mauna Loa, zoomed in to single years: the axes are numbered afresh and the key stays in its corner](docs/images/co2.gif)

**Plots** that rule their axes again as you zoom, and keep the key in view.

![Magnetic and VLF maps of the same ground, zooming together, with a cross on each at the same place](docs/images/paired-maps.gif)

**Maps** of the same ground that zoom together, with the pointer marked on both.

<sub>Data: NOAA Global Monitoring Laboratory; Geological Survey of Sweden (CC0).</sub>

## A deck

```rust
use stage::prelude::*;

fn main() -> ExitCode {
    Deck::new()
        .font("Arial")
        .text_size(pt(60.0))
        .assets(deck_root!())
        .slide(content![
            place(Horizon + Center).body(text("Hello").size(pt(96.0))),
        ])
        .run()
}
```

Because it is a program, loops, functions, data files and the compiler's error
messages are already there. There is no markup language to learn.

## Try it

You need [Rust](https://rustup.rs) 1.96 or later, and Windows or macOS.

```sh
git clone https://github.com/RobertCrummett/stage-rs
cd stage-rs
cargo build --release                             # the engine and its tool
target/release/stage run examples/01-hello.rs     # the smallest deck
target/release/stage run examples/playground.rs   # slides made to be poked at
```

Press `F1` while presenting for the keys. Then:

```sh
target/release/stage watch talk.rs                # rebuild and reload on save
target/release/stage run talk.rs pdf talk.pdf     # a handout
target/release/stage run talk.rs package out      # a folder for another computer
```

A built deck runs on a computer without Rust. It does need the fonts it was
written with; `package` says which.

[`examples/`](examples/README.md) is a series of short decks, one idea each, and
[`docs/writing-a-deck.md`](docs/writing-a-deck.md) is the guide.

## State

It works and has been used to give real talks. It is also young: the API will
change, nothing is on crates.io, and
[`docs/known-issues.md`](docs/known-issues.md) lists what is wrong or missing.

- **Windows** draws with Direct3D 11, and falls back to a software renderer.
- **macOS** presents with the software renderer. It has had less use.
- **Linux** has no window yet.

A deck is a program, so run only decks you trust.

## How it was made

Claude, Anthropic's AI model, wrote this code, along with its tests and
documentation. Robert Crummett directed it: what it should do, how it should
feel in front of an audience, what to keep and what to throw away, and found
what was wrong by giving real talks with it.

[`AGENTS.md`](AGENTS.md) is the brief the work was done from. It is long, and it
is the best account of why things are the way they are.

One rule in it shapes everything else: no third-party crates. Fonts, text
shaping, image decoding, mathematics, rasterizing and PDF are all written here,
on the standard library and the operating system's own interfaces. That was a
choice about understanding the whole thing, not a claim that these versions are
better than the established ones.

## Finding your way around

```
a deck            stage, stage-deck     the API a deck is written with
  ↓
document model    stage-doc             what a slide is
  ↓
layout            stage-layout          where everything goes; needs no GPU
  ↓
scene graph       stage-scene           kept between frames, addressable by name
  ↓
renderer          stage-render-d3d11, stage-render
  ↓
runtime           stage-runtime         camera, steps, animation, input
```

| to read about | |
|---|---|
| a subsystem | [`docs/architecture/`](docs/architecture) |
| a decision, including the reversed ones | [`docs/design/`](docs/design) |
| the authoring API | [`crates/deck/src/build.rs`](crates/deck/src/build.rs) |

`./scripts/check.sh` runs formatting, lints, the build and the tests. Some tests
compare rendered slides with reference images exactly, and some skip on a
computer without the fonts or tools they need;
[`docs/architecture/testing.md`](docs/architecture/testing.md) explains both.

## Licence

Either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), as you
prefer. Contributions are accepted on the same terms. The bundled font and a few
data files have their own: see [`THIRD-PARTY.md`](THIRD-PARTY.md).
