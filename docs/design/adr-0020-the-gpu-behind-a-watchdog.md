# ADR-0020 — The GPU behind a watchdog

**Status:** accepted
**Date:** 2026-09-08

## Context

On 8 September 2026 the author's deck froze twice on the development machine
(Windows 11, AMD Radeon RX 9070 XT, driver 32.0.22042.14002, with a Parsec
Virtual Display Adapter installed and no monitor on it). The first time a few
seconds into zooming a figure; the second time it "could not be closed after
starting", and Task Manager hung. The author's words:

> *"This presentation software needs to be made super robust. It can never
> crash during a live presentation. It would be worth a major refactor if it
> would improve reliability."*

What had happened was established with probes rather than inferred:

- Each frozen deck was a process that had **exited** (`HasExited = True`) with
  **one thread left**, in a kernel wait, immune to `taskkill /F`, to
  `Stop-Process -Force` and to Task Manager. Only a reboot clears such a
  process.
- The first freeze was a driver call — almost certainly `IDXGISwapChain::Present`
  or an upload during the zoom — that never returned.
- Once one process had wedged, **every** later Direct3D user wedged at
  **device creation**: seven configurations of a bare present loop (flip and blt
  models, vsync on and off, a visible, a cloaked and an off-screen window) all
  stuck inside `D3D11CreateDeviceAndSwapChain`, before a single present. That is
  why the second deck "could not be closed after starting": it never got past
  creating its device. The software renderer, which needs no driver, ran fine
  on the same machine at the same time.

So there are two facts to design against. **A driver call can block for ever**,
and nothing in user space can make it return. And **the state persists**: a
wedged driver stays wedged for every process until a reboot.

## Decision

**Every Direct3D call a presentation makes is made on a worker thread the
frame loop can abandon, and every request to that thread is waited for with a
deadline.** A worker that misses its deadline is given up on — never joined,
never spoken to again — and the frame loop swaps to the software renderer for
the rest of the session, through the same path a lost device already took.

Concretely (`stage_runtime::guard`):

- `GuardedGpu` implements the runtime's `Renderer` trait. It owns a channel to
  a thread that owns the `Presenter`. `resize`, `draw` and `present` are each
  one request and one reply; the reply is awaited with `recv_timeout`.
- Device creation happens on the worker too, awaited for **10 s**. A device
  that has not come up by then is reported as *"the Direct3D device did not
  come up within 10 s; the driver is not answering"*, and the deck opens in
  software. On the jammed machine this is exactly what happens: the window
  appears eleven seconds after launch and says why, where before it never
  appeared and could not be killed.
- The first frame gets **10 s** (shader compilation, first present); every
  later call gets **2 s**. Two seconds is a hundred frames late — a talk that
  has already stopped moving — and waiting longer buys nothing a presenter can
  see.
- A missed reply sets the guard *dead*, and every call after that fails
  **immediately**, so a frame loop that has not yet swapped renderers cannot
  wait a second deadline out on a thread already known to be gone.
- The error is `stage_platform::Error { call: guard::NO_ANSWER }`, and
  `backends::device_lost_note` turns it into *"d3d11 stopped answering within
  2 s; presenting in software"* — so the existing `surviving!` recovery in the
  frame loop handles it with no new branch.

### What crosses the thread boundary is owned

The frame loop records the scene into a `RenderList` on its own thread —
recording is pure CPU — and hands the worker `RenderList::to_owned()` together
with a clone of the `TextureCache`. Two changes made that possible:

- `RenderCommand` and `ClipShape` hold `Held<'a, _>` -- a borrowed reference or
  a boxed copy, pointer-sized either way -- rather than `&'a _`; `to_owned()` copies the geometry and boxes the
  image handles. The cost is proportional to the slide's geometry — a few
  hundred kilobytes for a dense one — against a sixteen-millisecond frame.
- `TextureCache` holds `Arc<Texture>`, so a snapshot is a map of handles;
  writes use `Arc::make_mut`, so a sharpening update racing an abandoned
  worker copies one texture rather than racing it.

An abandoned worker therefore owns everything it might still be looking at.
The frame loop can change its scene, drop textures, or exit with nothing
dangling. **No lifetime is erased and no `unsafe` was added to the runtime.**

### The swapchain lives in a child window

A flip-model swapchain bound to a window takes over that window's picture; GDI
painting into the same client area is not seen while the swapchain lives. A
wedged worker keeps its swapchain alive for ever. So the swapchain is created on
a **child window** (`stage_platform::GpuSurface`) filling the client area,
transparent to the mouse (`HTTRANSPARENT`) and never focused; the guard owns it;
dropping the guard destroys it. `DestroyWindow` is a `user32` call that does not
go through the display driver — checked on the jammed machine, where windows
could still be made and unmade while no device could — and once the child is
gone the parent is a plain GDI surface for the software renderer.

### The next run is told

A driver that stopped answering stayed that way until a reboot on the machine
it was seen on. So when the fallback was for *no answer* (not for a lost
device, which is a moment), the deck's `resume:` line carries `--software`, and
the watcher's replacement starts in software at once rather than spending ten
seconds finding out on every save.

## Consequences

- **A presentation cannot be taken down by the driver.** It can be slowed by
  one hitch of at most two seconds (ten on the first frame), after which it
  continues in software at about twelve milliseconds a frame.
- **A husk may remain.** A thread wedged in the kernel keeps its process alive
  as a one-thread husk after `main` returns. `process::exit` was considered and
  rejected: `ExitProcess` can itself block on such a thread, which would turn a
  clean return plus a husk into a hung exit. The husk is tolerated by the
  watcher's bounded reap (§58), is enumerable by Task Manager (checked: thirteen
  of them, all listed promptly), and is cleared by the next reboot.
- **The tests must not be able to wedge the runner.** Every test that creates a
  real device first asks `stage_render_d3d11::driver_answers`, a bounded probe
  on its own thread, and stands down with a `SKIP:` line when the driver does
  not answer. On a healthy machine the probe costs one device creation per test
  binary.
- **`GpuRenderer` remains** for the tests that compare the GPU against the
  software renderer pixel for pixel (`read_back`), which a guarded renderer does
  not offer. Nothing in a presentation uses it.

## What was rejected

- **Timeouts inside the driver calls.** There are none; `Present` and
  `CreateDevice` have no deadline parameter, and `DXGI_PRESENT_DO_NOT_WAIT`
  covers only a full present queue, not a driver that has stopped.
- **Recreating the presentation window on fallback.** Too much of the frame
  loop holds the window; the child surface achieves the same effect with one
  `DestroyWindow`.
- **Avoiding the wedge by configuration.** All seven present configurations
  wedged identically on the jammed machine. The trigger of the *first* wedge is
  a driver fault this project cannot see into; the defence has to hold whatever
  the trigger was.

## Amended the same evening: what the wedge actually was

After the machine was rebooted, one present probe was run before anything else.
It created its device on the RX 9070 XT in a few milliseconds, presented its
first frame in **0.4 ms**, and then took **2001–2014 ms for every present after
that**. Not a hang: half a frame a second, which a presenter cannot tell from
one. Killing that probe left a thread inside `Present`, and from that moment
every device creation on the machine wedged again — the same jam as the
morning, reproduced from a clean boot in under a minute.

`Win32_VideoController` then said why. **The monitor is attached to the
integrated Radeon, not to the RX 9070 XT.** The Dell P2723QE sits on the
iGPU's HDMI at 3840 × 2160; the 9070 XT reports no display mode and no output.
ADR-0016's policy picks the adapter with the most dedicated memory, so every
frame was drawn on a card with no screen and had to cross to the other adapter
through the compositor to be seen. On this driver that crossing costs two
seconds a present, and a thread terminated in the middle of it takes the
driver's device creation down with it.

So the causal chain, in full:

1. the adapter policy chose a card that drives no display;
2. every present became a two-second cross-adapter copy — the "freeze";
3. the watcher killed the crawling deck, leaving a thread inside `Present`;
4. that husk jammed device creation for every later process until a reboot —
   the "cannot close after starting".

Three consequences for the decision above, none of which reverse it:

- **The adapter policy now prefers a card that drives a display**, and only
  then memory (`adapter::preference`; ADR-0016 amended). On this machine that
  is the integrated Radeon, which draws a slide in a few milliseconds. The
  chosen adapter's line on the overlay says *"(drives no display)"* when the
  policy had no better choice or `--adapter` overrode it.
- **The guard finishes the worker's current call before the process moves on**
  (`EXIT_WITHIN`, three seconds), because ending a thread mid-present is what
  jammed the driver. A wedged worker is still abandoned after the bound.
- **The watchdog stays**, and is now known to be necessary rather than merely
  prudent: the 2 s present is a real thing a driver does, and step 4 is a real
  thing killing it does. A slow present trips `ANSWER_WITHIN` and the talk
  continues in software; a jammed creation trips `CREATE_WITHIN` and the talk
  opens in software. Neither can hang a window any more.

What is still not known is whether the two-second present is the AMD driver's
cross-adapter path in general or this machine's in particular (the Parsec
virtual display adapter is still installed). The fix does not depend on the
answer: a presentation renders where the display is.

**Measured after the policy change, same session, 9070 XT still jammed.** The
probe on the integrated Radeon: 16.7 ms a present, worst 47 ms over 120 frames,
clean exit. The guarded deck presents on it, reaches `ready`, quits on its order
in about a hundred milliseconds. Every GPU test target ran on it rather than
skipping. Device creation on the adapter that drives the display works while
device creation on the blind card is jammed: the jam is per adapter, which is
one more reason the policy is the fix and the watchdog is the insurance.

**Why it appeared now.** Direct3D became the default renderer in the commit
before blending. Until then a talk drew in software unless `--gpu`
was typed, so ADR-0016's memory-first choice had never been asked to present
through a card with no monitor. On the XPS 15, whose RTX 4050 also drives no
panel, cross-adapter present is the supported hybrid path and measured 0.73 ms;
the AMD desktop's is not. The new policy will choose the Intel part on the XPS
too; `--adapter` is the override.

## Amended again: the concrete cause, and the fix that is not a timer

The author's objection, verbatim: *"A timer is not the right solution. We need
to figure out why these presentations are consistently not finishing."* The
answer came from `dxdiag`, which reports the kernel's classification of each
adapter: **Hybrid Graphics GPU: Not Supported** for both AMD parts. Windows
supports rendering on one GPU and displaying on another only in a *hybrid
system* (`docs/design/adr-0016-adapter-selection.md`, third amendment); this
desktop is not one, so a swapchain on the 9070 XT presenting to the monitor on
the integrated Radeon is not a slow configuration but an unsupported one. The
two-second present, the device creation that never returned afterwards, and a
second run of the adapter-cost test that never finished — all of it was the
drivers improvising a path the OS does not define.

So the fix at the root is to read the classification and never take that path:
`Adapter::presentable`, the policy leaving such a card out, and `--adapter`
refusing it with the reason. The watchdog stays for what it was built for — a
driver that stops answering on a path that *is* supported — and the deadlines
in the adapter-cost test that were written this evening are gone, replaced by
the OS's own answer to "can this card present here?".

What is still true and still outside this project: the mixed AMD driver
versions and the Parsec virtual display are both things the author can change
on the machine, and either might be the reason the improvised path is as bad
as it is. Neither changes the decision, which is to stay on supported paths.
