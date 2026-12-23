# Video

AGENTS.md §26, §55; ADR-0009.

---

## Not a mode

§26 is explicit that a video must not be a full-screen subsystem the runtime
switches into, and that is the decision everything else follows from. A video is
a **rectangle in the layout**: placed like a figure, scaled by its aspect ratio,
under the camera, clipped by whatever clips it, composited with whatever is over
it, and exported to PDF as the frame that was showing.

```text
    decoder  ─►  frame  ─►  texture  ─►  scene node
```

Only the first arrow is new. A frame is written into a texture the same way a
live image is (§24), and from there it is drawn by the code that draws images —
which is why `NodeKind::Video` and `NodeKind::Image` carry the same fields.

The node kind is separate anyway, because §26 asks the scene to *contain* a
video: an inspector should be able to say what a node is, and PDF export has to
know that what it is writing is one frame of something moving.

## What this project owns, and what it does not

ADR-0009 draws the line and it is worth restating: **a codec is not presentation
logic**. H.264 is patent encumbered, every operating system ships a licensed
hardware decoder, and §1 permits OS APIs while forbidding dependence on someone
else's *presentation* architecture.

So `stage-video` owns:

- what a frame is,
- when it should be shown — `Player`, with play, pause, seek, loop and current
  time,
- and `Decoder`, a trait with five methods — size, duration, the frame at a
  time, forget what you last returned, and what went wrong.

Three decoders exist:

- **`Frames`**, a directory of numbered PNG or JPEG images. Not a stopgap: a
  simulation writes frames, and a scientist showing an evolving model usually
  has a directory of PNGs long before they have an MP4. It uses this project's
  own image readers, so it works wherever the runtime does.

  **Ordered by the number at the end of the name**, when every file has one:
  `frame-2.png` before `frame-10.png`, whatever the padding. Sorting by name was
  the original rule, defended on the grounds that a stray file should be an
  obvious mistake rather than a silent reordering — but the *ordinary* case is a
  simulation writing `frame-1` through `frame-100`, and by name that plays 1,
  10, 100, 11, 12 and says nothing. Padding fixes it and nobody remembers to.
  Where even one file ends in something other than a number the order falls back
  to the name, because then there is no numbering to honour; that is the case
  the original argument was really about, and it still holds.

  **The rate is checked when the sequence is opened.** `1.0 / fps` becomes a
  `Duration`, and `Duration::from_secs_f64` *panics* on a value that is not
  finite or does not fit — so a rate of `1e-20`, which is an ordinary thing to
  fall out of a division in a deck, took the talk down from inside a decoder.
  Zero used to mean "an hour a frame", silently, which is not what anybody who
  typed it meant either. Anything that is not finite, or outside 0.001 to 10000
  frames a second, is now a diagnostic naming what was asked for (§34).
- **`Generated`**, which computes its frames, so everything above can be tested
  with no media file, no platform and no fixture in the repository.

- **`Stream`**, for a video that can only be read forwards: a compressed
  file. Its pictures come from a `Source` — two methods, the next picture and
  "start again from at or before here" — and `stage-video` does not know what
  that is. On Windows it is `stage_platform::media::Reader`, which is
  `IMFSourceReader` through hand-written COM, joined to the trait by
  `stage_runtime::movie`; in the tests it is a list of colours.

  **The source lives on a thread of its own**, for two reasons: a 1080p picture
  is about twenty milliseconds to decode, and a platform decoder may belong to
  the thread that made it (COM's does), so `Stream::open` takes a function that
  *builds* the source and runs it there.

  **A few pictures ahead, never more.** The only way to know the showing
  picture is still the right one is to know when the next starts, so the
  stream holds that one too, and three more reads are in flight behind it;
  memory is five pictures whatever the length of the film, and the reader's
  own one decoded ahead and two idle pictures' storage (see "A 4K film at
  its own rate", below). It was one read, which capped a film at one new
  picture per frame drawn — see "Faster than the display", below.

  **A seek lands at or before**, on a key frame, and the stream reads forward
  from there. Going back always seeks. Going forward seeks only past two
  seconds, which is beyond the distance between key frames in anything an
  encoder writes by default — and the picture that comes out is the same
  either way, which a test holds, because §59 needs it to be.

  **Time is measured from the first picture.** Encoders often stamp it a frame
  in. A film whose pictures run from 0.033 s to 28.033 s is, to anybody
  watching, a film that runs from 0 to 28.

A deck does not choose between these. `video("clip")` names a directory and
gets `Frames`; `video("clip.mp4")` names a file and gets a `Stream`; the test is
whether the path is a file, and nothing after it knows the answer.

## Time arrives as an argument

Nothing in the player reads a clock. The runtime advances a video by the same
duration it advances an animation by, so a video moves in lockstep with
everything else — and §59's deterministic recording can step the clock rather
than read it and get the same frames every time. The tests need no sleeping,
which is the visible consequence.

## What costs what

`Decoder::frame_at` returns `None` when the frame has not changed. A
ten-frames-a-second animation shown at sixty uploads a texture ten times a
second rather than sixty, which is the difference between a video costing
nothing and costing a core.

Only videos on the slide being shown are advanced. A deck with a clip on every
slide would otherwise decode all of them for the length of the talk, for nobody.

**And the decode itself happens ahead of the frame that needs it.** A 1080p PNG
is ten to thirty milliseconds to decode and a frame at 60 Hz is sixteen, so
decoding on the drawing thread meant a video dropped a frame every time it
advanced — the one cost `frame_at` returning `None` was supposed to be avoiding,
paid on the sixth call instead of on all six. `Frames` keeps a worker thread and
asks it for frame *n+1* as soon as frame *n* is handed over, which at ten frames
a second gives it a hundred milliseconds for a job that takes thirty.

The default is **deterministic and not merely fast**: a frame the worker has not
finished is decoded on the calling thread rather than waited for or skipped, so
what comes out never depends on how quick the machine was. That is what keeps
§59's byte-identical recording byte-identical, and it is never worse than the
old behaviour — the worst case is the decode that used to happen every time.

`hold_when_behind`, on `Frames` and on `Stream` alike, asks for the other
trade, and is **for a presentation only**: hold the previous picture and take
the new frame when it arrives. A video a thirtieth of a second behind is
invisible in a room; a frame loop stalling on a decode is not. It must never be
used by `record`, where what is produced would then depend on a worker thread's
timing. `Session::for_presenting` is what turns it on, and only that — a
session made any other way waits, which is what every headless verb gets.
(This paragraph said for a long time that nothing turned it on. Something did.)

### Faster than the display

Reported from a talk (2026-10-22): sped up with `+`, a 1080p film at thirty
pictures a second, which draws its own clock as a bar along its foot, showed
the bar's mark crawling and then jumping.

The cause was `Stream` keeping **one** read in flight. Under
`hold_when_behind` a frame could take only the picture that had arrived since
the frame before, so a film was never shown faster than the display drew,
whatever its speed said. At four times its speed the film wants a hundred and
twenty pictures a second and got sixty: it fell behind the clock until it was
two seconds behind, was sought forward to catch up, and fell behind again.
`stage_runtime::movie`'s probe (`played_at_speed`, ignored, reads the file
named by `STAGE_VIDEO`) plays a real file the way a talk does, at 60 Hz in real
time, and measured it on that film:

| speed | before: behind by, worst | sought | after: behind by, worst | sought |
|---|---|---|---|---|
| 2× | 2 pictures | 0 | 0 | 0 |
| 4× | 65 | 8 | 53–67 | 0–5 |
| 8× | 88 | 11 | 76–86 | 8–9 |

Now three reads wait behind the next picture, and a frame takes every picture
that is due. Where the decoder keeps up, the film is on the clock; where it
cannot, the film still falls behind and is still sought. The figures for 4×
vary from run to run because that is where this film sits on the limit.

**The decoder is now the limit**: Media Foundation takes nine to ten
milliseconds a picture for this film on the AMD desktop — decode and its
conversion to RGB — so about a hundred pictures a second, which is a 1080p film
at thirty a second played at three times. The copy into RGBA is about a
millisecond of that.

Measured and **not** adopted: `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`
in place of `..._ENABLE_VIDEO_PROCESSING` took the same film to 2.6 ms a
picture. But it makes Media Foundation create a Direct3D device (WARP, the
software one — no hardware driver was loaded) where the plain converter loads
no Direct3D at all, and its pictures are not the same: on that film the worst
channel differed by 109 levels and 13% of channels differed at all, mean 0.27;
on `examples/assets/wavefield.mp4`, 57 at worst. That is a change to what a
film looks like, and it is the author's to make rather than a bug fix's.

### A 4K film at its own rate

Reported from the radon talk (2026-10-27): its two 3840 x 2160 films
"still render a little glitchy sometimes". The morning film, at thirty
pictures a second, jumped at about 07:00 -- it had fallen two seconds behind
and was sought ahead -- and the day film had been rendered at fifteen a
second because, its slide's comment said, the deck could not keep thirty 4K
pictures a second.

It could not, and the decoder was the least of it. Measured in the deck
itself -- a copy of the talk built against the engine with timing written
out per stage, in a window of its own at 3840 x 2160 device pixels, on the
integrated Radeon that drives this machine's 59.94 Hz display -- a picture
cost, one stage after another, with a MATLAB pool running on 20 of the 32
cores throughout (memory-bound, so every copy below is slower than on a
quiet machine; the quiet figures are given where they were taken):

| stage, per 4K picture | thread | cost | what it was |
|---|---|---:|---|
| premultiplying a copy | the one that draws | 18 ms quiet, 52 to 66 loaded | the texture copied the 33 MB picture to premultiply it, though an opaque pixel premultiplies to itself |
| `IMFMediaBuffer::Lock` | the reader's | 1 to 3 quiet, 13 loaded | the lock hands over a contiguous copy of the decoder's rows, made for the asking |
| conversion to RGBA | the reader's, on 8 cores | 12 to 35 | into storage made new for every picture, faulted in page by page |
| `CreateTexture2D` | the GPU worker | 4 to 25 | a new 33 MB texture on the card for every picture |
| level one, below half size | the GPU worker | 46 to 104 | `resample`, general and on one thread, for every picture of a film drawn under 1920 pixels across |

So the morning film was drawn at nine pictures a second and sought ahead five
to seven times in thirty seconds; in a window under 1920 pixels across, six a
second. What was done, each a commit:

- An opaque picture becomes a texture **over its decoder's own buffer**
  (`Frame::opaque`, `TextureCache::insert_shared_rgba8`,
  `Texture::from_opaque_rgba8_shared`). A texture's levels are shared
  storage. The pixels are the same.
- The NV12 rows are converted **where the decoder wrote them**
  (`IMF2DBuffer2::Lock2DSize`, checked against the extent it reports), not
  from the copy `Lock` makes. Under load, a reader that only copied the rows
  out went from 22 pictures a second to 40 for that alone.
- A film's next picture is **written into a texture of an earlier one**
  rather than a texture made for it: writable textures, two of them going
  round, so the one written was last drawn for the picture before the one
  showing (render-d3d11.md, "A replaced texture is written into"). Copied
  in on up to eight cores.
- A level **exactly half** the one above it is made by `halve`, which is
  `resample`'s arithmetic at a ratio of two, in the same order on the same
  `f32`s, on up to eight cores: the same bytes, held by a test, in 9 to 16 ms
  where `resample` took 46 to 104.
- A picture is converted into **the storage of one nobody holds any more**
  (`yuv::to_rgba_into`, `Reader::read_into`, and `movie`'s `Pictures`, which
  holds a reference to every picture it hands out so that the last one let
  go of is never the drawing thread's).
- A picture is **converted while the next is decoded**. With the copies
  gone, the two waits in a row were 13.5 ms of decoding and 15 of converting
  under load, so the reader made exactly thirty pictures a second and a film
  that fell behind at its start stayed most of a second behind. The read
  ahead happens on the reader's thread; only the locked rows are read by
  the cores.

The same deck, the same windows, before and after, run one after the other
under the same load (the MATLAB pool on 20 to 22 cores; "held" is a picture
on screen for its own time to within half a refresh, as the frame loop
measures it):

| | morning, 30/s, 4K | | day with wind, 15/s, 4K | | morning, 1916 x 1078 window | |
|---|---:|---:|---:|---:|---:|---:|
| | before | after | before | after | before | after |
| pictures shown a second | 9.4 | 23.1 | 10.9 | 15.0 | 6.5 | 27.9 |
| pictures skipped | 540 | 159 | 115 | 0 | 576 | 23 |
| sought ahead | 5 | 0 | 0 | 0 | 6 | 0 |
| held for its own time | 0% | 64% | 19% | 99.5% | 0% | 98% |
| the drawing thread, a picture | 64 ms | 0.0 | 60 | 0.0 | 62 | 0.9 |
| the GPU worker, a picture | 24 | 18 | 22 | 12 | 69 | 21 |
| the reader, a picture | 35 + decode | 25 | 34 + decode | 19 | 33 + decode | 20 |

With the pool on 12 to 14 cores, the same three were 715 of 735 pictures
held with 15 skipped, 415 of 415, and 750 of 750, none sought. PresentMon,
on the display's side, fullscreen on 20 cores: of the morning film's frames
86% were on screen for two refreshes, 12% for three and 2% for four or more,
none dropped; before, 99% were on screen for four or more.

**What was left was the frame, not the film** (and is taken up in "A film's
beat", below). At 4K on this card the GPU was
busy 23 to 26 ms a frame for a slide that is one picture, before and after
alike (clearing and drawing into the 8x multisampled target about 7, its
resolve about 5, under that load), so with a busy memory bus a frame loop of
33 ms has little to spare and one picture in eight is held a refresh long.
GPU colour conversion -- uploading the NV12 planes, 12 MB where RGBA is 33 --
would save the worker's copy and some sampling, not the resolve, and was not
done. Hardware decoding was not needed: Media Foundation's own decoder makes
130 4K pictures a second on a quiet machine and 40 on the loaded one.

`radon_day_wind_talk.mp4` is what the day slide was measured with: twice the
bitrate of the film it replaced, for the wind arrows, and no harder to keep.

### A film's beat

Reported from the radon talk (2026-10-27, later): "I am still dropping
frames on some of the radon wind videos, especially bad when I increase
frame rate with +." Measured with `STAGE_FILM_LOG` (below) on the day film
with wind, 3840 x 2160 at thirty a second, fullscreen on the integrated
Radeon, it was three things at once.

- **The frame.** Drawing a slide that is one picture cost the card 21 to
  28 ms at 4K, multisampled for edges that cut no pixel, and the frame loop
  waited on it. Such a frame is now drawn without samples and is the same
  bytes (render-d3d11.md, "A frame without samples"): 12 ms.
- **The timing.** A film moved with the wall clock and showed whichever
  picture was due when the frame loop came round, at the next refresh after
  it was drawn. Frames that took a refresh and a half went up one, two or
  three refreshes after the last, and the film stepped one, two or three
  pictures to make up the difference. With a MATLAB pool on 40% of the
  machine, 70% of the pictures were shown and 37% held for their own time.
  Now the film is on a beat, below.
- **The decoder at `+`.** At twice its speed the film wants sixty pictures
  a second, each decoded and made into RGBA, and the reader managed thirty
  to fifty: the film fell behind until it was two seconds behind, was
  sought, and fell behind again -- holds of a third of a second, then a leap
  of forty pictures. Now the decoder makes only the pictures the beat shows.

**The beat** (`stage_runtime::pace::Pace`). While a film plays and nothing
else on the slide moves, the frame loop moves it a fixed step at a fixed
interval: a new picture every *n* refreshes, held that long by the swapchain
(`Presenter::present_after`), the film moved the same whole number of
pictures each time. For a film of thirty a second on a 60 Hz display that is
every picture for two refreshes at its own speed, every second for one at
twice, every fourth at four times, every eighth at sixteen. The refresh is
measured from the display's frame statistics where it gives them (59.94 Hz
here), and the step is rounded to whole pictures within two percent, so the
film plays a thousandth slow rather than skip a picture a thousand. A step
that comes late is not caught up: the frame before it stays up a refresh
longer and the film goes on from where it was. A step taken in the half
refresh before it is due does not bring the next one sooner, or a frame
loop with nothing to draw would run the film half as fast again. Four late
steps in sixteen and the beat slows to the next one the machine keeps --
four refreshes and two pictures, not three refreshes and a picture and a
half -- and two seconds on time try the faster one again, waiting longer
each time it does not hold. The first two seconds of a film, or of a new
speed, are not held against it. A decoder that is behind does not slow the
beat: every picture has to be decoded at any beat, and a slower one only
showed fewer of those it did make. A camera move, a pane, a plot easing or
the light takes the film off the beat for as long as it moves; `record`,
`render` and `pdf` tick by the clock as they always did.

**Only the pictures the beat shows.** The player, put on a beat
(`Player::keep_to`), moves its clock to the middle of the picture showing,
so that whole steps land mid-picture and never on a boundary where which
picture shows is a matter of rounding, and tells the decoder where the beat
falls (`Decoder::sample_every`). The stream passes that to its source as a
predicate on a picture's start (`Source::read_wanted`): every picture is
still decoded, each being made from the ones before it, and only those a
moment of the beat lands on are converted to RGBA -- half of them at twice
the speed, a quarter at four times.

**The log.** `STAGE_FILM_LOG=<file>` writes a line for every frame presented
while a film is on the slide: the performance counter, the frame loop's draw
and present times, the card's time (timestamps, read back frames later), the
beat's refreshes, the film's clock and the picture in its texture, and the
display's frame statistics (which present went up at which refresh, when it
gives them). From those: which picture was on screen when, for how long, and
how far each step moved. Nothing is measured otherwise.

Measured with that log, a copy of the radon talk built against the engine
before these changes and after them, run one after the other, each fifteen
seconds, at high priority: the machine was shared with a MATLAB pool on 6
to 40% of 32 cores and two language models resident on the discrete card.
The display gave no frame statistics in these runs (the window did not have
the focus), so how long a picture stayed up is read from when it was handed
over, to the nearest refresh. "Shown" is the pictures shown of those due;
"same step" the share of steps that were the commonest number of pictures
at the commonest interval.

| day film with wind, 3840 x 2160, 30/s | before | after |
|---|---|---|
| fullscreen, own speed | 99% shown, 95% same step | 100% shown, 100% same step: every picture for two refreshes |
| morning film, the same | 98%, 92% | 100%, 100% |
| fullscreen, twice its speed | 49%; steps of 1, 2 and 3 pictures | 61%; steps of 1 or 2, no stall, no leap |
| fullscreen, four times | 17%; 17 leaps of 37 to 74 pictures | 18%; every second picture where any, 15 leaps |
| fullscreen, eight times | 5%; a seek every 18 to 20 refreshes | 4%; the same |
| the card's time a frame, fullscreen | 21 to 28 ms | 12 ms |
| a 1920 x 1100 window, own speed | 100%, 52% same step | 100%, 98% |
| WARP (`--adapter basic`), that window, own speed | 42%; 2 or 3 pictures every 4 to 7 refreshes; 78 ms a frame | 100%, 100%; 22 ms a frame |

On the Mac (the software renderer, a 1600 x 900 window, the morning film,
after only): every picture at its own speed, each for two refreshes; every
picture at twice; every second at four times; every fourth at eight -- the
same step every time, AVFoundation's decoder keeping up.

What the beat does not do is make a machine decode faster. On this machine,
loaded as it was, the wind film's 4K pictures decode at about forty to
sixty a second: at four times its speed it needs a hundred and twenty, falls
behind and leaps as before, only showing every second picture where it
shows any. Showing key frames alone was tried -- a seek to the key frame
due at each step -- and was worse: Media Foundation's decoder, after a
seek, decodes several pictures before it gives the first, and the film
froze for a second at a time. What would make four times regular at 4K:
hardware decoding (Media Foundation with a Direct3D device manager),
converting NV12 on the card (12 MB a picture uploaded where RGBA is 33, and
no conversion on the processor), or a 1920 x 1080 copy of the film, which
decodes about four times as fast and needs no code. Key frames more often
(every 15 pictures where these have 30) would help only a seek.

**What a 4K film needs.** Graphics memory, for a 4K display: the
multisampled target and its stencil, 265 MB each, which every slide with
words needs; its resolve, the plain target and its stencil and the two back
buffers, 33 MB each; the film's textures, three of 33 MB -- about 0.8 GB,
before any figure. At 1920 x 1080 the targets are a quarter of that and the
film is drawn from its half-size level, about 0.2 GB. Processor memory:
about seven 4K pictures, 230 MB, between the decoder, the stream and the
textures. The integrated Radeon here has 2 GB.

Play and pause are what a film needs. A *scientific* film — a wavefield, a
model converging, a day of weather — is something a presenter stops and points
at, and the frame they want is rarely the one playback happened to pause on.

| key | action | |
|---|---|---|
| `v` | `ToggleVideo` | play or pause |
| `r` | `RewindVideo` | the start, and the speed the deck gave |
| `.` `,` | `StepVideo` | one frame on or back, and it stops there; held, it walks |
| `>` `<` | `SkipVideo` | a second on or back, playing or not |
| `+` `-` | `ScaleVideoSpeed` | twice or half as fast, between 1/16 and 16 |
| `1`–`9` | `SeekVideo` | to that many tenths of the way through |

A deck says the speed it starts at with `video(..).speed(0.5)`. The `D` overlay
has a line per video on the slide: which frame of how many, the time, the speed,
and whether it is running.

**All of it is arithmetic on the player's one clock**, which is the design. A
step is a seek to a time; speed is a factor on the delta `advance` is given.
Nothing below `Player` learned anything except one question,
`Decoder::frame_interval` — how long a frame lasts — which a directory answers
from the rate the deck gave and a file from the rate it states. So the controls
are the same over `Frames` and over `Stream`, on both renderers, and in a
recording, because none of those is somewhere a control is implemented.

The decisions in it:

- **A step lands in the middle of a frame**, not on its first instant. Whether a
  time exactly on a boundary belongs to this frame or the last is a rounding
  question two decoders need not answer alike — half way through six frames at
  ten a second is 0.3 s, and `0.3 / 0.1` is 2.9999. The middle is the same frame
  to everybody. A jump to a fraction snaps to a frame for the same reason.
- **A step stops the video**, and a skip or a jump does not. Stepping is
  looking; "skip the next second" is not.
- **Stepping stays inside the video.** The frame after the last is not the
  first, whatever `looping()` says about playing.
- **A file is stepped backwards by seeking**: to the key frame at or before, and
  forward to the picture. `Stream` already did this for a rewind and a loop, so
  stepping back cost nothing new — and `a_file_is_stepped_through_exactly_as_
  its_frames_are` walks the example film to its end and back beside the frames
  it was encoded from, the same picture each time.
- **Speed is said when it changes** (`video at 1/4x`), because a film at half
  speed looks like a film. A rewind returns to the deck's speed: `r` is the key
  a presenter reaches for when a video has got away from them.
- **Speed has limits and ignores nonsense.** Outside 1/16 to 16 the halving and
  doubling keys would walk somewhere with no visible way back; a deck that
  writes `.speed(0.0)` gets a diagnostic and a video at its own speed (§35).
- **These are presenting keys.** `--present` removes the authoring keys and
  keeps these, for the reason it keeps the camera.

Which keys, since two of the obvious ones were not available: Windows gives
the comma, full stop, minus and plus keys codes that mean the same key on every
layout, and gives brackets and the slash codes that are the US layout's alone.
So speed is `-` and `+` rather than `[` and `]`. `+` is bound with and without
shift, and from the number pad, because which of those a keyboard — or a
remote, or a script — sends for "plus" is not this project's to know. Found by
sending one: the first test of the keys on a screen sent the number pad's.

**Not done:** playing backwards (cheap for frames, a seek per picture for a
file).

## A step's hand on it

The keys are for exploring. The sentence somebody has rehearsed — "the source
fires … *here* is the reflection" — wants the film to stop on the same frame
every time, so a step can say what a key does:

```rust
slide(content![tag("film", video("wavefield.mp4"))])
    .step(play("film"))
    .step(seek("film", 1.25).pause("film"))
    .step(show("label"))                       // the frame stays held
    .step(seek("film", 0.0).speed("film", 0.25).play("film"))
```

**A cue is an instruction, and every other change is a property.** `show`,
`dim`, `look_at`, `blend_to` say what is *true* in a state, each state carries
the final value of everything any step touches, and so stepping back lands
where stepping forward did. A video cannot be owned that way: it has a clock of
its own, and "what time it is in the film" is not something a state can hold
without stopping the film. So `Change::Video` writes nothing into a state's
node values. It is carried on the state as `State::videos` — the cues *that
step* gave, not accumulated — and `Session::enter_state` carries them out on
the way in, from either direction.

What follows from that, each held by a test in `runtime/tests/video.rs`:

- **A step that says nothing about a video leaves it alone.** The film keeps
  running under a step that reveals a label, and a frame a hand stepped to is
  not lost to the next press.
- **Stepping back onto a cue carries it out again.** Back onto "1.25 s and
  stop" is that frame, held; back onto `play` is the film running from wherever
  it is. That is the one place a video differs from §20's rule, and it is why.
- **Arriving on a step any other way replays the cues that lead to it** -- on a
  slide whose films have not been left before. The first arrival on a slide, a
  `resume:` line's `--at`, a key that jumps within the slide: each lands
  through `Session::arrive_at`, which rewinds the slide's videos to how the
  deck placed them and then carries out the cues of every state up to the one
  landed on, in order, **with no time passing between them** — none can be
  known. So a film a step stopped on a frame is on that frame, and one a step
  set playing is playing from where the last cue put it. It used to carry out
  the landing step's cue alone: in the example above, coming back from the
  next slide showed the label over frame nought.
- **Coming back to a slide finds its films as they were left** (below), and
  then carries out only the cues of the steps between the one they were left
  on and the one landed on: `Session::resume_at`. Back from the next slide onto
  the last step a film was left on is that film as it was; skipped past with
  the down arrow and come back, the steps skipped say what they say.
- **A cue names one video.** By the tag, which may be on the `video(..)` or on
  anything around it. `v` is every video on the slide because a key cannot
  carry a name; a step can.
- **The picture is in the texture before any time passes**, so `render` and
  `pdf` show the frame a step sought rather than the one before it.
- **Order within a step is speed, place, then whether it runs**, whatever order
  they were written in, so "go to 1.4 and play" starts from 1.4.
- **What a type cannot refuse is a diagnostic**: a name with no video under it,
  a time before the start, a speed that is not one (§35).

One limit, which is older than cues and which they make visible: **the same
path placed twice is one video in two places.** It has one texture, so a cue
for one is seen in both. Two videos are two files.

## Decisions a presenter can feel

- **A video does not start itself unless asked.** One that begins the moment a
  slide appears takes the room's attention before the presenter has said
  anything about it. `autoplay()` and `looping()` say otherwise.
- **The first frame is showing before anything plays.** A texture with nothing
  in it draws nothing, and an empty rectangle is not what a deck asked for.
- **Coming back to a slide finds its video as it was left**: at the same
  place, playing or not, at the same speed (asked for by the author,
  2026-10-22). A film runs only while its slide is showing, so one walked away
  from has stood still, and nothing is put back but its picture. It used to be
  rewound, on the argument that coming back should show it from the start;
  a presenter who stopped a film part way to look at another slide then had to
  find the place again in front of the room. `r` is the way back to the start.
  A first visit, a `resume:` line and a jump within the slide still rewind and
  replay (above): only a film that has been *left* is remembered.
- **A video that does not say how long it is can still be driven.** A decoder
  answers a duration of zero when the file has none to give, and zero is
  *unknown* to a `Player`, not "lasts no time": seeks are not clamped, a frame
  on is the next frame, and only "a tenth of the way through" does nothing,
  there being no whole. Clamped to an end of zero, every one of those keys was
  a rewind.
- **A film that stopped on a fault can be asked for again.** A refused seek, or
  a first picture that would not decode, stops a `Stream` so that a broken
  source is not read sixty times a second. A rewind, a seek or a loop coming
  round then starts it again from where it was asked for; before, nothing
  could, for the rest of the talk.
- **A looping video carries its overshoot** rather than resetting to zero, so a
  clip looped a hundred times does not drift earlier each time.
- **`v` plays or pauses, `r` rewinds** — every video on the slide, because a key
  press cannot carry a name and a slide with two clips wants them together.
- **A clip that cannot be opened is a diagnostic**, never a presentation that
  will not start.
- **And so is one frame of it that cannot be shown.** A file that will not
  decode, or that was re-exported at a different size, is skipped rather than
  drawn stretched — one bad file in a thousand costs one frame, not the talk —
  but a skipped frame is invisible: what the room sees is the previous picture
  held a little longer, which looks exactly like a slow simulation. So the
  failure is kept and `Player::failure` reports it, naming the file. The frame
  is recorded as showing *before* it is decoded, too, so a broken file is read
  once rather than sixty times a second for as long as the slide is up.

  `Session::advance_videos` is what asks, beside the texture upload, and says
  each distinct failure once. (This note said for a long time that nothing read
  `Player::failure`. `a_frame_that_cannot_be_decoded_is_reported_once` holds it.)
- **And so is a video that is there and cannot be shown at all.** A file that is
  not a video, a codec this machine has no decoder for, a directory with nothing
  in it: each reached the author as layout's `cannot load`, which is true and
  gives nothing to act on. The reason is now a diagnostic of its own, said when
  the deck is compiled, so `check` prints it.
