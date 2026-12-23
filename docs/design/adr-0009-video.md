# ADR-0009: Video decoding via Media Foundation

- **Status:** accepted; **implemented, and not quite where this says**
- **Date:** 2026-08-26; the Media Foundation decoder 2026-10-10
- **Relates to:** AGENTS.md §1, §26, §55

## What was actually built

Recorded here rather than rewritten below, because the decision stands and only
its shape moved. Read the "Interface" section against this.

- The trait is **`Decoder` in `stage-video`**, not `VideoDecoder` in
  `stage-platform`. Everything about *when* a frame is shown turned out to
  belong with the player rather than with the decoder, which left the decoder
  with four questions — size, duration, the frame at a time, and forget what you
  last returned — plus `failure`, so a frame that could not be produced is a
  diagnostic rather than silence. `stage-video` forbids `unsafe`.
- Frames are **8-bit straight RGBA**, not NV12 — see "The first cut asks for
  RGB" below, which is the one place the built thing chose against this text.
- **Media Foundation is written** (2026-10-10), because something needed it: a
  weather model's radon field through a survey day, 841 frames of 1920 x 1080,
  which is 976 MB as a directory of PNGs and 30 MB as an `.mp4`. Until then
  the user did not want videos in a talk and this was the one open item in §55.
  A deck names a file where it used to name a directory, and nothing else in it
  changes — which is the property this ADR exists to buy, and it held: nothing
  above `stage-video` was touched except the two lines that open one.

### Three pieces, and where each lives

```text
stage-platform::media::Reader     the file, through IMFSourceReader      (unsafe, COM)
stage-video::Stream               when a picture is shown                (no unsafe, no platform)
stage-runtime::movie              the dozen lines that join them
```

- **`stage_platform::media`** is hand-written COM against `mfobjects.h` and
  `mfreadwrite.h`, every vtable slot named and the called ones held by
  `offset_of!` tests, as `stage-render-d3d11`'s `sys` does it. `Reader` is a
  plain type — open, size, duration, the next picture, seek — because
  `stage-platform` depends on nothing and so cannot implement a trait from
  `stage-video`. The same shape as `process::Group`.
- **`stage_video::Stream`** is a `Decoder` over a `Source`: pictures that come
  in order, with a seek that lands *at or before*. It owns the worker thread,
  the one-picture read-ahead, the decision to seek rather than read forward,
  and the two modes `Frames` has — wait for a late picture (a recording) or
  hold the last one (a room). It is tested with a scripted source and no
  platform at all, which is where the timing logic should be testable.
- **`stage_runtime::movie`** implements `Source` for the reader, as
  `stage_runtime::supervise` joins a process group to `stage-live`.

### Decisions the code made that this text did not

- **Nothing is linked.** `mfplat.dll` and `mfreadwrite.dll` are loaded by name
  when the first compressed video is opened, and their five entry points found
  with `GetProcAddress`. An import is resolved when a process starts, and a
  Windows "N" edition without the Media Feature Pack has neither file — so
  linking them would mean a deck with no video in it refuses to start there.
  Their absence is a sentence in `check` (§34).
- **The reader stays on the thread that opened it.** COM is initialised per
  thread and must be uninitialised on the same one. `Stream::open` therefore
  takes a function that *builds* the source and runs it on the worker; the
  reader is never moved, and is not `Send`.
- **The first cut asks for RGB.** The source reader is given
  `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` and asked for `RGB32`, so the
  system converts from whatever the codec produces and this project swaps two
  bytes a pixel. Measured on the film above, on the AMD desktop with two other
  jobs running: **19 ms a picture**, of which the byte swap is under 2 — the
  rest is the system's software decode and its conversion. That is inside the
  33 ms a 30-frames-a-second film allows, on a worker thread, and it is not
  comfortable; a 60-frames-a-second 1080p film would not keep up. NV12
  converted in a shader, as argued below, and the hardware decoder (a D3D
  device manager handed to the reader) are the two things that would move it,
  and neither was needed for the film this was built for. **Open** -- until a
  3840 x 2160 film needed it.
- **Now it asks for NV12, and converts on every core.** On a 4K, thirty-a-second
  film the system's conversion was nearly the whole cost: **36.7 ms a picture**
  against 3.2 ms for the decode alone, measured on the desktop above. The film
  could not keep up -- the picture fell a second behind its clock, and a pause
  seemed not to take until the screen caught up. The reader now asks the
  decoder for NV12 and makes RGBA itself (`stage_platform::media::yuv`), using
  the stream's own matrix and range, or BT.709 and studio range as the system
  assumes when it does not say: **6.9 ms a picture** at 4K and 2.4 ms at 1080p,
  within one level of the system's pictures on every film checked
  (`nv12_against_the_system`). RGB32 from the system remains the fallback for
  a decoder that offers no NV12. The shader and the hardware decoder are still
  the next steps, and are no longer needed to keep a 4K film on its clock.
- **Time is measured from the first picture.** Both files this was written
  against stamp their first picture one frame in (1/30 s and 1/12 s). `Stream`
  starts its clock at the first picture a source produces, so picture *n* of a
  steady film is due at *n* / rate exactly as frame *n* of a directory is —
  which is what lets one test ask both decoders for the same film and require
  each picture to be nearer its own frame than either neighbour.
- **The picture is the display aperture**, not the decoded block: 1080 rows
  are decoded as 1088. The reader crops by `MF_MT_MINIMUM_DISPLAY_APERTURE`
  when the type carries one, and walks rows by the buffer's own pitch
  (`IMF2DBuffer`), negative for a bottom-up image.

### Not done, and said

- **Sound.** Only the first video stream is selected. §26 says "eventually".
- **`ComPtr` exists twice**, in `stage-render-d3d11::com` and, smaller, in
  `stage-platform::media`. The renderer sits above the platform crate, so its
  version cannot be used from below; moving it down is a change to the GPU
  backend that did not belong in the same commit as a new subsystem.
- **Rotation and non-square pixels** (a phone's film) are not read.
- **What a machine can decode is that machine's business.** H.264 in an
  `.mp4` is the one every Windows has; HEVC needs a store extension, and a deck
  that names one opens with the reason in `check`.

## Context

§26 requires a `Video` scene node with play, pause, seek, looping and current
time, occupying an arbitrary rectangle rather than being a special full-screen
mode. §1 forbids depending on an existing presentation, typesetting, rendering
or graphics codebase, while permitting operating-system APIs.

## Decision

Use **Media Foundation's Source Reader** (`IMFSourceReader`) through
hand-written COM, in `stage-platform`. Do not implement video decoding.

## Why this is not a violation of §1

§1's concern is that the project must own its *presentation* architecture — the
document model, layout, scene graph, rendering abstraction, animation,
interaction, live data and export. A video codec is none of those. Specifically:

- **H.264/HEVC are not presentation logic.** Implementing one from scratch is
  re-implementing a video codec, which teaches nothing about presentation and
  owns nothing §1 asks us to own.
- **Media Foundation is an OS API**, in the same category as Win32 and D3D11,
  both already accepted in ADR-0003 and ADR-0004.
- **Patent licensing.** H.264 and HEVC are encumbered. The OS decoder is
  licensed; a hand-written one would not be.
- **Hardware decode.** MF dispatches to the GPU's fixed-function decoder. A CPU
  decoder would spend a core per video and undermine the 60 FPS budget of §30.

What the project *does* own is everything around it: the `Video` scene node, its
identity and bounds (§17), the frame clock and its relationship to the
presentation timeline (§21), texture upload, and how a video composites with
transforms, clipping and the camera. The decoder is a frame source behind an
interface, nothing more.

## Interface

`stage-platform` exposes a `VideoDecoder` trait: open, seek, and
`next_frame(presentation_time) -> Option<Frame>` where `Frame` is a pixel
buffer with a format and a timestamp. Media Foundation is one implementation.
A test implementation that emits generated frames is another, so video scene
nodes are testable headlessly with no media file and no COM.

Frames are requested in **NV12** and converted to RGB on the GPU in a shader
(or on the CPU for the software renderer), avoiding a full-frame colour
conversion per frame on the CPU in the live path.

## Timing

Video time is slaved to the presentation clock, not the wall clock. That is what
lets §22 recording (§59) replay deterministically: at export or capture time the
clock is stepped rather than read, and the video advances in lockstep with
animations.

## Consequences

The removal cost, should it ever be needed, is one trait implementation. Nothing
above `stage-platform` knows Media Foundation exists — which is the same seam
ADR-0011 relies on for a second platform.

## Update, 2026-10-23: a Mac reads films through AVFoundation

`crates/platform/src/macos/media.rs`, selected in place of the Media
Foundation reader on macOS, with the same four answers. An `AVAssetReader`
hands over NV12 from the system's decoder -- hardware on Apple silicon -- and
the colour is made by `stage_platform::yuv`, the conversion the Windows reader
uses. H.264 decoding is bit-exact by its standard, so the two systems reach the
same pixels: the radiometric talk's 31 states, its two 4K films included, are
identical in every channel on Windows and on a Mac. `yuv::Nv12` gained a
`chroma_pitch`, because a Mac's two planes are two blocks, not one.

- **Seeking is starting again.** An `AVAssetReader` cannot be moved, so a seek
  replaces it with one whose time range begins there; it hands over the picture
  showing at that time first, which is "at or before".
- **Every picture, as Windows has it.** A file's pictures are commonly stamped
  from one interval to exactly the length its header gives, so the last starts
  where the presentation ends. AVFoundation honours the edit and drops it;
  Media Foundation ignores edits and does not. The reader opens the file as an
  `AVMutableMovie` and rewrites the video edit to the media's own presentation
  range from zero: 24 pictures of the example film and 841 of each talk film,
  as on Windows. Times then run from zero; the stream measures from its first
  picture on both systems, so nothing above notices.
- Measured on an M2 with the 4K morning film: never behind the clock at 1x, 2x
  or 4x, the decoder busy 35% of the time at 1x.
