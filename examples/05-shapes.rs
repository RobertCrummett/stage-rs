//! 05 — Shapes: everything a rectangle is not.
//!
//! `boxed` covers rectangles and their borders, which is most of what a slide
//! needs. `shape` is the rest: a rule under a heading, a bracket, a connector
//! between two figures, an arrow, a triangle.
//!
//!     stage run examples/05-shapes.rs
//!
//! **Try:** move a control point in `curve(..)`. The two control points pull
//! the line towards them; the third argument is where it ends.
//!
//! A figure made of several strokes is **one** shape with the pen lifted
//! between them -- `move_to` -- so it is placed as one thing and its strokes
//! keep their positions relative to each other. The coil at the bottom is
//! seven arcs in one shape; drawn as seven shapes, each would be placed by its
//! own box and they would all land on the same corner.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

/// A coil of `turns` half-turns, each `pitch` wide, as one shape.
///
/// The pen is lifted between the arcs, so they are separate strokes -- which
/// is what lets a deck draw the back half of a coil, then a core over it, then
/// the front half -- and one placed item, which is what keeps them together.
fn coil(turns: usize, pitch: f64) -> ShapeBuilder {
    let height = inches(0.8);
    let mut pen = shape(inches(0.0), height);
    for turn in 0..turns {
        let left = inches(pitch * turn as f64);
        let right = inches(pitch * (turn + 1) as f64);
        if turn > 0 {
            pen = pen.move_to(left, height);
        }
        pen = pen.curve((left, inches(0.0)), (right, inches(0.0)), (right, height));
    }
    pen.stroke(ACCENT, pt(5.0))
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Shapes")
        .font("Arial")
        .text_size(pt(26.0))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Shapes").size(pt(64.0))),
            // A shape's coordinates are its own; `place` puts the box they
            // describe wherever it goes, exactly as it does any other content.
            place(Top + Left).at(inches(1.2), inches(2.3)).body(
                shape(inches(0.0), inches(2.0))
                    .to(inches(2.0), inches(2.0))
                    .to(inches(1.0), inches(0.0))
                    .close()
                    .fill(ACCENT),
            ),
            place(Top + Left).at(inches(1.2), inches(4.7)).body(text("a filled triangle").fill(DIM)),
            place(Top + Left).at(inches(5.0), inches(2.3)).body(
                shape(inches(0.0), inches(2.0))
                    .curve(
                        (inches(2.2), inches(2.2)),
                        (inches(1.4), inches(0.0)),
                        (inches(4.0), inches(0.4)),
                    )
                    .stroke(COOL, pt(6.0)),
            ),
            place(Top + Left).at(inches(5.0), inches(4.7)).body(text("one cubic curve").fill(DIM)),
            place(Top + Left).at(inches(10.5), inches(2.3)).body(
                shape(inches(0.0), inches(0.0))
                    .to(inches(3.6), inches(0.0))
                    .to(inches(3.6), inches(2.0))
                    .to(inches(0.0), inches(2.0))
                    .close()
                    .fill(transparentize(COOL, 80.0))
                    .stroke(COOL, pt(3.0)),
            ),
            place(Top + Left)
                .at(inches(10.5), inches(4.7))
                .body(text("filled and stroked at once").fill(DIM)),
            // One shape, seven strokes: the pen is lifted between the turns of
            // the coil, so the whole figure is placed once and centred as one.
            place(Top + Center).at(inches(0.0), inches(5.6)).body(coil(7, 0.7)),
            place(Top + Center)
                .at(inches(0.0), inches(6.6))
                .body(text("seven arcs, one shape, centred as one").fill(DIM)),
            place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
                boxed().width(inches(14.0)).body(
                    text("Negative coordinates are fine: the shape's frame starts at the smallest of them, and nothing is quietly moved.")
                        .fill(DIM),
                ),
            ),
        ])
        .run()
}
