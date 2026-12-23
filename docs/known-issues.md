# Known issues

What is known to be wrong or missing. Delete a line when it is fixed; what was
decided on purpose is in `docs/design/` instead.

## Behaviour

- **Mixed sizes or fonts on one line are not aligned on their baselines**, and
  the largest run's line height reaches the lines after it.
- **A very small file can ask for a great deal of work.** An SVG with thousands
  of curves in one path, or an image that decompresses to the size limit, takes
  seconds and gigabytes. Open decks and figures you trust.
- **Very deep nesting overflows the stack** before anything is reported: some
  two hundred `boxed()` inside one another.
- **Geometry that is not a number passes `check`**, and the object is missing
  from the slide.
- **A PDF holds its figures at full resolution**, so a deck of photographs makes
  a large handout.
- **`package` does not follow a script's imports.** It copies the program a deck
  names and says that the rest is yours to copy.
- **SVG styling by `<style>` and `class` is not read**, only attributes, so many
  files from Inkscape or Wikipedia draw in black.

## Missing

- A glyph atlas on the GPU: text there is drawn as filled outlines.
- A GPU renderer on macOS, and colour emoji there. The software renderer
  presents. `docs/design/adr-0011-cross-platform.md` lists the other
  differences.
- Linux. The libraries are mostly portable; there is no window.
- Sound in videos.
- In plots: a second y-axis, and colour-mapped grids with a colour bar.

## Tests

- `the_same_scene_reads_the_same_every_time`, in
  `crates/render-d3d11/tests/timing.rs`, compares GPU timings and can fail on a
  laptop or a busy machine. Run it again by itself before believing it.
