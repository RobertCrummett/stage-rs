# ADR-0011: Cross-platform strategy — seams now, ports later

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §28, §29, §38, §64

## Context

§28 wants portable presentations and says portability must not be an
afterthought. §38 asks for a cross-platform strategy to be evaluated. But
Windows is the only machine available to test on, and the user's direction was
explicit: D3D11/Windows is the first live target, and no portable GPU
abstraction until the rendering model is stable.

Those pull in opposite directions. This ADR resolves the tension.

## Decision

**Build one platform, but confine it.** No second implementation is written, and
no abstraction is invented speculatively — but everything platform-specific is
kept behind a named seam so a port is a bounded, enumerable task rather than an
excavation.

Portability is enforced *structurally* rather than aspirationally: every crate
except `stage-platform` and `stage-render-d3d11` carries
`#![forbid(unsafe_code)]`, and since every OS call under ADR-0001 is an
`unsafe extern`, **the compiler guarantees no other crate can contain
platform-specific code**. That is a stronger portability property than a style
guide, and it is already in force.

## The complete seam inventory

A port must supply exactly these, and nothing else:

| Seam | Lives in | Windows implementation | macOS implementation (2026-10-23) |
|---|---|---|---|
| Window, event loop, input | `stage-platform` | Win32 (ADR-0003) | AppKit by hand (`macos/window.rs`, ADR-0003) |
| DPI awareness and scale changes | `stage-platform` | `SetProcessDpiAwarenessContext` (ADR-0002) | `backingScaleFactor`, compared each pump |
| System font enumeration | `stage-platform` | `%WINDIR%\Fonts` scan (ADR-0006) | the four Library/Fonts directories |
| Video frame source | `stage-platform` | Media Foundation (ADR-0009) | AVFoundation (`macos/media.rs`, ADR-0009) |
| Process spawn and pipes | `stage-platform` | `CreateProcessW`, job objects (ADR-0010) | POSIX process groups (`unix/process.rs`) |
| Clock and frame timing | `stage-platform` | `QueryPerformanceCounter` | `Instant` (`mach_absolute_time`) |
| GPU backend | `stage-render-d3d11` | D3D11 (ADR-0004) | none: the software renderer presents |

Everything else — parsing, evaluation, layout, scene graph, text shaping, glyph
rasterization, image and SVG decoding, math layout, animation, camera, PDF
export, and the entire software renderer — is portable Rust today, with no
conditional compilation and no OS calls.

## Why not abstract now

Writing a portable abstraction against a single implementation reliably produces
an abstraction shaped like that implementation. The D3D11 backend is the *second*
consumer of the `RenderCommand` interface; the interface will be wrong in ways
that only that second consumer reveals. Deferring means D3D11 gets to *correct*
the interface instead of inheriting its mistakes.

**Correction, 2026-09-01.** This paragraph said the D3D11 backend was the first
consumer of the `RenderCommand` interface. It could not have been: the interface
did not exist, in this or any other form, until ADR-0015 built it — the software
renderer walked the scene straight onto a `Canvas`. What is true now is what the
next sentence claims: the software renderer is a consumer of the command stream,
and therefore proves it is implementable by something that is not D3D11.

The cost of deferring is bounded because of the seam inventory above: the work
is knowable in advance, and the software renderer already proves the command
stream is implementable by something that is not D3D11.

The corollary still holds, and now has a name: the *runtime-level* choice
between backends — a trait covering resize, draw and present — is deliberately
**not** written yet, for exactly the reason this section gives. ADR-0015's seam
is the part that would have been expensive to retrofit; a trait with one
implementation, designed against a backend that does not exist, is the part that
would be wrong.

## Update, 2026-10-23: the headless half runs on a Mac

The seam held. The workspace builds, links and passes its suite on macOS on
Apple silicon (an M2, macOS 26) with nothing changed above `stage-platform`
except where Direct3D is named:

- `stage-platform` keeps its Windows modules where they are and, on any other
  system, compiles a stand-in from `src/elsewhere/` in their place -- same
  names, same signatures. The window, its surface, the video reader and the
  process group *refuse*, with a sentence; a window cannot exist there, and its
  type holds an `Infallible` to say so. The clock, opening a link, an error's
  code and where fonts live carry both answers in one file. `sys` compiles
  everywhere -- `event`'s translation is pure arithmetic on its constants --
  but its `extern` blocks, which name Windows libraries to the linker, do not.
- `stage-render-d3d11` is empty elsewhere, and is a Windows-only dependency of
  the runtime. `GuardedGpu::new` refuses, so a presentation would draw in
  software -- which is the reference renderer anyway.
- The colour emoji family is the system's (`colour_emoji_families`): Segoe UI
  Emoji on Windows and none elsewhere, because a Mac's Apple Color Emoji is
  bitmaps (`sbix`) and the engine draws COLR layers.

What it shows: every verb that does not open a window -- `check`, `render`,
`pdf`, `record`, `package` -- works, and draws **the same pixels**. Eighteen of
the twenty example decks were built into Mac executables by the suite, checked
clean with every face exact, rendered, and matched the references committed
from Windows at `Tolerance::EXACT`; the other two name an `.mp4`. The one golden
that differs is the inspector's, which prints `file!()` -- `\` on Windows, `/`
elsewhere -- and it has its own reference in `tests/golden/reference/macos/`.

What a Mac still lacks, in the order a talk would miss it: a window, events and
a surface (Cocoa, through the Objective-C runtime by hand, as everything here is
by hand); a video reader (AVFoundation, handing NV12 to the portable
`stage_platform::yuv`); a process group for live programs (a POSIX process
group and `kill`). And one thing that is not a seam: a Mac's Arial and Times New
Roman are Monotype's 5.01, not Windows' 7.x. Arial kerns the same pairs by the
same amounts and draws the same pixels, but neither has the subscript digits
Windows' Times has, and Times keeps its kerning only in the legacy `kern` table,
which `stage-text` does not read.

**Later the same day, all of that was done**, each piece checked on the Mac
without anyone looking at its screen (the programs read back their own
windows), and merged with both suites green:

- *A window, events and a surface* (`macos/`): a deck presents, and a slide in
  the window is the slide `render` draws, to the pixel. `stage watch` rebuilds
  and hands over; the reload tests run on a Mac.
- *Films* (`macos/media.rs`): the radiometric talk's 31 states, its two 4K
  films included, are identical in every channel on both systems.
- *Live programs* (`unix/process.rs`): a POSIX group, ended on drop and on
  interrupt; the supervision tests run on a Mac.
- *Fonts*: a Mac's Times now kerns through the legacy table as Windows' does
  through GPOS, and Arial Unicode MS sets the subscript digits from the place
  Windows' emoji font has in the chain.
- *The engine's staleness* is decided by cargo's list of what it was built
  from, so a source only another system compiles cannot make it stale.
- *The terminal title* of `stage watch` uses the terminal's title stack.
- *Any Mac*: `stage build --universal` makes one executable for Apple silicon
  and Intel, and Intel builds target macOS 10.15, below which Core Media is
  linked through a Swift library the system did not have yet.

What still differs, said rather than hidden:

- **Colour emoji.** A Mac's Apple Color Emoji is bitmaps (`sbix`); the engine
  draws COLR layers. A Mac sets the symbols Arial Unicode MS covers, in one
  colour. A deck that wants the same emoji everywhere ships a COLR emoji font
  in `fonts/` and names it.
- **No GPU backend on a Mac.** The software renderer presents: 5 ms a frame
  at 1080p on an M2, 17.5 at a 16-inch MacBook's full resolution.
- **Live resize** pauses the frame until the mouse is let go.
- **`kill -9`** of a presentation leaves its live programs running; nothing
  runs after it. Windows' job object closes with the process.
- **A PDF embeds each machine's own Arial** (7.06 on Windows, 5.01 on a Mac).
  The pages are vector-identical; a viewer that hints TrueType draws glyph
  edges a little differently from each.
- **Windows on ARM** builds only with Visual Studio's ARM64 build tools
  installed; the x64 build runs there under emulation.
- **Not seen by anybody:** how the window looks on a Retina panel, how live
  resize feels, and whether a reload's handover flashes on a Mac.

## What portability means for presentations, separately

§28's portable *package* is a different concern from a portable *runtime*, and
is not blocked by this decision. A package carries its own source, assets, fonts
and configuration, and resolves every path relative to the package root — never
the original authoring directory. That work is Phase 20 and is platform-neutral.

The font licensing problem (Arial, Times New
Roman and Segoe UI Emoji are not redistributable) is a packaging question, not a
porting one, and gets its own ADR when Phase 20 arrives.
