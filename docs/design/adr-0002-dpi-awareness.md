# ADR-0002: Per-monitor DPI awareness is set before any window exists

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §4.1 (logical coordinate system), §30 (high-DPI)

## Context

§4.1 requires that a presentation authored at 16x9 inches renders correctly at
1920x1080, 2560x1440, 3840x2160 and arbitrary window sizes "without changing
logical layout". §30 lists high-DPI displays as a renderer requirement.

Measured on the development machine during Phase 0:

```
before SetProcessDpiAwarenessContext:  1536x960  @  96 DPI
after  SetProcessDpiAwarenessContext:  1920x1200 @ 120 DPI
```

Windows silently lies to DPI-unaware processes. An unaware process is handed
virtualized coordinates and its output is then bitmap-scaled by the compositor —
which would blur every glyph and defeat §63 ("don't bake pixels too early")
without producing any visible error.

## Decision

`stage-platform` calls `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` as
its first action, **before any window is created**, and treats failure as fatal
with a diagnostic rather than silently continuing in virtualized mode.

All window and input geometry crossing the platform boundary is in **physical
pixels**. Conversion to the logical 16x9-inch presentation space happens in one
place, in the camera/viewport transform, per §32 ("never scatter unit conversion
throughout rendering code").

`WM_DPICHANGED` is handled: the runtime updates the viewport scale and honours
the suggested window rect, so dragging between the laptop panel and an external
projector is correct without relayout. The rect is read through the system rather
than by following the pointer (`docs/architecture/platform.md`).

## Consequences

The logical presentation coordinate system is fully decoupled from device
pixels, which is what makes §18's camera zoom resolution-independent rather than
a bitmap magnifier.

Testing note: because the software renderer is headless it never observes DPI at
all — it rasterizes the logical space at a caller-chosen scale. This is a feature.
It means golden-image tests are immune to whatever display the machine happens to
have, and it is why the software renderer is the verification substrate.
