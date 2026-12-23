//! 11 — States: a slide that changes while it is on screen.
//!
//! A slide is not one picture. Each press of the forward key applies a named
//! change to the scene already there — reveal something, fade something,
//! send the camera somewhere — so what used to be four near-identical slides
//! is one slide and three steps (AGENTS.md §20).
//!
//!     stage run examples/11-states.rs
//!
//! **Try:** right arrow four times, then left arrow back. Moving between
//! states is order-free: each state carries the *final* value of everything it
//! touches, so going from the fourth back to the first is the same operation
//! as stepping forward.
//!
//! Anything a later step *shows* starts hidden — otherwise showing it would do
//! nothing — and the camera framing is derived from the object's own bounds,
//! so moving the figure moves what the camera does with it.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("States")
        .font("Arial")
        .text_size(pt(32.0))
        .assets(deck_root!().join("assets"))
        .slide(
            slide(content![
                place(Top + Left).at(inches(1.0), inches(0.7)).body(text("States").size(pt(60.0))),
                place(Top + Left).at(inches(1.0), inches(2.0)).body(tag(
                    "figure",
                    image("earth.jpg").width(inches(5.6)),
                )),
                place(Top + Right).at(inches(-1.2), inches(4.2)).body(tag(
                    "claim",
                    boxed()
                        .stroke(ACCENT, inches(0.03))
                        .radius(inches(0.12))
                        .inset(inches(0.3))
                        .body(text("2.31 ppm").fill(ACCENT).size(pt(56.0))),
                )),
                place(Bottom + Left).at(inches(1.0), inches(-1.2)).body(tag(
                    "conclusion",
                    text("Nothing above writes a coordinate or a camera transform.").fill(COOL),
                )),
            ])
            .step(look_at("figure").label("the figure"))
            .step(show("claim").look_at("claim").dim("figure", 0.3).label("the reading"))
            .step(show("conclusion").whole_slide().dim("figure", 1.0).label("the point")),
        )
        .run()
}
