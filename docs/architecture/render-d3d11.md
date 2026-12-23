# The D3D11 backend

`stage-render-d3d11`. The second consumer of ADR-0015's `RenderList`, and the
one intended to drive the live presentation. ADR-0004 chose D3D11 and explains
why not D3D12, Vulkan, OpenGL or Direct2D; this file is how it is being built
and what has actually been proved.

> **Status.** It draws **general antialiased paths** — non-convex,
> multi-contour, curved, rotated, under either fill rule — and agrees with the
> software renderer to within multisample quantisation. That is **95% and 99%**
> of the two reference decks, up from 1.6% and 1.1% before the target became
> multisampled — *those two percentages are history, from the retired reference
> decks (ADR-0017), and predate images, strokes, clips and layers being drawn.*
> **Strokes** go through the software renderer's own stroker, so
> the two cannot disagree about a join; **translucency** blends premultiplied
> source-over, which multisampling turns out not to disturb at all; **images**
> sample the mip level the software renderer picks, which agrees to within a
> single rounding step; **non-rectangular clips** go through the same stencil
> buffer; and **opacity layers** are drawn into pooled offscreen targets. The
> example decks are **100% drawn with nothing declined**, in every camera pose,
> and compare against the software renderer within the multisample bound. It
> presents through a swapchain and is **what a presentation runs on**:
> `present` draws through it and `--software` is the way to ask for the
> rasterizer instead. The software renderer stays the correctness reference
> whatever happens here (§64), which is why that flag exists. The one open capability is a **GPU glyph atlas** — text is
> drawn as filled outline paths.
>
> **It presents on the card it chose**, which it did not always do. See below.

> **Verified on NVIDIA.** Everything above was built on the AMD desktop (Radeon
> RX 9070 XT, 32 cores) and has since been run on the XPS 15 (RTX 4050 Laptop
> beside an Intel Iris Xe, 20 threads). The synthetic parity census — 31
> capabilities through `tests/parity.rs` — comes back **29 same, 0 differing, 2
> declined**, which is **identical to the AMD record, row for row**. Adapter
> selection picks the discrete card, a cross-adapter swapchain presents with
> Intel driving the panel, hairlines agree on every adapter and on WARP, and the
> real decks draw in full. **Nothing in this backend is vendor-specific**: the
> vtable slot orders, struct layouts, IIDs and HRESULT sign handling are the
> same transcription on both, and two vendors' multisample resolve patterns —
> which need not agree in principle — produce the same numbers here.
>
> Not exercised on either machine: Alt+Enter exclusive fullscreen on an adapter
> with no outputs, and recovery after a real driver reset.

## Which card draws it

ADR-0016, and the finding that produced it: **for the life of this backend, the
wrong adapter was drawing every frame.**

`D3D11CreateDevice` with a null `pAdapter` and `D3D_DRIVER_TYPE_HARDWARE` takes
DXGI's *first* adapter, which is not a promise about quality. ADR-0004 recorded
"D3D11 handles adapter selection" and moved on, which was true of the machine it
was written on. The development machine now enumerates four:

```text
  0  AMD Radeon(TM) Graphics (2.0 GiB)      1 display
* 1  AMD Radeon RX 9070 XT (15.9 GiB)       1 display
  2  AMD Radeon(TM) Graphics (2.0 GiB)      0 displays
  3  Microsoft Basic Render Driver          software
```

and the implicit choice took the processor's integrated graphics. So the
`RenderList` executor, the census, the agreement tests and every timing
written down were the integrated part's. The overlay said `d3d11`,
which was true and was half the answer.

The selection is now explicit: `CreateDXGIFactory1` → `EnumAdapters1` →
`GetDesc1`, ordered by `adapter::preference`, and the winner is passed as
`pAdapter` with `D3D_DRIVER_TYPE_UNKNOWN` — required, not optional, since an
adapter *and* a driver type is `E_INVALIDARG`. **An adapter that drives a
display wins**, then most dedicated video memory, DXGI's order breaks a tie, and
software adapters are excluded. ADR-0016 argues each of those and the
alternatives that were rejected.

#### The display key, and why it is not "prefer the integrated part"

Two machines, and the rule picks a different *kind* of card on each:

| | drives the panel | policy picks | present cost, 1920×1080 |
|---|---|---|---|
| AMD desktop | integrated Radeon | integrated | 2 **s** from the RX 9070 XT |
| XPS 15 | discrete RTX 4050 | discrete | 0.83 ms, against 2.06 from the Iris Xe |

The laptop is the one that makes the rule believable, because it is the case
ADR-0016 originally *predicted* would go the other way — "a hybrid laptop's
discrete card commonly enumerates with zero outputs" — and it does not. DXGI
reports one output on the RTX 4050 and none on the Iris Xe.

**`Win32_VideoController` says the opposite on that machine**, and will be what
anybody checks first: Intel holding the current mode at 1920×1200, NVIDIA
`Availability = 8`, off line. That is Device Manager's view of which display
*controller* the OS enumerates the panel under. What governs a swapchain is
DXGI's view, so DXGI's output count is what `preference` reads — and
`tests/adapter_cost.rs` is the evidence that DXGI is describing something real:
presenting from the Iris Xe costs 2–5× more, and the *difference* grows with the
pixel count, which is a per-pixel copy rather than a slower card doing the same
work.

The two failure sizes are worth keeping apart. Two milliseconds is a frame at
60 Hz with room to spare; two seconds is a talk that has stopped, and is what
jammed the driver for every process on the machine until a reboot (ADR-0020).
Cross-adapter does not mean wedged — it meant wedged *there*, at that cost.

### The second cost was the texture budget

Less visible than the frame time and worse. The upload budget is a quarter of
the adapter's dedicated memory (ADR-0014), so it followed the wrong card too:
**505 MiB instead of 4076**. The ergodic deck needs 302 and fitted, but the
margin came from the wrong number, and the budget code — which was right — is
where anyone would have looked.

### What it bought

Every state of the ergodic deck at 1920×1080, on each hardware adapter
(`coverage.rs::what_each_adapter_draws_and_what_it_costs`):

| adapter | frame mean | worst frame | budget | agreement |
|---|---:|---:|---:|---|
| AMD Radeon RX 9070 XT | **0.47 ms** | **1.02 ms** | 4076 MiB | 70 / 0.1562 |
| AMD Radeon(TM) Graphics | 2.07 ms | 4.31 ms | 505 MiB | 70 / 0.1562 |
| AMD Radeon(TM) Graphics (2) | 2.00 ms | 3.11 ms | 505 MiB | 70 / 0.1562 |

4.4× on the mean, 4.2× on the worst frame — and the agreement column is
**identical on all three, to the digit**. Two cards need not agree pixel for
pixel in principle, since a multisample resolve pattern is the vendor's; that
they do here is what says this change moved which hardware draws without moving
what it draws. The full six-camera census over both reference decks reports the
same numbers before and after, byte for byte.

### "We asked for it" is not "we are on it"

`Device::adapter` walks `ID3D11Device` → `IDXGIDevice` → `IDXGIAdapter` →
`IDXGIAdapter1` at creation, rather than remembering the request. The two are
different statements and this whole section exists because only the second one
matters and it had never been checked. `tests/adapters.rs` compares the device's
LUID against the chosen adapter's, and `tests/present.rs` does the same for the
swapchain — the path a talk actually takes, and the one where the window may
well be on a *different* adapter's display — as it is on the XPS 15, where the
RTX 4050 draws and the Intel Iris Xe owns the panel.

### Naming one

`--adapter N` or `--adapter <part of a name>`, and `<deck> adapters` lists them
with the chosen one marked. A number that is a position in the list is a
position; a number that is not falls through to the name match, so
`--adapter 9070` finds the card a presenter read off the box.

Naming an adapter that is not here is `DeviceError::NoSuchAdapter` — a third
variant beside `Unavailable` and `Vtable`, and neither of them: the graphics
stack is fine, the transcription is fine, and the *request* is wrong. It does
not fall through to another card and does not fall back to WARP. Presenting on a
different card than the one asked for would answer the question with a lie.

### And which card is on screen during a talk

The `D` overlay says, under the backend name. §58 asked the overlay to say what
the runtime is doing, and "which renderer" turned out to be half of it — a
machine can have four adapters, they are not equally fast, and this project ran
on the wrong one of them without noticing. `present` also prints
`presenting on <card>` once, at startup — and, when the talk ends up on the
software renderer instead, one line saying so and saying why.

## COM without a bindings crate

ADR-0001 forbids third-party crates including binding-only ones, so the COM
interfaces are transcribed by hand. This is less exotic than it sounds: a COM
object is a pointer to a pointer to a table of function pointers, and calling a
method is indexing that table and passing the object as the first argument.

```text
ComPtr<ID3D11Device>
        |
        v
   ID3D11Device { vtable } ──> ID3D11DeviceVtbl { QueryInterface, AddRef,
                                                  Release, CreateBuffer, ... }
```

Every interface here is `#[repr(C)]` with a single vtable pointer as its first
field, and every vtable begins with `IUnknown`'s three slots. That second
property is what makes `ComPtr<T>` able to release any interface: it casts to
the `IUnknown` prefix, which is valid for all of them.

### Every slot is named, including the ones not used

The vtable structs list **all** the interface's methods in order, not merely the
ones being called. Unused slots are declared as [`sys::Slot`] — a raw pointer of
the same size, named for the method it stands for.

This is the single most important convention in the crate, and it exists because
of how this goes wrong. The failure mode is not a compile error or a null
dereference; it is calling the function that happens to sit at the index you
meant, with the arguments of the one you intended, which on a good day crashes
and on a bad day returns plausible nonsense. Writing the whole table means the
only thing that has to be right is the *order*, which can be checked against the
SDK header by reading down. Nothing anywhere computes a slot index.

Filling in an unused slot later is a type change in place. It can never shift
anything.

### The vtables are checked, not trusted

ADR-0004 asks for a start-up self-test, and there are two layers of it:

- **`Device::query_feature_level`** calls `ID3D11Device::GetFeatureLevel`, slot
  38 of 43, and checks the answer is a level that was actually requested. It is
  a good canary precisely because it is deep in the table: a table that is
  short, or misordered anywhere above slot 38, gives the wrong function. It is
  made once, by `self_test`, and `Device::feature_level` afterwards returns the
  field the device recorded at creation rather than asking again — so it is the
  *self-test* that exercises the slot, not every reader of the level.
- **The clear-and-read-back test** exercises seven more slots across three
  interfaces — `CreateTexture2D`, `CreateRenderTargetView`,
  `OMSetRenderTargets`, `ClearRenderTargetView`, `CopyResource`, `Map`,
  `Unmap` — and asserts the pixel that comes back is the colour that went in.
  A mis-transcribed slot in that path cannot produce the right colour.

Both run in `cargo test`, on the machine's real GPU, with a WARP fallback so a
machine without one still tests the plumbing rather than skipping.

### A self-test is worthless if its failure can be mistaken for a skip

This was demonstrated rather than reasoned about, by inserting a slot that does
not exist in the header just above `GetFeatureLevel` and running the suite. The
self-test fired exactly as designed — the call landed on `GetCreationFlags`, the
next slot, which has the same signature and returned `0x0020`, the creation
flags that were passed in. Textbook plausible nonsense.

**And the suite reported five passes.** `Device::new` returned an error; the
test helper read any error as "there is no D3D11 on this machine" and skipped;
and a skip prints nothing an eye catches.

So the two are different types now. [`device::DeviceError::Unavailable`] is a
fact about the machine and is the only thing a caller may skip on.
[`device::DeviceError::Vtable`] is a defect in this crate, and the test helper
panics on it. `Device::new`'s WARP fallback makes the same distinction: a failed
self-test does not fall back, because WARP has the identical table and falling
back would replace a true diagnostic with a misleading one.

It is the same split `stage_testkit::reference_figure` makes — no asset
directory means the assets are not on this machine, and is a skip; a directory
without the file means a figure was renamed, and is a failure. That helper still
probes `examples/<deck>/Figures`, which ADR-0017 deleted; the tests in this
crate probe `examples/assets` instead, which is what made them start running
again.

## Why bring-up is headless

The first increment creates a device with `D3D11CreateDevice` and renders to an
offscreen texture. No window, no swapchain, no message pump.

That is deliberate and not merely convenient. A swapchain needs an `HWND`, which
needs the message pump, which cannot run inside a unit test; wiring the two
together first would have meant the first thing proved was the hardest thing to
prove. Rendering to a texture and reading it back gives the same evidence — the
COM plumbing is right and the GPU drew what was asked — and gives it as an
ordinary assertion.

It is also how the backend will be *verified* long after bring-up. ADR-0004's
validation strategy is to execute one `RenderList` on both backends and diff the
pixels, and the software backend has no window either. Reading a GPU frame back
into memory is that comparison's other half, so it is worth having early.

## Filling a path: stencil, then cover

A path is not a triangulation. It may be non-convex, may have holes, may cross
itself, and means different things under the two fill rules — so handing
triangles to the rasterizer cannot work. The standard answer, and the one here,
is two passes over the same vertex buffer.

**Stencil.** Draw a triangle fan from each contour's first point, with colour
writes off. Front-facing triangles increment the stencil and back-facing ones
decrement it, so what accumulates at each pixel is exactly the winding number.
For even-odd, invert instead: a pixel covered an odd number of times ends up all
ones. The fan folds back on itself for a non-convex contour, and that is the
point rather than a problem — the folds cancel.

**Cover.** Draw the path's bounding box with colour writes on, testing the
stencil against zero, and *zeroing it on the way through* — so the buffer is
clean for the next path and a target is cleared once rather than per fill.

One cover state serves both rules, which is worth noticing: under even-odd an
inside pixel is `0xFF` and under nonzero it is some nonzero winding count, so
"not equal to zero" is the test for both.

Incrementing wraps rather than saturates. `INCR_SAT` would stick at 255 and
never come back down, so a path wound 256 times would fill wrongly. Nothing real
winds that far; picking the saturating one anyway would be choosing a bug that
never fires, for nothing.

## Antialiasing: multisampling, and what it costs in agreement

The software renderer computes **exact** coverage: a pixel an edge crosses
halfway is drawn at half strength. A rasterizer without multisampling decides in
or out per pixel, which is not a slightly worse picture but a different one — a
diagonal edge would be wrong by the full colour range along its whole length,
and no tolerance could honestly excuse that.

So a render target is multisampled: 8 samples on both machines this has run on
— the AMD desktop's RX 9070 XT and the XPS 15's RTX 4050 — chosen by asking
`CheckMultisampleQualityLevels` for the best of 16, 8, 4 that *both* the colour
and depth-stencil formats support. The stencil is multisampled to match, which
is what makes the two-pass fill produce coverage rather than a hard edge — the
winding is accumulated per sample. `ResolveSubresource` averages the samples
down on read-back.

**What that costs is exactness.** With `n` samples a pixel's coverage is some
`k/n`, so one edge crossing a pixel can land at most `255/n` from the true area
— 32 at eight samples, twice that where two edges cross one pixel. Measured on
the agreement scenes at 8 samples:

| scene | worst channel | mean over frame |
|---|---:|---:|
| circle | 36 | 0.17 |
| rotated rectangle | 35 | 0.17 |
| cubic outline | 39 | 0.20 |
| sub-pixel diagonal sliver | 54 | 0.41 |

Geometry that lands on whole pixels still agrees **exactly** — worst 0 — which
is worth keeping as a check: it says multisampling did not disturb the cases
that were already right.

Two consequences to hold on to:

- **Curve flattening must now match between the backends.** Each flattens on the
  CPU independently, and two different polygons disagree along an edge in a way
  that looks exactly like a multisampling disagreement — so it would hide under
  the tolerance above indefinitely. `execute`'s `TOLERANCE` is the software
  renderer's unscaled canvas value for that reason, and
  `a_curved_outline_flattens_the_same_way_in_both` is the guard.
- **A GPU frame can never be byte-compared against a committed reference
  image**, and should not be. The reference images are the software renderer's,
  exactly; a GPU frame is compared against a *freshly rendered* software frame
  under a stated tolerance.

## Images: pick the level on the CPU, tap on the GPU

`stage_render::Texture` holds a mip chain and chooses one level per draw from
the transform's scale — not per pixel. So this backend asks
`Texture::level_for_transform` for **the same level the software renderer would
use**, uploads that level alone, and lets the GPU do the bilinear tap. Nothing
on the GPU selects a mip, because there is only one.

The pixels go up **premultiplied**, exactly as stored, and the shader
un-premultiplies after the tap. That order matters: interpolating
un-premultiplied colour is wrong wherever alpha varies, which is why the
software renderer stores it premultiplied in the first place. Texture
coordinates are normalised over the *source* size rather than the level's,
because a capped texture has a level 0 smaller than its source and normalising
by the level would shift the picture.

What is left to differ is that D3D11 guarantees only 8 bits of sub-texel
precision on the bilinear weights where the software renderer uses `f32`.
**Measured worst 0 to 1** — at native size, scaled up five times, cropped, and
at half opacity. The tolerance is set there rather than at the loose bound
antialiased geometry needs.

Two things widen that, both found while testing detail windows and both
precision rather than geometry:

- **Resampling at a fractional rate.** Those measurements are on images at their
  own size and at clean scales, where most pixels land near texel centres and
  both renderers round alike. A hard checker resampled at a fractional rate has
  no such pixels: nearly every one is a blend, so nearly every one takes the
  single rounding step, and the *mean* approaches one whole step rather than a
  fraction of one. Worst stays at 1. `RESAMPLED` in the agreement tests is that
  case, with `worst` left exactly where `SAMPLED` has it — which is what keeps
  it a real test.
- **Sharply varying alpha under heavy minification**, which is larger and worth
  knowing about. The shader samples premultiplied and un-premultiplies, so a
  rounding step in a texel whose alpha is 90/255 is amplified by roughly three
  on the way out. A texture whose alpha alternates between 90 and 255 on a
  diagonal stripe, minified, disagreed at **worst 76** — far outside `SAMPLED`,
  and nothing to do with which pixels are being drawn. It is a limit of
  premultiplied sampling at eight bits, not a defect to fix, but it is the
  reason a test meaning to watch for something else must not use such a texture:
  it would swamp what the test was for.

Node opacity rides in the vertex colour's alpha rather than a constant buffer.
It is one number per draw, and this avoids a whole binding.

### Detail windows

A **detail window** is a sharper patch over part of a source, loaded as a viewer
zooms in (ADR-0014). The software renderer chooses between it and the mip level
*per sample point*, on a half-open rectangle in source coordinates. The GPU
draws that same rectangle as a **second quad on top of the first** — the same
choice, made per fragment instead. Two quads rather than one, because outside
the window the level is still what is wanted and the window rarely covers the
whole figure.

`draw_quad` therefore takes two rectangles rather than one. `quad` is the part
of the source to cover; `over` is the part of the source the texture's `0..1`
spans. They are the same rectangle for a mip level and are not for a window,
which holds only a patch — and separating them is the whole of what lets a patch
be drawn from a texture that holds only the patch.

**This was declined until it was not**, and the reason it went unnoticed is worth
recording: the deck coverage measurement renders both reference decks *without a
camera*, so no image in it ever carries a window. Nothing in that table could
have gone yellow. The consequence in the meantime was not a softer picture — a
declined frame is not shown at all, so zooming into a figure under `--gpu` froze
the presentation.

#### The age in the cache key

An upload is keyed on `(TextureId, Slot)`, where a `Slot` is either a mip level
or `Detail(age)`. The age is there because a detail window is replaced **in
place** as a viewer keeps zooming: the texture keeps its identity and the pixels
change under it, so a key on identity alone would serve the window from the
previous zoom for the rest of the talk. `Texture::detail_age` counts every set
and clear, and is the rest of the key.

Only a test that renders two frames through **one** device can see this: a fresh
device per frame has an empty cache and always agrees. Breaking the age — pinning
the slot to `Detail(0)` — takes the second frame to worst 255 across 1728
channels, against worst 1 and none when it is right.

### A clip is a rectangle, but not in device space

`rectangular_clip` reduces a clip chain to **a rectangle and the transform that
places it**, not to a device rectangle. Those are the same thing only while the
camera is upright, and the difference is a frozen slide.

The first version tested each clip for being axis-aligned *in device space* and
intersected device rectangles. Rotate the camera and a clip that is a rectangle
on the page is a turned quad on the screen, so it stopped being recognised, the
commands under it were declined, and the frame was not presented. Radiometric
declined exactly one command at 7 degrees where it declines none upright — and
one is enough, because the frame is refused whole.

The chain is now carried into the **first clip's own space** and intersected
there. That asks the question that actually matters — *are these rectangles
sharing an orientation?* — and leaves the orientation to the transform that
comes back. A camera is applied to every clip alike, so it cancels and never
reaches the test. `ClipRegion::corners` gives the four device corners, which
reach the depth buffer as two triangles; `ClipRegion::contains` carries a
command's device bounds back through the transform, so "does this clip cut
anything?" stays exact at any angle.

#### Exact equality was the second half of it

Fixing the space was not enough: the deck still declined one command. Carrying a
clip through a matrix **inverse** leaves off-diagonal terms around `1e-17` where
exact zero is meant, so a vertical edge comes back very slightly not vertical
and an `!=` comparison called the rectangle a parallelogram.

`axis_aligned_rectangle` now compares against a slack proportional to the
rectangle's own extent — a billionth of it. That cannot admit anything real: a
rotation that mattered displaces a corner by a *fraction* of the extent. The
lesson is narrower than "use epsilons" and worth stating as it happened: the
predicate was written for coordinates that had been through a scale and a
translation, and it silently became wrong when they started going through an
inverse.

Both halves were verified by breaking them. Replacing the four transformed
corners with the device bounding box takes the rotated clip tests to **worst
235 and 245** against worst 40 and 41 — and the bias goes to **+10 and +12**,
which is the signature of a clip keeping ink it should have removed rather than
of an edge quantising differently.

### What the camera sweep says

Both deck measurements now run through more than the upright camera, because
twice in a row the upright one was the reason a gap went unseen.

`what_a_rotated_camera_costs_the_gpu` sweeps ten cameras — rotations of 7, 45
and −90 degrees, zoom in to 12x and out to 0.15x, each of those turned, and a
horizontal mirror alone and turned. **Every command of both decks is drawn under
every one of them**, and the test asserts it rather than printing it.

`the_reference_decks_agree_between_backends` then compares the pixels under
three of them, which is the half that matters more: accepting a command and
drawing it wrongly is worse than declining it, because nothing says so.

| deck | camera | worst | worst per-state mean | past the two-edge bound |
|---|---|---:|---:|---|
| radiometric | upright | 95 | 0.2892 | 241 of 348M |
| radiometric | rotated 45° | 75 | 0.1201 | 10 of 348M |
| radiometric | mirrored, turned 31° | 109 | 0.0590 | 232 of 348M |
| ergodic | upright | 70 | 0.1560 | 1 of 365M |
| ergodic | rotated 45° | 75 | 0.0984 | 183 of 365M |
| ergodic | mirrored, turned 31° | 87 | 0.0336 | 36 of 365M |

The **mirror** is in that list for a specific reason and not for symmetry: a
negative determinant swaps front and back faces, and the stencil pass
accumulates winding with `INCR` on one and `DECR` on the other. Both fill rules
happen to be symmetric under a sign flip — nonzero asks "is it not zero", and
even-odd inverts either way — so the argument says it is fine. The row says it
is fine, which is different.

The means fall under rotation because a turned page leaves more of the frame as
flat background; the worst channel does not move much, which is the number that
would.

### Merging draw calls: measured, and not worth doing

A fill is a stencil pass and a cover pass — two draws and two state changes per
shape — and merging them has been on the open list since it became so. Merging
needs to know which paths overlap, which is its own problem, so the question to
answer first was whether it would buy anything.

`what_submitting_a_draw_costs` answers it. The same shape counts are drawn at
two sizes: a 3x3 rectangle covers nine pixels and a 60x40 covers 2400, so what
they share is submission and what separates them is fill.

| | 0 | 100 | 1000 | 4000 | marginal |
|---|---:|---:|---:|---:|---:|
| 60x40, with fill | 0.00 ms | 0.17 | 1.67 | 7.34 | 1.891 us/shape |
| 3x3, submission | 0.00 ms | 0.06 | 0.57 | 2.39 | **0.607 us/shape** |

Against the real decks: radiometric averages 62 commands a state and ergodic 91,
so submission is **0.038 ms and 0.055 ms a state**. A 60 Hz frame is 16.7 ms.
Merging every draw in the frame could not buy more than a quarter of one percent
of the budget, and it would cost an overlap analysis. The item is closed.

That is stated in **milliseconds against the frame budget on purpose**, and an
earlier version of this paragraph was not: it said "1.1% of a 3.54 ms frame",
taking the denominator from `what_a_real_frame_costs_on_each_backend`. That
number ends its timing with `read_back`, which resolves the multisampled target
and copies eight megabytes to the CPU — something presenting never does. It is a
fine number for what that test compares, and the wrong denominator for this
fraction. The absolute cost is what the conclusion rests on and it does not move.

**Where the rest of a GPU frame goes is not known, and is not currently
measurable here.** See below.

### Timing GPU work needs an instrument this backend does not have

Two attempts, both wrong, and the way they were wrong is worth keeping.

`Device::flush` is the **batch** flush: it drains queued fills into one draw
call. It does not wait for the GPU. Ending a timing with it measures how long the
CPU took to describe the frame, with the GPU still working when the clock
stopped — 0.35 ms a state where the read-back-terminated measurement says 3.54.

`read_back` does wait, and costs about **8.7 ms** doing it on a 1920x1080
eight-sample target. That is larger than everything being measured, so it does
not merely add a constant: the noise in it swamps the signal. An experiment that
drew both decks with and without their figures came back with the figures
costing **−16 ms** on one of them, which is how it announced itself. It has been
deleted rather than kept with a caveat.

`Device::timer` is the instrument that replaces both. `D3D11_QUERY_TIMESTAMP`
brackets the work and `TIMESTAMP_DISJOINT` supplies the tick rate to divide by —
and, more usefully, says whether the GPU changed clock rate inside the window,
in which case `read_timing` answers `None` and the caller must measure again.
No synchronisation, no transfer, and the number is what the GPU did rather than
what the CPU waited for.

`crates/render-d3d11/tests/timing.rs` checks the instrument before anything
trusts a reading from it: that a reading exists and is a duration, that it rises
with the number of shapes, that it rises with the area covered, that an empty
frame is cheaper than a full one, and that the same scene read five times agrees
with itself. **Five readings of one scene now spread 0.3%.**

#### Three confounds it took to get there, all in the harness

None of these were bugs in the timer, and every one of them produced numbers
that looked like results.

- **The query enumerants.** `D3D11_QUERY_TIMESTAMP` is 2 and `TIMESTAMP_DISJOINT`
  is 3. A first version had 8 and 7, which are stream-output queries — so a
  query was created happily and `GetData` failed later with `E_INVALIDARG`,
  because a different kind of query returns a different size of answer.
- **The GPU's clock.** A card idles low and needs sustained work to boost, and
  **a minimum over twenty runs does not save you**: if it is asleep for all
  twenty, all twenty are slow. One warm-up draw left 2000 rectangles measuring
  3.5 ms where another test measured 4000 at 1.5. Forty milliseconds of warm-up
  was better and still wrong — the same scene measured twice read 3.46 ms then
  0.70, reproducibly. `gpu_ms` now runs rounds until one stops being faster than
  the one before it, with a floor of six rounds, because "two rounds agreed" is
  also what a card that has not started boosting looks like. That floor took
  1000 rectangles from 1.40 ms to 0.27.
- **A fresh render target per measurement.** Allocating a 1920x1080 eight-sample
  target costs enough on first use that whichever scene got a new one read
  high. The same order effect as the vertex buffer, in a different resource.

The tests also take a mutex, because cargo runs a binary's tests on several
threads and two of them timing one GPU destroys the repeatability the file
exists to establish. The rest of this crate's measurements ask for
`--test-threads=1`; the gate runs `cargo test --workspace` and cannot pass a
flag per binary, so this one enforces it.

#### What it says so far

Only what has been checked. An **empty frame is 0.000 ms** on the GPU clock, so
the 8.7 ms attributed to an empty frame earlier was entirely the resolve and the
copy back — none of it drawing. Rectangles cost about 0.3 microseconds each at
these counts, consistently from 200 to 4000.

#### Where a real deck's frame goes

`where_a_gpu_frame_goes` answers it by subtraction: every state drawn, then
drawn again with the figures hidden, all lists recorded before the window opens
so no CPU work lands inside it.

| | radiometric | ergodic |
|---|---:|---:|
| whole deck | 0.46 ms a state | 1.49 ms a state |
| without figures | 0.34 ms | 0.44 ms |
| the figures | 26% | **71%** |
| per figure | 0.066 ms | **1.45 ms** |

Two things fall out immediately. **A GPU frame is well under a millisecond of
drawing on one deck and about one and a half on the other** — the 3.54 ms this
document used to quote was mostly the read-back that measured it. And
**everything that is not a figure costs about 0.35 ms on both decks**, which is
2625 and 4003 commands of text, maths and vector graphics; that number barely
moves between two decks of quite different character.

The interesting number is the last row: ergodic's figures cost **17 times** what
radiometric's do, each.

#### That is not fill rate, it is a cache one notch too small

The obvious explanation is area, and it is wrong. Radiometric's figures cover
**36.0 megapixels** across the deck and ergodic's cover **29.9** — ergodic
covers *less* and costs twelve times more per megapixel. Whatever it is, it is
not the number of pixels being written.

It is the upload cache. Raising the budget from its 256 MiB default to something
nothing can exceed:

| deck | holds at 256 MiB | given 8 GiB | frame | unbounded | |
|---|---:|---:|---:|---:|---:|
| radiometric | 206 MiB | 206 MiB | 0.463 ms | 0.407 ms | 1.13x |
| ergodic | 244 MiB | **302 MiB** | 1.490 ms | **0.531 ms** | **2.8-3.9x** |

Radiometric's working set fits and the budget costs it nothing. **Ergodic's is
302 MiB against a 256 MiB budget — 18% too big** — so the LRU evicts a figure to
make room for the next one, and the round after that re-uploads every figure it
just discarded. Three to four times the frame time, and none of it drawing.

The consequence is worse than the ratio suggests, because it is a **cliff**. A
deck whose figures fit pays nothing; a deck 18% over pays three times. Nothing
reports it, and the symptom is that one deck feels heavy and nobody knows why.

#### Fixed by asking the card, not by picking a bigger number

`Device::texture_budget_for` is **a quarter of what the adapter says is its
own**, never below the old 256 MiB. Raising the constant would only have moved
the cliff to whichever deck came next.

A quarter, because the card holds other things at the same time: a multisampled
render target and its depth buffer are over a hundred megabytes together at
1080p, there is a swapchain, and the compositor and everything else the
presenter has open are on the same card. Staying well inside real memory is the
point — a budget that let the working set exceed it would hand the thrashing to
the driver, which is worse because it is invisible from here.

The floor matters as much as the fraction. An integrated part commonly reports
**0 or 128 MiB** dedicated and borrows the system's memory for the rest; a
quarter of that would be *smaller* than the constant being replaced, which is
the one outcome the change must not have. `texture_budget_for` is a pure
function so those cases are asserted on any machine rather than only on one that
happens to have them.

Reaching the number is the only `QueryInterface` in this crate: `ID3D11Device`
-> `IDXGIDevice` -> `IDXGIAdapter` -> `GetDesc`. Everything else is a `Create*`
that hands back exactly what was asked for.

**Measured on the XPS 15** (RTX 4050 Laptop) — 5.78 GiB reported, so a 1481 MiB
budget; on the AMD desktop the RX 9070 XT reports 15.9 GiB and the budget is
4076 MiB. The decks named in the table are the retired reference decks
(ADR-0017), so these rows are history:

| deck | frame before | frame after | figures were | now | working set |
|---|---:|---:|---:|---:|---:|
| radiometric | 0.46 ms | 0.46 ms | 26% | 25% | 206 MiB |
| ergodic | **1.49 ms** | **0.475 ms** | **75%** | **26%** | **507 MiB** |

Ergodic is 2.75x faster and the two decks now cost the same per state, which is
what two decks of similar character should. Every reference image and every
cross-backend comparison is unchanged — a budget changes speed, not pixels.

Two things this corrected in the paragraph above. Ergodic's working set is
**507 MiB, not 302**: the earlier figure was read out of a cache that eviction
had already trimmed, so it under-reported the very thing it was measuring. And
the measurement's own restore line said `set_upload_budget(256 MiB)` — the
default at the time it was written — which quietly put the *second* deck of the
loop back on the old budget and hid the fix on the first run after it landed. It
now restores whatever the device chose.

#### And it says so when it does not fit

`Uploaded` travels from the backend to the developer overlay through the
`Renderer` trait, defaulting to `None` — the software renderer samples the same
textures the rest of the runtime holds and uploads nothing, so it has no budget
to be inside or outside of, and a line reading `0 of 0 MiB` would be worse than
no line. The GPU line reads:

    uploaded 507 of 1481 MiB, 32 sent, 0 evicted

`uploaded` rather than `figures` because the resource inspector already has a
`figures` line and that one is the *CPU* cache — the decoded images everything
samples from. Two lines both called figures, with different numbers, would be
worse than either alone.

`Uploaded::is_thrashing` is a **fraction**, not `evictions > 0`: a long deck
moving past figures it never returns to evicts legitimately, and warning about
that is a warning nobody can act on. More than a quarter of what has been
uploaded also thrown away means the deck is cycling through more than fits, and
the overlay says so in its own line.

#### The order effect that nearly got recorded as a result

The first version of this measurement warmed each scene once and timed it
immediately. It reported that a **3x3 rectangle costs three times what a 60x40
one does** — stably, across three repeated runs, which is what made it look like
a finding rather than noise. It is impossible: the small one does strictly less
work with identical geometry and identical vertex counts.

Reversing the order moved the effect with it. Whichever size ran *first* cost
2.36 microseconds a shape and whichever ran second cost 0.6. It was the vertex
buffer growing to fit four thousand shapes, paid once by whoever got there
first.

Both sizes are now warmed at every count before anything is timed, and the
numbers came back correctly ordered — fill above submission, as they must be.
The lesson is an ordinary one and it still caught me: **a per-run warm-up warms
the run, not the process**, and repeating a measurement three times confirms
stability, not validity.

### What each backend can draw, as a census

`tests/parity.rs` is the list, and it deliberately includes the rows the GPU
refuses. Every capability is drawn both ways and comes back as **same** (the
pixels agree within multisample quantisation), **DIFFERS** (both drew it and
they do not agree — the only genuinely bad outcome, because nothing reports it),
or **declined** (the GPU refused and said so, and the frame is not presented).

**35 same, 0 differing, 1 declined.** What remains declined, by decision, is **a
paint asking not to be antialiased** — see below — and
`only_a_request_for_hard_edges_is_declined` pins the list at that one, which no
deck can write.

Everything else agrees: fills under both rules, translucency, strokes, curves,
rotation, images plain and cropped and scaled and with detail windows, clips of
every kind in every combination — rectangular, nested, rotated, elliptical,
rounded, two paths in one chain, two rectangles at different angles — and
opacity layers in every arrangement tested.

Five of those rows were added after an audit, and each was a slide the default
renderer would not show or drew wrongly while the software one drew it:

| row | what it used to do |
|---|---|
| a stroke of no width, over a fill | declined, fill and all (`stroked`) |
| a segment of no length | declined |
| two rectangular clips at different angles | declined (`clipped`) |
| a path clip inside a rotated rectangle | **drawn wrongly, and presented** |
| 256 stroke stamps on one pixel | **drawn with a hole, and presented** |

#### `Paint::anti_alias` was being ignored

`Paint` carries an `anti_alias` flag. The software renderer honours it — it
snaps a span's ends to pixel centres in *x*, so membership is all-or-nothing
horizontally — and this backend read it nowhere. That is a **silent
disagreement**, the class of defect this whole file exists to prevent, and it
had been there since the first fill.

It is declined rather than honoured. A multisampled target computes coverage per
sample for every triangle and offers no per-draw way to stop it, and nothing in
the runtime or either deck sets the flag — it exists so a test can reason about
exact pixel membership.

**It was found by a threshold that was briefly too tight, and that is worth
being honest about.** It measured worst 64 across 3 channels of 76,800 — which
is inside what the census now admits as corner quantisation. Counting pixels
cannot tell a difference that small from noise, so the fix is to decline the
capability rather than to keep a tolerance narrow enough to catch it. See
`STRAY` in the census for the same point stated where a reader will hit it.

### Opacity layers

A group with opacity below one and **more than one drawable child** must
composite as a unit, which is `PushLayer` / `PopLayer`. These were declined for
a long time, with a note saying declining them was what kept blending exact, and
the note was right:

> GPU source-over and `Color::over` agree only where the backdrop is opaque; a
> target is cleared to an opaque page colour and blending leaves alpha at one.
> A layer starts transparent. The answer is probably premultiplied blending.

It was. Done once for the whole backend rather than as a second path: both pixel
shaders emit premultiplied colour and `blend` reads `ONE, INV_SRC_ALPHA`. That
is algebraically identical to the straight-alpha version wherever the old one
was valid — `src*a + dst*(1-a)` either way — and **every agreement test and all
six deck comparisons were unchanged by the switch**, which is what says the
algebra was right rather than merely plausible. It also removed a divide from
the image shader, which used to un-premultiply a texel so the blend could
multiply it straight back in.

A layer is then an ordinary render target from a small pool, cleared to
transparent, drawn into, resolved, and drawn onto its parent as one textured
quad at the group's opacity. `ps_image` already multiplies a premultiplied texel
by the vertex alpha, so compositing needed no new shader.

The target stack lives in `execute` rather than on the device. That is not
tidiness: a pool the device both owned and handed references out of cannot
coexist with `&mut self` on every draw, so a layer is *moved* out of the pool
for as long as it is open and moved back on close.

#### The bug that looked like a blending bug

Opening a layer must **flush first**. Fills are batched into one vertex buffer
and submitted at the next `flush`; switching targets without flushing sends the
parent's backdrop into the layer, where it is then composited at the group's
opacity.

It presented exactly like a premultiplication error — wrong colours, only at
layers, only where something had been drawn first. The two cases that caught it
are the two with a backdrop: a layer over a filled background (worst 137) and a
nested layer whose outer layer had already drawn (worst 99), against worst 1 for
a layer with nothing behind it. Removing the flush again reproduces both, which
is how the census earns its place: the simplest layer scene passes either way.

### Clips that are not one rectangle

A clip chain is **every clip from a node up to the root, intersected**, and
`stage_render::clip_plan` hands a backend all of them. `ClipPlan::rect` is
`Some` when the whole chain is rectangles sharing an orientation — a pane, a
clipped box, a figure's viewport, which is nearly every chain — and that case is
one quad written into depth, as below. Anything else is laid down **a clip at a
time**:

1. depth is cleared to **zero**, which is "inside";
2. for each clip, its path's winding goes into the stencil exactly as a fill's
   does (`begin_stencil`, under the clip's own fill rule);
3. a quad over the whole target writes depth **one** wherever the stencil is
   still zero (`begin_clip_exclude`) — the clip's *outside*, taken away;
4. the stencil is cleared, and the next clip does the same.

What is still zero at the end is inside every clip. That is their intersection,
for any number of clips of any shape at any angle, and no path-versus-path code
exists anywhere.

The shader emits one depth and the exclusion needs the other, so the "outside"
value comes from the **viewport**: a depth range of one-to-one maps everything
drawn through it to one. That saves a constant buffer or a second shader for a
draw that happens once per clip change.

#### What this replaced, and why

The first version handled "rectangles, and at most one path that is not a
rectangle": the path went in through a stencil pass and a cover that wrote
depth *inside*, and the rectangles restricted that cover quad. It was chosen
from what decks were thought to contain. An audit found three things wrong with
it, all reachable from an ordinary deck:

- **Two paths in one chain were declined** — a rounded box inside a rounded box.
- **Two rectangles at different angles were declined** — a clipped box turned a
  few degrees inside a pane. Each was recognised as a rectangle; the second was
  then asked to be axis-aligned in the *first* one's space, was not, and took
  the whole plan with it through a `?`.
- **A path inside a rotated rectangle was drawn wrongly.** The rectangles
  reached the cover quad as their *device bounding box*, which is the rectangle
  only while nothing is rotated. Turned, the box is bigger by a triangle at each
  corner and the path showed through them. The frame was complete, so it was
  presented, and nothing but a comparison could see it.

A declined chain is a frame that is never presented, so the first two were
slides that stopped changing on the default renderer. Excluding each clip's
outside in turn removes all three at once and is less code than the special case
was. The only chain with no plan now is one that names a clip the list does not
hold — a malformed list — and that is what `Executed::clipped` counts.

#### The stencil has to be wiped afterwards, not merely covered

The exclusion draws where the stencil is **zero** and so leaves the winding
exactly where it was. Left there, it is the first thing the next clip's pass —
or the next fill's cover, which paints wherever the stencil is nonzero — finds.
`set_clip` clears the stencil after each clip. The same lesson was learned once
already with the older scheme, at worst 255: a clip that admitted a whole
ellipse where it should have admitted the part inside a rectangle.

#### A clip is remembered against the target it was written into

`Device::clip` holds `(target identity, ClipId)`, not a `ClipId`. A `ClipId` is
unique within one recording and not between recordings, and the depth buffer
belongs to a target — so remembering the id alone means that drawing scene B
into a fresh target, where B's first clip happens to reuse A's last id, skips
laying the clip down and reads whatever that depth buffer contained.

The census does exactly this, a target per capability, and it produced a clip
cutting to a shape from the scene before. The identity is a **counter**, not the
address of the depth-stencil view: a target dropped before the next is created
frees its view, and the allocator may hand the same address back — which is the
`ResourceId` aliasing mistake wearing different clothes, and was rejected here
because that one had already been paid for once.

### The upload cache, and the key that was wrong

The obvious key is `(ResourceId, level)`. It is wrong: a `ResourceId` is unique
*within* a deck and not between decks, so that cache served one deck's figure
for another's. It cost a title slide, and **no isolated test could see it** —
they all use one deck. What found it was the sequential measurement running two
decks through one device, and the tell was the outlier counter: 2.7 million
channels past the two-edge bound where quantisation gives one.

Nor would an address do: an allocation freed and remade lands wherever it lands.
So `stage_render::Texture` now mints a `TextureId` at construction, unique for
the life of the process, and the cache is keyed on `(TextureId, level)` — sound
by construction rather than by an argument about what addresses get reused.
`two_textures_sharing_a_resource_id_do_not_alias` is the guard, and keying on a
constant makes it fail.

The cache is **bounded by bytes and evicted least-recently-used**: a long deck's
figures are more than a card wants to hold, and an unbounded cache in a
presentation that runs for an hour is a leak with a different name. Least
recently used, because a presenter moves between neighbouring slides. An image
larger than the whole budget is held rather than thrashed — drawing it beats
drawing nothing. `Device::set_upload_budget` exists so a test can drive eviction
with a budget it can exceed in a millisecond.

It is worth about 15% of a frame: 3.97 and 4.40 ms became 3.47 and 3.51.

#### An upload is retired when its texture is replaced

Identity says whether two textures are the same texture. It cannot say that one
has been *replaced* — and a film replaces the texture under one resource thirty
times a second, each with an identity of its own. The cache kept every frame
until the byte budget pushed it out. About a second of 1080p filled the default
budget; the figures on neighbouring slides were evicted to make room for more
dead frames; and from then on every upload was matched by an eviction, which is
exactly what `Uploaded::is_thrashing` reads as "the figures do not fit". A deck
with one video in it said so on the overlay, and it was not true.

So a texture carries a **lineage** as well (`stage_render::Texture::lineage`):
the identity of the first texture in a run of replacements, handed on by
`TextureCache` when one texture takes another's place. Before uploading a
texture, `Uploads::retire_predecessors` drops every upload of the same lineage
under a different identity. A film now holds one frame on the card.

Retirements are counted apart from evictions (`Device::retirements`), on
purpose: an eviction says the working set did not fit, a retirement says a film
moved on a frame. `a_film_does_not_fill_the_card_with_frames_it_has_finished_with`
draws forty frames through a budget of four and asserts no eviction at all.

#### A replaced texture is written into, not made again

Retiring a film's last frame still left every frame made from nothing: an
unchangeable texture, uploaded whole through `CreateTexture2D`, which for a
3840 x 2160 picture was 4 to 25 ms of the worker on the integrated Radeon,
with the frame loop waiting on it. So a texture that took another's place
(its lineage is not its own identity) is uploaded **writable**, and a
retired writable upload is kept as a spare, counted in the budget and the
first thing evicted from it. A later texture of the same lineage, slot and
size is written into a spare (`Device::refill`: a discarding `Map`, and the
rows copied at the driver's pitch, in bands on up to eight cores past 4 MB
-- `copy_rows`; one thread's copy was 25 to 38 ms of a 4K picture with a
MATLAB pool keeping memory busy, eight's 6.5).

**Two spares, and the older is the one written** (`SPARES`). The spare just
retired is the picture still on screen, perhaps still being drawn, and a
discarding `Map` of a texture the GPU has not finished with waits for it:
refilling that one held the worker 14 ms a picture in `Map`, the driver
turning between two copies of the one texture. Written into the texture of
the picture before, the `Map` took 12 microseconds. So a film holds two
textures on the card, 66 MB at 4K; the first picture of a run is still made
unchangeable, as a figure is, and spares of a slot the lineage no longer
draws go when it is next replaced. `Device::refills` counts the refills, and
the film test holds forty frames to two textures and every frame landing
whole at an awkward width.

## One buffer a frame, not one a shape

Every fill used to create its own immutable vertex buffer: on a real slide that
is a hundred and thirty allocations a frame before a triangle is rasterised, and
on the four-thousand-rectangle benchmark it was **twenty-seven of the thirty
milliseconds**. Fills are now queued into one `Vec` and written to a single
**dynamic** buffer with `WRITE_DISCARD`, which hands back fresh storage rather
than stalling on the last frame's draws.

The draw calls are unchanged — a fill is still a stencil pass and a cover pass.
Only the buffer went away, and it was most of the cost.

**Ordering is what makes this need care.** Z-order is draw order (§12), so a run
of fills held back past an image would surface above it. `draw_image` flushes
the pending run before drawing itself, and `execute` flushes at the end.
`read_back` and `Presenter::present` flush too, because a caller who has to
remember will eventually not — and the symptom would be a frame missing its last
run of fills.

## Translucency: coverage and alpha commute

> **Superseded in one respect, and it is the one this section is about.** The
> blend state is now `ONE` / `INV_SRC_ALPHA` on **premultiplied** colour
> (`pipeline.rs`), and opacity layers are **implemented** rather than declined.
> The premultiplied switch is exactly the answer this section predicted would
> be needed — see the paragraph on `Executed::layers` below, which called it —
> and it removes the "backdrop must be opaque" condition, because a layer that
> starts transparent composites correctly under it. Everything else here still
> holds: the commuting argument, the measurements, and the reason a translucent
> counter would be a lie.

Source-over blending, originally `SRC_ALPHA` and `INV_SRC_ALPHA` on straight
(non-premultiplied) colour. It matches `stage_core::Color::over` exactly, but
only under a condition worth stating: **the backdrop must be opaque**. The
software formula divides by the composited alpha; the GPU's does not, and the
two coincide when that alpha is one. A target is cleared to an opaque page
colour and source-over leaves alpha at one, so it holds.

Multisampling does not disturb it, which is the part that could have gone
either way. For a pixel with coverage `c` and source alpha `a`, the software
computes `src*(c*a) + dst*(1 - c*a)`. The GPU blends `c` of its samples fully
and leaves the rest; the resolve averages `c*(src*a + dst*(1-a)) + (1-c)*dst`,
which multiplies out to the same thing. Coverage and alpha commute.

Measured: three stacked half-transparent rectangles on whole pixels agree
**exactly** — worst 0 — so 8-bit blending on the target and `f32` blending in
software land on the same byte for these values. Translucency over an
antialiased edge measures worst 52, bias −0.009.

**What this cost was a coupling**, recorded on `Executed::layers`: opacity
groups were declined, and declining them is what kept the backdrop opaque.
A layer starts *transparent*, so whoever implemented layers had to answer the
condition above — probably with premultiplied blending into the layer. That
is what happened, and it is why the blend state changed: `Device::take_layer`
clears a pooled multisampled target to transparent, `composite_layer` resolves
it and draws one textured quad at the group's opacity, and `Executed::layers`
now counts only the case where no target could be had.

The `translucent` counter is gone rather than left reading zero. An always-zero
counter suggests a check that no longer exists.

## Strokes: one stroker, not two

A stroke becomes a fill through `stage_core::stroke_contours` — **the same
function the software renderer calls**, with the same half-width and the same
tolerance. So the two cannot disagree about where a join or a cap goes, because
there is only one implementation of the question. (This backend calls it as
`stroke_into`, which writes the same stamps over storage kept from the last
stroke; `stroke_contours` is `stroke_into` with storage of its own. See "Shapes
kept between frames".) The stamps overlap by
construction, and are drawn as their **union** — which is what the software
path's forced nonzero rule computes, and is not quite what a nonzero *winding
count* computes here.

### A stroke is a union, and its stencil saturates

A fill counts winding with `INCR` and `DECR`, which **wrap**, and must: a fan
folds back on itself for a non-convex contour, and the count passes below zero
on the way to the right answer. But a stroke's stamps are all forced to one
orientation, so their count only goes up — and an eight-bit count that only goes
up reaches zero again at 256, and zero is "outside". A sample that exactly 256
stamps cover was not painted. A dense series (thirty thousand points across a
few hundred pixels) or a coastline drawn small gets there; the software renderer
has no eight-bit counter and drew those samples.

So a stroke goes through `Device::fill_union` and its own stencil state: **both
faces `INCR_SAT`**. Saturating would be wrong for a fill and is exact here,
because every stamp is convex — a segment's quad, a join's wedge or kite, a
cap's half-disc — so its fan never folds and "some triangle covers this sample"
is precisely "some stamp does". Both faces count, so nothing depends on which
way the stamps face once y has been flipped on the way to clip space.

The alternative considered was splitting a stroke into batches of at most 255
stamps. It is wrong for a translucent stroke: each batch needs its own cover
pass, and the overlap *between* batches would then be blended twice.

Measured on `examples/stress` and `examples/demo`, every state: identical
agreement with the software renderer before and after, to the last digit. The
row that differs is the one built to — 256 passes along one line.

### A stroke with nothing to draw draws nothing

`stroke_contours` answers with no stamps for a stroke of no width and for a
butt-capped segment of no length. The software renderer fills the empty list
and carries on. This backend used to count it as a decline (`stroked`) and skip
the shape's *fill* with it — so `boxed().stroke(colour, pt(0.0))`, which is how
an author turns a border off without deleting the line, was a frame the GPU
refused to present. It is dropped now, the fill is drawn, and `stroked` is a
count that no longer feeds `declined()`.

This is the shape to prefer wherever it is available. It is why strokes took an
afternoon and cost no new agreement risk, while images will cost some: there is
no equivalent shared function for a bilinear sampler.

A shape that is both filled and stroked is decided **entirely before anything is
drawn**. Filling it and then declining for some other reason would leave a
partial shape on the target while `complete()` still called the frame whole,
which is the one thing `Executed` exists to make impossible.

## Clips, in the depth buffer

A rectangular clip is a rectangle written into the **depth** buffer at zero,
with everything outside it at one; a draw under it tests `EQUAL` against the
zero its shader emits. The buffer was allocated beside the stencil from the
beginning and went unused until now.

**It is multisampled along with everything else**, which is the whole reason to
use it rather than a scissor rectangle: the clip edge resolves at the same eight
samples as the geometry, so a clip at a fractional coordinate is antialiased
rather than cut square. Radiometric's clips sit at 1402.67, 538.67, so that is
not hypothetical.

Nested rectangular clips that share an orientation are intersected on the CPU by
`stage_render::rectangular_clip` and laid down as one rectangle — five levels of
`TernaryArrow.svg` become one quad. A clip that provably contains everything
under it is skipped entirely. A chain that is *not* one rectangle is laid down a
clip at a time, the other way up; see "Clips that are not one rectangle".

**The clip restricts the stencil pass, not the cover pass.** Winding that
accumulated outside the clip would survive a cover pass which zeroed only what
it painted, and leak into the next path. Restricting where winding is written at
all leaves nothing to leak.

Two things learned by breaking them rather than by reasoning:

- **Lifting a clip clears nothing.** An unclipped draw uses a state with the
  depth test off, so what the buffer still holds cannot reach it. Removing the
  clear-on-lift changed no test, which is how it was found to be work rather
  than a safeguard.
- **Setting a clip must clear.** The previous clip's zeros would otherwise let
  its area through as well, and two clips in a row would draw through their
  union. The lift test does not catch that at all;
  `two_clips_in_a_row_do_not_draw_through_their_union` catches it at worst 255
  over five thousand channels.

## Declining is the design

`execute` draws general antialiased paths, images, strokes, translucency,
rectangular and non-rectangular clips, and opacity layers. What matters is what
it does with the rest: it **counts** it, by reason, on `Executed` — and
`Executed::complete()` says whether the frame was drawn in full.

The counters, and what each one actually means today:

| counter | fires when |
|---|---|
| `needs_antialiasing` | the device granted one sample and the geometry is not on whole pixels |
| `wants_hard_edges` | a `Paint` asked for no antialiasing on a multisampled target |
| `clipped` | a clip chain names a clip the list does not hold — a malformed list, never a deck |
| `layers` | no layer target could be had for an opacity group; its subtree is skipped |

`shapes_drawn` and `images_drawn` are the other half of the ledger. There is no
`DeclineReason` enum; these are fields, summed by `declined()`.

`stroked` is on `Executed` too and is **not** a decline: it counts strokes that
had no geometry and so, correctly, drew nothing.

A layer that cannot be had skips everything up to the pop that closes it. The
doc said so for a long time while the code went on drawing those commands into
the parent at full opacity — harmless to a presentation, which never shows an
incomplete frame, and wrong for anything that reads the target back.

A backend that draws what it understands and silently ignores the rest produces
a picture that is wrong in a way nothing reports, which is the failure shape
this project has met four separate times. Nothing may present
an incomplete frame, and the cross-backend comparison asserts completeness
*before* it compares a single pixel — because a backend that declined everything
agrees beautifully with a blank page.

It also makes growth measurable, and `tests/coverage.rs` is that measurement —
the example decks through `execute` at 1920x1080, counting by reason.

**Every number this file attributes to that census before 11 September 2026
counted slides, not states.** Each measurement looped
`for slide in 0..compiled.len()`, called the result "states", and drew each
slide's *base* scene once — so a step's revealed paragraph, its dimmed figure
and its state-local camera were never handed to the GPU by any of them. On a
deck built out of steps that is most of what there is to draw, and it makes the
old command counts and per-state means figures about a different thing. The
census now walks a `Session` state by state, the way `stage::regression::check`
does, and takes the camera from the state rather than assuming an upright one;
the cross-backend comparison composes its rotations *onto* that camera rather
than replacing it, so a step that zooms stays zoomed under the mirror.

**On the XPS 15** (RTX 4050 Laptop, 20 threads), walking every state:

| | stress | demo |
|---|---:|---:|
| states | 68 | 8 |
| drawable commands | 16363 | 559 |
| **drawn** | **100.0%** | **100.0%** |
| declined, every reason | 0 | 0 |

*The counts before the states fix, for comparison, were 40 slides and 10170
commands for the stress deck and 8 and 488 for the demo — the demo's slide and
state counts coincide, which is part of why nobody noticed. Nothing declined
then either, and nothing declines now, so the fix moved the size of the sample
rather than the answer.*

**On the AMD desktop** (RX 9070 XT, 32 cores) the same census reports 100% and
nothing declined. Both are green because every capability these decks use is
drawn; the counters stay because a device that grants no multisampling and a
layer with no target are both still declines, and a backend that met one
silently would produce a wrong slide that nothing reports.

*History:* the earlier version of this table, against the two retired reference
decks (ADR-0017), read 2702 and 4035 drawable commands at 100% drawn with a
single clipped command; and before the target became multisampled,
`needs_antialiasing` was **93.6%** and **97.9%** of them. Reading that is what
set the order of the work: clipping and opacity layers, both of which looked
like substantial subsystems, were between them 0.0% of those decks, and
antialiasing was not the next thing but very nearly the only thing.

`needs_antialiasing` survives as a count rather than an assumption: a device
offering no multisampling at all would otherwise draw every edge hard and say
nothing.

### The hole in it: a path that neither drew nor declined

Reported from a real session, and worth putting near the top of this file rather
than at the bottom: **`B` outlined nothing under `--gpu` and outlined everything
in software.** The inch grid, `shift-B`, was worse — it was drawn, and about a
tenth of it appeared.

Not a decline. `Executed` counted nothing, `complete()` said the frame was
whole, and it was presented. Every guarantee in the section above was intact and
the picture was still wrong, because there was one path through `execute` that
did neither:

```rust
let outline = flatten(&shape.path, transform);
if outline.is_empty() {
    continue;                       // counted by nothing
}
```

and `flatten` was throwing geometry away:

```rust
contours.retain(|contour| contour.points.len() >= 3);
```

**A contour of two points encloses no area, so it cannot be filled — and it is
exactly what a stroke turns into a visible quad.** A `move_to` and one `line_to`
is a straight line. The filter deleted every one in the project before
`stroke_contours` ever saw it: the whole developer grid, and the leader lines of
the bounds overlay. The software renderer hands `path.flatten` to the stroker
unfiltered, which is why only one backend lost them.

The filter also bought nothing. `Device::fill` already skips contours of fewer
than three points, for the same reason and in the right place. Removing it is
the whole fix.

**Why nothing caught it.** Three separate safety nets, each looking slightly
past it:

- The **census** counts declines, and this declined nothing.
- The **agreement tests** stroke a rectangle and a cubic — five and six points
  wide, many points long. Every stroke test was in a regime where the filter was
  invisible. `hairlines_thinner_than_a_pixel` and `a_single_hairline` are the
  cases that were missing, and both fail with `nothing was drawn` when the
  filter is put back.
- The **reference-deck comparison** renders slides, and neither reference deck
  contains a straight-line stroke. Its numbers are byte-identical either side of
  this fix. That is worth stating plainly: 172 states across six cameras, and
  the decks simply do not exercise it.

**Was it about one vendor?** No, and that is checked rather than reasoned.
The defect was in `flatten`, which is path arithmetic on the CPU that never
reaches a driver — but "it cannot possibly be vendor-specific" is what everybody
says before it is. `hairlines_agree_on_every_adapter_this_machine_has` puts the
same scene through every hardware adapter *and* through WARP, which is
Microsoft's own rasterizer and shares no code with any vendor's. Four
independent rasterizers, **worst channel difference 0** against the software
renderer on all of them. Nothing about this backend is vendor-specific: the only
code that knows a vendor exists is `Adapter::vendor_name`, which prints a word.

What actually caught it was a person pressing a key. So the overlays are now
compared like anything else — `switching.rs::the_overlays_draw_the_same_picture_on_both_backends`
draws the real bounds and grid scenes at 1280x720 on both backends and compares
the **count of lit pixels** as well as the per-channel difference. The count is
the assertion that matters here: a per-channel bound cannot see a line that is
simply absent, because an absent line differs from a present one only where the
line was. The grid painted 4941 pixels against software's 46553; it now paints
46449.

**Reading that table found a defect in the table.** `clipped` was 0 while the
radiometric recordings contained six clips — because the clip test lived inside
the `Shape` arm, so a clipped *image* was attributed to `images`. Still declined,
so nothing drew wrongly; but the column read as "clipping does not appear in
these decks", which would have sent a later increment to the wrong subsystem.
The clip is asked about first now, for every kind of command. A count that
exists to direct work has to be right about *why*, not only about how many.

## Agreement with the software renderer

`tests/agreement.rs` records one `RenderList` and executes it both ways.

Two rules make it mean something:

- **Completeness first**, as above.
- **The scenes are chosen so the two *should* agree exactly.** The software
  renderer computes analytic coverage; this backend rasterizes with **8 or 16
  multisamples** (best-first from `SAMPLE_COUNTS`, granted by
  `CheckMultisampleQualityLevels` for the colour *and* depth formats, falling
  back to 1), which is a quantised approximation of the same thing. On an edge
  falling between pixels they will differ by up to a sample step, and a
  disagreement larger than that is real work still to do rather than something
  to hide under a loose tolerance. So these scenes use rectangles on integer
  pixel boundaries, where coverage is 0 or 1 and both agree by construction, and
  the tolerance that remains is one step of `UNORM` quantisation. `parity.rs`
  and `coverage.rs` are where antialiased geometry is compared, under the
  sample-step bound.

  The bound is a **constant** in the tests that assumes eight samples — "two
  times 255/8". A card that grants four would fail every antialiased comparison
  with no message saying why. Latent: NVIDIA and AMD both grant eight here.

### A tolerance sized for quantisation hides geometry, so it is not the only test

A deliberate 2.5% error in the stroke half-width **passed all sixteen agreement
tests**. That is exactly what this file warned could happen and did: a stroke
0.125 px thin all the way round moves each edge pixel by less than the bound
that multisample quantisation needs.

The fix is a third statistic rather than a tighter number. Quantisation is
*unbiased* — an edge lands above the true coverage as often as below, so it
cancels along an edge. A geometry error does not cancel: a stroke drawn thin is
thin everywhere. So the **signed** mean difference separates them cleanly:

| | correct | 2.5% thin stroke |
|---|---:|---:|
| signed bias | +0.013 to +0.059 | −0.257, −0.316, −0.507 |

An order of magnitude apart, and opposite in sign. The bound sits at 0.10,
which bounds the sensitivity honestly at roughly a 1% geometry error.

Widening those scenes is how this backend grows, and each widening should fail
here first. Shifting the GPU output by a single pixel fails the tests and names
the first disagreeing pixel; swapping the two fill-rule states fails exactly the
two tests that distinguish the rules and leaves the rest passing. Both were
checked by doing them.

### And then on real slides

`coverage.rs::the_reference_decks_agree_between_backends` is the test the rest
of this was for. It runs the two reference decks — real text, real geometry, at
1920x1080 — through both backends and compares. A state is compared **only if
the GPU drew all of it**, because comparing against a partial frame measures
nothing.

On the XPS 15, every state of both example decks, through three cameras:

| | states compared | worst channel | worst per-state mean | past the two-edge bound |
|---|---:|---:|---:|---:|
| stress, as the state has it | **68 of 68** | 74 | 0.1618 | 253 of 564M (0.000045%) |
| stress, rotated 45 degrees | 68 of 68 | 62 | 0.0958 | 0 of 564M |
| stress, mirrored and turned | 68 of 68 | 58 | 0.0342 | 0 of 564M |
| demo, as the state has it | 8 of 8 | 57 | 0.1105 | 0 of 66M |
| demo, rotated 45 degrees | 8 of 8 | 59 | 0.0691 | 0 of 66M |
| demo, mirrored and turned | 8 of 8 | 57 | 0.0398 | 0 of 66M |

*History, from the two retired reference decks (ADR-0017): radiometric 42 of 42,
worst channel 95, worst per-state mean 0.29, 241 of 348M past the bound;
ergodic 44 of 44, 70, 0.16, 1 of 365M.*

The worst channel is above the two-edge bound of 64 on one row, which is why the
last column is there: a *handful* of pixels past it is several edges crossing
one pixel — a miter tip, a glyph stem meeting a serif — and is quantisation.
Thousands would be a structural disagreement wearing the same clothes. 253 in
564 million is the first. The per-state means say what matters: across two
million pixels of a real slide the two renderers differ by a sixth of one 255th
on average.

**Nothing is now left uncompared**: every state of both decks, under every
camera, is drawn in full and compared. The sentence that used to stand here —
"the states not compared are the ones still holding an image, a stroke or a
translucent fill" — has been true of nothing since those four capabilities
landed.

## Is it faster? Yes — about thirty times, on real slides

**This section previously said no, and then said six times.** The "no" was
measured when the backend drew solid rectangles and nothing else. The "six
times" was measured on the wrong adapter (ADR-0016), which is a different kind
of wrong and a more embarrassing one: it was a correct measurement of a machine
nobody meant to be running.

Both backends draw whole reference-deck states, so the comparison is the thing a
presenter actually waits for — on the card the backend now chooses:

| | GPU mean | GPU worst | software mean | software worst | ratio |
|---|---:|---:|---:|---:|---:|
| radiometric, 42 states | 0.44 ms | 1.16 ms | 13.15 ms | 15.63 ms | **29.6x** |
| ergodic, 44 states | 0.49 ms | 0.83 ms | 13.07 ms | 15.29 ms | **26.8x** |

Software across the AMD desktop's 32 cores. Both halves run back to back,
because absolute numbers on any one machine drift far more between sessions than
the difference being measured.

**That table is from the retired reference decks; this one is the example
decks, every state, on the XPS 15** (RTX 4050 Laptop, software across its 20
threads), taken on an idle machine after a first attempt made while other
crates were compiling had come out at 3.41 and 3.36 ms for the GPU — a
reminder that a timing run needs an idle machine, and that the difference
between a loaded one and an idle one is larger than the difference being
measured:

| | GPU mean | GPU worst | software mean | software worst | ratio |
|---|---:|---:|---:|---:|---:|
| stress, 68 states | 2.75 ms | 5.48 ms | 15.50 ms | 18.23 ms | **5.6x** |
| demo, 8 states | 2.83 ms | 4.33 ms | 13.97 ms | 15.77 ms | **4.9x** |

This is wall-clock from the frame loop's side — upload, draw and present — and
so it is not the number the per-adapter census reports, which reads the GPU's
own timer around the draw alone: 0.60 ms mean and 0.75 worst for the demo,
0.88 and 1.29 for the stress deck's 68 states, on the same card in the same
session. The two differ by what presenting costs on a hybrid laptop, and both
are inside a 60 Hz frame with room to spare.

The number that matters is not the mean but the **worst frame**: the GPU's worst
is a sixteenth of a 60 Hz budget, and the software renderer's worst is inside
one but with little room for a deck heavier than these. §30's target is met on
the slowest slide rather than on the average.

**Nothing about the drawing changed between six times and thirty.** The whole
difference is which card the device was created on, which is why ADR-0016 exists
and why the per-adapter table in it is the honest form of this measurement:
same process, same code, one card against another.

### Shape count, where the synthetic benchmark stops being informative

| rectangles | GPU | software x1 | software x32 |
|---:|---:|---:|---:|
| 100 | 0.56 ms | 2.33 ms (4.2x) | 9.70 ms (17.3x) |
| 1000 | 1.86 ms | 19.09 ms (10.3x) | 11.30 ms (6.1x) |
| 4000 | 5.75 ms | 72.80 ms (12.7x) | 15.07 ms (2.6x) |

**These GPU numbers are worse than the ones this table held before, on a faster
card, and that is not a regression.** This benchmark flushes per measurement
rather than amortising the read-back, so it is latency-bound: a submit, a
resolve, a copy and a map, none of which a bigger card makes shorter. It also
runs the two backends in one process, so the software half's 32 threads contend
with the GPU half's submission.

It is kept because it was right about the *method* and because it still says
something true — the advantage no longer shrinks as the scene grows, which is
what batching fixed. It is no longer the number to quote. The real-slide table
above is, and the read-back is amortised out of that one.

Run with `--test-threads=1`, which matters and was got wrong once here already:
without it these measurements compete with each other for the same twenty cores
and report nonsense — 620 ms for a thousand rectangles in one run.
`rendering.md` records the same trap about `frame_cost.rs`, which is where the
`#[ignore]` on all of these comes from.

Software is across all twenty threads of the XPS 15 (RTX 4050 Laptop); both
halves are run back to back, minutes apart, because absolute numbers on any one
machine drift far more than that between sessions.

The number that matters is not the mean but the **worst frame**: the GPU's is
inside a 60 Hz budget and the software renderer's is two and a half times over
it. §30's target is met on the slowest slide rather than on the average.

**The read-back is amortised out**, and doing that changed the answer by a
factor of four. Presenting hands a surface to the swapchain and never reads it
back; timing a resolve, a copy and a map into system memory per frame measured
the harness. Twenty frames then one flush is the honest shape, and it is the
same trick the synthetic benchmark already used — which is why that one was
right and this one was wrong until it was fixed.

What that earlier measurement *did* get right is that submission is the cost
here: two draws per fill, and an upload per image per frame. Neither has been
fixed, which means the thirty times is a floor rather than a ceiling — and the
flush-bound table above is the direct evidence, since it is measuring exactly
the part that has not been worked on.

### The earlier measurement, kept because it was right about the method

> **History, and its conclusion has been overtaken.** What follows was taken
> when the backend drew 1-2% of a slide and had no swapchain. It now presents,
> and on real decks it is 4-6x the software renderer across every core: 0.73 ms
> mean for `examples/demo` at 1920×1080 on the XPS 15 (RTX 4050), 0.47 ms on the
> AMD desktop (RX 9070 XT). The sentence below beginning "there is no measurable
> speedup" is no longer true. The *method* is why it is kept: it is the record
> of measuring submission rather than fill rate, and of the software renderer
> being slower across twenty cores than on one at a hundred shapes.



`tests/coverage.rs` also measures a synthetic workload -- solid whole-pixel
rectangles at 1920x1080, on the XPS 15, GPU timing flushed rather than merely
queued. (When this was taken it was the *only* workload both backends could
draw.)

| rectangles | GPU | software, 1 core | software, 20 cores |
|---:|---:|---:|---:|
| 100 | 1.06 ms | 5.67 ms | 11.56 ms |
| 1000 | 7.07 ms | 39.20 ms | 18.26 ms |
| 4000 | 27.54 ms | 164.64 ms | 37.12 ms |

Against one core the GPU is a steady 5-6x. Against the renderer that actually
ships -- banded across every core -- the advantage **shrinks as the scene grows**:
2.6x at a thousand shapes, 1.3x at four thousand. That is the opposite of what a
GPU should do, and it points at the submission path rather than at fill rate.
Four thousand shapes is four thousand immutable vertex buffers created, eight
thousand draw calls and four thousand full state changes, for about nineteen
million pixels of fill that a modern card would not notice.

The honest summary *at the time* was: **there is no measurable speedup for a
presentation yet**, because this backend draws 1-2% of a real slide and does
not present at all. Both halves of that have since changed — it draws a whole
slide and presents through its own swapchain, and the real-deck timings at the
top of this file are 4-6x the software renderer. Batching had to come first for
that to mean anything -- a per-shape buffer and two draws was a
correctness-first path that was never meant to be the shipping one.

Worth recording as a by-product: at a hundred shapes the *software* renderer is
slower across twenty cores (11.56 ms) than on one (5.67 ms). Spawning a thread
per band costs more than the drawing saves when a scene is small.
`docs/architecture/rendering.md` notes the same effect past sixteen bands on a
full slide; this is the other end of it, and it suggests the band count should
fall out of the scene's size rather than the core count alone.

## Presenting: one frame waiting, not three

DXGI lets three presented frames wait for the display unless told otherwise,
and nothing told it. A presentation that redraws when the mouse moves, which
the crosses on joined plots do (§25), fills that queue on the first movement
and keeps it full: each frame then reaches the screen three refreshes after the
pointer was read, plus the compositor's own, while the system's pointer is
drawn by the hardware at once. The twin cross trailed the pointer by four or
five refreshes.

`Presenter` now asks for one (`Device::queue_at_most`, through `IDXGIDevice1`),
so `Present` waits for the frame before it to go out, and the loop reads the
pointer again only after that. Measured on the development machine (the
integrated Radeon driving a 59 Hz display, a 1916x2004 window, a pointer moving
the whole time), from reading the pointer to the frame being on screen
(`IDXGISwapChain::GetFrameStatistics`):

| slide | frame | three frames (median / p90) | one frame (median / p90) |
|---|---:|---:|---:|
| two linked maps (survey talk, 22) | 2.6 ms | 66 / 82 ms | 32 / 48 ms |
| a survey and its close-up (8) | 2.0 ms | 81 / 82 ms | 32 / 48 ms |

Nothing is lost by it: a frame a presentation draws is one somebody is waiting
for, never one drawn ahead to keep a pipeline busy. A device that refuses the
limit presents anyway with the default, and says so through
`Presenter::latency_error`, which the window test asserts is empty.

## A frame without samples, where none would change it

Multisampling is for edges that cross a pixel. A pixel a draw covers
entirely is the same colour in every one of its eight samples, and their
average is that colour, so a frame whose every edge falls between pixels
comes out the same drawn into one sample a pixel. A film filling the screen
is that frame: the page's background rectangle and one picture, both on
whole pixels. Drawn multisampled it cost the integrated Radeon 21 to 28 ms a
frame at 3840 x 2160 -- the 265 MB target cleared, the picture written into eight
samples, the resolve read -- which was most of a 33 ms beat.

So `Presenter` begins each frame in neither target (`Surface`). A list that
`needs_multisampling` answers no for is drawn into a single-sample target
of the window's size and copied to the back buffer; the first list that
does need samples moves the frame across -- the multisampled target cleared
to nothing and the plain frame drawn into it as one opaque quad, as an
opacity layer is composited -- and the frame carries on there exactly as
every frame once began. The answer is no only for images whose edges all
lie on pixel boundaries or off the target (within a sixty-fourth of a
pixel, inside the sixteenth between a pixel's edge and the nearest standard
sample position), fills whose every edge runs along the grid, and clips on
pixel boundaries; anything stroked, curved, slanted, layered or with a
detail window is multisampled. The present tests hold both paths to the
bytes of drawing multisampled throughout: the film alone, and the film with
a curved shape drawn over it afterwards (the words `+` shows for a few
seconds).

Measured on the radon talk's day film, fullscreen at 3840 x 2160 on the
integrated Radeon, a MATLAB pool on the machine: the card's time a frame
went from 21 to 28 ms (median) to 12, and with this alone the pictures shown
at the film's own speed from 70% to 97%. On WARP, the software rasterizer
(`--adapter basic`), in a window of 1920 x 1100, it was 78 ms and is 22. Zoomed in, the picture's edges are off the screen
and it is still drawn plain, but the page's rectangle then has corners off
the pixel grid and the frame is multisampled; and a slide with words over
the film is multisampled for as long as they are there.

The single-sample target is made the first time it is wanted and costs what
a back buffer does with its stencil: about 100 MB at 3840 x 2160.

## Presenting a frame for so many refreshes, and asking when it went up

`present_after(n)` presents with a sync interval of `n`, one to four: the
frame stays up at least `n` refreshes after the one before it, however long
within that it took to draw. A film's beat stands on it (`video.md`, "A
film's beat"). `shown` reads the swapchain's frame statistics -- which
present the display put up last, at which vertical blank, and the
performance counter then -- and `presents` the count they are numbered by;
`time_frames` and `frame_time` time each frame on the card with timestamp
queries read back frames later, without waiting, for `STAGE_FILM_LOG`.

## A frame kept, for the crosses over it

The crosses on joined plots move with the pointer over a slide that does not,
and the frame loop draws the slide once and begins each frame in which only the
pointer moved from it (`runtime.md`, "Drawing again only what the pointer
moved"). On this backend that is `Presenter::keep` and `Presenter::resume`,
over `Device::keep` and `Device::resume`:

- **Keep** resolves the multisampled target into a `Kept`: one sample per
  pixel, so it costs what a back buffer does (15 MB for the 1916x2004 window
  measured above) rather than another multisampled target (123 MB). It is its
  own texture, not the target's resolve, so `read_back` cannot change what a
  later frame begins from.
- **Resume** clears the target to nothing and draws the kept frame over it, one
  texel to a pixel, through the image pipeline. Every sample of a pixel is then
  the kept pixel, so a pixel nothing is drawn over resolves to exactly what was
  kept. Where a cross covers part of a pixel its samples meet the kept pixel
  rather than the samples that made it, which is the settling an opacity layer
  has; `tests/kept.rs` measures 27 and 54 at worst where a cross's edge meets
  the slide's, inside the bound for a pixel two edges cross, and nothing at all
  anywhere else -- the place the cross was included.

Keeping every multisampled sample instead would be exact and cost a second
multisampled target, up to 265 MB at 4K on a card with two gigabytes; the
difference is a cross's antialiased cut at a plot's edge, for the frame it is
there. A kept frame of another size is refused, and a resize drops it.

## Shapes kept between frames

A kept frame serves a frame in which only the pointer moved. A zoom or a drag
of a plot is a frame in which the plot really is drawn again, and every shape
on the slide went with it: flattened, stroked and fanned into triangles on the
GPU worker, every frame. On the survey talk's slides 23 and 25 that was 50 to
85 ms of the worker's time a frame (audit of 27 October 2026, finding 1).
Measured apart, it was not where it was expected:

- **Fanning, not stroking, was the largest part.** `Device::queue` built each
  fill's vertices in a vector of its own and copied it onto the pending ones;
  for a stroke of a long line, five megabytes of fresh memory a frame. It now
  writes straight into `pending`, which keeps its allocation: 20 to 45 ms
  became about 5 for the same vertices.
- **The stroker's allocations were a few milliseconds.** A stamp each, eighty
  thousand on slide 23. `Device::stamps` is a `stage_core::stroke::Stamps` the
  next stroke is written over (`stroke_into`); the stamps are the same.
- **What had not changed was made again.** A zoom of slide 23's close-up lowers
  the overview beside it again, to move the box on it, and its flight lines --
  two shapes, 376,000 vertices -- were made again with nothing about them
  different. `tessellations.rs` keeps a large shape's vertices (a path of 256
  points or more) once it has been drawn the same in two lists running, and
  `execute` queues a shape that comes back the same from them
  (`Device::queue_built`).

**The same means every input, bit for bit**: the path, compared point by point
on a hit rather than trusted to its hash; the transform; the fill and stroke as
they reach the device, opacity folded in; and the target's size, which places
a pixel in clip space. A kept shape is therefore exactly the vertices making it
again would give, and a clip is laid down when the shape is queued, as before,
so a kept shape under a clip that has changed is cut by the new one
(`tests/tessellations.rs`). A shape that changes every frame is never copied in,
nor is one come back to after a while (a drag out and back would otherwise copy
every line on the way back); past 2^20 vertices, 32 MB, the shapes used
longest ago go.

**What is not kept is a shape whose transform moved.** A camera move, or the
zoomed plot's own lines, are made again. Keeping those would mean tessellating
in the path's own space and applying the view as a transform -- not exact for a
stroke, whose width is in device pixels, so it would be a re-stroke past some
tolerance of scale and a different picture inside it. It was not needed for the
slide where the time was going, and the two linked maps of slide 25, which
both change on every frame, could not use it anyway: their lines are cut to
the view as geometry before they are paths (`plotting.md`).

Measured with every core of the machine sharing with a busy twin (a MATLAB
pool), the worker's median and p90 for a scripted zoom and drag, 1916x2004:

| | `main` | fans and stamps | and kept shapes |
|---|---:|---:|---:|
| slide 23, zoom of the close-up | 53-87 / 64-136 ms | 33-47 / 40-59 | 15 / 18-20 |
| slide 23, drag of the close-up | 60-61 / 71-75 | 35-40 / 39-49 | 13-14 / 17-18 |
| slide 25, zoom of a linked map | 63-69 / 78-84 | 24-42 / 44-54 | 32-39 / 48-51 |
| slide 25, drag one way | 39-50 / 63-87 | 21-25 / 48-52 | 22-27 / 43-61 |
| slide 23, a camera zoom | 62-67 / 75-82 | -- | 36-37 / 48-50 |
| slide 8, light, zoom of the close-up | 0.8-0.9 | -- | 0.7-0.8 |

Every frame of each, read back, hashes as on `main`. What is left on slide 25 is
the frame itself, 450,000 vertices made on one thread: stroking them is 10 to
16 ms, fanning and copying them 7 to 20. Stroking the contours of a large shape
on several threads, and a stencil vertex of position alone (8 bytes, not 32:
the stencil pass writes no colour), are the next two steps if it is wanted.

## Behind a watchdog: a driver that stops answering

A driver call can block for ever. Not fail — *stop*: the call enters the kernel
and never returns, the thread cannot be killed, the process cannot be ended,
and Task Manager hangs enumerating it. It happened twice on the development
machine on 8 September 2026, and a clean reboot reproduced the whole chain in a
minute: the adapter policy chose the RX 9070 XT, whose **monitor is on the
integrated Radeon** — the 9070 drives no display — so every present was a
cross-adapter copy at **two seconds a frame**; the crawling deck was killed
mid-present; and from then on every device creation in every process wedged
inside `D3D11CreateDeviceAndSwapChain`. ADR-0020 has the investigation, and
the adapter policy now prefers a card that drives a display (ADR-0016, amended).
The watchdog stays because both halves of that chain are things a driver
demonstrably does.

Nothing in user space can make such a call return, so the presentation is
built to **not be the thread that made it**:

- `stage_runtime::guard::GuardedGpu` implements the runtime's `Renderer`. A
  worker thread owns the `Presenter`; the frame loop sends it a job and waits
  for the reply with a deadline (`CREATE_WITHIN` 10 s, `FIRST_FRAME_WITHIN`
  10 s, then `ANSWER_WITHIN` 2 s). A missed reply marks the guard dead — every
  later call fails at once — and is reported as `guard::NO_ANSWER`, which
  `backends::device_lost_note` turns into the software fallback the frame loop
  already had for a lost device.
- What crosses to the worker is **owned**: `RenderList::to_owned()` (commands
  hold `Held<Shape>`, `Held<Path>` and `Held<Image>` -- a reference or a boxed copy) and a `TextureCache`
  clone (a map of `Arc<Texture>`). An abandoned worker owns everything it might
  still look at; no lifetime is erased and the runtime stays `unsafe`-free.
- The swapchain is created on a **child window** (`stage_platform::GpuSurface`),
  not the presentation window. A flip-model swapchain owns its window's picture
  for as long as it lives, and a wedged worker's lives for ever; destroying the
  child — a `user32` call that needs no driver, checked on the jammed machine —
  takes it off the screen and leaves the parent a plain GDI surface for the
  software renderer. `Presenter::for_detached` is the door the worker uses.
- A fallback for *no answer* puts `--software` on the `resume:` line, so the
  watcher's next rebuild starts in software at once: the jam outlives the deck.

**What the tests do about it.** `device::driver_answers` creates and drops a
device — after listing adapters, which wedges just the same — on a thread that
can be abandoned, once per process, and `Device::new`, `Presenter::for_window`
and `adapter::adapters` all ask it first. On the jammed machine every test in
this crate stands down with a `SKIP:` line ten seconds after its binary
starts, where before the first of them stuck the runner for ever. The worker
the probe abandoned stays as a one-thread husk of the test binary; the process
handle still signals, so `cargo test` moves on. A presentation never comes
through these doors — the guard creates its presenter on the thread it is
prepared to walk away from.

**Why the display-less card is not merely ranked last.** The kernel classifies
every adapter (`D3DKMT_ADAPTERTYPE`, read in `adapter::role_of`), and a card
that drives no display can present only if it is the hybrid-discrete part of a
hybrid system. On a machine that is not hybrid — this desktop, per `dxdiag` —
there is no supported path from that card to a screen, and the two-second
present was the drivers improvising one. `Adapter::presentable` says so;
`preference` leaves such a card out; `--adapter` naming it is refused with the
sentence; and `tests/adapter_cost.rs` does not measure it, which is why that
test needs no deadline. ADR-0016's third amendment has the table.

**And which display, not merely a display.** The policy's first key is whether
the card drives the display the swapchain's *window* is on, matched by monitor
handle between `MonitorFromWindow` and each adapter's `IDXGIOutput::GetDesc`
(`Adapter::displays`, `adapter::preference_for`). Counting outputs could not
tell a headset on one card from the monitor on the other, and a headset that
appeared as a monitor would have put the talk back on the cross-adapter path.
`Device::drives_the_window` says what was obtained, and the overlay says
*"(does not drive this display)"* when `--adapter` chose otherwise. ADR-0016's
fourth amendment.

**What this does not fix.** A present that is merely slow on a card that *can*
present — the policy prefers the card driving the window's display, and
`--adapter` can choose another that Windows allows; and
the husk a genuinely wedged thread leaves, which only a reboot clears —
`process::exit` was rejected because `ExitProcess` can block on a thread stuck
in the kernel, turning a clean return plus a husk into a hung exit. The guard
does wait up to `EXIT_WITHIN` for a worker to finish the call it is in, since
ending a thread mid-present is what jammed the driver. `examples/present_probe.rs`
is the experiment that found all of this and is kept for the next driver.

## Errors

`HRESULT` rather than `GetLastError`, so this crate carries its own error type
rather than reusing `stage_platform::Error`. It records the call that failed and
the code, and the code is printed as hexadecimal because that is the only form
in which a D3D error is searchable: `0x887A0004` is
`DXGI_ERROR_UNSUPPORTED` to a search engine and −2005270524 is nothing to
anybody.

## What is not decided yet

- ~~**Whether the GPU should be the default.**~~ **It is**, by the author's
  decision. The bar this set was not another measurement, and it was not one
  measurement that met it: everything the old default was waiting on — nothing
  declined on either example deck, agreement within the multisample bound in
  every camera pose, a swapchain, a chosen adapter, and a fallback that survives
  a device lost mid-talk — is now true, and the last of those is what made the
  flip safe rather than merely justified. `--software` is the opt-out, and exists because the
  software renderer is still the correctness reference (§64) and comparing the
  two on a real deck is how a disagreement gets found. `--gpu` is accepted and
  names the default. **A run that ends up in software says so and says why**,
  which is the condition on the flip rather than a courtesy: with the GPU as the
  default, software can now be reached without anybody typing a flag.
- ~~**Merging the draw calls.**~~ **Measured, and not worth doing.** See below.
- ~~**Non-rectangular clips.**~~ **Drawn**, any number of them in a chain, at
  any angle: each clip's outside is written into depth in turn and what is left
  is the intersection. Nothing a recorder can write is declined for its clips.
- ~~**Opacity layers.**~~ **Drawn**, out of a pool of layer targets, which is
  what forced the blend state to premultiplied — see `Executed::layers`.
- ~~**A swapchain.**~~ **Presents.** `Presenter` owns an `IDXGISwapChain`
  (flip-model, blt fallback), draws into an offscreen multisampled target,
  resolves into the back buffer and flips.
- **A GPU glyph atlas** — the one genuinely open capability. Text arrives as
  ordinary `Shape` commands and is drawn as filled outlines, one
  stencil-and-cover pass per glyph. `SoftwareRenderer::draw` hands its frame the
  CPU glyph cache; `GpuRenderer::draw` passes the frame through bare. See the
  note at the end of this list.
- **The layer pool used to leak, and the fix is a rule.** It kept four pooled
  targets and never evicted by size, and the shader-view cache keyed on texture
  address was never cleared — so a drag-resize, which produces a new size every
  frame, allocated a fresh full-window multisampled target per frame and pinned
  every one of them. Measured on a scratch deck cycling six window sizes: 208 MB
  climbing past 1800 MB with no plateau. The pool is **single-sized** now —
  anything unlike the current size is released before a layer is taken and
  before one is returned — and the view cache is released with it. The rule
  worth keeping: a pool keyed on *count* leaks whenever the thing it holds is
  sized by the window.
- **Device loss does not end the talk.** `Present` and `ResizeBuffers` return
  `DXGI_ERROR_DEVICE_REMOVED` after a driver reset or a TDR, and the frame loop
  used to propagate it out of `run`. The runtime now falls back to the software
  renderer and carries on, and the `D` overlay says which renderer is drawing —
  so the symptom is a slower frame rather than a process that vanished mid-talk.
  The fallback at *creation* time was always there; this is the mid-session one.
- **The flattening tolerance is load-bearing**, and is a constant in `execute`.
  Two backends that flatten one curve differently disagree along its edge in a
  way indistinguishable from multisample quantisation, so it would hide under
  the tolerance indefinitely. It should come from the target the way the
  software renderer takes its own from the canvas.
- **The glyph cache.** `GlyphSource` on a command exists so a backend can key an
  atlas on it, and a GPU atlas is a texture rather than a coverage mask. The
  admission policy that keeps a camera pan from thrashing the software cache is
  a CPU-cost argument and may not apply.
