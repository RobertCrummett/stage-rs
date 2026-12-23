//! 06 — Lists: bullets, numbers, and a marker of your own.
//!
//! `list` and `enumerate` take anything that iterates, so a list of findings
//! can be a `Vec` the deck computed rather than three lines somebody typed.
//!
//!     stage run examples/06-lists.rs
//!
//! **Try:** change `.spacing(..)`. Leading separates the *lines* of a wrapped
//! item; spacing separates the items. They are different settings, and a list
//! that sets only one of them looks wrong in a way that is hard to name.

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    // The deck computes: three findings, and the list is built from them.
    let findings = ["potassium rises", "thorium falls", "uranium is flat"];

    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Lists")
        .font("Arial")
        .text_size(pt(32.0))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Lists").size(pt(64.0))),
            place(Top + Left).at(inches(1.0), inches(2.1)).body(
                boxed().width(inches(6.6)).body(
                    list([
                        text("an ordinary bullet").into_content(),
                        text("one carrying ") + math("sigma^2") + text(" inline"),
                        text("one long enough to wrap, so the hanging indent under the marker shows")
                            .into_content(),
                    ])
                    .leading(em(0.4))
                    .spacing(em(0.7)),
                ),
            ),
            place(Top + Right).at(inches(-1.0), inches(2.1)).body(
                boxed().width(inches(6.6)).body(
                    styled().leading(em(0.4)).spacing(em(0.7)).align(Left).body(
                        enumerate(findings)
                            + v(inches(0.5))
                            // The engine reserves no marker. Choosing one is a
                            // setting, not a feature (§14).
                            + list([
                                text("a marker the deck chose"),
                                text("and its second item"),
                            ])
                            .list_marker("→")
                            .fill(ACCENT),
                    ),
                ),
            ),
            place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
                text("The body starts half an em after the widest marker, so 10. and 1. line up.")
                    .size(pt(26.0))
                    .fill(DIM),
            ),
        ])
        .run()
}
