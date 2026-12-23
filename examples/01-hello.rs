//! 01 — Hello: the smallest deck there is.
//!
//! A deck is a Rust program (AGENTS.md §15b), and this is the whole of one: no
//! manifest, no build system, no markup language. `run()` reads the command
//! line, so the same file presents, renders, exports and packages itself.
//!
//!     stage run examples/01-hello.rs           present it
//!     stage run examples/01-hello.rs check     compile it and say what happened
//!     stage run examples/01-hello.rs pdf       a handout
//!
//! **Try:** right arrow for the next slide; close the window, or ctrl-`Q`, to
//! leave. Escape does not: it puts the camera back on the whole slide.

use stage::prelude::*;

fn main() -> ExitCode {
    Deck::new()
        // Sixteen by nine inches, white, 60pt black text is the default. A
        // deck states only what it wants differently: these examples are dark.
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Hello")
        .font("Arial")
        .slide(content![
            //
            place(Horizon + Center).body(text("Hello").size(pt(140.0))),
        ])
        .slide(content![
            place(Horizon + Center).body(text("and a second slide").size(pt(72.0))),
            // A deck is written before it is broken into pages, so it cannot
            // know its own page number. Layout fills this in.
            place(Bottom + Right)
                .at(inches(-0.6), inches(-0.5))
                .body(counter("page") + text(" / ") + counter("total"))
                .size(pt(28.0)),
        ])
        .run()
}
