//! 04 — Boxes: the container primitive.
//!
//! A box is a rectangle that may have a width, a fill, a border, rounded
//! corners, padding, and something inside it. Title cards, highlighted
//! warnings, legends and black occlusion panels are all this one thing.
//!
//!     stage run examples/04-boxes.rs
//!
//! **Try:** delete `.width(..)` from the first box. A box with no width fits
//! its contents; with one, it constrains them and the text inside wraps.
//!
//! **A gotcha worth meeting early.** A placement supplies the alignment for
//! the text inside it, so a paragraph in a box placed at `Top + Right` comes
//! out right-aligned. That is usually what you want for a page number and
//! never what you want for a paragraph — say `.align(Left)` on the paragraph
//! and the inner scope wins.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Boxes")
        .font("Arial")
        .text_size(pt(30.0))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Boxes").size(pt(64.0))),
            place(Top + Left).at(inches(1.0), inches(2.1)).body(
                boxed()
                    .width(inches(6.4))
                    .fill(transparentize(COOL, 85.0))
                    .stroke(COOL, inches(0.03))
                    .radius(inches(0.15))
                    .inset(inches(0.35))
                    .body(text("Filled, stroked, rounded, and padded away from its own edge.")),
            ),
            place(Top + Right).at(inches(-1.0), inches(2.1)).body(
                boxed()
                    .width(inches(6.4))
                    .height(inches(2.2))
                    .stroke(ACCENT, inches(0.03))
                    .radius(inches(0.15))
                    .inset(inches(0.35))
                    // Without `.align(Left)` this paragraph would be
                    // right-aligned, because the placement it sits in is.
                    .body(
                        text("A stated height as well, and a paragraph told to stay left.")
                            .fill(ACCENT)
                            .align(Left),
                    ),
            ),
            // `.clip()` cuts whatever is inside to the box's own shape,
            // rounded corners included.
            place(Top + Left).at(inches(1.0), inches(5.2)).body(
                boxed()
                    .width(inches(5.0))
                    .height(inches(2.4))
                    .radius(inches(0.4))
                    .clip()
                    .body(rotate(
                        -20.0,
                        shape(inches(-2.0), inches(0.0))
                            .to(inches(9.0), inches(0.0))
                            .to(inches(9.0), inches(4.0))
                            .to(inches(-2.0), inches(4.0))
                            .close()
                            .fill(COOL),
                    )),
            ),
            place(Top + Left)
                .at(inches(1.0), inches(7.8))
                .body(text("a rotated shape, clipped to a rounded box").size(pt(26.0)).fill(DIM)),
            // Draw order is source order (§12), so a box written later sits on
            // top of one written earlier. That is the whole layering model.
            place(Top + Left).at(inches(7.6), inches(5.2)).body(
                boxed().width(inches(5.0)).height(inches(2.4)).fill(transparentize(COOL, 60.0)).body(text("")),
            ),
            place(Top + Left).at(inches(8.6), inches(5.9)).body(
                boxed()
                    .fill(transparentize(Color::BLACK, 20.0))
                    .stroke(ACCENT, inches(0.02))
                    .radius(inches(0.08))
                    .inset(inches(0.2))
                    .body(text("on top, because it is written later").fill(ACCENT).size(pt(26.0))),
            ),
        ])
        .run()
}
