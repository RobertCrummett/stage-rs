//! Presents the stress deck, which is mostly useful for looking at what the
//! benchmarks are actually measuring.

use stage::prelude::*;

fn main() -> ExitCode {
    deck_stress::deck().run()
}
