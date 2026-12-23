# ADR-0016: The adapter is chosen, not left to D3D11

- **Status:** accepted
- **Date:** 2026-09-02
- **Relates to:** AGENTS.md §30, §31, §58, §68; ADR-0004, ADR-0011, ADR-0014

## Context

ADR-0004 chose D3D11 and, in its rationale, wrote:

> The machine has a hybrid NVIDIA/Intel setup; D3D11 handles adapter selection
> and present without us writing a swapchain negotiation layer.

That was a claim about the machine it was written on and a claim about D3D11,
and only the second half is examined here. `D3D11CreateDevice` with a null
`pAdapter` and `D3D_DRIVER_TYPE_HARDWARE` does not choose a *good* adapter. It
takes DXGI's first one. On a machine with one card the two are the same
sentence; on a machine with more than one they are not, and nothing in the API
promises they will be.

The development machine now has four adapters:

```text
  0  AMD Radeon(TM) Graphics (2.0 GiB)      1 display
  1  AMD Radeon RX 9070 XT (15.9 GiB)       1 display
  2  AMD Radeon(TM) Graphics (2.0 GiB)      0 displays
  3  Microsoft Basic Render Driver          software
```

The implicit choice took **adapter 0**: the processor's integrated graphics.
Every frame the GPU backend drew, every number
measured since the machine changed, and every state of both reference decks
compared against the software renderer, was the integrated part's work. Nothing
anywhere said so. The developer overlay reported `d3d11`, which was true and was
half the answer.

The second cost is quieter and worse. ADR-0014 sizes the texture budget as a
quarter of `DXGI_ADAPTER_DESC::DedicatedVideoMemory`, precisely so that the
budget follows the card rather than being a constant with a cliff in it. Sized
from the wrong card it was **505 MiB**; from the right one it is **4076 MiB**.
The ergodic deck needs 302 MiB. It fitted, but the margin came from the wrong
number, and the next deck is the one that would have paid — for a reason no
amount of reading the budget code would have revealed, because the budget code
was right.

## Decision

Enumerate the adapters through DXGI and name one, rather than letting the
runtime pick.

`CreateDXGIFactory1` → `IDXGIFactory1::EnumAdapters1` → `IDXGIAdapter1::GetDesc1`
gives the list. `stage_render_d3d11::adapter::preference` orders it. The winner
is passed to `D3D11CreateDevice` as `pAdapter` with `D3D_DRIVER_TYPE_UNKNOWN`,
which is required rather than merely allowed: an adapter and a driver type
together are `E_INVALIDARG`.

**The policy: the most dedicated video memory wins, and DXGI's own order breaks
a tie.** Software adapters are excluded from the ordering entirely.

`--adapter N` or `--adapter <part of a name>` overrides it, and `<deck> adapters`
lists what the machine has and marks the one that would be chosen.

## Rationale

**Why memory, and not something more direct.** There is no "how fast is this
card" in DXGI. The candidates are: the description string, the PCI device
identifier, the number of outputs, and the memory. A description is marketing
text — the two adapters above share the words "AMD Radeon" and nothing else that
matters. A device identifier would mean this project maintaining a table of
graphics hardware, which is a maintenance liability with no end. Dedicated video
memory is a number the API actually provides, it separates discrete from
integrated reliably because an integrated part has little or none of its own, and
**it is already the number the texture budget is computed from** — so choosing
the card with the most of it makes the two decisions consistent instead of
accidentally opposed.

**Why not "the adapter with a display attached".** It is the intuitive rule and
it is wrong on exactly the machines this matters most on. A hybrid laptop's
discrete card commonly enumerates with *zero* outputs and presents through the
integrated part's display; preferring an adapter with an output would pick the
weaker card there every time. Measured on the machine above, presenting from
adapter 1 works, and `tests/present.rs` asserts that the swapchain lands there.

> **Both halves of that paragraph turned out to be wrong**, and the second one
> was wrong about the very machines it named. See the two amendments below: the
> desktop's monitor was on the *integrated* card, and the hybrid laptop's panel
> enumerates on the *discrete* one — the exact opposite of the prediction. It is
> kept because a rejected alternative that was rejected for a reason that did
> not hold is worth being able to find.

**Why software adapters are excluded rather than ranked last.** The Microsoft
Basic Render Driver enumerates like any other adapter. Presenting a talk through
it would be slower than this project's own rasterizer, which at least knows what
it is drawing — so it is worse than the fallback a caller already has, and being
worse than the fallback means it should never be reached by falling forward.
`Driver::Warp` stays reachable deliberately and explicitly, so that a machine
with no GPU at all still *runs the tests* that check this crate's COM
transcription.

**Why a named adapter that is absent is an error.** `DeviceError::NoSuchAdapter`
is a third variant beside `Unavailable` and `Vtable`, and it is neither: the
graphics stack is fine and the transcription is fine, and what is wrong is the
request. Quietly presenting on a different card than the one asked for would
answer the question with a lie, and the caller's fallback — reporting the error
and using the software renderer — is the honest outcome. It is also refused by
`Device::new`'s WARP fallback, for the same reason.

**Why `Device::adapter` is read off the device.** It walks
`ID3D11Device` → `IDXGIDevice` → `IDXGIAdapter` → `IDXGIAdapter1` at creation
rather than remembering what was requested. "We asked for the big card" and "we
are running on the big card" are different statements, and this whole ADR exists
because only the second one was ever checked — never. `tests/adapters.rs`
compares the device's LUID against the chosen adapter's, which is a test that
could not have been written when the answer was implicit.

## What it is worth, measured

Every state of the ergodic deck at 1920×1080, drawn through `execute` and timed
with the read-back amortised out, on each hardware adapter in turn
(`coverage.rs::what_each_adapter_draws_and_what_it_costs`), on **the AMD
desktop** (Radeon RX 9070 XT, 32 cores). The deck is one of the two ADR-0017
retired, so these rows are history:

| adapter | frame mean | worst frame | texture budget | agreement |
|---|---:|---:|---:|---|
| AMD Radeon RX 9070 XT | **0.47 ms** | **1.02 ms** | 4076 MiB | 70 / 0.1562 |
| AMD Radeon(TM) Graphics | 2.07 ms | 4.31 ms | 505 MiB | 70 / 0.1562 |
| AMD Radeon(TM) Graphics (2) | 2.00 ms | 3.11 ms | 505 MiB | 70 / 0.1562 |

**4.4× on the mean and 4.2× on the worst frame**, which is the number a
presenter waits for. Against the software renderer across the AMD desktop's 32 cores the whole
backend is now 27–30× rather than the ~6× recorded before, and the change to
that ratio is entirely this ADR: nothing else about the drawing moved.

**The agreement column is identical on all three, to the digit.** Worst channel
difference 70 and worst per-state mean 0.1562 against the software renderer, on
every adapter. That was not assumed — two cards need not agree pixel for pixel
in principle, because a multisample resolve pattern is the vendor's business —
and it is the evidence that this change moved *which* hardware draws without
moving *what* it draws. The full six-camera census over both decks reports the
same numbers before and after, byte for byte.

**And then across vendors.** The same policy on **the XPS 15** (RTX 4050 Laptop,
5.8 GiB, beside an Intel Iris Xe) picks the discrete card, excludes WARP from
the preference order, and sizes the budget at 1480 MiB — Intel floors at 256.
The synthetic parity census comes back **identical to the AMD record**: 29 same,
0 differing, 2 declined. The swapchain presents cross-adapter, with NVIDIA
drawing and Intel driving the panel. So the heuristic is not an AMD heuristic,
which was the obvious way for it to have been wrong.

## Consequences

- One more DXGI entry point and two more vtables to transcribe:
  `IDXGIFactory1` (14 slots) and `IDXGIAdapter1` (11), both under the same size
  assertions as the rest, plus `DXGI_ADAPTER_DESC1` at 312 bytes.
- The selection has a fallback chain rather than a single call: each preferred
  adapter is tried in turn, then the implicit null-adapter choice, then WARP.
  A card that enumerates but will not create a device — being reset, a virtual
  adapter — costs the next candidate rather than the whole backend.
- A machine where DXGI cannot be reached at all behaves exactly as before.
- **Every GPU measurement in this repository taken between the machine changing
  and this ADR was the integrated part's.** They have been retaken.

## Alternatives rejected

**Leave it to D3D11 and document the hazard.** What this project did, without
knowing it was doing it, for the life of the backend. The failure mode is silent
and survives every test: the wrong card draws the same picture, so nothing
disagrees, and the only symptom is that the talk feels heavier than it should.

**An environment variable.** `--adapter` is a flag on a command line that
already has `--software` beside it, is listed by `help`, and travels in the
`resume:` line a reload passes back (§58) — as do `--software` and `--present`,
so a rebuild cannot silently move the talk onto the other renderer. An
environment variable would be invisible in all three places.

(Written when the flag beside it was `--gpu` and Direct3D was the opt-in. The
default has since flipped: a presentation runs on the GPU and `--software` is
the opt-out. Nothing in this decision changes — a chosen card still has to be
announced and still has to survive a reload — but the announcement now carries
more weight, because with the GPU as the default a talk can end up on the
software renderer without anybody typing a flag. So a run that does says one
line saying which renderer and why, which is this ADR's own argument applied to
the renderer rather than to the card.)

(That last claim was written here before it was true: `LeftAt::arguments`
carried the slide, the overlays, the window and the focus, and none of the three
flags. It carries them now. An ADR that states a consequence has to be checked
against the code that is supposed to deliver it.)

**Pick by PCI device identifier against a table of known cards.** Precise, and
wrong the day a card ships that is not in the table — which is every card, at
first. The memory heuristic degrades gracefully instead: on an unknown card it
still separates discrete from integrated.

**Prefer the adapter the window is on.** Correct-sounding, and it makes the
choice depend on where the presenter dragged the window — so moving a talk to
the projector would silently change which card is drawing it, mid-talk, with a
swapchain that cannot be recreated without a flicker. The card is chosen once,
when the device is created, and DXGI carries the frame to whichever display the
window is on.

## Amended 2026-09-08: a display before memory

Most dedicated memory was the wrong first key. On the development machine the
monitor turned out to be on the integrated Radeon, and the 16 GiB RX 9070 XT
this policy chose drives no display at all: every frame it drew crossed to the
other adapter through the compositor, at **two seconds a present**, and a
thread killed inside one of those presents jammed device creation for every
process until a reboot (ADR-0020). `preference` now orders adapters that drive
a display first, then by memory; an adapter whose outputs were not counted is
not penalised. `--adapter` still overrides, and the overlay's adapter line says
*"(drives no display)"* when that is what was chosen.

## Amended 2026-09-09: confirmed on a second machine, which chooses the other card

The first amendment was written from one machine, and a rule derived from one
machine is a rule that fits one machine. The XPS 15 — an RTX 4050 Laptop GPU
beside Intel Iris Xe graphics — is the check, and it is the interesting one
because the answer there is the **opposite card**:

```text
* 0  NVIDIA GeForce RTX 4050 Laptop GPU (5.8 GiB)  [NVIDIA]  1 display(s)
  1  Intel(R) Iris(R) Xe Graphics (0.1 GiB)        [Intel]   0 display(s)
  2  Microsoft Basic Render Driver (shared memory) [software] 0 display(s)
```

So the amended policy picks the **discrete** card here and the **integrated**
one on the desktop, and on both it picks the card that owns the panel. That is
the property worth having: the rule is about where the display is, not about
which kind of card it is, and nothing in it names a vendor or a class.

**DXGI and WMI disagree here, and DXGI is the one to believe.**
`Win32_VideoController` reports the Intel part as the adapter holding the
current mode (1920x1200, "Running/Full Power") and the NVIDIA part as
`Availability = 8`, off line — the reading a person gets from Device Manager,
and the reason "surely the integrated one drives the screen" is the natural
guess on any Optimus laptop. DXGI says the output belongs to the NVIDIA
adapter. What governs a swapchain is DXGI's view, so that is what `preference`
reads, and the measurement below says DXGI is describing something real.

**Measured** by `crates/render-d3d11/tests/adapter_cost.rs`, presenting frames
to a real window on each card:

| window | NVIDIA (1 display) | Intel (0 displays) |
|---|---|---|
| 640 x 360 | 0.18 ms | 0.65 ms |
| 1280 x 720 | 0.36 ms | 1.80 ms |
| 1920 x 1080 | 0.83 ms | 2.06 ms |
| 2560 x 1440 | 2.12 ms | 4.86 ms |

Intel is two to five times more expensive to present from, and the *difference*
grows with the pixel count — 0.5 ms, 1.4, 1.2, 2.7 — which is the signature of a
per-pixel copy rather than of a slower card doing the same work. Presenting from
Intel on this machine is the cross-adapter path; presenting from NVIDIA is not.
The policy picks the cheap one.

**The failure mode is not the desktop's, though.** Two milliseconds is a frame
at 60 Hz with room to spare, where the desktop's cross-adapter present was two
*seconds*. Choosing wrongly here would cost throughput; choosing wrongly there
made a talk unusable and jammed the driver. Worth stating so that nobody reads
"cross-adapter" as "wedges" — what wedged was that machine, at that cost, and
ADR-0020 is what makes either survivable.

**And drawing is unaffected by any of this.** Both cards draw all five slides of
`examples/demo` and all forty of `examples/stress` with nothing declined, at 8x
multisampling, agreeing with the software reference to worst channel 73 and 74
respectively and to the same per-state mean of 0.1618 — the same picture, from
two vendors' rasterizers. `coverage.rs`'s `what_each_adapter_draws_and_what_it_costs`
is that measurement and now runs both decks rather than only the demo.

## Amended a third time, 2026-09-08: the kernel says which cards can present

Counting outputs was a proxy. The fact it stood in for is one the kernel holds
and `dxdiag` prints as **"Hybrid Graphics GPU"**: whether Windows classifies the
machine as a *hybrid system*, in which the discrete card is render-only and the
integrated part scans its frames out through cross-adapter resources. That is
the only supported way for a card that drives no display to reach a screen.
Where the machine is not hybrid there is no such path, and what happens when an
application presents from the display-less card is whatever the drivers
improvise. On the AMD desktop — **Hybrid Graphics GPU: Not Supported** on both
adapters — that was two seconds a present, and afterwards a card whose device
creation never returned until a reboot, even after the presenting process had
exited normally.

`Adapter::role` now carries `D3DKMT_ADAPTERTYPE`, read through
`D3DKMTOpenAdapterFromLuid` / `D3DKMTQueryAdapterInfo` in `gdi32`, and
`Adapter::presentable` is the rule:

| outputs | role | presentable |
|---|---|---|
| some | any | yes |
| none | hybrid discrete | yes — the laptop case, measured at 0.73 ms |
| none | hybrid integrated | not claimed; offered last — the XPS 15's Iris Xe under the MUX, which drives nothing while the panel is on the RTX 4050 and still presents at 2 ms (second amendment), because the machine *is* hybrid and has the cross-adapter machinery |
| none | not hybrid | **no** — no supported path to the screen |
| unknown | unknown | not claimed; offered last |

The third row was added after the first draft of this amendment, which would
have refused the Iris Xe with a sentence saying the laptop is not a hybrid
system. It is one; the refusal is for machines that are not.

`preference` leaves a non-presentable card out entirely rather than ranking it
last, because last is still chosen on a machine where it is the only card.
Naming one with `--adapter` is refused before a swapchain exists, with the
sentence: *"drives no display, and Windows does not treat this machine as a
hybrid system … Plug the monitor into it, or name a card that drives a
display."* The adapter-cost test measures only what the policy offers and
prints the same sentence for the rest, which is what removed the need to bound
it with a timer: a test does not time a thing the OS says has no defined cost.

Two more facts from the same `dxdiag`, recorded because they bear on this
machine: the two AMD adapters run **different driver versions** (32.0.21042.62
on the integrated part, 32.0.22042.14002 on the 9070 XT — two Adrenalin
packages), and the Parsec Virtual Display Adapter is a display-only device
attached to the integrated part, which is why DXGI lists that part twice. The
second entry carries the kernel's `IndirectDisplayDevice` flag and is labelled
so in `<deck> adapters`.

## Amended a fourth time, 2026-09-09: the display the window is on, not a display

"Drives a display" was still one step short of the fact. The author asked
whether a VR headset plugged into the 9070 XT, idle, could cause trouble; it
cannot today, because Windows keeps a head-mounted display off the desktop and
out of DXGI's outputs, but the question exposed the rule's gap. Had the
headset appeared as a monitor, the 9070 XT would have counted as driving a
display, memory would have ranked it first, and every frame of a talk shown on
the *integrated* part's monitor would have crossed adapters again — the same
class of mistake as the original, one step removed.

So the policy now asks the question a swapchain actually turns on: **which
card drives the display this window is on?** Each adapter records its displays
by monitor handle (`Adapter::displays`, from `IDXGIOutput::GetDesc`), the
swapchain plan asks `MonitorFromWindow` for the window's, and
`adapter::preference_for` ranks in three grades — known to drive that display,
not known either way, known not to — before the older keys of "drives any
display" and memory. `preference` is the same policy for a window on no
display in particular, which is what a listing has; `<deck> adapters` assumes
the primary display, names each adapter's displays, and says which is primary.
`Device::drives_the_window` reports what was obtained, and the overlay says
*"(does not drive this display)"* when `--adapter` chose a card that does not.

Two limits, stated. A window dragged to a monitor on another card after the
swapchain exists keeps its card; the compositor carries the frames across, and
this project does not re-plan mid-talk. And `Some(false)` is reported, not
refused: a card that drives *some* display is a card the compositor has a
device on, which is a defined path, unlike the display-less card the third
amendment refuses.
