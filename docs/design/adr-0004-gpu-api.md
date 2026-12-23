# ADR-0004: D3D11 for the live renderer

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §30, §38; ADR-0001

## Context

§30 asks for a GPU-accelerated renderer supporting high-DPI, arbitrary
resolution, smooth camera movement, large images, many vector objects, text,
transparency, clipping and transforms, at a 60 FPS baseline.

The user's direction during planning was explicit: the software renderer is for
verification, D3D11/Windows is the first live target, and **no portable GPU
abstraction until the rendering model is stable**.

## Decision

D3D11 (feature level 11_0), reached through hand-written COM vtable structs in
`stage-render-d3d11`.

Both backends consume the same `RenderCommand` stream produced by
`stage-render`. Neither backend defines the command vocabulary; the scene does.

**This sentence described nothing for most of the project's life.** There was no
`RenderCommand` type: the software renderer walked the scene onto a `Canvas` as
it went, and every caller handed it one. ADR-0015 built what this paragraph
promised, and the software renderer is now one consumer of it rather than the
only way to draw. Read ADR-0015 before starting the D3D11 backend; it is the
interface being implemented.

## Rationale

- D3D11's implicit state management and lack of explicit synchronisation make it
  dramatically less code than D3D12 or Vulkan for the same output. Manual memory
  and fence management buys nothing for a 2D vector renderer whose bottleneck is
  fill rate and glyph uploads, not draw-call submission.
- The development machine at the time had a hybrid NVIDIA/Intel setup; D3D11
  handles adapter selection and present without us writing a swapchain
  negotiation layer.

  **Half of that sentence was wrong, and cost something.** D3D11 handles
  *present* — no swapchain negotiation layer was ever needed, and none was
  written. It does not handle adapter *selection* in any sense worth relying on:
  a null `pAdapter` takes DXGI's first adapter, which on a machine with more
  than one is arbitrary. The machine later changed to two AMD adapters, the
  implicit choice took the integrated one, and the whole backend ran on it —
  every frame, every census, every timing — with nothing anywhere saying which
  card it was. ADR-0016 makes the choice explicit and has the measurement.

  The line is left standing rather than edited because it is a good example of
  the failure this repository keeps writing down: an assumption recorded as a
  rationale, correct on the machine in front of the author, and silent when it
  stopped being true.

  **Which machine, since this ADR has now described three.** The project has
  been developed and run on two: **the AMD desktop** (Radeon RX 9070 XT beside
  two integrated Radeons, 32 cores) and **the XPS 15** (RTX 4050 Laptop beside
  an Intel Iris Xe, 20 threads) — hybrid NVIDIA/Intel again, which is where it
  started. Every measurement in this repository now names its machine.

  The finding that matters for *this* decision: **nothing in the backend is
  vendor-specific.** The vtable slot orders, struct layouts, IIDs and HRESULT
  sign handling are one transcription, and it has been exercised on **NVIDIA,
  Intel, AMD and WARP**. The synthetic parity census comes back identical on
  NVIDIA and AMD — 29 same, 0 differing, 2 declined — and hairlines agree on
  every adapter including the software one, which was not a given: a multisample
  resolve pattern is the vendor's business and two cards need not agree pixel
  for pixel in principle.
- `DXGI_SWAP_EFFECT_FLIP_DISCARD` gives tear-free vsync presentation, which is
  what §30's "smooth camera movement" actually requires.

## COM without a bindings crate

COM is a vtable ABI, not magic. Each interface becomes a `#[repr(C)]` vtable
struct of `unsafe extern "system"` fn pointers, plus a thin wrapper that calls
through the object pointer. The three `IUnknown` slots come first in every
vtable, then the inherited interface's, then the derived one's — that order is
the ABI, and getting it wrong is a silent jump to the wrong function rather than
a compile error.

Mitigation: each vtable is transcribed directly against the SDK header ordering,
and `stage-render-d3d11` runs a start-up self-test that calls a method with a
known answer (`ID3D11Device::GetFeatureLevel`) before anything else is trusted.
This is the risk ADR-0001 flags; the self-test is how a
mis-ordered vtable is found in one second instead of one week.

## Alternatives rejected

**D3D12 / Vulkan** — far more surface area, explicit synchronisation and
descriptor management, for no quality gain in 2D. Vulkan would also be portable,
but the user ruled out a portable GPU abstraction until the model settles, and
Windows is the only machine available to test on.

**OpenGL 3.3** — genuinely less FFI work, since it is a flat C API with no
vtables, and portable. Rejected because Windows OpenGL drivers are a
compatibility minefield, the WGL extension dance is its own tedium, and it is a
dead end on the platform being targeted first.

**Direct2D** — an OS API, so §1 does not forbid it outright, but it *is* an
existing 2D rendering codebase and would supply exactly the path rasterization,
clipping and compositing §1 says we must own. Rejected on charter grounds
rather than technical ones.

## Consequences

The live renderer is Windows-only until ADR-0011's seam is exercised. Because
the software renderer consumes the identical command stream and is the
correctness reference, any future backend is validated the same way D3D11 will
be: diff it against software output over the same commands.
