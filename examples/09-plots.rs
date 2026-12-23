//! 09 — Plots: axes, series, and nothing rasterised.
//!
//! A curve is a path, a tick label is glyphs, a legend is a sample and a word.
//! So a plot exports to PDF as vectors, can be handed new numbers while it is
//! on screen without anything around it moving — and can be *looked into*.
//!
//!     stage run examples/09-plots.rs
//!
//! **Try:** put the pointer over the curve and turn the wheel. The plot does
//! not get bigger: its *ranges* get narrower about the value under the
//! pointer, the ticks are chosen again at round values for what is showing,
//! and the axes stay on the edges of the frame. Drag to slide it. Over the
//! numbers along the bottom the wheel stretches that axis alone; over the
//! numbers up the side, the other. Escape puts it back. Control-wheel is still
//! the slide, which makes the plot bigger the way it makes anything bigger.
//!
//! **A label is content.** The curve below is keyed by its equation and the
//! threshold is labelled with a fraction, by the same `math(..)` that writes
//! mathematics anywhere else on a slide. There is no second notation hiding in
//! a string: `"$1/e$"` is a dollar sign, a fraction bar and another dollar
//! sign, and is drawn as exactly that.
//!
//! **The key is asked for.** A plot has no legend until `.legend()` says so,
//! and each entry is drawn by the series it names — a length of line for the
//! curve, a dot for the scatter, never a line through points nobody joined.
//!
//! The second slide says with steps what the wheel says by hand, which is how
//! a zoom gets into a recording or a handout. `19-plot-styles.rs` is the rest
//! of what a plot can be told.
//!
//! The data here is a closed form; a CSV the deck reads would do as well. The
//! engine deliberately has no binning or fitting: counting samples into bins
//! is nine lines of Rust, and doing it here would make the engine the owner of
//! choices — how many bins, what becomes of a `NaN` — that are the author's.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

/// The decay length, in kilometres.
const TAU: f64 = 2.4;

fn decay() -> Vec<[f64; 2]> {
    (0..=60).map(|i| f64::from(i) / 10.0).map(|x| [x, (-x / TAU).exp()]).collect()
}

/// The plot both slides draw: a modelled curve, what was observed, and the
/// level at which the amplitude has fallen to a fraction `1/e` of itself.
fn amplitude() -> PlotBuilder {
    let modelled = decay();
    let observed: Vec<[f64; 2]> = modelled.iter().copied().step_by(10).collect();
    plot()
        .size(inches(9.6), inches(5.2))
        // Half the size of the prose rather than the two fifths a plot takes
        // by default: an equation's exponent is small, and this one is read.
        .text_size(em(0.5))
        .x_label("offset (km)")
        .y_label("amplitude")
        // Stated, not fitted: an axis that follows the data makes a
        // converging solver look like it is standing still.
        .x_range(0.0, 6.0)
        .y_range(0.0, 1.0)
        .grid()
        .ink(DIM)
        .legend()
        // Keyed by its equation. Any content will do for a name.
        .series(curve(math("e^(-x/tau)"), &modelled).colour(COOL).width(pt(3.0)))
        .series(scatter("observed", &observed).colour(ACCENT).marker_size(pt(9.0)))
        // A level worth pointing at, labelled with a fraction.
        .guide(yline(1.0 / std::f64::consts::E).dashed().label(math("1/e")))
        .note_on(Top + Right, [TAU, 1.0 / std::f64::consts::E], math("x = tau"))
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Plots")
        .font("Arial")
        .text_size(pt(28.0))
        .slide(content![
            place(Top + Left).at(inches(0.8), inches(0.7)).body(text("Plots").size(pt(60.0))),
            place(Top + Left).at(inches(0.8), inches(1.9)).body(amplitude()),
            place(Top + Left).at(inches(11.0), inches(2.2)).body(
                boxed().width(inches(4.2)).body(
                    styled().fill(DIM).leading(em(0.45)).body(
                        text("A curve keyed by its equation, a scatter keyed by its dots, and a threshold labelled with a fraction. Turn the wheel over it."),
                    ),
                ),
            ),
        ])
        // The same plot, named, so that steps can say which part of it to
        // show. Each is drawn again over the ranges it names rather than
        // magnified, so the ticks are round values at every step.
        .slide(
            slide(content![
                place(Top + Left)
                    .at(inches(0.8), inches(0.7))
                    .body(text("Looking into one").size(pt(60.0))),
                place(Top + Left).at(inches(0.8), inches(1.9)).body(amplitude().name("decay")),
                place(Top + Left).at(inches(11.0), inches(2.2)).body(
                    boxed().width(inches(4.2)).body(
                        styled().fill(DIM).leading(em(0.45)).body(
                            text("Three steps: the knee of the curve, then the same stretch of offset at full height, then the whole plot again."),
                        ),
                    ),
                ),
            ])
            .step(zoom_plot("decay", (1.8, 3.0), (0.25, 0.5)).label("the knee"))
            .step(zoom_plot_y("decay", 0.0, 1.0).label("the same offsets, whole"))
            .step(whole_plot("decay")),
        )
        .run()
}
