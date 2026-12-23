"""A stand-in for a real computation, feeding the demonstration deck.

Run by the deck itself — see `src/lib.rs` — so there is nothing to start by
hand. What it does is what a geophysical inversion does in outline: iterate,
report the misfit each time, and say when it has converged.

The only thing worth copying is the shape:

    live.wait_for_hello()      # check the protocol, learn the region names
    while not live.should_stop():
        ...                    # do the work
        live.series(...)       # send what changed
        live.scalar(...)

**stdout is the protocol.** Print to stderr, or use `live.log`.

The `time.sleep` at the bottom of the loop stands in for the work a real solver
would be doing, and it is worth knowing what happens without one. A loop that
sends as fast as it can is not a fault — the runtime bounds what it takes from a
child per frame, keeps only the newest value for each name, and lets the pipe
fill so the kernel makes the sender wait. So a tight solver is *throttled* rather
than buffered, and a presentation drawing sixty times a second shows sixty of
its values. Sending more often than that costs the sender and buys the room
nothing.
"""

import math
import os
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "live"))
import stage_live as live  # noqa: E402


def main():
    targets = live.wait_for_hello()
    live.log(f"solver attached to {', '.join(targets)}")
    live.listen()

    history = []
    misfit = 1.0
    for step in range(60):
        if live.should_stop():
            break

        # A plausible convergence: fast at first, then grinding, with the noise
        # a real objective function has.
        misfit *= 0.88 + 0.05 * math.sin(step * 1.7)
        history.append((step, misfit))

        live.series("residual", history)
        live.scalar("misfit", misfit)
        if misfit < 0.02:
            live.text("verdict", "converged")
            live.log(f"converged after {step + 1} iterations")
            break

        time.sleep(0.08)
    else:
        live.text("verdict", "stopped at the iteration limit")


if __name__ == "__main__":
    main()
