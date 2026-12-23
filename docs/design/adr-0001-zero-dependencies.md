# ADR-0001: Rust with zero third-party crates

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §1 (Own the Core), §29, §30

## Context

`AGENTS.md` never names an implementation language, but §1 is emphatic that the
project must own its document representation, layout model, scene graph,
rendering abstraction, animation system, interaction model, live-data interface
and export architecture. It also explicitly permits operating-system, graphics
and low-level platform APIs.

The ambiguity that needed resolving was **where exactly the line sits** — may we
use a bindings-only crate that contains declarations but no logic?

## Decision

Rust, with an **empty `[workspace.dependencies]` table**. `std` only. Every
operating-system facility is reached through hand-written `unsafe extern "system"`
declarations in `stage-platform` (or `stage-render-d3d11` for D3D11 COM).

`[workspace.dependencies]` carries a comment stating that adding an entry
requires an ADR answering §1's four questions.

## Rationale

- Satisfies §1 to the letter: there is nothing to remove later, so §1's fourth
  question ("what would be required to remove it") is answered trivially.
- Extern declarations are not a dependency in any meaningful sense — they are
  the ABI of the OS we are already permitted to call. Writing them ourselves
  costs transcription time and nothing else.
- Rust's memory safety matters disproportionately here because this codebase is
  extended over long unattended runs. A use-after-free introduced at 3am in a
  rasterizer is expensive to find.
- The toolchain is already present and verified: rustc 1.96.0,
  `x86_64-pc-windows-msvc`, MSVC 14.44 and Windows SDK 10.0.26100 available.

## Enforcement

`#![forbid(unsafe_code)]` in every crate **except** `stage-platform` and
`stage-render-d3d11`. This makes §64 ("a layout object should be able to exist
without a GPU") a compiler-enforced property rather than a convention. The
guardrail was verified to actually reject `unsafe` before being relied on.

## Alternatives rejected

**Rust + binding-only crates (`windows-sys`, `raw-window-handle`).** Would save
days of transcription and carries no logic, so lock-in is minimal. Rejected
because it weakens the letter of §1 for a saving that is measured in days on a
project measured in months, and because "just this one binding crate" is exactly
how dependency creep starts.

**C11 or C++20.** Closest to "own everything" in spirit and FFI-native. Rejected
because `cl` is not on PATH (only MinGW gcc), `ninja` is absent, a build system
would have to be hand-rolled, and the defect rate under long unattended
development is materially worse.

**Zig.** Not installed; would add a toolchain acquisition to the critical path.

## Consequences

We must hand-write: DEFLATE, PNG, baseline JPEG, an OpenType parser including a
CFF/Type2 charstring interpreter, the MATH and COLR/CPAL tables, a path
rasterizer, an XML/SVG parser, a PDF writer, Win32 windowing, and D3D11 through
manual COM vtables. This is understood and is the schedule.

The D3D11 COM vtable work is flagged as the highest-risk item; see
ADR-0004.
