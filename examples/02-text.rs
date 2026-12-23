//! 02 — Text: runs, and how they join.
//!
//! A run of text is a *value*. It goes in a variable, comes back from a
//! function, and joins to another run with `+`. That is why mixing three
//! styles inside one sentence needs no markup: it is three values added
//! together.
//!
//!     stage run examples/02-text.rs
//!
//! **Try:** change a `.size(..)` and run it again. The paragraph re-wraps.

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Text")
        .font("Arial")
        .text_size(pt(36.0))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Text").size(pt(72.0))),
            // A box with a width is what makes a paragraph wrap: without one,
            // a run is as wide as it is long.
            place(Top + Left).at(inches(1.0), inches(2.0)).body(
                boxed().width(inches(14.0)).body(
                    styled().leading(em(0.5)).spacing(em(0.9)).body(
                        text("Roman, ")
                            + text("bold").bold()
                            + text(", ")
                            + text("italic").italic()
                            + text(", ")
                            + text("underlined").underline()
                            + text(", and ")
                            + text("coloured").fill(ACCENT)
                            + text(" — all inside one sentence, because a run is a value and ")
                            + text("+").font("Courier New")
                            + text(" joins two of them.")
                            + parbreak()
                            + text("A second paragraph, with a word set ")
                            + text("larger")
                            .size(pt(64.0))
                            + text(" in the middle of it. Paragraph spacing and leading are ")
                            + text("different settings")
                            .italic()
                            + text(": one separates paragraphs, the other separates lines.")
                            + parbreak()
                            + text("Unicode is ordinary: αβγ ΔΣΩ, 10 µm, ±0.5 ‰, 25 °C.")
                            .fill(DIM),
                    ),
                ),
            ),
            place(Bottom + Left)
                .at(inches(1.0), inches(-0.9))
                .body(rotate(-6.0, text("and any of it can be rotated").fill(ACCENT))),
        ])
        .run()
}
