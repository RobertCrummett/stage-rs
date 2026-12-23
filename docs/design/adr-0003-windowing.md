# ADR-0003: Raw Win32 windowing

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §22, §29, §39; ADR-0001, ADR-0002

## Context

Phase 2 needs a window with resize, close, keyboard, mouse and a frame loop.
ADR-0001 forbids third-party crates, so the choice is which OS surface to use,
not which library.

## Decision

`stage-platform` owns a `Window` built on `CreateWindowExW` with a
`WNDCLASSEXW`, a hand-written `WndProc`, and a `PeekMessage`-driven loop.

The message loop is **pump-then-render**, not `GetMessage`-blocking:

```text
loop {
    while PeekMessageW(.., PM_REMOVE) { TranslateMessage; DispatchMessageW }
    if quit { break }
    app.frame(now);          // update, animate, render, present
}
```

§30 requires a stable 60 FPS frame loop, and a blocking `GetMessage` loop only
wakes on input — animations and live-data updates would stall between events.

`WndProc` does **no application work**. It translates messages into a
`PlatformEvent` enum pushed onto a queue drained by the runtime. This keeps
§22's "do not hard-code all interaction behavior into the rendering loop" true
by construction, and avoids reentrancy: Windows calls `WndProc` recursively
during modal resize/move loops, so doing work there would re-enter the renderer.

## The modal-loop problem, and an honest correction

This ADR originally claimed that a `WM_TIMER` started on `WM_ENTERSIZEMOVE`
would "keep frames flowing" during a window drag. **That was wrong**, and
implementing the window exposed why.

`WM_ENTERSIZEMOVE` and `WM_EXITSIZEMOVE` bracket a modal loop in which Windows
never returns to our `PeekMessage` pump. A timer does cause `WM_TIMER` to be
*dispatched* during that loop — but it is dispatched **to `WndProc`**. So the
timer only helps if `WndProc` renders, which directly contradicts this ADR's own
rule that `WndProc` performs no application work.

There is no way around that: to draw during a modal loop, application code must
run inside the window procedure. Every toolkit that renders during a resize does
exactly this.

The resolution, rather than pretending otherwise:

- The rule stands as written for **event translation**, which is what actually
  needs to stay reentrancy-safe. `translate` is a pure function and `WndProc`
  only queues its result.
- Rendering during a modal loop is a **deliberate, documented exception** to be
  added in Phase 3, when there is a renderer to call. It needs a frame callback
  stored beside the event queue, invoked both by the pump and by `WM_TIMER`, with
  the reentrancy hazard handled explicitly — that design belongs with the
  renderer, not guessed at in advance.
- Until then the window simply does not repaint mid-drag. `Window::in_size_move`
  reports the state so the runtime can tell the difference, and the timer is not
  installed, because installing one that nothing services would be cargo cult.

## Alternatives rejected

**A cross-platform windowing crate** (winit and similar) — excluded by ADR-0001,
and §29 wants the parser not to know about window handles anyway; a portable
window abstraction is one of the things §1 says we should own.

**UWP/WinRT or a XAML host** — pulls in a component model and a compositor we
would then be fighting for control of the swapchain and the frame clock.

**`GetMessage` blocking loop** — simpler, but incompatible with §21 animation
and §24 live data as described above.

## Consequences

Roughly 300 lines of `extern "system"` declarations plus a `WndProc`. All Win32
types are declared locally in `stage-platform`; nothing above it sees an `HWND`.
When a second platform arrives (ADR-0011), `PlatformEvent` and `Window` are the
seam, and neither changes.

## Update, 2026-10-23: the second platform, and the seam held

A Mac window is `crates/platform/src/macos/window.rs`, selected in place of
this module by `lib.rs`; `PlatformEvent` and `Window` did not change, and
nothing above `stage-platform` knows which one it has. It is AppKit through the
Objective-C runtime, declared by hand as Win32 is here (`macos/objc.rs`):
`objc_msgSend` cast to each call's exact signature, because on arm64 a variadic
call puts its arguments where no method looks.

- **The pump is the same pump.** `poll_events` takes every queued `NSEvent`
  with a date already past, never blocking. Keys, the mouse and the wheel are
  read off each event before it is dispatched, so no view of ours exists to
  receive them; mouse events are then dispatched (the title bar drags, the
  edges resize) and key events are not (an unhandled key beeps). Size, scale
  and focus are compared once per pump. The close button asks a delegate,
  which says no and records it: `CloseRequested`, as for `WM_CLOSE`.
- **Units are Windows'.** Events and sizes in physical pixels from the
  content's top left; `WindowConfig` and `placement` in points with the
  position from the main screen's top left, so they round-trip as here.
- **Keys:** letters by the character typed (layout-aware, like virtual-key
  codes), everything else by position. Command is control, so command-Q is the
  control-Q that quits and the `resume:` line still prints.
- **Fullscreen is borderless**, as here, not a Mac's animated move to a Space:
  that cannot be asked whether it has finished and cannot start a window that
  is not yet shown, which the reload handover needs. The menu bar and Dock
  hide while it covers the screen.
- **The surface** sets the content view's layer to a `CGImage` of the frame
  inside an explicit transaction: synchronous, as `StretchDIBits` is, where
  `drawRect:` would draw on the next turn of the run loop. BGRA, tagged sRGB.
- **The modal-loop problem has a Mac form.** Live resize runs AppKit's own loop
  until the mouse is let go; the frame stretches meanwhile and snaps after.

Checked without anyone looking at the screen, by a program of its own on the
main thread (`crates/platform/tests/cocoa.rs`, `harness = false`): posted
`NSEvent`s come out as the bindings name them, a frame reaches the layer byte
for byte, and the window as composited -- read back by the program, which may
read its own windows -- shows it exactly. `crates/runtime/tests/
presenting_on_a_mac.rs` does the same for a whole slide through the runtime's
software renderer: zero pixels apart from `render`, which is itself the same
on a Mac as on Windows. Not checked: how it looks on a Retina panel, how live
resize feels, and the handover's flash -- a person at the Mac's screen.
