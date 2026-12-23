//! 08 — Figures: raster and vector.
//!
//! A PNG or JPEG becomes a texture; an SVG is parsed into this project's own
//! paths, so it stays sharp however far the camera goes in. Both are placed
//! the same way, and both are rectangles in the layout rather than modes.
//!
//!     stage run examples/08-figures.rs
//!
//! **Try:** scroll to zoom into the tiger, then into the photograph. The
//! tiger is several hundred paths and stays crisp at any magnification; the
//! photograph is re-read from its file at whatever resolution the camera is
//! asking for, so its detail keeps arriving until the pixels run out.
//!
//! Then press `s` while you are in there. The screen goes into shadow around
//! the pointer and the view stays where you found it: the wheel now sizes the
//! light, ctrl-wheel still zooms, and escape puts it out (§18b). That is how
//! you say *this whisker*, to a room, without zooming until it is all there
//! is.
//!
//! And press ctrl-`e` to arrange the slide by hand (§58b). Drag the tiger's
//! panel somewhere else and the corner of the window says which line of this
//! file to change and what it should say. Click the annotation over Mars, then
//! click again without moving: the first click has the annotation, because it
//! is drawn on top, and the second has the planet under it. Nothing is written
//! here; ctrl-`e` again leaves, and shift-`u` puts everything back.
//!
//! The assets are public domain and live in `examples/assets`, which is what
//! `assets(..)` points at: a deck says where its figures live, and never
//! assumes the working directory (§28). `examples/assets/CREDITS.md` records
//! where each came from.

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Figures")
        .font("Arial")
        .text_size(pt(26.0))
        .assets(deck_root!().join("assets"))
        .slide(content![
            place(Top + Left).at(inches(0.8), inches(0.7)).body(text("Figures").size(pt(60.0))),
            // Give one dimension and the other follows the aspect ratio.
            place(Top + Left).at(inches(0.8), inches(2.0)).body(image("mars.jpg").width(inches(4.2))),
            // Source order is draw order (§12), so this panel sits on the
            // figure and its words sit on the panel.
            place(Top + Left).at(inches(1.1), inches(5.4)).body(
                boxed()
                    .fill(transparentize(Color::BLACK, 25.0))
                    .stroke(ACCENT, inches(0.02))
                    .radius(inches(0.08))
                    .inset(inches(0.18))
                    .body(text("annotated in place").fill(ACCENT)),
            ),
            place(Top + Left).at(inches(0.8), inches(6.4)).body(text("a raster: a texture").fill(DIM)),
            // On a light panel, because an SVG with no `fill` of its own is
            // black by the specification and this slide is not. A figure sits
            // inside a box like anything else.
            place(Top + Left).at(inches(5.6), inches(2.0)).body(
                boxed()
                    .fill(hex("#E8E4DA"))
                    .radius(inches(0.12))
                    .inset(inches(0.15))
                    .body(image("tiger.svg").width(inches(4.0))),
            ),
            place(Top + Left).at(inches(5.6), inches(6.4)).body(text("an SVG: 240 contours").fill(DIM)),
            // Opacity belongs to a subtree, so a figure and whatever is
            // grouped with it fade together and keep their relation.
            place(Top + Left)
                .at(inches(10.6), inches(2.0))
                .body(opacity(0.5, rotate(-8.0, image("earth.jpg").width(inches(4.2))))),
            place(Top + Left)
                .at(inches(10.6), inches(6.4))
                .body(text("rotated, at 50% opacity").fill(DIM)),
            place(Bottom + Left).at(inches(0.8), inches(-0.6)).body(
                boxed().width(inches(14.4)).body(
                    text("Opacity belongs to a subtree, so a figure and whatever is grouped with it fade together and keep their relation to each other.")
                        .fill(DIM),
                ),
            ),
        ])
        .run()
}
