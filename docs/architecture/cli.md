# The command-line tool

`stage` is not how a presentation is shown. A deck is a Rust program (§15b), so
it is its own executable and needs no launcher: `talk.exe` presents it,
`talk.exe render` writes PNGs, `talk.exe check` compiles it and says what
happened. `crates/stage/src/driver.rs` implements those, and the deck's `run()`
dispatches to them.

What is left for a separate tool is what does not belong to any one deck.

## `stage build <deck.rs>`

Building a deck is one `rustc` invocation, because a deck depends on exactly one
thing. That is the whole argument for a deck not having a `Cargo.toml`: cargo
exists to order twenty crates, and a deck has one.

But the invocation is long, it names a directory inside this repository, and
several ways of getting it slightly wrong produce errors about the *engine*
rather than about the deck. So it goes in the tool, where it can be tested.

```
rustc --edition 2024 -Copt-level=2 -L dependency=<where cargo put the rlibs> \
      --extern stage=<rlib> --out-dir <dir> talk.rs
```

`-Copt-level` rather than `-O`, because `watch` builds with `-Copt-level=0` and
one flag that takes a value is easier to reason about than two spellings of the
same setting (see *What a rebuild costs* below, and `build_with`). The line the
tool echoes is built from the same argument vector it runs, so it can be pasted;
that used to be written out by hand and had drifted, omitting `-L dependency=`
and anything the caller added.

Five things it knows that a hand-typed command does not:

- **Which `libstage` to use.** A target directory accumulates rlibs from previous
  builds of the engine, and `--extern stage` with no path refuses to choose:
  `error[E0464]: multiple candidates`, which is a failure to compile a deck that
  has nothing wrong with it. The newest is passed by path — nothing is deleted,
  because somebody may be bisecting with the others.
- **That the engine may be older than its source**, and then it is rebuilt
  first. A deck built against a stale rlib fails with errors about API that has
  since changed, pointing at lines of the deck — or, worse, compiles and *is*
  the old engine, which is how the first compressed video this project played
  came to be a black rectangle for an afternoon. That used to be a warning
  naming the `cargo build` that would fix it; nobody read it, so the tool runs
  `cargo build -p stage` itself, into the target directory it was found in, and
  refuses the deck (`Failure::Engine`) if that fails. It is the one place this
  tool calls cargo, and only when a source is newer than the library.

  The comparison is against the sources the **library** is built from, and the
  rule for which those are is by name, so that it costs a directory walk rather
  than a `cargo metadata`: every `.rs` under `crates`, except anything in a
  directory called `tests`, `examples`, `benches` or `bin`, and except a file
  called `main.rs` or `tests.rs`. Each of those is a binary of its own or a
  `#[cfg(test)]` module, and cannot make an rlib stale.

  Getting that list short was not cosmetic. Counting a test produced a rebuild
  that could not help; counting `crates/cli/src/main.rs` — this tool, which the
  library does not depend on — or `crates/scene/src/tests.rs` was a trap:
  `cargo build -p stage` rightly did nothing, the library was still older than
  the file, and every deck build was refused with "cargo reported success, and
  the library here is still older than its sources" until somebody touched an
  unrelated file. What a rule by name cannot see is a library crate outside
  `stage`'s dependency closure; there is none, and one would show up as that
  same refusal.
- **That a running deck holds its own executable open.** The linker cannot open
  a file another process has open — `LNK1104` — but renaming one *is* allowed,
  which is how rebuilding while presenting works at all (§58's reload loop
  depends on it). If the build then fails, the old executable is renamed back:
  a typo must not cost somebody the deck they were presenting from.
- **`--out-dir` rather than `-o`.** On Windows `-o talk` writes a file called
  `talk` with no extension, which Windows will not run. Left to name the file
  itself, rustc writes `talk.exe`.
- **Where the executable belongs**: beside its source, which is the directory
  `deck_root!()` names and a deck's assets resolve under (§28), and the
  directory that gets copied to the conference laptop.

### It does not test whether the executable is held

An earlier version did, by opening it for appending, and that probe was wrong in
the one direction that matters: a plain read handle in Rust shares more than
`link.exe` is willing to accept, so a file the probe called free was one the
linker could not open. It renames unconditionally instead, and decides
afterwards — delete the renamed copy if the build succeeded, rename it back if
it did not. Doing beats asking.

#### Putting it back is a guard, not two `if let`s

"Delete it if the build succeeded, rename it back if it did not" is exactly
right and was implemented as two branches on the two ways out anybody had
thought of. There were three more, and the deck somebody was presenting from was
lost down each:

- **`rustc` would not start.** The `?` on that returned past both branches, and
  the renamed executable stayed renamed — on a machine with no toolchain on the
  path, which is when that error happens.
- **`rustc` succeeded and wrote nothing.** The old copy was deleted on the
  strength of the exit status, and the executable was looked for *afterwards*.
- **Ctrl-C in the middle.** Nothing put it back, and the *next* build's sweep
  deleted it as a leftover.

`Aside`'s `Drop` restores unless something has explicitly said otherwise, so
every path out — including one added later by somebody who has not read this —
either confirms a new executable or puts the old one back. The order matters
too: the new executable is confirmed on disk *before* the old one is let go. And
the sweep only removes `talk.old.*` while there is a `talk.exe` beside them;
with no current executable, the newest `.old.` file is the only copy and is
renamed back.

### `rustc` runs behind a deadline

`Command::output()` has no bound at all. A linker that stops answering is not
hypothetical here — `docs/architecture/render-d3d11.md` and AGENTS.md §30 record
a driver wedging a thread the kernel cannot bring back — and under `watch` that
meant the loop stopped rebuilding, stopped diagnosing and stopped exiting, with a
window still on screen and nothing to say why. Five minutes, which is two orders
of magnitude past the 240 ms a rebuild costs.

### Where the engine is found

From `current_exe()`, not from a profile name or an environment variable.
`stage` sits in `target/<profile>/` with its rlibs in directories below, whichever
profile built it; guessing "release" would silently build a deck against a
different engine than the tool came from.

Which directories is cargo's business, and it changed. Until Rust 1.100 every
rlib was in `target/<profile>/deps`; since then each crate has its own,
`target/<profile>/build/<crate>/<hash>/out`. This tool knew only the first, so
with a current Rust every deck build failed with "no deps directory", on a clean
clone, at the first command the README gives. Nobody working on it noticed,
because their toolchains were older. Both layouts are looked for now, the newest
library in either wins, and `rustc` is given one `-L` per directory
(`toolchain::Engine`).

Cargo calls the layout internal and offers `--message-format=json` instead. That
is a run of cargo on every deck build, which `watch` is built to avoid, so it is
not used; the price is that a third layout would need adding here, and would be
reported as an engine that is not there.

A *test* binary is deeper inside the target directory than `stage` is, by a
different amount in each layout, so the lookup climbs from the executable until
it reaches a directory with an engine in it.

That is also what makes the `quick` profile (`Cargo.toml`) need no support here.
Somebody changing the engine builds the tool with it and runs that copy —

```sh
cargo build --profile quick -p stage -p stage-cli
target/quick/stage watch talk.rs
```

— and the deck is built against the engine in `target/quick` because that
is where the tool it was asked of is standing. Rebuilding the engine after a
one-line change to `stage-core` is 2.9 s that way against 5.6 s for `release`,
which stays the profile a deck is *shipped* with because it is bit-reproducible
and this is not.

### What a rebuild costs

The number the watch loop is made of, measured on a one-file deck as best of
five: **240 ms**, of which 70 ms is the front end (`--emit=metadata`), 35 ms
codegen, and the remaining 110 ms linking. The deck it then starts reaches its
first frame in another 20.

There is nothing obvious left in it. `rust-lld` in place of the default linker
is 216 ms against 219 — no difference worth the flag. `-Cstrip=debuginfo` saves
6 ms, and an engine built without debug info saves 13 more while costing the
line numbers in every backtrace. The engine is already an rlib, so a rebuild
compiles the deck and nothing else, which is the reason this is milliseconds
rather than seconds. `watch` runs cargo only when an engine source is newer than
the library, which for somebody writing a deck is never.

## `stage run <deck.rs> [args…]`

Build, then run, passing on everything after the file and returning the deck's
own exit code — so `stage run talk.rs check` fails the way `talk.exe check`
does, and can be used in a script. This is the verb to reach for while writing a
deck; `build` is for producing the artefact.

**The deck's path is where this tool's arguments end.** Everything after it is
somebody else's — the deck's for `run`, `rustc`'s for `build` — and is passed on
untouched, flags included. What comes *before* it can only be this tool's own,
and `run` and `build` have no flags, so `stage run --software talk.rs` is
refused with a line saying where the flag goes; it used to be taken for the
deck and answered with "no such file". `read` in `crates/cli/src/main.rs` is
the whole of it, and is tested there.

## `stage watch [--release] <deck.rs>`

`--release` builds the deck's own code optimised, which `watch` otherwise does
not: the *engine* is already an optimised rlib and a deck is structure-building,
so leaving it at `-Copt-level=0` halves the rebuild and costs nothing to run
(measured — 1001 ms against 1011 ms to render every state of the playground
deck). The exception §15b invites is a deck that **computes**: reads a data file,
runs a solver, generates a hundred slides from a directory. That code is the
deck's own, and unoptimised it is unoptimised. `--release` is the way out.

It is also the only flag `watch` has, and anything else is refused wherever it
stands: `watch` passes nothing on to the deck, since the replacement is opened
where the running deck says it is. `stage watch --relase talk.rs` used to build
unoptimised without a word, and `stage watch talk.rs --at 3` opened on slide
one.

The authoring loop, and what §58 means by source reload. Present the deck; edit
and save while it is open and it is **replaced in place** — same slide and step,
every developer overlay still up, the camera still where it was, the window
still where it was, because those are what somebody was in the middle of when
they decided to change a number. All of the overlays, not only the outlines: see
`stage_runtime::Overlays` and the note in `docs/architecture/developer-mode.md`.
And everything that had been moved by hand, wherever the deck does not yet say
it (`--moved`, `docs/architecture/arrange.md`) — which is what lets a save that
changes one line leave the rest of what was being arranged where it was.

Reload is rebuild-and-replace rather than re-parse, because a deck is a program:
`rustc` does the first half and this does the second. Doing it inside the
running deck would mean a process replacing its own executable while presenting
from it, which is a worse trade than replacing the process.

### Nothing closes

The obvious order is: close the window, build, open a new one where the old one
was. That worked for a long time and it read badly. The window vanishes, the
desktop shows through for the second the new process spends compiling fonts and
laying out a slide, and then a window arrives in the same place. Nothing is
lost, and the eye is thrown on every save — which for somebody adjusting a
figure by saving a file *is* the experience.

So it is the other way round. While the old window is still up:

1. rebuild;
2. ask the running deck where it is — `where?`, answered with the same `resume:`
   line it would print on the way out, and asked while it is still on screen, so
   the answer is current rather than a second old. **Anything already waiting in
   the channel is thrown away first**: a `where?` that timed out does not cancel
   the deck's answer, it arrives a moment later, and the next ask then returned
   *that* — restoring where the presenter was one rebuild ago, with nothing
   saying so;
3. start the replacement **hidden**, at that slide, step, camera and window;
4. wait for it to say `ready`, which it does once its first frame is drawn and
   its window is on screen;
5. only then tell the old one to `quit`.

What an author sees is the slide changing. There is no moment with no window in
it, and the second the rebuild takes is a second of looking at the old slide.
`stage_runtime::orders` is the deck's end of it; `WindowConfig::visible` and
`Window::show` are what let a window be built before it is seen.

#### The keyboard stays where it was

The first version of this took the focus, and the report was immediate: writing
a deck in an editor beside the presentation means **typing**, and a replacement
that activates on every save sends the next keystroke into the presentation.
Getting back means reaching for the mouse, once per save — which is worse than
the flash it was fixing.

So focus is carried across the handover like the slide and the camera are. A
running deck reports whether it has the keyboard — `GetForegroundWindow`, asked
rather than assumed — and says `--unfocused` in its `resume:` line when it does
not; the replacement is then shown with `SW_SHOWNA` instead of `SW_SHOW`.

Both directions matter, which is why this is carried rather than simply switched
off: somebody driving the deck with the arrow keys should still be driving it
after a save. The flag is the negative one so that a window nobody has said
anything about — the first of a run, or a line typed by hand — takes the
keyboard, because that is what somebody who typed a command means. `--present`
overrules it: a talk is not given from behind an editor.

It also removed most of what was left of the flash. A window that takes focus
draws an **active** frame while the one it is replacing draws an inactive one,
so the swap showed up as the border changing.

#### The window is cloaked, not hidden

Two things were left after that, and the second is the one that mattered.

The compositor's own open and close animations — a fade and a slight scale —
are right for a window somebody asked for and exactly wrong for one standing in
for a window already on screen. A window built for a handover turns them off
with `DWMWA_TRANSITIONS_FORCEDISABLED`.

And "built hidden" was not quite the right idea. A window that has never been
shown has no surface for the renderer to draw into, so the frame has to be
handed over *after* the window is on the screen — and handing a frame over is
not free. **Measured at 7.07 ms** for a 1280x720 deck, which at a 60 Hz
compositor is a two-in-five chance of one composited frame with an empty window
in it: reported, accurately, as "sometimes a little flash".

So the window is *shown* and **cloaked** (`DWMWA_CLOAK`). It has a surface and
can be drawn into; the compositor simply does not put it on screen. The whole
first frame is drawn and handed over, and then the window is uncloaked — one
composited frame, with no interval in it at all. Verified by screenshotting the
desktop after a reveal and finding the deck's colour, which is the check that
matters: the risk in this design is that drawing into a cloaked window is
discarded, and it is not.

Where the compositor will not cloak — no DWM, composition off — this falls back
to genuinely withholding `ShowWindow`, which is the older behaviour and the
older flash. A degraded reveal beats a blank window sitting on somebody's screen
for the length of a build.

Two consequences worth knowing about. For a fraction of a second there are
**two decks running**, so a deck with external programs (§23) briefly has two of
each; the old one is asked to `quit` rather than killed, which is what shuts
them down instead of orphaning them. And a deck that compiles but will not
*open* — a panic while building it, a page with no slides — is treated exactly
like one that does not compile: say so, keep what is on screen, wait for the
next save.

### Closing the window stops the loop

Both ways out now work: close the presentation, or interrupt the watcher. Before
the watcher owned the handover it could not tell a rebuild from a person, so a
window that was closed simply reopened, and Ctrl-C was the only way out of
something nobody had asked for.

### The terminal's title says what the loop is doing

A rebuild that does not compile leaves the window exactly as it was. That is the
right thing to do, and it is indistinguishable from a build still running, from
an edit that changed nothing visible, and from a save that never reached the
disk — so the author is left watching a window that will not respond and
guessing why.

The terminal is usually behind the presentation or in another tab, and its title
is the part of it that stays visible. So the state goes there:

    stage watch - talk.rs      up to date, watching
    building - talk.rs         rustc is running
    BUILD FAILED - talk.rs     it does not compile; look at the terminal
    DECK FAILED - talk.rs      it compiled and would not open
    OLD ENGINE - talk.rs       the engine's sources changed and it does not build

**The interesting word comes first**, because a tab strip truncates from the
right: `talk.rs - BUILD FAILED` would read `talk.rs - BUI` in exactly the
situation it exists for.

The old title comes back when the loop ends, including when it is interrupted —
`SetConsoleCtrlHandler` restores it and then declines the event, so Ctrl-C still
stops the process. A tool that renamed somebody's terminal permanently would be
a tool people stop running. Where there is no console at all — output going to a
pipe, or a process started from a launcher — every part of this is a no-op that
says nothing, because a convenience that produced diagnostics would be a
nuisance. `stage_platform::console` has it.

### `LeftAt::arguments` and `Resume::parse` are a pair

The `resume:` line the deck prints when it closes is passed back **verbatim** by
`watch`, which never interprets it: `LeftAt::arguments` in the runtime decides
what is worth restoring, so adding to that list needs no change in the watcher.

Something does have to read it, though, and that is `Resume::parse`, which sits
next to `LeftAt` for the reason a pair should: they are only a loop if they
agree, and each was previously written in one file and read in another, which is
how a pair drifts. A test drives one into the other.

Window geometry is the field that most needed this. It is carried unconditionally
— unlike the camera there is no "where a slide starts" to compare against — and
the units are mixed on purpose: an outer top-left, because that is what
`CreateWindowExW` places, and a **client** size in logical pixels, because that
is what `WindowConfig` means by width. Returning the outer *size* was the first
attempt, and the frame was then read back as client area and added again, so the
window grew by forty points every save.

Interactive **pane views** were the last thing on the line, and are the case
that shows what "adding to that list needs no change in the watcher" is worth:
each moved pane travels as `--pane <name>,<zoom>,<x>,<y>`, the one flag that
repeats, and `watch` passes it back without knowing it exists.

**Fullscreen** travels as `--fullscreen`, beside the rectangle the window would
come back to. Without it a deck left fullscreen reported the monitor's own
rectangle as its window, and the replacement was a framed window whose client
area was the whole display -- its title bar off the top of the screen, on every
save.

How the run was **drawing** travels too — `--software`, `--adapter` and
`--present`. Direct3D is what a presentation runs on unless `--software` says
otherwise, so the flag on the line is the opt-out; `--gpu` is still accepted and
now names the default, because stored lines and habits carry it. A run that ends
up in software says so at startup and says why, which is the half of this that
must not be quiet.

A deck that does not compile is the ordinary case while writing one. rustc has
already said where, so it waits for the next save rather than looping on the
same error — and the terminal's title says so, since the window cannot.

### Polling, not a watcher

`ReadDirectoryChangesW` and `inotify` are two more platform surfaces to own for
a question that is one `stat` of one file, every 400 ms, whose cost is
unmeasurable next to the compile it triggers. Polling also cannot miss an editor
that writes a temporary file and renames it over the original, which is what
most of them do and what watchers most often get wrong — the same save that
makes the file briefly *absent*, which is why "when was this last written" has
to have an answer for a file that is not there.

**What a look is compared against is read before the build, not after it.** The
loop notes when the source was last written, builds, hands over, and only then
starts looking — so the note has to be as old as the build is. Taking it
afterwards was the obvious order and lost saves: a file written while rustc was
running became "what the file looks like", the window showed the older source
under a title saying all was well, and nothing rebuilt until the save after.

## `stage fonts [dir…]`

What discovery can actually see. §6 wants explicit diagnostics rather than an
assumption that a face is present because it is installed on the developer's
machine, and the question is worth answering *before* standing in front of a
projector with a deck that was not built for it. It belongs here rather than in
a deck because it is a question about the machine.

## Deliberately thin

Everything the tool does is a call into a library that can be driven without it:
`stage::toolchain` and `stage::driver`. A command-line interface that owns
behaviour is behaviour no test can reach, and every interesting thing about
building a deck is about the world — where the rlibs are, what rustc names the
output, whether the result is something the operating system will run. Those are
tested by doing them, in `crates/stage/tests/building.rs`.

## A flag the deck does not read is said, not swallowed

`Resume::parse` ignores what it cannot read, which is right for a `resume:`
line that has gone stale — a camera that no longer parses should not stop the
deck opening. For a long time that was also how a typo was answered: `--sofware`
presented on the GPU without a word, and `--camera nan` left the deck where it
opens as if nothing had been asked, while `render out 192o` was refused aloud.
The same mistake, answered two ways by one program.

`Resume::unread` is the seam that was missing: it reads the line again with the
same grammar — every value through the same function `parse` uses, so the two
cannot disagree — and returns each argument that had no effect as a sentence.
The `present` arm prints them as `note:` lines before the window opens:

    note: `--sofware` was ignored: it is not a flag this deck reads
    note: `--camera nan,1,1` was ignored: `--camera` takes `zoom,x,y`
    note: `--at 5` was ignored: `--at` was already given, and only the first is read

Notes rather than refusals, because everything on the line except `--at` is a
restoration, and `--at` is already refused on its own. A line a run printed to
resume itself produces no note at all, which a test holds, so the reload loop
stays quiet.

## What is not here

- **A `new` verb.** Not a template: `scripts/new-deck.sh` is one, and writes a
  deck *crate* — `Cargo.toml`, `src/main.rs`, `src/lib.rs`, and the entry in the
  workspace's `members`, which is the part that cannot be guessed and the part
  copying an existing deck gets wrong. What is absent is a verb in this tool for
  it, and deliberately: a one-file deck needs no template at all
  (`examples/01-hello.rs` is a dozen lines and `README.md` prints it), and the
  crate shape is wanted rarely enough that a script in the repository is the
  right home for it. See "When to use a Cargo package instead" in
  `docs/writing-a-deck.md`.
- **Anything that reads a document.** There is no presentation file format, and
  `stage` opens nothing. This used to be the launcher for one; ADR-0012 is why
  it is not.
