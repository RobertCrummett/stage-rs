"""Speak the stage live-data protocol from Python.

AGENTS.md §23 asks that an external computation be able to update a
presentation while it is running, in whatever language the computation is
already written in. This is what that costs in Python: about two hundred and fifty lines,
no dependencies, and nothing to install.

The protocol is length-prefixed binary frames over stdin and stdout
(ADR-0010). Everything is little-endian:

    frame := u32 body_len | u8 kind | u32 name_len | name_utf8 | payload

**stdout is the protocol. Do not print to it.** Use `log()` for anything the
presenter should see, or write to stderr, which the runtime passes through
untouched — precisely so that a stray `print` cannot corrupt a frame.

A solver looks like this::

    import stage_live as live

    live.wait_for_hello()
    for step in range(100):
        live.series("residual", [(i, r) for i, r in enumerate(history)])
        live.scalar("misfit", misfit)
        if live.should_stop():
            break

Run it from a deck with `Program::new("python").arg("solver.py")`
-- `"python3"` on a Mac, which has no `python`.
"""

import os
import struct
import sys
import threading

VERSION = 1

# The largest frame this client will read or send, in bytes.
#
# The same 64 MiB the runtime refuses past, and for the same reason stated from
# the other side: a length prefix is four bytes somebody else chose, and
# `_read_exactly` on `u32::MAX` is four gigabytes of chunks accumulating in a
# list until the machine gives up — on a solver that was told to read one
# message. Mirrored rather than derived, because this file deliberately imports
# nothing.
MAX_FRAME = 64 << 20

_UPDATE_SCALAR = 1
_UPDATE_TEXT = 2
_UPDATE_SERIES = 3
_UPDATE_IMAGE = 4
_LOG = 5
_FAILED = 6
_HELLO = 7
_TICK = 8
_SHUTDOWN = 9
_POINTER = 10
_WHEEL = 11

_out = sys.stdout.buffer
# Read through the raw file descriptor rather than `sys.stdin.buffer`.
#
# A background listener blocked on the buffered reader still holds its lock when
# the interpreter shuts down, and Python prints
#
#     Fatal Python error: _enter_buffered_busy: could not acquire lock ...
#
# over a solver that finished perfectly well. `os.read` takes no such lock, and
# nothing else in this module touches `sys.stdin`, so no buffered data is lost.
_fd = sys.stdin.fileno()
_lock = threading.Lock()
_stopping = False


def _frame(kind, name, payload=b""):
    name = name.encode("utf-8")
    body = struct.pack("<BI", kind, len(name)) + name + payload
    # Refused here, where the traceback names the call, rather than sent and
    # dropped at the other end.
    if len(body) > MAX_FRAME:
        raise ValueError(f"{len(body)} bytes is past the {MAX_FRAME}-byte limit for one message")
    with _lock:
        _out.write(struct.pack("<I", len(body)) + body)
        _out.flush()


def scalar(name, value):
    """Send a number: a residual, a reading, an iteration count."""
    _frame(_UPDATE_SCALAR, name, struct.pack("<d", float(value)))


def text(name, value):
    """Send a string: a status line, a formatted result."""
    encoded = str(value).encode("utf-8")
    _frame(_UPDATE_TEXT, name, struct.pack("<I", len(encoded)) + encoded)


def series(name, points):
    """Send a curve or a point set as (x, y) pairs.

    Ten thousand points is one frame of about 160 KB, which is the reason the
    protocol is binary rather than JSON.
    """
    points = list(points)
    payload = bytearray(struct.pack("<I", len(points)))
    for x, y in points:
        payload += struct.pack("<dd", float(x), float(y))
    _frame(_UPDATE_SERIES, name, bytes(payload))


def image(name, width, height, rgba):
    """Send pixels: 8-bit straight RGBA, row-major from the top.

    A large picture is ready to draw sooner, by two to ten times, if its width
    and height are multiples of 8.
    """
    if len(rgba) != width * height * 4:
        raise ValueError(f"expected {width * height * 4} bytes, got {len(rgba)}")
    _frame(_UPDATE_IMAGE, name, struct.pack("<II", width, height) + bytes(rgba))


def log(message):
    """Say something the presenter should see."""
    encoded = str(message).encode("utf-8")
    _frame(_LOG, "", struct.pack("<I", len(encoded)) + encoded)


def failed(message):
    """Report that the computation cannot continue."""
    encoded = str(message).encode("utf-8")
    _frame(_FAILED, "", struct.pack("<I", len(encoded)) + encoded)


def _read_exactly(count):
    chunks = []
    while count:
        try:
            chunk = os.read(_fd, count)
        except OSError:
            return None
        if not chunk:
            return None
        chunks.append(chunk)
        count -= len(chunk)
    return b"".join(chunks)


def read_message():
    """Block until the runtime says something. `None` at end of input.

    Returns ``("hello", version, targets)`` or ``("shutdown",)``, and for a
    program the deck started with ``follows_pointer()``,
    ``("pointer", plane, (x, y), held)`` -- where the pointer is on a plane, in
    its own units, and whether a drag the program claimed is holding it -- or
    ``("pointer", "", None, False)`` when it has left every figure on one. One
    started with ``wheels(plane)`` is also sent ``("wheel", plane, (x, y),
    notches)``. A frame this client cannot make sense of comes back as
    ``("unknown", kind)``.

    **This never raises on what it is given.** Every bound the Rust decoder
    applies is applied here too, because the caller is usually a background
    thread (see `listen`) and an exception there kills the thread, leaves
    nothing reading stdin, and leaves `should_stop()` answering false for the
    rest of the talk — so a solver polling it never stops. A frame that is
    truncated, oversized, or internally inconsistent is a return value.
    """
    global _stopping
    header = _read_exactly(4)
    if header is None:
        _stopping = True
        return None
    (length,) = struct.unpack("<I", header)
    if length > MAX_FRAME:
        # Unrecoverable, exactly as in the Rust decoder: the length is the only
        # thing that would let a reader resynchronise, and this one cannot be
        # trusted. There is nothing to skip past, so the stream ends.
        _stopping = True
        return None
    body = _read_exactly(length)
    if body is None:
        _stopping = True
        return None

    # Every field is checked against what actually arrived. `unpack_from` raises
    # `struct.error` when it runs off the end, and a name length is four bytes
    # the other end chose.
    if len(body) < 5:
        return ("unknown", None)
    kind, name_len = struct.unpack_from("<BI", body, 0)
    at = 5 + name_len
    if at > len(body):
        return ("unknown", kind)
    if kind == _HELLO:
        if at + 8 > len(body):
            return ("unknown", kind)
        version, count = struct.unpack_from("<II", body, at)
        at += 8
        targets = []
        for _ in range(count):
            if at + 4 > len(body):
                return ("unknown", kind)
            (size,) = struct.unpack_from("<I", body, at)
            at += 4
            if at + size > len(body):
                return ("unknown", kind)
            targets.append(body[at : at + size].decode("utf-8", "replace"))
            at += size
        return ("hello", version, targets)
    if kind == _TICK:
        # Reserved and sent by nothing. Handled so that the two ends agree about
        # what the frame type byte would mean, not because one ever arrives.
        if at + 8 > len(body):
            return ("unknown", kind)
        (seconds,) = struct.unpack_from("<d", body, at)
        return ("tick", seconds)
    if kind == _SHUTDOWN:
        _stopping = True
        return ("shutdown",)
    if kind == _POINTER:
        if at + 17 > len(body):
            return ("unknown", kind)
        plane = body[5:at].decode("utf-8", "replace")
        flags, x, y = struct.unpack_from("<Bdd", body, at)
        return ("pointer", plane, (x, y) if flags & 1 else None, bool(flags & 2))
    if kind == _WHEEL:
        if at + 24 > len(body):
            return ("unknown", kind)
        plane = body[5:at].decode("utf-8", "replace")
        x, y, notches = struct.unpack_from("<ddd", body, at)
        return ("wheel", plane, (x, y), notches)
    return ("unknown", kind)


def wait_for_hello():
    """Read the opening message and check the protocol version.

    Returns the names the deck offered. Raises if the runtime speaks a version
    this client does not, because a misread array is worse than a missing one.
    """
    message = read_message()
    if message is None or message[0] != "hello":
        raise RuntimeError(f"expected a hello, got {message!r}")
    _, version, targets = message
    if version != VERSION:
        raise RuntimeError(f"runtime speaks protocol {version}, this client speaks {VERSION}")
    return targets


def listen():
    """Watch for a shutdown on a background thread, so a busy loop can poll.

    A solver that never reads its input would otherwise only notice it should
    stop when its output pipe breaks.

    Whatever happens on that thread, `should_stop()` ends up true. The thread is
    the *only* thing that can ever set it, so an exception escaping it — a
    closed descriptor at interpreter shutdown, a bug in this module, anything —
    used to leave a solver's `while not live.should_stop()` loop polling a flag
    that nothing was left alive to raise. Stopping for the wrong reason is a
    solver that finishes early; not stopping at all is one the runtime has to
    kill.
    """
    def run():
        global _stopping
        try:
            while read_message() is not None:
                pass
        except Exception:
            pass
        finally:
            _stopping = True

    thread = threading.Thread(target=run, daemon=True)
    thread.start()
    return thread


def should_stop():
    """Whether the runtime has asked this program to finish."""
    return _stopping
