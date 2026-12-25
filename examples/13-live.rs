//! 13 — Live values: a region somebody else fills in.
//!
//! A deck can leave a hole and let a *running program* put the number in it.
//! The deck says what it looks like and what it is called; the program says
//! what it is, as often as it likes, while the slide is on screen.
//!
//!     stage run examples/13-live.rs
//!
//! The protocol is language-independent and the client is a couple of hundred
//! lines with no dependencies — `examples/live/stage_live.py` — so the program
//! on the other end can be Python, C, Julia or MATLAB. `examples/demo` runs one:
//! `solver.py` iterates and drives a live curve while its slide is up.
//!
//! **Try:** run this as it is, and what you see is the placeholders: it starts
//! no program, and they are what a printed handout shows, which is why they are
//! styled rather than blank. Then give it one. The protocol is the program's
//! own standard input and output, so the deck is what starts it -- there is
//! nothing to connect to from another terminal -- and one line before `.run()`
//! does it:
//!
//!     .program(Program::new("python").arg("my_solver.py"))
//!
//! where `my_solver.py` imports that client and calls
//! `live.series("residual", ..)`, `live.scalar("misfit", ..)` and
//! `live.text("verdict", ..)`. `examples/demo/solver.py` is one to copy. On a
//! Mac the command is `python3`; there is no `python`.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Live values")
        .font("Arial")
        .text_size(pt(32.0))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("Watching it converge").size(pt(60.0))),
            // A live plot: the deck fixes the axes, the colour and the wording,
            // and an external program supplies the points. Stating the ranges
            // matters here -- an axis that rescales with every point makes a
            // converging solver look like it is standing still.
            place(Top + Left).at(inches(1.0), inches(2.0)).body(live(
                "residual",
                plot()
                    .size(inches(8.6), inches(5.0))
                    .x_label("iteration")
                    .y_label("misfit")
                    .x_range(0.0, 60.0)
                    .y_range(0.0, 1.0)
                    .grid()
                    .ink(DIM)
                    .series(curve("residual", &[]).colour(ACCENT).width(inches(0.04))),
            )),
            // A live scalar. The placeholder fixes the style as well as the
            // space, so an update replaces the value and never the typeface --
            // the program need not know a typeface exists.
            place(Top + Left).at(inches(10.6), inches(2.4)).body(text("misfit").fill(COOL)),
            place(Top + Left)
                .at(inches(10.6), inches(3.1))
                .body(live("misfit", text("—").size(pt(72.0))).decimals(4)),
            place(Top + Left)
                .at(inches(10.6), inches(4.6))
                .body(live("verdict", text("waiting").size(pt(30.0)).fill(DIM))),
        ])
        .run()
}
