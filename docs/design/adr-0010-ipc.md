# ADR-0010: Live-program IPC

- **Status:** accepted
- **Date:** 2026-08-26
- **Relates to:** AGENTS.md §23, §24, §53

## Context

§23 requires that an external computation update presentation content during a
talk, that the renderer **not** execute arbitrary external programs inside
itself, and that the protocol be language-independent — Python, C, C++, Rust,
Julia, MATLAB or any executable. §23 also states that for Version 1 a simple
robust mechanism beats premature optimisation.

## Decision

**Length-prefixed binary framing over the child process's stdin/stdout**, with
the runtime as parent.

```text
frame := u32_le total_len | u8 msg_type | u32_le id_len | id_utf8 | payload
```

- stdin/stdout works identically on every platform and from every language named
  in §23 without any of them linking a library. A Python script needs
  `sys.stdout.buffer.write`; MATLAB needs `fwrite`. That is the whole client
  requirement, and it is why this beats sockets for Version 1.
- **stderr is left as a pass-through diagnostic channel.** The child can print
  freely without corrupting the protocol, which matters because scientific code
  prints.
- Length prefixing rather than a delimiter means binary numeric payloads need no
  escaping — the point of §24 is shipping arrays, not text.
- `id` is the **stable scene object identity** from §17, so the protocol speaks
  in terms of `<curve>` and `<residual>` rather than array indices.

## Message types

Child to runtime: `Update` (object id + typed payload), `Log`, `Failed`.
Runtime to child: `Hello` (protocol version, object inventory), `Shutdown`.

`Tick` has a frame type byte and **is sent by nothing**. It is encoded and
decoded so that the two ends agree what the byte would mean, and it is kept in
the message set because a type byte cannot be reused; a client that waits for
one waits for ever. It was listed here as a capability for as long as this
document has existed, which was a promise nothing kept. Nothing has wanted it:
a solver that runs free is the shape every live example takes, and one that
wants to be driven has `Hello` to start on and `Shutdown` to stop on.

Payload types cover §52's list: scalar, text, `f64` array (curve, point set),
and raw pixel buffer (image). **The type is the frame's kind byte**, one per
payload shape, rather than a `dtype` field beside a count: there are four
payloads and they are fixed by the protocol version, so a separate type tag
would be a second place for a client to be wrong. A series carries its point
count and an image its width and height, both checked against what actually
arrived — so a mismatched array is `Error::Short`, naming what was being read
and how many bytes were missing, rather than a misread.

*(As built: `crates/live/src/protocol.rs`. The failure message is `Failed`, not
`Error`; this section named one that never existed, and a `dtype` field that
was never written.)*

## Layout change versus data change

§24's central requirement, and **the paragraph that used to be here described a
design that was never built**. It is kept, struck through in prose rather than
deleted, because it is the sort of thing a future reader would otherwise
reinvent: it said that a numeric payload marks a node's *data* dirty and never
its layout, that only a changed measured extent escalates, and that the whole
distinction lives in "the scene graph's dirty-flag model".

There is no dirty-flag model in the scene graph, and there never was. What was
built is simpler and is in the runtime, in `Compiled::set_live`:

- **`Text`, `Scalar` and `Series`** all put their value into the placeholder the
  deck wrote and **lay that region's subtree out again**, immediately, on the
  frame loop. A series is not exempt: its plot is lowered again, ticks and all.
- **`Image`** replaces the texture's pixels and measures nothing, because the
  node already knows how big it is drawn.

Nothing outside the region moves in either case, which is the requirement §24
actually states, and the ~30 µs §52 measured for a text update *is* the relayout.

`stage-live` briefly carried a `Value::changes_layout` that claimed to make this
decision. It was dead code and it was wrong — it said a `Series` needed no
layout — and it is deleted rather than corrected, because the question is not
the value's to answer. What an update costs depends on what the deck put in the
region, which is the runtime's knowledge; IPC only delivers the message, and
that part of the old paragraph was right.

## Bounds, because a child chooses what it sends

Not in the first version of this decision, and every one of them is a fault that
was reached rather than imagined. A child in a tight loop is an ordinary solver,
not a hostile one.

- **Both channels between the host and a child's pipes are bounded**, so a child
  that outruns the presentation is stopped by the kernel rather than buffered.
  With unbounded queues a `while True:` loop with no sleep in it produced 12.8
  million reports from one `poll` and a thirty-gigabyte allocation.
- **`send` never writes to the pipe on the caller's thread.** `write_all` to a
  child that is not reading blocks until it does; a large `Hello` to one held a
  caller for 89 seconds. It queues, and answers `false` when the queue is full.
- **A poll is bounded** in messages and bytes, and **only the newest update per
  name survives it**, because the older ones would be laid out and drawn over
  within the same frame.
- **A string is bounded separately from a frame** (64 KiB against 64 MiB), since
  text is set in a font when it arrives and pixels are not.
- **Nothing is joined on the frame loop**, and a killed process that will not be
  reaped goes to a detached thread rather than being dropped unwaited.

`docs/architecture/ipc.md` has the numbers and the reasoning;
`crates/live/tests/hostile.rs` has the children.

## Process lifecycle

Spawn with redirected handles, monitor for exit, and **restart with backoff** on
unexpected termination (§53). A dead child must never take the presentation down
mid-talk: the affected objects keep their last known values, a diagnostic is
recorded, and the presentation continues. Shutdown is graceful first (`Shutdown`
message, then wait), forceful second.

The `Hello` inventory is **resent to every restarted process**, because a
replacement is a new process and nothing the dead one heard reaches it. A
greeting sent only to the first one leaves a client blocked in its opening read
for the rest of the talk, with the runtime reporting it as running.

## Deferred

Shared memory for large arrays (§23 lists it as worth investigating). The frame
protocol is designed so a payload can later be replaced by a shared-memory
handle without changing message framing or object identity. Local sockets and
named pipes are likewise deferred — they buy cross-machine capability that
Version 1 has no use for, at the cost of setup complexity in every client
language.

Benchmarking update latency (§52) is a Phase 15 task; the protocol is simple
enough that the measurement will be meaningful rather than measuring our own
overhead.
