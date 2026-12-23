# IPC

Speaking to a program that is not this one.

Covers `stage-live`: the wire format (`protocol.rs`), the process that speaks it
(`host.rs`), and the Python client (`examples/live/stage_live.py`). AGENTS.md
§23, §29, §34, §53; ADR-0010. What a message *means* once it arrives is
`docs/architecture/live.md`.

---

## The shape of it

```text
    Session ──► Child ──spawn──► python solver.py
                  ▲                    │
                  │  stdout: frames    │
                  ├────────────────────┤
                  │  stdin:  frames    │
                  │  stderr: text      │
                  ▼
              poll() ──► Vec<Report> ──► Session
```

§23's prohibition is the reason for the shape: the renderer must not execute
anything inside itself. So a child is a *process* with redirected handles, and
nothing about it reaches the frame loop except a vector of things that happened.

Two rules hold the design up:

- **Nothing here waits on the frame loop's thread, and nothing here grows
  without a bound.** This used to read "nothing here blocks the frame loop",
  which was a claim about the reading half stated as a claim about all of it.
  Four separate things have to be true, and each is true for its own reason:

  | | |
  |---|---|
  | A read never reaches the frame loop | each stream has a thread that reads, puts messages together and hands them over whole |
  | A write never reaches it either | `send` hands bytes to a **bounded** queue and a writing thread, and answers `false` rather than waiting |
  | Nothing is ever joined here | a reader blocked on a pipe a grandchild holds never returns; threads are abandoned |
  | A poll is bounded | 4096 messages and 8 MiB, and what is left arrives at the next one |

  The channels in both directions are **bounded**, which is the mechanism
  rather than a precaution: a reader that cannot hand over stops reading, the
  pipe fills, and the kernel makes the child wait. See *Backpressure*, below.
- **Nothing here knows what a scene is.** What crosses the boundary is a name
  and a value. The name is §17's stable object identity, and what it addresses
  is the runtime's business (§29) — which is why the protocol is testable
  without a renderer and the renderer without a subprocess.

## Framing

```text
frame := u32_le body_len | u8 kind | u32_le name_len | name_utf8 | payload
```

Little-endian throughout. `body_len` counts everything after itself, which is
the property the whole thing rests on: **a frame that cannot be understood is
skipped whole, on its length**, so one bad message costs one message rather than
desynchronising the stream for the rest of the talk. `next_message` returns a
`Result` per frame and carries on.

Binary rather than JSON because §24's point is shipping *arrays*: a megapixel
image is four megabytes of pixels or eight megabytes of decimal digits, and the
text form would oblige this project to own a JSON parser to read it back. What
the binary form costs a client is `struct.pack` in Python and `fwrite` in MATLAB
— no library, in any of the languages §23 names.

`encode` and `decode` are pure functions over bytes; the `Decoder` is fed
whatever a pipe happened to hand over and yields whole messages. It is tested a
byte at a time, which is the worst case a pipe can produce and the one that finds
an off-by-one.

### Hostile input is input

A child can put any four bytes anywhere, and the reader assumes none of them.

- A length prefix past `MAX_FRAME` (64 MiB — a 4K RGBA frame is 33 MiB) is
  refused rather than allocated, and the frame is skipped by its length as it
  arrives: one error, none of it kept, and the next frame is read. Dropping only
  what had arrived left the rest of the body to be read as frames, which was
  millions of errors from one 4096 x 4096 image, whose header takes it just past
  the limit. The Python client refuses to send one.
- An image header is checked with `checked_mul` **before** anything is sized
  from it. `width * height * 4` on two attacker-chosen `u32`s overflows a
  `usize`, which panics where overflow checks are on and wraps to a plausible
  small number where they are not.
- A truncated payload names what was being read, how many bytes it needed and
  how many were there, because the person reading that is debugging a client in
  another language with no debugger attached to ours.
- A name or string that is not UTF-8 is reported, never guessed at.
- **A count is reserved against the bytes that are actually left**, not against
  what it claims. A nine-byte frame saying `u32::MAX` points asked for
  sixty-four gigabytes before a single point had been read. A point is sixteen
  bytes, so what remains in the body is the bound; the frame still fails with a
  `Short` naming what was missing.
- **A name is refused past `MAX_NAME`** (1 KiB). One that nothing answers to is
  quoted in a note, and 64 MiB of it was laid out on the overlay.
- **What a program says is printed as one line that begins `note:`**, with no
  control character in it. `stage watch` and the keeper read the same stream for
  `resume:`, and what follows that word is a command line, so a log that held a
  line break could have chosen the next deck's arguments.
- **A string is refused past `MAX_TEXT`** (64 KiB), separately from the frame
  limit and for a different reason. `MAX_FRAME` is a bound on *pixels*, and
  pixels are cheap — memcpy'd into a texture, measured by nobody. A string is
  set in a font when it arrives (§24), on the frame loop's thread, so 64 MiB of
  it is not a large allocation but a shaping pass that stops the talk for
  minutes. It applies to a `Text` update, a `Log` and a `Failed`: all three
  become type on a slide.

### Backpressure is the bound that matters

Every check above bounds one frame. None of them bounds how many frames a child
sends, and a child in a tight loop with no sleep in it — which is an ordinary
shape for a solver reporting every iteration — sends them faster than a
presentation can consume them. With unbounded channels that arithmetic has only
one ending: **12.8 million reports out of a single `poll`, and a thirty-gigabyte
allocation on the way to an abort.**

So there are bounds, and they compose:

- **What a reader may hold is bounded, in bytes.** A reader thread that has four
  megabytes nobody has taken stops reading; the pipe fills; the kernel blocks
  the child's next `write`. Backpressure is a facility the pipe already has and
  this is what lets it through. Bytes and not messages, because one message may
  be a picture of 64 MiB; one larger than the whole allowance goes through by
  itself, since refusing it would be waiting for ever.
- **A poll takes a frame's worth**: 4096 messages or 8 MiB of payload,
  whichever comes first, and what is left is waiting sixteen milliseconds
  later.
- **Messages are put together on the reader's thread**, not by the poll. A
  picture of 4095 pixels square took 27 to 71 ms to assemble and copy out of its
  frame, on the thread that draws, every time one was sent. The poll that takes
  it now costs a quarter of a millisecond, whatever its size.
- **Only the newest update for each name survives a poll.** A thousand values
  for one curve between two frames are a thousand layouts of which nine hundred
  and ninety-nine are drawn over before anybody sees them. The runtime coalesces
  again on its own side; doing it here is what keeps the returned vector
  proportional to the number of *names* rather than to how fast the child
  writes. A `Log`, a `Failed`, a line of stderr and an exit are all kept whole:
  those are things that happened, not values that were superseded. The
  *received* count still counts every message, because "has this thing said
  anything" is a question about the child rather than about what was worth
  drawing.

The adversarial cases are tests: `crates/live/tests/hostile.rs` runs real Python
children that flood, that never read their input, and that are fed frames no
sane runtime would send. Each is bounded by a deadline, because the regression
every one of them guards is a *hang*.

## The message set

`protocol::Message`, and the frame-type bytes are stable — a change to them is a
protocol version.

Child to runtime:

| Message | Carries |
|---|---|
| `Update` | a target name and a `Value` |
| `Log` | something the presenter should see |
| `Failed` | the computation cannot continue |

Runtime to child:

| Message | Carries |
|---|---|
| `Hello` | the protocol version and every name the deck offers |
| `Shutdown` | stop |
| `Pointer` | where the pointer is on a plane (§19b), to a program that asked |
| `Wheel` | shift-wheel notches over a plane whose wheel the program claimed |

**`Pointer` is opt-in, per program, and not a protocol version.** A deck asks for
it when it starts the program -- `Program::new(..).follows_pointer()` -- and only
that program is ever sent one, so every version-1 client is unaffected; the frame
type byte (10) is new and the ones before it are unchanged. It carries the plane's
bare name (in the frame's name field) and, after a flag byte, two `f64`s in the
plane's own units; the flag is zero and the name empty when the pointer has left
every figure on a plane. The answer is the inspector's (`plane_under`: the topmost
figure under the pointer that declared a plane), asked once a frame from
`Session::poll_programs` and **sent only when it changes** -- the pointer moved, or
the camera, a pane or the slide moved under a still one -- so a program can block
on its input and sleep while the mouse is still. It exists for a program that
answers a question about the place a presenter is pointing at by repainting a
live figure (a computation over a map, say, which paints from
the pointer outward and abandons a pass when a newer position arrives). Tested in
`crates/runtime/tests/live.rs` (told where, over a map inside a live region, and
its repainted map lands; not told when it did not ask) and the protocol's own
round trip. The Python client returns it from `read_message()` as
`("pointer", plane, (x, y), held)` or `("pointer", "", None, False)`.

Three refinements came from using it in a talk. **A
drag or a click can be the program's** (`Program::grabs(plane)`): a drag that
begins on a figure on that plane is told with `held` set and does not pan the
slide, and a click there is told as one `held` message and then one without. **A
picture clipped away is not under the pointer**: in a plot that has been looked
into, an underlay runs far past the plot's frame, and before
`Scene::clipped_out` its hidden part, lying over a second plot on the same
plane, answered for that plot -- pointing at one of two zoomed maps told the
program a place on the other. **And `Wheel` (type byte 11)**: shift-wheel over a
figure on a plane the program claimed (`Program::wheels(plane)`), when no blend
under the pointer wants it (§19c keeps shift-wheel for blends first), carries the
plane's name and three `f64`s -- where on the plane, and the notches, positive
away from the presenter. For a setting turned by hand over a live picture, such
as a window size. A plot whose pointer such a program draws says so
(`Plot::pointer_drawn`), and has no crosshair over it and no cross on it (§25),
with the system pointer hidden there. Tested in `crates/runtime/tests/live.rs`
and `crosshair.rs`; the Python client returns `("wheel", plane, (x, y), notches)`.

**`Tick` is reserved and sent by nothing.** It carries seconds since the child
started, it is encoded and decoded so that the two ends agree what the frame
type byte would mean, and no part of this runtime has ever sent one — so a
client that waits for one waits for ever. It is listed in `Message` rather than
deleted because a type byte cannot be reused, and it is unsent because nothing
has wanted it: a solver that runs free is the shape every live example takes,
and one that wants to be driven has `Hello` to start on and `Shutdown` to stop
on. This document described it as a capability for a long time, which was a
promise nothing kept.

A `Value` is §52's list: `Scalar`, `Text`, `Series` (a curve and a point set
share it — they differ in how they are *drawn*, not in what arrives) and `Image`
(8-bit straight RGBA, row-major from the top).

**Where §24's distinction is decided: in the runtime, in `Compiled::set_live`.**
There was a `Value::changes_layout` here that claimed to answer it, and it was
both dead — nothing ever called it — and wrong, because it said a `Series` did
not change layout. What `set_live` actually does:

| Value | What happens |
|---|---|
| `Text`, `Scalar`, `Series` | the value goes into the deck's placeholder and **that region's subtree is laid out again** |
| `Image` | the texture's pixels are replaced and **nothing is measured** |

A large `Image` is made ready on another thread first and shown when it is done:
`docs/architecture/live.md`.

Nothing outside the region moves in any case, and there is no dirty-flag model
under this: the subtree is relaid immediately, on the frame loop, and the cost
is the ~30 µs §52 measured. The decision cannot live in `stage-live` because it
depends on what the *deck* put in the region — a scalar goes into a text
template, a series into a plot — which is knowledge the runtime has and this
crate deliberately does not (§29).

**stderr is not part of the protocol and deliberately so.** Scientific code
prints. Anything on stderr is passed through as a `Report::Stderr` and never
parsed, precisely so that a stray `print` cannot corrupt a frame. It is drained
byte-wise and decoded lossily: Python on Windows writes stderr in the machine's
ANSI code page, so an accented character in a traceback is not UTF-8, and a drain
that stopped there would leave the child blocked on a full pipe after a few
kilobytes — a lost line is nothing, a stalled solver is the talk.

## The handshake

`Hello` goes over as soon as the process starts, before it has said anything. It
carries the version and the deck's whole inventory of live names, so a client can

- refuse a version it does not recognise, because a misread array is worse than
  a missing one, and
- fail loudly on a name the deck no longer has, rather than sending values into
  nothing for the length of a talk.

Nothing obliges a client to wait for it. `stage_live.wait_for_hello()` does, and
that is the ordinary shape.

**A greeting belongs to the child, not to the first process it runs.** `Child`
keeps it (`greet`, or `start_with_greeting`) and sends it again to every
replacement, because a restarted solver is a new process and nothing the dead
one heard reaches it. Sending it once left a restarted client blocked in its
opening read for the rest of the talk, with a status of `Running` and nothing
anywhere saying why it had gone quiet.

## Lifecycle

§53's requirement, and the one that shapes the rest: **a dead child must not end
the talk.** A child that exits, crashes or writes nonsense leaves the
presentation running and its objects showing their last known values.

- **A program that cannot be run is a diagnostic**, not a failure to open: the
  child is stopped, its status says why, and the deck starts (§34).
- **A program that exits with zero has finished, and is not restarted.** The
  budget below is for a program that *died*. It was consulted before the exit
  code was, so a solver that converged and returned was run again from the top
  three times, replaying its curve on the slide each time.
- **Restart is a total budget rather than a rate** — three attempts by default,
  over the child's whole lifetime. A program that works for ten minutes and then
  dies has met something it cannot handle, and a presenter would rather be told
  once than watch it fail every few seconds until the end.
- **Backoff doubles**, from a quarter second, so a program that fails instantly
  on startup is not respawned as fast as the machine can fork.
- **Exit is decided by `try_wait`, and only after the pipes are drained.** A
  disconnected stdout is not a dead child — a solver that has sent its last
  result and gone to sleep is still running — and draining first is what
  delivers the last thing a child said before it exited. *Drained* means read
  to the end, which a bounded poll may take several of: an exit seen while a
  poll stopped at its bound is remembered and acted on later, once the pipe has
  closed or has been open and empty for a tenth of a second. Acting on it at
  the bound dropped the queue with the pipe — five thousand values in a burst
  left the 4096th on the slide.
- **Shutdown asks before it enforces**: a `Shutdown` message, then stdin is
  closed (a client blocked on a read sees end-of-file, which is the idiom in
  every language §23 names), then a wait, then a kill.

## Killing the tree, not the process

`TerminateProcess` ends one process. A live program is frequently not one
process: `py.exe` is a launcher that runs the real interpreter, a `.bat` runs
under `cmd.exe`, `mpiexec` runs ranks. Killing only what was spawned left the
rest running — and the grandchildren inherit the child's stdout, so one of them
held the pipe this host reads. `Child::finish` used to *join* its reader threads,
on the frame loop's own thread, so the symptom was not a stray process in Task
Manager: it was **a presentation that would not close**.

Two things came out of that, and only one of them is below. The group is the
remedy. **Not joining is the guarantee**, because the group is a facility the
operating system may simply refuse to give — `Child::supervision` exists to say
so — and nothing on the frame loop may depend on a remedy that can be declined.
So the threads are abandoned: a leaked thread blocked for ever costs a stack
that is never reclaimed, a join that never returns costs the talk. Their handles
are kept, so that the ones which did retire are dropped and so that a program
stranding one per restart is *countable*; past eight of them the program is not
started again, and the reason says what is holding its output open.

The fix is a hole and a filling, in two crates, because of one constraint:

```text
stage-live      trait Supervisor { adopt(&process); terminate() }   std only,
                                                                    no unsafe
stage-platform  Group — a Win32 Job Object                          every OS
                                                                    call
       ▲ both, joined by
stage-runtime   supervise::group(), one per program, in Session::attach
```

`stage-live` is deliberately `std`-only and `#![forbid(unsafe_code)]`, and
killing a process tree is an operating-system call. So the host states the two
moments it has — a process has just started, the group must go — and
`stage-platform`, which owns every OS call in the project (ADR-0011), offers a
`Group` with those two methods on it. **Neither crate names the other.**
`stage-runtime` depends on both already and joins them in a dozen lines, makes
one group per attached program and hands it over; a `Child` with no supervisor
behaves exactly as one always did, which is what keeps this crate's own tests
and any future platform working.

The first version had `stage-platform` implement `Supervisor` itself, one arrow
instead of two, and it was reversed for a reason worth keeping: **it points the
wrong way against this document.** The next things listed below to investigate —
local sockets, named pipes, shared memory for large numerical arrays — are all
OS calls, and every one of them would make `stage-live` depend on
`stage-platform`. With the arrow the other way that is a cycle. It also made
`stage-render-d3d11` compile the live-data crate to draw a triangle, which is
two seconds onto a build chain AGENTS.md §68 already calls the bulk of a
workspace build.

On Windows the group is a **Job Object**. A process assigned to a job takes its
children into the job with it, so the job *is* the tree.
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` is set at creation, which means the tree
also dies when the last handle closes — including when the runtime dies without
running one of its own destructors, which is the guarantee that cannot be
written in Rust.

Three decisions inside it:

- **`terminate` runs on exit as well as on shutdown**, and *before* the reader
  threads are let go. Terminating the group closes the last handle to the
  child's stdout and the blocked read returns zero, which is what lets those
  threads retire rather than accumulate. It is the remedy and not the
  guarantee — see above — because a machine may refuse the group.
- **Several programs are stopped together** (`Child::shutdown_all`). All are
  asked, the grace runs once for all of them, what is left is ended, and the
  half second allowed for that to take effect is shared too. One after another,
  five that would not listen were five graces and five waits, on a deck somebody
  had closed.
- **Every process is reaped, and never on the frame loop.** A killed process
  that has not gone within the deadline is handed to a detached thread that
  waits for it. Dropping the handle instead does not wait, which on Unix leaves
  a zombie in the process table for as long as the runtime lives — a talk that
  starts and stops a solver per slide accumulates them, and nothing collects
  them because the only handle has just been dropped.
- **The adoption race is accepted, deliberately.** A grandchild started between
  `CreateProcess` returning and `AssignProcessToJobObject` escapes the job.
  Closing that window means `CREATE_SUSPENDED` and a `ResumeThread`, and
  `std::process` hands back no thread handle to resume — so it would mean
  `stage-live` spawning through `CreateProcessW` itself, pipes and all: `unsafe`
  in a crate that forbids it, and a reimplementation of the standard library.
  The window is the microseconds between the spawn returning and the next line
  of Rust; the case it guards against is a launcher that must read a file and
  start an interpreter, milliseconds away.
- **A refusal is a limitation, not an error.** Windows 10 and 11 nest jobs, so a
  runtime already inside somebody else's job is the expected case rather than a
  problem; older Windows refused with `ERROR_ACCESS_DENIED`. Either way the
  program still runs, and `Child::supervision` carries a sentence saying what
  will not be cleaned up (§34).
- **The tree is also walked by parent id, because a job is not always enough.**
  A launcher that starts the real program with `CREATE_BREAKAWAY_FROM_JOB`, or
  through a broker that does, leaves the job holding the launcher and nothing
  else. The Python install manager that the Microsoft Store puts on `PATH` as
  `python.exe` does exactly this — the proof below found it, failing on a
  machine where `python` had become that launcher — and adopting it suspended,
  before it had run an instruction, changed nothing: the interpreter landed in
  no job at all. So `Group::terminate` (and its drop) also takes a Toolhelp
  snapshot, follows parent ids from every process the group was asked to hold,
  and ends what it finds. A parent id outlives the parent and can be reused, so
  the walk trusts it only when creation times agree: a child born before its
  supposed parent belongs to an earlier holder of the id, and a root whose id
  now names a process that started at a different time is not followed. A root
  that has *exited* is followed only because the group holds a handle to it
  (`Group::pins`): the system does not give an id out again while a handle to
  its last owner is open, so the id still means the member. Without the handle
  a dead root is not followed at all — a stranger that took the id, started
  something and left would otherwise have its child ended as this deck's.
- **Every wait on a killed process is bounded.** `TerminateProcess` returns
  once termination is *signalled*; a process is not reaped until every thread
  has left kernel mode, and a thread wedged in a display driver never does. An
  unbounded `wait()` after `kill()` then blocks for the life of the machine.
  `Child::shutdown` and the watch loop's `tell_to_quit` both poll against a
  two-second deadline and carry on, saying so, when it passes.

The proof is `crates/platform/tests/process.rs`, and it is shaped like the
defect: a child starts a grandchild that would outlive it, the child is stopped,
and the *grandchild* is watched. It reports itself by writing a counter to a
file every 50 ms, and a counter that stops advancing is a process that is gone.
The second test in that file is the control — the same grandchild, unsupervised,
still counting after its parent has been killed — because without it a heartbeat
that never worked would read as a pass.

## Diagnostics a presenter can act on

`Child` counts what has arrived and when the last message was, which §58's
overlay shows beside the command and the restart count. The number that matters
is **how long since the last one**: a solver that stopped three minutes ago looks
exactly like one that is thinking hard, and nothing else on screen distinguishes
them.

## The client

`examples/live/stage_live.py` — about a hundred lines, no dependencies, nothing
to install. §23's language independence is only honestly demonstrated by a client
in another language, so the integration tests in `crates/live/tests/child.rs`
drive that module through a real process, real pipes and real exits, rather than
testing our encoder against our decoder. They skip where Python is not installed:
an interpreter belongs to the machine, not to this repository.

Four things it has to get right, all found by running it:

- **stdout is the protocol.** Use `log()`, or write to stderr.
- **Reads go through the raw file descriptor.** A listener thread blocked on
  `sys.stdin.buffer` still holds its lock at interpreter shutdown, and Python
  prints `Fatal Python error: _enter_buffered_busy` over a solver that finished
  perfectly well. `os.read` takes no such lock.
- **`read_message` mirrors every bound the Rust decoder applies, and never
  raises on what it is given.** A length past `MAX_FRAME` ends the stream rather
  than accumulating four gigabytes of chunks; a body that stops short of the
  fields it promises comes back as a value rather than as a `struct.error`. The
  bounds matter more on this side than on ours: the caller is usually a
  background thread.
- **`listen()` sets `should_stop()` whatever happens to it.** That thread is the
  only thing that can ever set the flag, so an exception escaping it left a
  solver's `while not live.should_stop()` loop polling something nothing was
  alive to raise — and the only thing that ever stopped it was the kill at the
  end of `shutdown`. Stopping for the wrong reason is a solver that finishes
  early; not stopping at all is one the runtime has to kill.

## Deferred

Shared memory for large arrays, and local sockets or named pipes (§23 lists both
as worth investigating). The framing is designed so a payload can later become a
shared-memory handle without changing the frame layout or object identity.
Sockets buy cross-machine capability Version 1 has no use for, at the cost of
setup in every client language.
