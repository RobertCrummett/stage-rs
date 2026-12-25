# Writing a deck

A deck is a Rust program (AGENTS.md §15b). This is how to make one.

## The short version

```sh
# once, ever: build the engine and its command-line tool
cargo build --release

# then, per deck: one file, one command
stage build ~/talks/gmrc/talk.rs
```

(`stage` is `target/release/stage`. Put that directory on your `PATH`, or write
the path out; nothing below changes either way.)

That writes `talk.exe` beside `talk.rs` on Windows, `talk` on Unix, and prints
the path. `stage run talk.rs check` does the same and then runs it, which is the
one to reach for while writing:

```sh
stage run talk.rs check     # compile it and say what happened
stage run talk.rs           # present it
```

Once built, the deck is its own command and needs no `stage` at all:

```
talk.exe check          compile it, and say what happened
talk.exe render s 1920  one PNG per state
talk.exe pdf            export it
talk.exe inspect 4 grid where a tagged object actually ended up
talk.exe record f 30    every frame of the talk, camera and all
talk.exe package ~/gmrc assemble everything it needs to run elsewhere
talk.exe --at 7.2       present it, opening on slide 7 step 2
talk.exe                present it, in a window
```

There is no `Cargo.toml` in that. There does not need to be.

**Run `check` first.** The bare command opens a presentation window and blocks
until it is closed, which looks like nothing happening if you were watching the
terminal.

## Why the engine has manifests and your deck does not

Cargo exists to answer one question: given twenty-odd crates that depend on each
other, in what order does `rustc` have to be run, and with which `--extern`
flags? The engine is those twenty crates, so the engine has manifests.

A deck depends on exactly one thing — `stage` — and `rustc` can be told about
one thing on the command line:

```sh
rustc --edition 2024 -O \
    -L dependency=target/release/deps \
    --extern stage=target/release/deps/libstage-<hash>.rlib \
    --out-dir . talk.rs
```

That is the shape of it up to Rust 1.99. Since 1.100 cargo keeps each crate's
library in a directory of its own, `target/release/build/<crate>/<hash>/out`, and
the command needs a `-L dependency=` for every one of them. `stage build` prints
the whole command it runs, which is the one to copy.

`stage build` is that command with the paths looked up for you. Nothing else:
no manifest, no lock file, no dependency resolution, nothing cached. It takes
about a second for a whole deck.

The paths are why it exists. A target directory accumulates rlibs from previous
builds of the engine, and `--extern stage` with no path of its own refuses to
choose between them:

```
error[E0464]: multiple candidates for `rlib` dependency `stage` found
```

which is a failure to compile a deck that has nothing wrong with it, on a
machine where the engine has simply been built twice. `stage build` passes the
newest by path, so nothing has to be deleted.

It also notices when the engine's *sources* are newer than the library a deck
would be built against — the cause of otherwise baffling errors about API that
has since changed, and of a deck that compiles and quietly *is* the old engine.
Then it rebuilds the library first (`cargo build -p stage`, the one time this
tool runs cargo) and refuses to build the deck if that fails. Nothing is spent
on it otherwise: the check is a walk of the engine's sources, and a deck author
who is not changing the engine never sees cargo run.

`scripts/build-deck.sh` is a thin shell wrapper that builds the *tool* first,
for a checkout where there is no `stage` yet.

`--out-dir` rather than `-o` is deliberate, and worth copying if you write your
own command. On Windows `-o talk` writes a file called `talk` with **no
extension**, and Windows will not run it: `cmd` says it is not recognised as a
command and Explorer asks which program to open it with. Left to name the file
itself, `rustc` writes `talk.exe`.

The executable lands **beside the source file**, which is the directory
`deck_root!()` names and everything the deck reads resolves under (§28). Copy that
directory to the conference laptop and it runs: no toolchain, no source, no
Cargo.

## Building from an editor

`stage build <file>` is short, has no build hash in it and no temporary paths,
and is the same command on every machine — which is what makes it worth putting
in an editor's configuration.

Anything after the file goes to `rustc` untouched, which is how the flag below
gets there.

Compiler diagnostics reach your terminal uninterrupted: nothing is captured,
reformatted or summarised. That matters more than it sounds. §15b's whole
argument for a deck being Rust is that `rustc` reports a misspelled method at
the line you wrote it on, and anything that swallows or flashes past that output
has thrown away the reason for the choice.

### Neovim

```lua
vim.bo.makeprg = "stage build % --error-format=short"
vim.bo.errorformat = "%f:%l:%c: %tarning: %m,%f:%l:%c: %trror: %m,%f:%l:%c: %m"
```

Then `:make` fills the quickfix list and `:copen` shows it. `--error-format=short`
puts each diagnostic on one line —

```
talk.rs:8:76: error[E0599]: no method named `sixe` found for struct `Text`
```

— which is what the `errorformat` above matches. Drop it if you would rather
have rustc's full output with the source excerpt and the underline; the quickfix
entries still work and the message reads better.

Rebuild the engine yourself when you change it — `cargo build --release` — since
`:make` will not. `stage build` will say so if you forget.

### VS Code

A task, in `.vscode/tasks.json`:

```json
{
  "label": "build deck",
  "type": "shell",
  "command": "stage build ${file}",
  "problemMatcher": "$rustc",
  "group": { "kind": "build", "isDefault": true }
}
```

### Anywhere else

There is nothing to integrate. `stage build <file>` is a command that exits
non-zero on failure and prints rustc's diagnostics on standard error, which is
the whole contract.

## The smallest deck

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

`run()` reads the command line and does what is asked — open a window, write
PNGs, export a PDF, print diagnostics. One deck, one binary, several outputs,
and the same compilation behind all of them, so what is exported is what was
shown.

The page is white and the text black, as paper is, unless the deck says
otherwise. A dark deck says both:

```rust
Deck::new().fill(Color::BLACK).text_fill(Color::WHITE)
```

Saying only one of them is how a deck ends up white on white.

## A deck with more than one slide

Four shapes, in the order you will reach for them.

**One `.slide(...)` per slide, in order.** The settings come first and apply to
everything.

```rust
Deck::new()
    .title("A talk")
    .font("Arial")
    .text_size(pt(60.0))
    .assets(deck_root!())
    .slide(opening())
    .slide(results())
    .run()
```

**A slide is a value, so give it a name.** `content![...]` builds a body, and a
body is a value like any other — held in a variable, returned from a function,
collected from an iterator. This is what stops a deck being one enormous `main`.

```rust
fn opening() -> Content {
    content![
        heading("A talk"),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(text("What it is about.")),
        page_number(),
    ]
}
```

"Collected from an iterator" is literal — `Content` is `FromIterator`, so a row
per record needs no intermediate `Vec` and no `content![]` around it:

```rust
fn legend(units: &[(&str, Color)]) -> Content {
    units.iter().map(|(name, colour)| geo_entry(name, *colour)).collect()
}
```

It flattens, so a helper returning several items nests no deeper than writing
them out would have.

**A run of near-identical slides is one slide with steps.** `tag(name, ...)`
names an object; a step says what is different about it. `show` reveals, `dim`
fades, `look_at` flies the camera to it — and the deck never writes a camera
transform, because the object's own bounds are enough.

```rust
fn evidence() -> Slide {
    slide(content![
        heading("Steps"),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(tag("claim", text("A claim."))),
        place(Top + Left).at(inches(1.0), inches(4.0)).body(tag("proof", text("The evidence."))),
    ])
    .step(look_at("claim"))
    .step(show("proof").dim("claim", 0.4))
    .step(whole_slide().dim("claim", 1.0))
    .into()
}
```

An object a later step `show`s starts hidden; nothing has to say so. Note
`slide(...)` rather than a bare `content![...]` — `.step` hangs off a slide.

**A section is `slides![...]`.** A function that returns several of them wants
the sequence macro, not a `vec![]`: `slide(..)`, a bare `content![..]` and a
builder carrying steps are three different types that all become a `Slide`, and
`slides!` converts each one so you do not write `.into()` on every element.

```rust
fn the_survey() -> Vec<Slide> {
    slides![
        content![heading("Potassium"), map("potassium.png"), page_number()],
        slide(content![heading("Ratios"), map("ratio.png")]).step(look_at("map")),
    ]
}
```

`heading`, `page_number` and `map` are the deck's own — three helpers of the
kind the next section is about, not engine calls. `map` is whatever that deck
wanted a figure to look like:

```rust
fn map(file: &str) -> Content {
    place(Horizon + Center).body(tag("map", image(file).width(inches(9.0))))
}
```

**Slides from a loop.** `.slides(...)` takes anything that yields slides, so a
directory of figures or a column of a data file becomes a run of slides without
the engine growing a feature for it. This is the reason a deck is a program.

```rust
.slides(survey.sites().map(|site| site_slide(site)))
```

### Two rules that keep helpers short

**`.body(...)` goes last.** It finishes a builder and gives you `Content`, so
there is nothing to convert afterwards and nothing more to configure. Anything
conditional comes before it:

```rust
let mut card = boxed().width(inches(4.0));
if warning { card = card.stroke(RED, pt(4.0)); }
place(Top + Left).at(inches(1.0), inches(2.0)).body(card.body("Mind the gap"))
```

**Take `impl IntoContent`, not `Content`.** A helper typed that way accepts a
`text(..)`, a `boxed(..)`, a string or content, so callers hand it whatever they
have:

```rust
fn caption(words: impl IntoContent) -> Content {
    place(Bottom + Center).at(inches(0.0), inches(-0.6)).body(words)
}

caption("Survey area")                       // a string
caption(text("Survey area").bold())          // a run
caption(content![text("K"), text(" / eTh")]) // content
```

One catch: `+` joins `Content`, so a parameter still generic cannot be added to
anything. A helper that composes with `+` converts once at the top, which is the
same shape as `fn f(s: impl Into<String>) { let s = s.into(); }`:

```rust
fn figure(caption: impl IntoContent, path: &str) -> Content {
    let caption = caption.into_content();
    caption + parbreak() + image(path)
}
```

Closures cannot take `impl Trait` at all — that is Rust, not this API — so a
closure parameter stays `Content`.

### Two more worth keeping

Both are one-liners, both live in the deck, and both are worth copying. The
reference decks this project was built against had them under "the deck's own
vocabulary"; those decks have been removed (ADR-0017), and `examples/stress`
and the numbered examples keep the same two helpers.

**Name figures, not paths.** Every figure lives under `Figures/`, and writing
that forty-four times is forty-four chances to write it differently:

```rust
fn fig(name: &str) -> Figure {
    image(format!("Figures/{name}"))
}

fig("Potassium.png").width(inches(11.6))
```

Note the return type: `Figure`, not `Content`, so the caller can still say
`.width(..)`. Every builder type is in the prelude for exactly this.

This stays in the deck rather than becoming an engine setting. `assets(deck_root!())`
already answers where a deck's files are (§28), and a second root would make
every `image("x.png")` ambiguous about which one it resolved against — a
question a reader should not have to ask. Splitting `Figures/` into `maps/` and
`plots/` next year is an edit to this one line.

**Name your house style.** Which corner a deck measures from is a preference,
and the engine has no opinion about it (§14):

```rust
fn at(x: f64, y: f64) -> Placed {
    place(Top + Left).at(inches(x), inches(y))
}

at(1.0, 2.6).body(text("A claim."))
```

`place(Top + Left).at(inches(1.0), inches(2.6))` was, by some way, the commonest
placement in the retired radiometric reference deck (ADR-0017), and this says
the same thing four times shorter. The same three lines give whatever else a
deck leans on — a `centred(y)` for `place(Top + Center).dy(inches(y))`, which
was the next most common there.

### The helpers are yours

There is no `SlideTitle` and no `PageNumber` in the engine (§14). `counter("page")`
is the only piece it supplies, because a slide cannot know its own number before
the deck is laid out; everything around it is four lines you write once.

```rust
fn heading(title: &str) -> Content {
    place(Top + Left).at(inches(1.0), inches(0.8)).body(text(title).size(pt(76.0)))
}

fn page_number() -> Content {
    place(Bottom + Right).at(inches(-0.6), inches(-0.5)).body(counter("page")).size(pt(32.0))
}
```

#### Mark them `#[track_caller]` if you want to find them again

`place` and `tag` remember which line of your deck wrote them, and `B` shows
that line beside the object on screen (`ratio  talk.rs:99`). A helper is an
ordinary function, so by default every call reports the line *inside the
helper* — right for "which helper made this", wrong for "which of the six calls
did".

One attribute fixes it:

```rust
#[track_caller]
fn heading(title: &str) -> Content {
    place(Top + Left).at(inches(1.0), inches(0.8)).body(text(title).size(pt(76.0)))
}
```

Now each call reports its own line. Nothing else changes, and the attribute
costs nothing at run time.

`examples/playground.rs` does this, and the difference is worth seeing:

```text
$ playground names          # without it
slide 4  first   playground.rs:136
slide 4  second  playground.rs:136
slide 4  third   playground.rs:136

$ playground names          # with it
slide 4  first   playground.rs:162
slide 4  second  playground.rs:163
slide 4  third   playground.rs:164
```

The first is true and useless: the number you want to change is on the *call*,
and there are three calls.

### Placing things

`place` takes an anchor — `Top`, `Horizon`, `Bottom` crossed with `Left`,
`Center`, `Right` — and `.at(x, y)` offsets from it, or `.dx`/`.dy` for one
axis. An offset is measured *inward*, so `Bottom + Right` at `(-0.6, -0.5)` is
six tenths of an inch in from the right edge and half an inch up from the
bottom.

An anchor with no offset sits exactly on the page edge, margins being zero:
`place(Bottom + Center).body(text("World"))` puts the baseline on the bottom of
the page rather than near it. Add `.dy(inches(-1.0))`.

If that is hard to picture, stop picturing it. Press `B` while presenting, or
run

```sh
talk render slide 1600 --bounds
```

and every named object comes back with its box, the **anchor** its offset was
measured from marked with a cross, and a thin arrow along each axis saying how
far — labelled with the number you wrote. Which is generally enough to see why
a figure is a quarter-inch out without changing anything and rebuilding.

Move the pointer over one of them and you get the line back:

```text
place(Top + Right).at(inches(-0.90), inches(2.00))
```

Which is the placement itself, not a description of it. Press **`y`** and it is
on the clipboard, so you can paste it rather than retype it — and after a
right-drag with nothing under the pointer, `y` gives you the measurement as
`.at(inches(2.00), inches(-4.00))`, ready to go straight into a `place`.

What comes back distinguishes the size you *wrote* from the size the thing came
out: `.width(inches(6.20))` is a number you can change, `(6.20 x 4.10 in)` in
brackets is a measurement. For anything that fits its contents there is no width
in the source at all, and the measurement is the only size there is.

None of this needs the thing to be tagged. `B` outlines what you *named*, but
whatever you point at gets its box, its offsets and its line whether the deck
named it or not — a heading you never tagged shows up as `lib.rs:47`.

Better still: **drag the object itself**. Ctrl-`E`, take hold of it, put it
where you want it, and read off what to change. That has a section of its own:
[Arranging a slide by hand](#arranging-a-slide-by-hand).

For the number you *want* rather than the one you wrote, **right-drag** across
the slide while presenting. You get the same arrows, in white, and both ends
snap to whatever is near — the page's edges, a named object's edges and centre
lines, the anchor a placement measured from. It tells you which, so the number
is quotable: `dx +2.00 in   figure right -> panel left` is a line you can go and
type. Zooming in makes the snap finer rather than stickier, so it stays useful
at the precision you need it at. Click anywhere to dismiss it.

### At the keyboard

Right, Space, Enter and Page Down go forward one state; Left, Backspace and
Page Up go back. Down and Up jump a whole slide, Home and End go to the ends.
`g`, a number and Enter go to the slide with that number on it. If the deck
prints `counter("page")` that is a page, so every step counts, as in the PDF.
Otherwise it is the slide's place in the deck, and `g12.3` is its third step.
Ctrl-`O` comes back to where you were. Escape gives up on the number.
`F` is fullscreen, Escape (or `0`) puts the camera back on the whole slide, Tab
moves to the next tagged object, and Ctrl-Q quits. `S` is the spotlight, which
has a section of its own below.

`B` outlines every object the slide `tag`s, with its name above it — including
the ones a step has not revealed yet, marked `(hidden)` and drawn dimmer. That
is the answer to "why does my step reveal nothing?", which is usually that the
object is somewhere other than where you thought. It follows the camera, because
an outline belongs to the thing it is around.

`D` shows the developer overlay, in the top-left corner: which slide and step
you are on, where the camera is, the frame rate and the worst frame in the last
two seconds, and what the figures are costing — how many are held, how many
megabytes, how many have been cut down to thumbnails to stay inside the budget,
and how far past its stored resolution the sharpest one has been taken. It reads
and never writes, so turning it on and off leaves the talk exactly as it was.

### At the mouse

The wheel zooms towards the pointer and drag pans. The wheel is eased over a
tenth of a second, so a run of notches reads as one movement rather than a
staircase; a drag is not, because the content has to stay under your hand.
Escape returns to the whole slide. A touchpad's pinch is the wheel, on Windows
as on a Mac: over a plot it zooms the plot. Control held on the keyboard makes
either one the slide's.

Over plots joined to each other the pointer is a crosshair and the others
draw its twins; **hold Alt** (Option on a Mac) to point with the one cross
alone (see [A map with axes](#a-map-with-axes)).

**The view stays where you put it.** A slide dragged aside or zoomed into stays
that way through the next step and onto the next slide, and back again, until
Escape — the only thing that puts it back. A step that frames something
(`look_at`) still takes the camera there, and a framing a step made stays with
its slide rather than following you onto the next. `zk` frames every slide
whole instead, for the rest of the talk or until pressed again;
`Deck::reset_view()` makes that the deck's way, and `--view keep` or
`--view reset` overrules the deck when it opens. What you zoom *inside* a plot
stays with its slide, and comes back with it, until Escape (see
[Looking into one](#looking-into-one)).

### Arranging a slide by hand

Getting a figure into the right place by changing a number, saving and looking
is a loop, and it is the loop this is for getting out of.

Press **ctrl-`E`**. A frame comes up round the window, and a short list in the
corner that begins `ARRANGING`. From then on:

| | |
|---|---|
| drag a thing | moves it, snapping to the page's edges and centre lines, to anything you `tag`ged, and to the grid if shift-`B` is showing its lines |
| drag the background | pans, as always — and the **middle button** pans from anywhere, for a slide that is all figure |
| click | chooses the thing under the pointer |
| click again in the same place | chooses the one *beneath* it |
| arrows | nudge what is chosen by 0.05 in; with shift, 0.01 |
| Escape | lets go of what is chosen |
| `u` or ctrl-`Z` | takes back the last move |
| shift-`U` | puts everything back where the deck has it |
| shift-`Y` | copies every change |
| ctrl-`E` | stops |

**Nothing is written to your deck.** What you get is the list:

```text
ARRANGING   2 moved   ctrl-e leaves
u undoes, shift-u puts all back, shift-y copies

talk.rs:99   figure
  place(Top + Left).at(inches(4.40), inches(2.60))
  was .at(inches(4.00), inches(2.80))   dx +0.40  dy -0.20

talk.rs:142
  place(Bottom + Right).at(inches(-0.50), inches(-0.90))
  was .at(inches(-0.50), inches(-0.40))   dy -0.50
```

Each entry is a place, what that `place(..)` should now say, what it said, and
how far that is. The same thing goes to the terminal as you let go of each
one, with the place written as `path:line:column` — which most editors'
terminals make a link you can click.

**Under `stage watch` this is the whole loop.** Move three things. Change one
line and save. The window comes back still being arranged, with the other two
things still where you dragged them and still on the list; the one you wrote
has gone from it, because the deck now says it. A typo in what you wrote shows
as that thing landing somewhere you did not drag it to.

**When things are on top of each other**, the first click takes what is drawn
on top, because that is what you are looking at. If you wanted the panel under
the caption, click again without moving: the list says `2 of 3 here`, and the
thing's own label does too. Once the one you want is chosen, a drag from
anywhere on it moves *it*, whatever is drawn over it where your hand came down.
Something a step has not revealed yet cannot be picked up — step forward to it
first.

Before you press the button, the thing a press would take is outlined, with
the line that wrote it. So you can see which you are about to get.

**Two things the list will warn you about.**

```text
  ! that line places 12 things across the deck: a change there moves them all by dy -0.50
```

means the line is in a helper, or a loop — a page number, most often. There is
no number on that line that belongs to this one thing; changing it moves every
one of them, by that much. (If the line shown is *inside* your helper and you
wanted the call site, mark the helper `#[track_caller]`: see
[The helpers are yours](#the-helpers-are-yours).)

```text
  ! it now runs past the page's right edge, where a rebuild may set it differently
```

means you have dragged something up against the edge. A placement is laid out
in the room between where it starts and the far edge of the page, so text moved
there has less room when the deck is rebuilt than it had in the window, and may
wrap.

**It cannot be turned on by accident in front of a room.** `--present` takes
the key away with every other authoring key; without `--present` it still needs
control held; and while it is on, the frame is there on every side. Leaving it
keeps what you moved, so you can look at the slide clean — and says how many
things are still out of place. Shift-`U` puts them back.

### Pointing at something

Zoom into a figure and the room knows which figure. The next thing you say is
"and you can see *here* that…", and a hand waved at a projection screen does
not say where *here* is.

Press **`S`**. The screen goes into shadow and a circle around the pointer is
left as it was; move the mouse and the light goes with it. The view does not
move — this is a layer over the zoom you found, not another kind of zoom — and
while the light is on the **wheel sizes it** instead, so the one gesture a hand
makes by accident cannot knock the view out from under what you are pointing
at.

| | |
|---|---|
| `S` | the light on, and again off |
| wheel | bigger and smaller, while it is on |
| ctrl-wheel | still the slide's zoom |
| drag | still pans, and the light goes with your hand |
| Escape | puts the light out; again, puts the view back |
| joined plots | no crosses: the light hides the pointer, and the crosses that twin it on the other plots go too, until it is out |

It is the same size on screen however far in you are, it stays on when you
change slide, and it is there under `--present`: unlike `B` and `D`, this one
is for the room. Its edge has a thin pale rim so that you can see where it is
over an empty part of a black slide, where shadow and page are the same colour.

It is drawn for a hand, so `render`, `record` and `pdf` do not have it.

**A pointer the room can see.** The pointer over a slide is the system's
arrow, as small and as white as the machine makes it, and on a projected white
page that is hard to find. `Deck::pointer(look)` brings the deck's own: the
regular arrow drawn from `look` at the screen's scale, the same on Windows and
on a Mac whatever the machine's settings.

```rust
Deck::new()
    .pointer(PointerLook { core_rgba: [255, 0, 191, 255], outline_rgba: [0, 0, 0, 255], ..PointerLook::default() })
```

A `PointerLook` is the colour inside (`core_rgba`), the outline's colour
(`outline_rgba`) and width (`outline`, in logical pixels, 1 by default), and a
`scale`: 1 is the system's regular pointer at 100 %, twelve pixels by
nineteen, and `scale: 1.5` is half as big again, outline and all.
`PointerLook::default()` is the system's standard arrow, white outlined in
black. It is the pointer everywhere over the slide except where the pointer is
something else: over joined plots it is still the crosshair (the system's, or
the deck's own with `Deck::crosshair` -- give both for a pink pair), and with
the light on there is none. The title bar and the window's edges keep the
system's pointers. A deck that does not ask has the system's pointer, as the
machine's settings make it.

**Zoom is not magnification.** Text is re-set, paths are re-drawn, and a
photograph is re-read from its file for the part you are looking at — so a
16-megapixel figure placed on a slide has 16 megapixels to give when you go
into it, not the four thousand pixels it is stored at. It arrives a moment
after you stop moving, with the coarse image showing until it does, and the
memory goes back when you pull out. Put the largest figures you have in a deck;
nothing about the size of a file reaches the frame rate.

## What goes on a slide

Everything below is a value. It can be held in a variable, returned from a
function, collected from an iterator, and added together with `+`. That is the
whole of the composition rule, and it is why a deck can have helpers of its own
without the engine knowing anything about them.

`ACCENT` and `RED` below are the *deck's* constants, not the engine's — the
engine names no colour except the handful on `Color` itself. Declare them once
at the top of the file, either way round:

```rust
const ACCENT: Color = hex("#8FC5FB");
const RED: Color = Color::rgb(220, 53, 69);
```

`hex` is in the prelude and is `const`; so is `Color::rgb`, which takes bytes.
`Color::new` takes floats and is not `const`, which is the one that catches
people. `Color::BLACK`, `WHITE`, `RED`, `GREEN` and `BLUE` exist for the cases
where a name is not worth inventing.

**Text, and formatting inside it.**

```rust
text("The ").size(pt(44.0))
    + text("anomaly").bold()
    + text(" resolved at 2.31 ppm").fill(ACCENT)
```

`.bold()`, `.italic()`, `.oblique()`, `.underline()`, `.size()`, `.fill()`,
`.font()`, and `linebreak()`, `parbreak()`, `h(..)` and `v(..)` for the spacing.

**The same settings apply to a whole block**, said either before it or after it.
After it is usually shorter, because there is nothing to wrap:

```rust
list(["one", "two", "three"]).leading(em(0.4)).spacing(em(0.7))

place(Bottom + Right).body(counter("page") + text(" / ") + counter("total")).size(pt(28.0))

content![heading("Results"), body, page_number()].font("Times New Roman")
```

The last of those sets the font for a whole slide. `styled().size(..).body(..)`
says the same thing the other way round, and is what you want when the style is
a preamble to a long block — a paragraph's leading, say, which the reader should
meet before the paragraph rather than after it.

Two things to know. A style stated *inside* wins, so a coloured run inside a
block set to grey stays coloured; and these set the style of the **text**, so an
object's own properties — a box's fill, a figure's width — stay on that object's
builder, before its body. `boxed().fill(Color::BLACK).body("hi")` is a black box;
`boxed().body("hi").fill(Color::WHITE)` is white words with no box behind them.

A `+` chain needs brackets before a style, because a method binds tighter than
`+`: write `(a + b).size(pt(28.0))`, or hang the style off the `place` that
holds the chain, as above.

**Figures, raster or vector.** The same call for both; the file decides.

```rust
image("Figures/grid.png").width(inches(6.5))
image("Figures/PieChart1.svg").width(inches(3.0))
```

Give one dimension and the other follows the aspect ratio. Give neither and the
figure takes its own size — a 3104-pixel histogram exported at 600 dpi comes out
five inches across, because `pHYs` and JFIF density are read.

**Mathematics**, in the notation you already write:

```rust
math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2 + lambda")
display_math("integral_0^oo e^(-x^2) upright(d) x = sqrt(pi) / 2")
```

Not a string that becomes a picture: it becomes a tree of mathematical objects,
so it can be tagged, zoomed into, and exported as selectable text. The table at
the top of `crates/math/src/parse.rs` lists every *head* the notation knows —
accents, braces, alphabets, spaces, `limits`, `dif` — and the individual symbol
names it draws on are a vocabulary of 5,653. A name that is in neither is an
error with an offset and a suggestion, never a silently-wrong glyph.

**`math` and `display_math` set the same notation differently**, and the
difference people notice first is where a sum's bounds go:

| written | `math(..)` | `display_math(..)` |
|---|---|---|
| `sum_(i=1)^n x_i` | bounds *beside* the sigma | bounds *above and below* it |
| `a/b` | a tight fraction | an airy one |
| where it sits | inside a line of prose | on a line of its own |

That is TeX's rule and not a limitation: a stacked pair inside a paragraph would
push the lines around it apart, which is why inline mathematics does not do it.
So an equation on its own line wants `display_math`, and if a sigma's limits are
beside it when you expected them above, that is the call to change.

An integral is the standing exception — `integral_0^1` keeps its limits beside
even in display, because a stacked pair reads badly on a tall slanted sign — and
`limits(base, under, over)` states the geometry outright when you want it
regardless.

Words in quotation marks, `x = 2.31 " ppm"`, are set in the font of the text
around the equation. Three more are for tables of equations: `display(a/b)` sets
a fraction at full size inside a `mat` cell, `1 slash 6` is a slash rather than a
fraction, and a backslash makes the next character only itself, so
`lr(\(, size: 240%)` is one tall bracket.

`examples/07-maths.rs` shows both side by side, and is short enough to read in
one sitting.

**Links**, around anything:

```rust
link("https://doi.org/10.1190/1.1440465", text("Backus & Gilbert, 1968"))
link("https://example.org/data", image("Figures/map.png").width(inches(5.0)))
```

`link` leads out of the deck. `link_to` leads within it, to the first slide
carrying a name you gave something with `tag` -- a citation to its entry in the
references at the end:

```rust
link_to("backus-gilbert-1968", text("Backus & Gilbert, 1968"))   // on the slide that cites it
tag("backus-gilbert-1968", text("Backus, G., and F. Gilbert, 1968, ..."))   // in the references
```

Clicking one goes to that slide's first step, and **ctrl-`O`** comes back to
the slide and step you clicked it on. An exported PDF carries it as a jump to
that page. `check` reports a `link_to` whose name nothing in the deck carries.

**Lists**, boxes, rotation and transparency:

```rust
list(["Sizes", "Densities", "Fourier transforms"])
enumerate(["First", "Second"])
boxed().stroke(RED, pt(4.0)).inset(inches(0.25)).radius(pt(8.0)).body(text("Warning"))
rotate(270.0, text("Depth (m)"))
opacity(0.35, image("Figures/context.png").width(inches(4.0)))
```

**Plots**, drawn as curves rather than rasterised, so they export as vectors
and can be looked into:

```rust
plot()
    .size(inches(7.0), inches(4.0))
    .x_label("iteration")
    .y_label("misfit")
    .series(curve("data", &misfit))
```

There is a section on them below.

**A name**, so a step or the camera can address it (§17):

```rust
tag("anomaly", image("Figures/grid.png").width(inches(6.5)))
```

**A live region**, for a number an external program sends during the talk:

```rust
live("reading", text("-.-- ppm"))
```

A plot in a live region takes the points into its first series, or into the one
marked `.live()`, so that a moving line can be drawn over the rest.

The program can also be told where you are pointing, and answer. It has to be
asked for, on the figure and on the program:

```rust
plot().image_on("Figures/map.png", extent(0.0, 0.0, 6.0, 3.0), "ground")
Program::new("python").arg("explore.py").follows_pointer()
```

(On a Mac the command is `python3`; there is no `python`.)

It is then sent the place on `ground`, in the map's own units, whenever that
changes. `.grabs("ground")` gives it the drags and clicks that begin there, and
`.wheels("ground")` the shift-wheel. If the program draws its own mark for the
pointer, `.pointer_drawn()` on the plot hides the ordinary one.

`crates/deck/src/build.rs` is the whole API, one documented builder after
another, and is the place to look when this list runs out.

## Plots

A plot is axes and series, and every part of it is drawn rather than pasted in:
a curve is a path, a tick is glyphs. `examples/09-plots.rs` is the short version
of this section and `examples/19-plot-styles.rs` is the long one.

```rust
plot()
    .size(inches(9.6), inches(5.2))
    .x_label("offset (km)")
    .y_label("amplitude")
    .x_range(0.0, 6.0)
    .y_range(0.0, 1.0)
    .grid()
    .legend()
    .series(curve(math("e^(-x/tau)"), &modelled).colour(COOL).width(pt(3.0)))
    .series(scatter("observed", &observed).colour(ACCENT))
    .guide(yline(0.37).dashed().label(math("1/e")))
```

**State the ranges** of a plot whose data will change. An axis that follows the
data makes a converging solver look like it is standing still.

**Every label is content.** A title, an axis label, a curve's name, a note, a
tick you placed — each takes anything a slide can hold, so a curve is keyed by
its equation with the same `math(..)` that writes one anywhere else. There is no
second notation inside a string: `"$1/e$"` is drawn as a dollar sign, a
fraction bar and another dollar sign. A plot's lettering is two fifths the size
of the prose around it, which makes an exponent very small; a plot keyed by
equations usually wants `.text_size(em(0.5))`.

**The key is asked for.** A plot has none until `.legend()`, or
`.legend_at(Bottom + Left)`, or `.legend_outside()` to put it beside the data
rather than over it. Each entry is drawn by the series it names: a length of
line for a curve, a marker and no line for a scatter.

### Looking into one

While a plot is on screen, **the wheel over it narrows its ranges** about the
value under the pointer, and **a drag slides them**. The plot does not get
bigger. It is drawn again over what it is now showing, so its ticks are round
values at a finer step, its axes are still on the edges of its frame, its line
is as thick as it was and its key is where it was.

A marker stays as big, too, which is right for a curve's points and wrong for a
map of stations: looked into, the ground between them opens up and the dots are
specks. Such a scatter can ask to grow:

```rust
scatter("stations", &stations).marker_size(pt(1.6)).marker_grows(0.5)
```

Its dots are drawn at their size times the plot's magnification to that power —
a half doubles them at four times — and never smaller than the size given.

Over the numbers along the bottom the wheel stretches that axis alone; over the
numbers up the side, the other. **Escape** puts the plot back, and
**ctrl**-wheel is still the slide — which makes a plot bigger the way it makes
anything bigger.

A step says the same thing reproducibly, in the plot's own units:

```rust
slide(content![plot().name("decay").series(curve("modelled", &modelled))])
    .step(zoom_plot("decay", (1.8, 3.0), (0.25, 0.5)).label("the knee"))
    .step(zoom_plot_y("decay", 0.0, 1.0))
    .step(whole_plot("decay"))
```

`zoom_plot_x` and `zoom_plot_y` move one axis and leave the other however it is.
A step that names a plot overrules a hand; a step about something else leaves a
plot you have zoomed alone, so advancing to reveal a note does not put the curve
back under it. **And leaving the slide leaves it too:** go on, come back, and
each plot is as your hand left it, until Escape over it (or away from every
plot) puts it back -- which is the only thing that does. Coming back onto a
step that names the plot is that step's view, as stepping onto it is. Plots
joined by `.link` keep one view between them on every slide they are on (see
[A map with axes](#a-map-with-axes)). A rebuild under `stage watch` keeps the
plots on the slide it reopens on, and forgets the rest.

The name is the plot's own — `.name("decay")`, which also makes it something
`look_at` can frame and `hide` can hide — or a `tag` put round it.

`.fixed()` keeps hands off a plot whose framing is the point.

### What a series, an axis and a plot can be told

```rust
// How a series is drawn.
curve("fit", &fit).colour(COOL).width(pt(2.5)).dashed()        // or .dotted()
scatter("measured", &readings).marker(Marker::Diamond).marker_size(pt(9.0))
curve("mean", &mean).band(&sigma)                               // a shaded band either side
scatter("measured", &readings).error(&errors)                   // a whisker at each point
line(&profile).fill_to(0.0)                                     // filled down to a level

// How an axis is scaled and marked.
plot().x_log().y_log().minor_grid()
plot().x_tick_every(0.5).minor_ticks(4).y_decimals(2).y_unit("%")
plot().x_ticks_at([(0.0, math("0")), (PI, math("pi")), (2.0 * PI, math("2 pi"))])
plot().y_range(10.0, 0.0)                                       // reversed: a depth axis
plot().pad(0.05)                                                // room round fitted data

// How the plot is ruled and lettered.
plot().title("Convergence").framed().ticks_inward().text_size(em(0.5))
plot().hide_x_axis().hide_y_axis()                              // a sparkline

// Reference lines and spans, behind the data.
plot().guide(yline(6.0).dashed().label("design depth")).guide(xspan(3.0, 6.0))

// A note, on a chosen side of its point.
plot().note_on(Top + Right, [2.4, 0.37], math("x = tau"))
```

The markers are `Dot`, `Ring`, `Square`, `Diamond`, `Triangle`, `Cross` and
`Plus`. A series can have a line *and* markers *and* a band; `scatter` is a
series with a marker and no line, and `line` is a `curve` with no name.

What a plot will not do is arithmetic on your data: binning, fitting, smoothing.
Those are a few lines of Rust in the deck, where their decisions are yours to
see and change.

### A map with axes

A figure can be drawn *under* a plot's data, over the ground it covers:

```rust
plot()
    .size(inches(11.7), inches(1.25))
    .size_is_area()
    .ticks(6, 2)
    .image("map.png", extent(456.6, 4459.062, 486.6, 4462.262))
```

`extent` takes west, south, east, north, as `.plane` does. Look into the plot
and the map goes with it, while the ticks are chosen again for what is showing:
zoomed in, `465` and `470` become `465.5` and `466`, so the numbers along the
edges stay true however far in anybody goes. A picture of a map with its axes
printed on cannot do that. Its numbers stay where they were printed and stop
meaning anything at the first turn of the wheel.

With no range stated, the plot covers the figure edge to edge. The figure is
cut to the plotting area and sharpened like any other as the plot is zoomed.

These make maps like this behave as a set:

- **`.link("ground")`** looks into every plot given the same link together. A
  wheel, a drag, Escape or a step on any one of them, and the others show the
  same ranges, like windows on one plane. Three maps of one ground stacked to
  be compared are the case it is for. **Across slides too:** a plot given the
  same link on another slide opens where your hand left the group, in its own
  units and at its own size, so two slides comparing the same ground at two
  station densities can be flicked between at one zoom; zoom again there, and
  coming back shows that. Escape over any of them, on any slide, puts the
  whole group back everywhere. Only the same name joins: `"compare"` and
  `"real-compare"` are two groups. A step that zooms one is still that step's,
  and does not travel.
- **`.size_is_area()`** makes the size the plotting area's, with the numbers
  outside it. By default the area is what the margins leave, and the margin
  for the numbers up the side widens when `4460` becomes `4460.5`. Plots
  stacked in a column, or laid exactly over the rest of a figure, want the
  area where they were put.
- **`.rule_ink(colour)`** rules the frame and the ticks in a colour of their
  own, and leaves the numbers in `.ink`'s. A grey frame round white numbers is
  a common look for a map, and one colour for both cannot give it.
- **`.hide_x_numbers()`** ticks an axis without numbering it, for every map in
  a column but the bottom one, whose numbers would otherwise be written over
  the map below. `.hide_y_numbers()` is the same up the side.
- **`.keep_aspect()`** keeps a map in shape when it is zoomed. By default a
  wheel over a plot's numbers zooms that axis alone, which a curve wants and a
  map does not: in a tight column a quick wheel drifts onto the numbers, or
  the gap where a hidden axis's numbers would be, and the map is stretched out
  of its frame. With it, every zoom moves both axes together, wherever the hand
  is.
- **`.locates("closeup")`** boxes, on this plot, what the plot named
  `closeup` on the same slide is showing. A whole survey beside a close-up of
  part of it: drag on the survey and the box goes with the hand, and the
  close-up with the box; a drag that takes hold outside the box brings it to
  the hand first. The wheel over the survey makes the box larger or smaller,
  Escape sends the close-up home, and looking into the close-up itself moves
  the box. The survey is never looked into, and its units must be the
  close-up's. The box is in the PDF too, where the deck put the close-up.
- **`.locates_mapped("closeup", [[a, b], [c, d]], [tx, ty])`** is `.locates`
  for a close-up drawn in other coordinates: a point `(x, y)` of the close-up
  is at `(a x + b y + tx, c x + d y + ty)` on this plot, in each plot's own
  units. A survey's lines run straight across a close-up drawn along and
  across them, and at an angle on a map in eastings and northings; with
  the close-up's x along lines at azimuth `A` and its y across them, both in
  km from `(e0, n0)`, the matrix is `[[sin A, cos A], [cos A, -sin A]]` and
  the offset `[e0, n0]`. The box is the close-up's view carried through the
  map, a turned rectangle; a drag moves the close-up by the hand's movement
  carried back through the matrix, a drag that takes hold outside the turned
  box (its empty corners included) brings it to the hand, and the wheel,
  Escape and crosses behave as under `.locates`, the crosses carried through
  the map. A matrix that cannot be undone (determinant zero) is an error at
  build, and the plot is drawn without a box. `.locates(name)` is this with
  the identity.
- **A crosshair across joined plots.** Over the plotting area of a plot
  looked into with others (`.link`), or of a survey and its close-up
  (`.locates`), the pointer becomes the system's crosshair and each of the
  others draws its twin at the same values: the same figure, the same size on
  that screen, in the same colours -- on Windows read from the pointer itself,
  so a pointer colour chosen in Settings is the cross's colour too. A
  close-up looking elsewhere draws none, and a cross near a plot's edge is cut
  off there. It is drawn over the slide on screen, as the light is, so it is
  the pointer's size at any zoom and is not in the PDF. Nothing to ask for:
  joining the plots is the request.

  **`Deck::crosshair(look)`** brings the deck's own crosshair instead: the
  pointer over joined plots is painted from `look` and its twins are drawn
  from it, the same picture on Windows and on a Mac, whatever pointer the
  machine has. It is the way to be sure of the cross on a laptop first seen at
  the talk. A `CrosshairLook` is in logical pixels: `reach` (centre to tip),
  `core` and `outline` (widths) and their two colours;
  `CrosshairLook::default()` is Windows' standard size.

  ```rust
  Deck::new()
      .crosshair(CrosshairLook { core_rgba: [255, 0, 191, 255], outline_rgba: [0, 0, 0, 255], ..CrosshairLook::default() })
  ```

  **Hold Alt** (Option on a Mac) for one cross instead of several: the twins
  go and the pointer stays, still the system's crosshair over the plot, so
  the room sees exactly the place you mean. Let go and they are back where the
  pointer now is, without moving it. The mouse is unchanged while it is
  held: the wheel zooms, a drag pans, a click clicks. The keys are not: a key
  pressed with Alt down is that key with Alt, which here is nothing (the
  arrows nudge while arranging), so let go before stepping on. A presenter's
  remote sends page keys and cannot hold Alt; this one is for the hand on the
  keyboard.
  With the light on (`S`) there are no twins at all: the light hides the
  pointer, and its twins go with it.
- **`.scale_bar(1000.0)`** draws a scale bar in a map's lower left corner
  (`.scale_bar_right()` puts it in the lower right, for a map whose lower left
  holds something else),
  given how many metres one unit of the horizontal axis is (here, a map in
  kilometres). The bar is a round length about a fifth of the width showing,
  chosen and labelled again for every view, so a close-up with its numbers
  hidden still says how big things are, however far it is zoomed.
- **`line(&segments).gaps()`** draws many short lines as one series, each
  ended by a point that is not a number, as a plotting script draws a set of
  segments: every planned station joined to where it was delivered. A line
  always breaks at a NaN; `.gaps()` says the breaks are meant, so the build
  does not report them as a solver that diverged.

Bold numbers come from the style around the plot, as everything else in it
does: `styled().bold().body(plot())`.

## Two maps that zoom together

A **pane** is a window with a view of its own. Zooming inside one changes that
part of the screen and leaves the rest of the slide alone:

```rust
pane("west").width(inches(6.9)).height(inches(3.6)).body(
    image("magnetics.png").width(inches(6.6)),
)
```

That alone is useful — a window onto a figure too big to show whole. The rest is
what makes two of them move together. Tell each figure what ground it covers:

```rust
image("magnetics.png")
    .width(inches(6.6))
    .plane("survey", extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0))
```

`extent` takes west, south, east, north — the order `gdalinfo` prints them, so
the four numbers can be copied across without being shuffled. For an axis that
runs the other way (a depth section, a time axis) use `Extent::corners`, which
states which edge is which and assumes nothing.

Two panes whose figures name the same plane now track each other: turn the wheel
over either one and both show the same place at the same scale. **Ctrl**-wheel
zooms the slide instead, wherever the pointer is — which is the way back out
when the panes fill the screen.

Make the pane **bigger than the figure** and you have a split view rather than
two picture frames: each window is a whole half of the screen, and zooming fills
it with data instead of stopping at the edge of an image. Draw any mount or
background *behind* the pane rather than inside it, or it will zoom along with
the data.

A step can drive both windows at once:

```rust
.step(look_on("survey", (515_100.0, 4_310_800.0), 1_500.0).label("the anomaly"))
```

That is "both windows, on the anomaly, showing fifteen hundred metres". The last
argument is an amount of **ground**, not a zoom factor — a factor would mean
something different in each pane, since the figures are drawn at different
sizes. `None` moves the windows and leaves the magnification alone, and
`whole_slide()` puts them back.

A step's moves take under half a second, which suits a glance. A long zoom
reads better slower, and a step can say how long its moves take, there and
back, in seconds: `.taking(0.8)`. The windows, the camera and any plot the step
moves all take that long; fades keep their own pace.

Three things worth knowing:

- **The figures need not match.** Not in pixel size, not in size on the page,
  not even in the region they cover. They need only overlap. What has to agree
  is the ground they *say* they cover.
- **The extent is a calibration, not a fence.** Zoom past the corner of a figure
  and it keeps working and keeps tracking. The extent says what the corners
  hold; the map that follows is valid everywhere.
- **Nothing here knows what a projection is.** A plane is a name and an affine
  map. If you declare two figures on one plane and they were exported
  differently, they will zoom together and be wrong, and nothing can tell you.
  Export both the same way — which is what you would do anyway.

`examples/15-panes.rs` is the worked example; `docs/architecture/panes.md` is
the design.

## Two maps in one frame, dissolved

Panes put two pictures side by side. A **blend** puts them in the same place and
fades between them, which is the stronger comparison: nothing moves, so nobody
has to re-find a hill in the second picture to see whether the anomaly is under
it.

```rust
place(Top + Left).at(inches(2.25), inches(1.5)).body(
    blend("field")
        .layer("topography", image("terrain.png").width(inches(11.5)))
        .layer("gravity", image("bouguer.png").width(inches(11.5))),
)
```

That is the whole declaration. There is no trailing `.body(..)`: a blend's
contents are its layers.

**Drive it with your hand.** Hold shift and turn the wheel over the map. A fifth
of a layer per notch, so you can stop half way and leave it there while you say
why. It works at any zoom — the mix is opacity and the camera is a transform
above it, so neither knows about the other. Escape puts it back, and a rebuild
under `stage watch` does not: the mix travels on the `resume:` line.

**Or say it in a step**, which is what makes it repeatable and puts it in a
recording:

```rust
.step(blend_to("field", "gravity").label("what is underneath"))
.step(blend_to("field", 0.5).label("half and half"))
.step(blend_to("field", "topography"))
```

Name the layer rather than numbering it. It reads as the sentence you are about
to say, and it survives you inserting a third map above the second. A number is
for the thing a name cannot say — held part way.

Three things worth knowing:

- **Give the layers the same width.** They are drawn from one origin at the size
  you asked for, and nothing stretches or crops them to fit each other. Same
  width, same aspect ratio, and they line up. Get it wrong and the engine says
  so; get it wrong by covering different *ground* at the same size and nothing
  can tell you, exactly as with a plane.
- **A layer is content, not a figure.** Put the caption inside the layer and it
  fades with the map it belongs to. Put the two captions at opposite ends of the
  map, or half way through a dissolve you will have two of them on top of each
  other.
- **A handout gets both maps.** `pdf` appends a page for any layer your steps
  never showed whole — so a blend you only ever scrub by hand still exports as
  two pages rather than one.

`examples/16-blend.rs` is the worked example; `docs/architecture/blend.md` is the
design.

## Putting a video on a slide

A video is a **directory of numbered images**, and it goes on a slide like a
figure:

```rust
place(Top + Right)
    .at(inches(-1.0), inches(2.4))
    .body(video("Frames").width(inches(7.0)).fps(12.0).looping()),
```

`.fps(n)` is the rate the frames were made at, `.autoplay()` starts it when the
slide appears, and `.looping()` does both and runs it until the slide changes.
With neither, it waits: `V` plays or pauses whatever is on the slide, `R` sends
it back to the first frame.

A video is not a mode. It occupies a rectangle in the layout like anything else,
so it can be placed, sized, layered under a label, tagged, zoomed into, and
faded by a step.

Files are taken in **sorted** order, so zero-pad them:

```
Frames/frame-000.png
Frames/frame-001.png
...
Frames/frame-015.png
```

`frame-10.png` sorting before `frame-2.png` is an obvious mistake to make and a
hard one to see, which is why the loader refuses a directory it cannot read as a
sequence rather than showing a shuffled animation.

### If what you have is an MP4

Name the file: `video("talk.mp4").width(inches(7.0))`. A directory is frames
this project decodes itself; a file is a compressed video the operating system
decodes. Nothing else about it changes — it is placed, layered, zoomed into and
started with `V` exactly as above — and `examples/17-film.rs` shows the two
side by side.

Three things are different, and worth knowing before a talk:

- **A file keeps its own time**, so `.fps` is for directories and is ignored
  for a file.
- **What plays depends on the machine.** H.264 in an `.mp4` is the one every
  Windows has. A film this machine cannot decode leaves a slide that still
  opens and a line in `check` saying why — so run `check` on the laptop you will
  present from, as for fonts.
- **There is no sound.**

Frames are still the better choice when frames are what you have. A simulation
writes them, they need no codec, they are exact where a codec is not, they
survive being copied to any machine, and they can be regenerated when the model
changes. A file is the better choice when the frames would be a gigabyte: 841
frames of 1920 x 1080 are 976 MB as PNGs and 30 MB as an `.mp4`.
`docs/design/adr-0009-video.md` has the reasoning and what was measured.

Pick the rate you actually want to show. Twelve frames a second of a diffusing
wavefield reads as well as sixty and is a fifth of the files.

## Writing one, and seeing the change

```sh
./scripts/watch-deck.sh examples/playground.rs
```

Presents the deck, and rebuilds it **while it is open**. So the loop is:

1. Edit a number and save.
2. A second later the slide changes.

That is the whole of it. Nothing closes and nothing flashes: the rebuilt deck is
assembled behind the window that is up and swapped in when it has a frame ready,
on the same slide and step, with the same camera, the same window, and every
developer overlay still as you left it.

**It does not take the keyboard from your editor.** With the deck in one half of
the screen and an editor in the other, saving changes the slide and leaves the
cursor where it was, so you can keep typing. If you were driving the deck with
the arrow keys when you saved, you still are.

Close the window to stop, or Ctrl-C. A deck that does not compile leaves the
running one exactly as it is and says so rather than looping on the error — and
because the window is unchanged, the **terminal's title** is what tells you:

```text
stage watch - playground.rs      up to date
building - playground.rs         rustc is running
BUILD FAILED - playground.rs     it does not compile; go and read the terminal
DECK FAILED - playground.rs      it compiled and would not open
OLD ENGINE - playground.rs       the engine changed and does not build
```

So a save that produces no visible change is never a mystery: either the title
says the build failed, or the build was fine and the change did not show. A
save made *while* a build is running is not lost either — it is rebuilt as soon
as the one in progress is on screen.

Two pieces make it work. A running deck answers the question "where are you?"
with the arguments that would open it there again, which is also what it prints
if you close it yourself:

```text
left at 7.2
resume: --at 7.2 --bounds --arrange --camera 2.400,5.100,3.200 --pane west,4.000,1.500,0.500 --blend field,0.600 --plot decay,2.2,2.6,0.31,0.44 --spotlight 1.500,5.250,3.100 --moved 7,tl,4.000,2.800,0,4.400,2.600
```

which the watcher passes straight back to the replacement. The slide, the step,
the overlays that were on, the camera, the window, the keyboard — a `--pane` for
each split-view window you had zoomed into by hand, a `--blend` for each blend
you had scrubbed and a `--plot` for each plot you had zoomed, so a save does not
cost you the view, the dissolve or the stretch of curve you had just found. The
spotlight too, if it was on, where it was pointing. And a `--moved` for each
thing you had moved by hand, so that changing one line does not put the others
back. And
`stage build` moves the *running*
executable aside before writing the new one, because the linker cannot open a
file a process has open — `LNK1104: cannot open file talk.exe` — but renaming it
is allowed. If the build then fails, the old one is renamed back: a typo must
not cost you the executable you were presenting from.

You can use `--at` by hand too:

```sh
talk.exe --at 7        # open on slide 7
talk.exe --at 7.2      # on its second step
```

And the rest of the line is readable and retypable for the same reason: `--pane
west,4.000,1.500,0.500` points the pane called `west` at four times
magnification, centred an inch and a half across and half an inch down its own
window, and `--blend field,0.600` holds the blend called `field` three fifths of
the way from its first layer to its second. `--plot decay,2.2,2.6,0.31,0.44`
shows the plot called `decay` from 2.2 to 2.6 across and from 0.31 to 0.44 up,
in the plot's own units; a plot with no name is known by its place on the slide,
so `--plot 2,..` is the second one. `--spotlight 1.500,5.250,3.100` is the light
an inch and a half from middle to edge, pointing five and a quarter inches
across the window and a little over three down. `--moved
7,tl,4.000,2.800,0,4.400,2.600` is something moved by hand on slide seven: the
first (`0`) placement there that the deck anchors `Top + Left` at four inches
across and 2.8 down, now at 4.4 and 2.6. It is known by what the deck *says* of
it rather than by its line, so it still finds the thing after you have edited
the lines above it — and stops finding it once you have written the move into
the deck, which is when it should.

Only what your *hand* moved is on the line. A pane, a blend or a plot a step
drives comes back because `--at` enters the state again — putting it on the line as well is
how two sources of truth come to disagree.

Out of range is clamped rather than refused: delete a slide between builds and
you land on the last one instead of on an error.

This is §58's "source reload", and a deck being a *program* is why it takes this
shape. There is nothing to re-parse — the reload is a rebuild — and replacing a
running executable from inside itself, while presenting from it, is a worse
trade than replacing the process.

### The keys that make the loop short

With the window open (`F1` lists all of them):

| | |
|---|---|
| `B` | outline what you named: box, anchor, offsets, source line, size |
| point at anything | its box, its line, and the `place(..)` that put it there |
| ctrl-`E` | arrange the slide by hand: drag things, click to choose, and read the list of changes |
| …then drag a chosen thing's right or bottom edge | choose a size: a dashed ghost and the call to type |
| …then `u`, shift-`U` | take back the last move; put everything back |
| right-drag | measure between two things, snapping, and say what it ran between |
| `y` | copy what is under the pointer, or what is chosen |
| shift-`Y` | copy every change, each with the source line to make it on |
| ctrl-`F` | find a named object anywhere in the deck |
| `i` | the whole scene report for what is under the pointer |

Nothing you do here is written to your deck — it is a Rust program and its text
is the truth. The *line to change* is what you take away.

## Recording it

`talk.exe record <prefix> [fps] [hold] [width]` writes every frame of the talk
as a PNG — following the camera, drawing the moves between states, and pausing
`hold` seconds on each. Then one command turns it into a film, which `record`
prints for you:

```
ffmpeg -framerate 30 -i f%05d.png -c:v libx264 -pix_fmt yuv420p talk.mp4
```

It is deterministic: the same deck records the same frames every time, because
the runtime is driven by a time *step* rather than by a clock. So a recording
can be re-made, checked, and diffed.

This is not a screen capture. Nothing is scaled up from a window — every frame
is laid out and rasterised at whatever width you ask for, so `record f 30 2.5
3840` is a 4K film of a talk that has never been shown on a 4K screen.

## Notes in the PDF, for tools rather than people

`.metadata(key, value)` puts text into the exported PDF's document metadata:

```rust
Deck::new()
    .metadata("Title", "GMRC '26, Radon Pitch")
    .metadata("Author", "R. Crummett")
    .metadata("Reproduction", include_str!("reproduce.md"))
```

It is metadata and nothing else. It is on no page, so it cannot be seen,
selected or searched in a viewer, costs the renderer nothing, and the
presentation never reads it. What reads it is a tool: a viewer's document
properties dialog shows the standard entries, and `pypdf`, `pdfinfo -custom` or
`exiftool` show all of them, so a deck can carry pages of notes for someone, or
some agent, who wants to know how its results were made.

`Title`, `Author`, `Subject` and `Keywords` are the standard entries. Any other
key is yours: ASCII letters, digits, `-` and `_`, starting with a letter. A
value can be as long as you like, and is written twice, the same text in both
places: into the document information dictionary (`/Reproduction`, which
`pypdf`'s `reader.metadata["/Reproduction"]` reads) and into the XMP metadata
(`pdfx:Reproduction`, which `reader.xmp_metadata.custom_properties` and
`exiftool` read). A key that cannot be written is left out and `pdf` says so.

`.title(...)` is the window's title and does not reach the file; a deck that
sets no metadata exports the same bytes it always did.

## Taking it somewhere else

`talk.exe package <dir>` writes a directory holding the executable, the figures
and video frames the deck actually names, the fonts that may travel, and a note
saying what to do with it. Copy that directory to the conference laptop and run
the executable: nothing is compiled there, and no toolchain is needed.

It carries what the deck *uses*, not what happens to be beside it — a `Figures/`
directory of forty images belonging to a talk that shows nine sends nine.

**Keep the assets under the deck.** The figures are written where the *copy*
will look for them, which is wherever the deck keeps them relative to itself:
`.assets(deck_root!().join("assets"))` packages into `<dir>/assets/`. A deck
whose assets are somewhere else — `deck_root!().join("../shared")`, or a path
typed out in full — would look outside the package once copied, so `package`
refuses it and says so, and `check` says the same on its `elsewhere:` line.

**A program the deck runs travels as far as it can.** A script the deck names
that sits under the deck is copied to the same place; the interpreter that runs
it is not, and neither is anything the script imports. Both `package` and the
note it writes name the command the other machine has to have — `python` — the
way they name a font.

**Fonts mostly do not travel, and this is not a limitation to work around.**
Arial, Times New Roman and Segoe UI Emoji are licensed to the machine they are
installed on. `OS/2.fsType` will tell you that Arial may be *embedded in a
document*, which is a different permission from putting `arial.ttf` on somebody
else's computer, and a font file carries no answer to the second question. So a
font travels only if this project ships it — the mathematics font does — and
everything else is listed in the note as something to install first:

```
These typefaces are licensed to the machine they are installed on rather than
to this presentation, so they could not be copied. Install them before
presenting, or the text will be set in something else:

    Arial
    Segoe UI Emoji
    Times New Roman
```

If the other machine is another Windows laptop it already has all three, and
`check` there will say so.

## When to use a Cargo package instead

Three reasons, and only these:

- **You want a regression test.** `stage::regression::check` compares every
  state against a committed image (§36), and a test is a Cargo concept.
  `examples/demo` is a package for this reason, and the two retired reference
  decks were (ADR-0017).
- **Your deck grows past one file.** `mod` works in a single file too, but at
  some point `src/slides/results.rs` is nicer than a thousand-line `talk.rs`.
- **You want `cargo run` rather than a build step.**

`./scripts/new-deck.sh mytalk` writes a package under `examples/`, wires it into
the workspace, and puts a two-slide deck in it. Three things have to agree
before Cargo will look at a new package — the package name, the library and
binary names inside it, and the workspace's `members` list — and copying an
existing deck gets you the first and none of the others.

## Where to look next

| Want | Read |
|---|---|
| The whole API in one place | `crates/deck/src/build.rs` — every builder, with what it is for |
| A short deck using most of it | `examples/demo/src/lib.rs` — figure, equation, video, live plot, camera |
| A deck at length | `examples/stress/src/lib.rs` — forty slides, generated in a loop |
| What the maths notation understands | the table at the top of `crates/math/src/parse.rs` |
| Why layout does what it does | `docs/architecture/layout.md` |

## When something goes wrong

### Something is not where you put it

`talk.exe inspect <slide> <name>` says exactly where a tagged object ended up:

```
$ talk.exe inspect 4 grid
#29 group
  name       <grid>
  transform  matrix(1 0 0 1 0 0)
  world bnds 72.0,172.8 .. 576.0,298.7 (504.0 x 125.9)
  visible    true
  parent     #28
  children   #30:group
```

With no name it prints the whole slide as a tree, in draw order — which is also
z-order, so a later line is drawn over an earlier one. With a name the slide
does not have, it lists the ones it does.

`B` while presenting is the same question asked visually, and is usually
quicker; `inspect` is what to reach for when the answer is a number. And if the
answer you want is "put it *there*", ctrl-`E` and drag it:
[Arranging a slide by hand](#arranging-a-slide-by-hand).

### `multiple candidates for rlib dependency 'stage' found`

`target/release` is holding two builds of the engine. `cargo build` writes
a new `libstage-<hash>.rlib` and does not remove the old one, and `--extern stage`
with no path of its own cannot choose between them.

**`stage build` does not have this problem** — it passes the newest rlib by
path, so there is nothing for `rustc` to choose between. You will only meet the
error if you write the `rustc` command yourself with a bare `--extern stage`.

The fix then is to name the library, `--extern stage=<path>`, as the command
`stage build` prints does.

`check` is the verb to reach for. It is everything that can be known about a
deck without standing up:

```
$ ./talk check
42 slide(s)
fonts: every requested face resolved exactly
nothing wrong: every figure, font and equation resolved
assets: 41 file(s), 130.0 MB
elsewhere: install Arial, Segoe UI Emoji, Times New Roman there first -- `package` writes the rest
```

(The figures in that transcript are from one of the retired reference decks,
ADR-0017; yours will differ. The *shape* of the report is the point.)

Slides and states, whether every face resolved *exactly* or something was
substituted, every diagnostic with its severity, what the deck's figures weigh,
and whether it would survive being copied to another machine. It exits non-zero
on an error — a missing figure, a symbol the maths does not know — and zero on a
warning, so it is usable in a build without becoming something people learn to
ignore.

A font that was substituted, a figure that could not be found, a symbol the
maths notation does not know — each is a message naming the thing and, where
there is one, a suggestion. `rustc` catches everything else, at the line you
wrote it on, which is the reason a deck is Rust rather than a markup language.
