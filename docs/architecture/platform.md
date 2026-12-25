# stage-platform

All Win32 FFI. One of two crates permitted `unsafe` (the other is
`stage-render-d3d11`), and one of ADR-0011's two platform seams.

## Layering

```text
sys      raw declarations, no logic
 |
event    pure message -> PlatformEvent translation (headlessly testable)
 |
window   window lifecycle and the message pump

browser  clipboard  clock  console  fonts  process  surface  -- one OS facility
media                                                           each
```

The translation layer being a **pure free function** is the main design choice
here. `translate(msg, wparam, lparam, &mut modifiers)` takes four integers and
returns an event; it touches no OS state and creates no window. That means the
entire input layer is unit-testable without a display, and it keeps the number
of decisions made inside the `unsafe` boundary as small as possible — which
matters, because this is the first crate where a mistake is memory-unsafe rather
than merely wrong.

## Coordinates and units

Everything here is in **physical pixels**. `stage-platform` deliberately does
not use `Abs`, because ADR-0002 requires logical-to-device conversion to happen
exactly once, in the viewport transform. A platform event carrying `Abs` would
be that conversion leaking downward.

## How the window procedure finds its state

`WndProc` is an `extern "system" fn` with no captured environment, so the state
must be recovered from the handle:

1. `Window::new` boxes a `WindowState` and passes its address as the final
   argument to `CreateWindowExW`.
2. That address arrives as `CREATESTRUCTW::lpCreateParams` with `WM_NCCREATE`,
   the very first message a window receives, and is stored in the window's
   user-data slot.
3. Every later message reads it back out.

`WindowState` uses `Cell`/`RefCell` rather than `&mut`, because Windows
dispatches reentrantly — an exclusive reference would be unsound, not merely
inconvenient. `poll_events` takes the queue with `mem::take` rather than
returning a borrow, so a caller can never hold a borrow across a dispatch that
re-enters the procedure.

`Window::drop` clears the user-data slot *before* destroying the window, so any
message dispatched during teardown sees null and falls through to
`DefWindowProcW` instead of touching freed memory.

## Decisions worth knowing

**`WM_CLOSE` is swallowed and re-emitted as a request.** `DefWindowProcW` would
destroy the window immediately, taking the decision away from the runtime. A
presentation may well want to confirm before exiting mid-talk.

**No background brush.** The renderer owns every pixel; letting the system erase
first causes visible flicker on resize.

On a Mac the content's layer is black for the same reason, and **the title bar's
backdrop is off** (`titlebarAppearsTransparent`). macOS 27 ends that backdrop in
a dark line drawn over the top row of the content, which darkened the slide's
first row of pixels to about a third in a window; full screen has no title bar
and never had it. `titlebarSeparatorStyle` does not remove that line. The window
keeps the system's own colour, so the bar looks as it did.

**A full-screen window on a Mac has no shadow.** The window server draws a light
outline with the shadow, about a point and a half wide and over the content, so
a talk had a pale rim round the whole screen. A window's own pixels, read back,
do not show it: the capture has to include the framing.

**Each window registers a uniquely-named class**, serial-numbered, and
unregisters it on drop. A shared name would fail the second registration and
leak atoms across runs.

**Modifiers are tracked, not queried.** `GetKeyState` would make translation
impure. Losing focus clears them, because the matching key-up is delivered to
whichever window took focus — without that, a modifier stays latched forever.

**Except on the wheel, which carries its own.** `WM_MOUSEWHEEL` puts shift and
control in the low word of `wParam`, and that is the authoritative answer: a
wheel message goes to the window under the *pointer* whether or not it has the
keyboard, so a presenter holding control while their editor has the focus
produces a control-wheel this loop never saw a control key for. Reading the
tracked state made control-wheel — which is how the slide is reached on a deck
of panes (§19b) — work only when the presentation was already in front. Alt has
no `MK_` bit and still comes from the tracked state, which nothing binds.

**A modifier alone is a change, not a key.** It used to be nothing at all: the
state changed and no event said so, which was enough while every use of a
modifier was a key or a wheel that carried it. Holding one is a gesture now —
alt held hides the crosses on joined plots (§25) — and that has to be known
when the hold starts and when it ends. So a transition that changes what is
held is `PlatformEvent::ModifiersChanged { modifiers }`, and an auto-repeat of
a held modifier, which changes nothing, is still nothing. It is deliberately
not a `KeyDown`: the bindings and the two-key sequences look at every one of
those, and a shift pressed between `g` and `g` is not the key that comes next.
On a Mac it is AppKit's `NSEventTypeFlagsChanged` (12), compared against the
last flags said, forgotten when the window loses the keyboard as Windows
forgets them.

**The keyboard never opens the window's menu.** The default procedure takes a
bare alt, or alt and a key, for the keyboard asking for a menu (`WM_SYSCOMMAND`
with `SC_KEYMENU`: a character of nought for alt alone, space for the system
menu, a letter for a menu bar this window does not have) and enters the menu's
own modal loop, which keeps the thread until a key or a click ends it — so
`poll_events` did not return, and the talk stopped drawing, for as long as
nobody pressed anything. Measured before the fix: a posted alt down and up held
the pump until a `WM_CANCELMODE` came 1.5 s later. With alt a held gesture, a
hand lets go of it alone all the time, and a hand holding it to point that taps
space to step on opened the system menu over the slide. So `wndproc` answers
the command itself, every form of it; the title bar's icon still opens the
system menu to a click, and alt-F4, a different command, still closes. Two
window tests post the keys and the command and require the next key through
within two seconds; each fails on the procedure before it.

**The window takes the mouse capture while a button is down.** `SetCapture` on
the first press and `ReleaseCapture` on the last release, counted with a
bitmask so a second button still held does not give it back early. Without it a
button released over another window is never delivered here, the drag stays
held, and the next movement of the mouse pans the camera with nothing down.
An **unsolicited** `WM_CAPTURECHANGED` becomes `PlatformEvent::PointerLost` as
belt and braces: if something takes the mouse away, no button-up is coming at
all, and whatever was held has to be let go.

**Unsolicited is doing load-bearing work in that sentence, and it was missing
for a while.** Windows delivers `WM_CAPTURECHANGED` *synchronously* from inside
`ReleaseCapture` — the documentation is explicit that a window receives it even
when it releases the capture itself — so the procedure re-entered while the
button-up that had just called it was still being translated. The queue read
`[press, PointerLost, release]`, the input layer cleared its drag on the
`PointerLost` and found none left on the release, and `Action::Activate` never
fired: **every hyperlink in the system was dead** (§13), on a path where
`ReleaseCapture` was the fix for the *previous* bug in the same three lines.

So a flag is set immediately before the call and cleared in the
`WM_CAPTURECHANGED` arm, which then returns to `DefWindowProc` without
translating anything. Only a loss nobody here asked for is reported. Two tests
in `crates/platform/tests/window.rs` hold both halves apart: a synthetic click
must produce press-then-release with no `PointerLost` anywhere in it, and a
bare `WM_CAPTURECHANGED` must still produce one.

**And that is the whole of it: `WM_MOUSELEAVE` is deliberately not tracked.**
The item was left open when capture landed, and it is closed here rather than
carried, so what it does and does not cover is written down.

What capture covers is every case where something is *held*: a drag released
over another window, a drag interrupted by a system gesture, an object being
moved or resized, a pane being panned. Those are the cases where a missing event
leaves the runtime in a state the presenter cannot get out of, and none of them
can now happen.

What is left is the pointer leaving with **no button down**, after which
`Session::pointer` keeps its last position. Four things read it, and none of
them is wrong for doing so:

- `B` (the bounds overlay) and `i` (the scene report) go on showing what was
  under the pointer when it left the window. They are developer tools, the
  person who moved the mouse away is the person reading them, and what they show
  is the last thing that was actually pointed at rather than something invented.
- `Escape` resets the pane under the pointer, and falls back to resetting
  everything when there is none (§19b). With the mouse parked outside the
  window, "the pane I was just looking at" is a better answer than "all of
  them", so clearing the pointer would make this *worse*, not better.
- The spotlight (§18b) is drawn round it, and goes on being drawn where the
  pointer left the window. That is the last thing a presenter pointed at, and
  it is the right thing to leave lit while they reach for their notes: the
  alternatives are a light that jumps to the middle of the slide or a screen
  that goes wholly dark, and neither is something anybody asked for by moving
  a mouse. This is the one of the four an audience sees, which is why it is
  argued rather than assumed.

Nothing else is drawn from the pointer: there is no hover highlight, no cursor
that changes shape over a link, and a link is followed on a click — which cannot
arrive from outside the window when nothing is captured. So there is no stale
chrome to clear.

Against that, the cost is not zero. `TrackMouseEvent` has to be re-armed after
every leave, which means either a call inside `WM_MOUSEMOVE` — a syscall per
mouse movement, on a loop that spends a talk doing nothing — or a second piece
of arming state in the window procedure, which is the part of this crate where
mistakes are memory-unsafe rather than merely wrong. And the event would mark
the session dirty on its way out, costing a frame every time the presenter
reaches for something on the desk.

If a hover state ever *does* get drawn — a link that lights up, a cursor that
changes over one — this becomes worth doing, and the paragraph above is the list
of what to check.

**A minimise is not a resize.** `WM_SIZE` with `SIZE_MINIMIZED` reports a client
area of 0x0, which is true and useless: nothing can be drawn at that size and
nobody is looking. Every consumer clamped it to 1x1, so it never crashed
anything — but the GPU backend takes a resize at its word, so minimising a talk
threw away the full-size render target and the multisampled buffers and built
them again from one pixel on the way back. The event is simply not reported, and
the last real size stands until the restore, which sends its own `WM_SIZE` with
the size the window had.

**A window closed on this thread does not close the next one.** `WM_QUIT` is a
property of the *thread*: `Window::close` destroys the window, the `WM_DESTROY`
handler posts the quit, and if nobody pumps afterwards it waits in the queue for
whoever does. The next window's first `poll_events` found it and shut down
before drawing a frame — which is a reload handover, and any test that makes two
windows in a row. `Window::new` drains `WM_QUIT..=WM_QUIT` with `PM_REMOVE`
before it starts, which disturbs nothing else in the queue.

**A sideways wheel is its own event.** `WM_MOUSEHWHEEL` becomes
`PlatformEvent::MouseHWheel` rather than a signed `MouseWheel`, because a tilt
is "look left" and the vertical wheel is "come closer"; folding them together
would zoom when somebody meant to pan. The runtime maps it to a `PanBy` with no
position, like an arrow key.

**Fullscreen is borderless, and belongs to the window.** `set_fullscreen` saves
the style and the outer rectangle, swaps `WS_OVERLAPPEDWINDOW` for
`WS_POPUP | WS_VISIBLE`, and covers the monitor the window is *on*
(`MonitorFromWindow` + `GetMonitorInfoW`, never the primary display — that is
the version that fails exactly when a presenter has dragged the window to the
projector). `SWP_FRAMECHANGED` is what makes the frame actually go. Borderless
rather than exclusive: the swapchain and the surface survive, the compositor
keeps running, and alt-tabbing during a talk does not change the display mode.
The resize arrives as an ordinary `WM_SIZE`, so the renderer learns nothing.
Restoring writes the saved style and rectangle back verbatim, which is why they
are saved rather than recomputed: a window that has been made borderless no
longer carries the frame it had, and the operating system's idea of "restore"
is a maximised window's, not this one's. `WS_VISIBLE` is re-added deliberately —
it is part of `GWL_STYLE`, and a style swap without it takes the window off the
screen, which reads as a crash. `resize_client_area` reads the *current* style
for the same reason: growing a rectangle by a frame the window does not have
would make the client area too large by exactly that frame.

**A window can be created hidden, shown without taking focus, and told not to
animate.** All three exist for one caller: the handover in `stage watch`, which
builds a replacement behind the window already showing and puts it on screen
only when it has a finished frame in it.

- `WindowConfig::visible` and `Window::show` — between creating a window and
  drawing into it there is a moment with nothing in it, and a moment of nothing
  is the flash the loop exists to remove. The window is **cloaked** (`DWMWA_CLOAK`)
  rather than withheld: shown as far as Win32 is concerned, so it has a
  redirection surface the renderer can draw a whole frame into, and kept off the
  screen by the compositor until `show` reveals it. Withholding `ShowWindow` was
  the first attempt and leaves a hole — with no surface, the frame can only be
  handed over after the window is on screen, which was measured at 7.07 ms of
  visible nothing. Where composition is off, that older behaviour is the
  fallback. `is_visible` asks the operating system and then subtracts the one
  case it would answer `true` for and a person would not: shown, and cloaked.
- `Window::show_without_taking_focus` (`SW_SHOWNA`) and `Window::has_focus`
  (`GetForegroundWindow`) — a replacement that activates on every save takes the
  keyboard away from the editor the author is typing in. The runtime asks
  whether the deck being replaced had it and shows the new one the same way
  round.
- `DWMWA_TRANSITIONS_FORCEDISABLED`, set on any window built hidden — the
  compositor's open and close animations are a fade and a slight scale, which
  are right for a window somebody asked for and wrong for one standing in for a
  window already on screen: the replacement fades *in* over what it replaces,
  and the one being taken down fades *out* through it. Failure is ignored; this
  is a nicety, not a requirement.

**The console title is borrowed, not taken.** `console::Title` remembers what
was there and puts it back on drop — and on Ctrl-C, through
`SetConsoleCtrlHandler`, because nothing in Rust runs on the way out of a
`CTRL_C_EVENT` and that is how a watch loop actually ends. The handler returns
*not handled*, so the interrupt still stops the process: swallowing it to be
tidy would be much worse than a stale title. A process with no console gets a
no-op that reports nothing, since a convenience that produced diagnostics would
be a nuisance.

**A live program is a process *tree*, and `process::Group` owns it.** A Job
Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: a process assigned to it takes
its children in with it, so terminating the job — or closing the last handle —
ends the whole tree. It exists because `TerminateProcess` ends one process, and
`py solver.py` is a launcher plus an interpreter whose grandchild inherits the
pipes `stage-live` reads on the frame loop's thread; the symptom was a
presentation that would not close. The job is not the whole of it: a launcher
that breaks its child away from the job — the Store's Python install manager
does — defeats it, so `terminate` also walks the tree by parent id through a
Toolhelp snapshot, guarded by creation times against reused ids
(`docs/architecture/ipc.md` has the detail). `Group` implements no trait and this crate
takes no dependency to offer it — two inherent methods, `adopt` and
`terminate`, and `stage-runtime` joins them to the `Supervisor` trait
`stage-live` declares (`stage_runtime::supervise`, a dozen lines).

That was the other way round first, with this crate implementing `Supervisor`
directly, and it was reversed. It reads well — the consumer owning the
interface is ordinary dependency inversion — and it made every user of a
*window* compile the live-data crate: two seconds onto a serial chain, paid by
`stage-render-d3d11`, which has no interest in external processes. The deciding
cost was ahead of it. ADR-0011 assigns process spawning and pipes to this crate,
and §23 names local sockets, named pipes and shared memory as the next things to
investigate for IPC; all of those are OS calls, so all of them would make
`stage-live` depend on this crate. That is a cycle, and undoing it would have
meant undoing the dependency first. The reasoning about the adoption race, nested jobs and
what happens when a group is refused is in `docs/architecture/ipc.md`; the
structure layouts are asserted in `sys::tests`, because
`SetInformationJobObject` with a wrong layout *succeeds* and simply sets no
limit.

**The clock is `QueryPerformanceCounter`, not `Instant`.** §59's deterministic
recording needs a *steppable* frame clock, and `Instant::now()` cannot be
substituted. Exposing elapsed time as a value the runtime reads means a
recording mode can supply fixed increments with nothing downstream noticing.

**A GPU swapchain presents into a child window, not the window itself.**
`Window::gpu_surface` makes a `GpuSurface`: a child filling the client area,
transparent to the mouse (`HTTRANSPARENT`), never focused, never erased. It
exists because a flip-model swapchain owns its window's picture for as long as
it lives — GDI painting into the same client area is not seen — and a swapchain
in a thread wedged inside the driver lives for ever. Destroying the child is a
`user32` call that does not go through the display driver (checked on a machine
whose driver had jammed: windows could be made and unmade while no device
could), and once it is gone the parent is a GDI surface again for the software
renderer. `stage_runtime::guard` owns one and destroys it when it gives the
driver up. It is not `Send`: Windows destroys a window only from the thread that
made it, so the compiler keeps it there, and the GPU's thread is given only the
handle.

**Nothing in a message is trusted because of its name.** Any program on the
desktop may send this window any message. `WM_DPICHANGED` carries the address of
a rectangle, which is read with `ReadProcessMemory` rather than followed, so a
bad one is ignored instead of ending the talk; the scale beside it is bounded
before a cursor is painted at it. (`WM_NCCREATE`, the other message that carries
an address, is believed once, while the window is being made.)

**A restored `--window` rectangle is checked against the displays**
(`on_a_display`) before it is used: a hundred pixels of the window must land on
some monitor's work area in both directions, else the position is dropped and
the size kept. A `resume:` line outlives the display topology it was written
on, and a rectangle from a virtual display that had since gone away was once
replayed on every rebuild eleven pixels on screen.

## Bugs this caught

**Window sizing at the wrong DPI.** The first implementation adjusted the frame
rectangle at the 96-DPI baseline, because the real DPI is not knowable until the
window exists. On the 120-DPI development display the frame is thicker, leaving
the client area about 17% short of the requested size. Fixed by querying
`GetDpiForWindow` after creation and re-adjusting.
`client_area_matches_the_requested_logical_size` is the regression test, and it
asserts against the scale factor rather than a fixed number so it stays valid on
any display.

## Known limitation

The window does not repaint during a modal move/resize drag. Fixing that
requires calling application code from inside `WndProc`; see the honest
correction in ADR-0003. `Window::in_size_move` reports the state meanwhile.

## Testing

70 tests plus the process group's five. The message-translation, ABI-layout, fullscreen-bookkeeping and
console-title tests are headless; fourteen integration tests create real windows
and cover what only the operating system can confirm — that the class registers, messages reach the procedure, the state
pointer round-trips through the user-data slot, `WM_CLOSE` does not destroy the
window, `Drop` really unregisters (50 sequential create/destroy cycles), several
windows coexist, and a window built hidden has a client area to render into
before anybody can see it.

**Four of them skip where nothing can be seen.** A process on a non-interactive
window station — a session over SSH, a locked machine, a scheduled task, any CI
runner without a desktop (§37) — can register a class, create a window, size it
and pump its messages, which is why the other ten are unconditional. What it
cannot do is put anything on a screen, and `IsWindowVisible` there answers
`false` for every window in the session, the desktop window included. So
`desktop_is_live()` asks that of the *desktop* and the two visibility tests
report `skipped:` rather than failing. The two fullscreen tests skip the same
way and for the same reason: they compare client sizes before and after, and a
window station with no monitor has nothing to cover. What can be checked without
one — that the style swap keeps `WS_VISIBLE`, drops every frame bit, and leaves
the saved style untouched — is a unit test on a free function in `window.rs`.

Asking `IsWindowVisible` of the desktop rather than of our own window is what
keeps this a skip and not a weakening: a live desktop plus an invisible window
of ours still fails. Note also what the question does *not* mean — a minimised
window is still "visible" to Win32, as are one behind another and one on a
virtual desktop nobody is looking at. Nothing here needs the stricter question,
and answering it would mean asking the compositor rather than the window
manager.

**The process-group tests spawn real processes**, and two of them skip where
Python is not installed. One proves a grandchild dies with the child that
started it; the other is its control, asserting that the same grandchild
survives *without* a group — because a heartbeat that never worked would
otherwise make the first test pass for the wrong reason.

Structure layout is asserted rather than assumed: `MSG` must be 48 bytes on
x64 or `PeekMessageW` writes past the end of it and corrupts the stack,
`CREATESTRUCTW::lpCreateParams` must be at offset 0 or the state pointer is
wild, and `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` must be 144 bytes with its
`LimitFlags` at offset 16 — a wrong layout there makes
`SetInformationJobObject` succeed, set nothing, and leave a process tree that
quietly outlives the runtime.
