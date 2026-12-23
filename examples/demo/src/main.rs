//! Runs the demonstration deck.
//!
//! `cargo run -p deck-demo` presents it; `-- render` writes PNGs; `-- check`
//! compiles it and says what happened. All the binary does is hand over the
//! deck, because everything a deck can be asked to do belongs to the runtime.

use stage::prelude::*;

fn main() -> ExitCode {
    deck_demo::deck().run()
}
