//! 03 — Placement: anchors and offsets.
//!
//! Absolute placement is first-class here, not an escape hatch (AGENTS.md
//! §4.2). An **anchor** says which corner an offset is measured from, so a
//! caption pinned near the bottom-right stays pinned however the page changes
//! size.
//!
//!     stage run examples/03-place.rs
//!
//! **The rule.** An offset is *added* to the anchor. From a top or left edge
//! that means a positive number moves inwards; from a bottom or right edge a
//! negative one does. The first slide sets nine labels with exactly that rule
//! and no other arithmetic.
//!
//! **Try:** the second slide shows that `place` resolves against the frame it
//! is *in*. Put something inside a box and its coordinates are the box's.

use stage::prelude::*;

const DIM: Color = hex("#93A0B6");
const EDGE: Color = hex("#3A465C");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Placement")
        .font("Arial")
        .text_size(pt(30.0))
        .slide(anchors())
        .slide(nesting())
        .run()
}

/// The nine anchors, written once. A deck is a program, so a row of
/// placements is a loop rather than nine near-identical lines.
fn anchors() -> Content {
    let mut out = content![
        place(Horizon + Center)
            .dy(inches(-1.4))
            .body(text("the nine anchors of the page").size(pt(40.0)).fill(DIM)),
    ];
    for y in [Top, Horizon, Bottom] {
        for x in [Left, Center, Right] {
            // Inwards from whichever edge the anchor names.
            let dx = match x {
                Left => inches(0.6),
                Center => inches(0.0),
                Right => inches(-0.6),
            };
            let dy = match y {
                Top => inches(0.5),
                Horizon => inches(0.0),
                Bottom => inches(-0.5),
            };
            let at = y + x;
            out = out + place(at).at(dx, dy).body(text(at.describe()));
        }
    }
    out
}

/// A container is a coordinate system.
fn nesting() -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Inside a box").size(pt(60.0))),
        // The offsets below are the *box's*, not the page's: "inwards from
        // that edge" still holds, but the edge is the box's edge.
        place(Top + Left).at(inches(1.0), inches(2.2)).body(
            boxed()
                .width(inches(14.0))
                .height(inches(4.5))
                .stroke(EDGE, inches(0.02))
                .radius(inches(0.12))
                .inset(inches(0.3))
                .body(content![
                    place(Top + Left).body(text("top + left of the box")),
                    place(Horizon + Center).body(text("horizon + center")),
                    place(Bottom + Right).body(text("bottom + right")),
                ]),
        ),
        place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
            boxed().width(inches(14.0)).body(
                text("Nesting boxes nests coordinates, which is how a figure and its label move together.")
                    .size(pt(26.0))
                    .fill(DIM),
            ),
        ),
    ]
}
