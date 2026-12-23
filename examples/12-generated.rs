//! 12 — The deck computes.
//!
//! This is the reason a deck is a program rather than a document. Loops,
//! functions, iterators, `format!`, a CSV reader, a solver — all of it is
//! already in the language, and the engine never has to grow a feature for it
//! (AGENTS.md §15b).
//!
//!     stage run examples/12-generated.rs
//!
//! **Try:** add a row to `READINGS`. The table grows, the colours follow the
//! rule, and the slide count in the corner changes on its own.
//!
//! Three things are computed here: a table built row by row, a slide built by
//! a function, and a run of slides built from an iterator.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");
const MONO: &str = "Courier New";

/// The data. In a real deck this is a file the deck reads.
const READINGS: &[(&str, f64, &str)] = &[
    ("Potassium", 1.42, "%"),
    ("Thorium", 12.70, "ppm"),
    ("Uranium", 3.15, "ppm"),
    ("Chargeability", 2.31, "ms"),
];

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("The deck computes")
        .font("Arial")
        .text_size(pt(32.0))
        .slide(table())
        // A run of slides from an iterator: one per reading, no copy-paste.
        .slides(READINGS.iter().map(|&(name, value, unit)| detail(name, value, unit)))
        .run()
}

/// One row of content per row of numbers. The engine has no table feature and
/// needs none.
fn table() -> Content {
    let mut rows = Content::new();
    for &(name, value, unit) in READINGS {
        // Four words of Rust the engine never sees.
        let ink = if value > 3.0 { ACCENT } else { COOL };
        rows = rows
            + text(format!("{name:<15}")).font(MONO)
            + text(format!("{value:>6.2} {unit}")).font(MONO).fill(ink)
            + linebreak();
    }
    content![
        place(Top + Left).at(inches(1.0), inches(0.7)).body(text("From data").size(pt(60.0))),
        place(Top + Left).at(inches(1.0), inches(2.2)).body(rows.leading(em(0.55))),
        place(Bottom + Left).at(inches(1.0), inches(-0.8)).body(
            text("Readings over 3 are picked out. That rule is one line, and it lives in the deck.")
                .size(pt(26.0))
                .fill(DIM),
        ),
    ]
}

/// A slide is a value, so it can come back from a function.
fn detail(name: &str, value: f64, unit: &str) -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(0.7)).body(text(name).size(pt(60.0)).fill(COOL)),
        place(Horizon + Center)
            .body(text(format!("{value:.2} {unit}")).size(pt(120.0))),
        place(Bottom + Right)
            .at(inches(-0.6), inches(-0.5))
            .body(counter("page") + text(" / ") + counter("total"))
            .size(pt(28.0))
            .fill(DIM),
    ]
}
